//! Nybble Nock virtual machine.

use crate::arena::Arena;
use crate::noun::Noun;
use crate::op::{Instr, Op};
use crate::tree;

/// Runtime error
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VmError {
    StackUnderflow,
    AtomExpected(Noun),
    CellExpected(Noun),
    LoobeanExpected(Noun),
    TreeError(tree::TreeError),
    Crash,
}

impl From<tree::TreeError> for VmError {
    fn from(e: tree::TreeError) -> Self {
        VmError::TreeError(e)
    }
}

/// A running VM instance.
pub struct Vm<'a> {
    arena: &'a mut Arena,
    stack: Vec<Noun>,
    /// Simple-encoded program
    code: &'a [u32],
    pc: usize,
}

impl<'a> Vm<'a> {
    pub fn new(arena: &'a mut Arena, code: &'a [u32], subject: Noun) -> Self {
        Vm {
            arena,
            stack: vec![subject],
            code,
            pc: 0,
        }
    }

    /// Run until completion or error.
    pub fn run(&mut self) -> Result<Noun, VmError> {
        loop {
            let instr = self.fetch();
            if instr.op == Op::Read && instr.imm == 0 {
                // /0 = return
                return self.pop();
            }
            self.execute(instr)?;
        }
    }

    fn fetch(&mut self) -> Instr {
        if self.pc >= self.code.len() {
            // Reading past end yields /0 (return)
            Instr::new(Op::Read, 0)
        } else {
            let word = self.code[self.pc];
            self.pc += 1;
            Instr::from_simple(word)
        }
    }

    fn execute(&mut self, instr: Instr) -> Result<(), VmError> {
        match instr.op {
            Op::Read => {
                // /x - read address x from TOS
                let n = self.pop()?;
                let result = tree::read(self.arena, n, instr.imm)?;
                self.push(result);
            }
            Op::Lit => {
                // $x - replace TOS with literal
                self.pop()?;
                self.push(Noun::imm(instr.imm));
            }
            Op::Run => {
                // ]* - pop formula and subject, eval
                let subject = self.pop()?;
                let formula = self.pop()?;
                let result = self.call_formula(formula, subject)?;
                self.push(result);
            }
            Op::CellP => {
                // ^? - push 0 if cell, 1 if atom
                let n = self.pop()?;
                let is_cell = n.arena_index()
                    .map(|i| self.arena.is_cell(i))
                    .unwrap_or(false);
                self.push(if is_cell { Noun::YES } else { Noun::NO });
            }
            Op::Inc => {
                // + - increment
                let n = self.pop()?;
                let val = n.as_immediate().ok_or(VmError::AtomExpected(n))?;
                self.push(Noun::imm(val.wrapping_add(1)));
            }
            Op::Eql => {
                // ]= - deep equality
                let b = self.pop()?;
                let a = self.pop()?;
                let equal = self.deep_equal(a, b);
                self.push(if equal { Noun::YES } else { Noun::NO });
            }
            Op::If => {
                // ]?{a - conditional jump
                let cond = self.pop()?;
                let val = cond.as_immediate().ok_or(VmError::LoobeanExpected(cond))?;
                match val {
                    0 => {} // true, fall through
                    1 => {
                        // false, jump forward
                        self.pc += instr.imm as usize;
                    }
                    _ => return Err(VmError::LoobeanExpected(cond)),
                }
            }
            Op::Thin => {
                // ~; - end hint (no effect for now)
            }
            Op::Let => {
                // .] - cons in reverse: a b -- [b a]
                let b = self.pop()?;
                let a = self.pop()?;
                let cell = self.arena.alloc_cell(b, a);
                self.push(Noun::from_arena(cell));
            }
            Op::Call => {
                // !x - shorthand for [ . /x ]*
                if instr.imm == 0 {
                    return Err(VmError::Crash);
                }
                let subject = self.peek()?;
                let formula = tree::read(self.arena, subject, instr.imm)?;
                let result = self.call_formula(formula, subject)?;
                self.pop()?;
                self.push(result);
            }
            Op::Hint => {
                // ]~x - consume hint value (ignore for now)
                self.pop()?;
            }
            Op::Sys => {
                // \x - system call (unimplemented)
                todo!("sys call {}", instr.imm);
            }
            Op::Cons => {
                // ] - cons: a b -- [a b]
                let b = self.pop()?;
                let a = self.pop()?;
                let cell = self.arena.alloc_cell(a, b);
                self.push(Noun::from_arena(cell));
            }
            Op::Dup => {
                // [ - duplicate TOS
                let n = self.peek()?;
                self.push(n);
            }
            Op::Exch => {
                // . - exchange top two
                let b = self.pop()?;
                let a = self.pop()?;
                self.push(b);
                self.push(a);
            }
            Op::Then => {
                // }{a - unconditional jump
                self.pc += instr.imm as usize;
            }
        }
        Ok(())
    }

    fn call_formula(&mut self, formula: Noun, subject: Noun) -> Result<Noun, VmError> {
        // For now, formula must be a cell containing simple-encoded code
        // TODO: support noun-as-formula compilation
        // For testing, we'll handle literal code pointers specially
        
        // Actually, we need to handle this properly.
        // For now, let's just error - we'll implement formula compilation later
        let _ = (formula, subject);
        todo!("formula execution not yet implemented")
    }

    fn deep_equal(&self, a: Noun, b: Noun) -> bool {
        if a.0 == b.0 {
            return true;
        }
        // Both must be arena refs to possibly be equal
        let (ai, bi) = match (a.arena_index(), b.arena_index()) {
            (Some(ai), Some(bi)) => (ai, bi),
            _ => return false,
        };
        // Get cells
        let (a_car, a_cdr) = match self.arena.get_cell(ai) {
            Some(c) => c,
            None => return false,
        };
        let (b_car, b_cdr) = match self.arena.get_cell(bi) {
            Some(c) => c,
            None => return false,
        };
        self.deep_equal(a_car, b_car) && self.deep_equal(a_cdr, b_cdr)
    }

    fn push(&mut self, n: Noun) {
        self.stack.push(n);
    }

    fn pop(&mut self) -> Result<Noun, VmError> {
        self.stack.pop().ok_or(VmError::StackUnderflow)
    }

    fn peek(&self) -> Result<Noun, VmError> {
        self.stack.last().copied().ok_or(VmError::StackUnderflow)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::op::Op;

    fn code(instrs: &[(Op, u32)]) -> Vec<u32> {
        instrs.iter().map(|&(op, imm)| Instr::new(op, imm).to_simple()).collect()
    }

    #[test]
    fn test_identity() {
        // /1 - return the subject
        let mut arena = Arena::new();
        let program = code(&[(Op::Read, 1)]);
        let mut vm = Vm::new(&mut arena, &program, Noun::imm(42));
        assert_eq!(vm.run().unwrap(), Noun::imm(42));
    }

    #[test]
    fn test_lit() {
        // $99 - replace with literal
        let mut arena = Arena::new();
        let program = code(&[(Op::Lit, 99)]);
        let mut vm = Vm::new(&mut arena, &program, Noun::imm(0));
        assert_eq!(vm.run().unwrap(), Noun::imm(99));
    }

    #[test]
    fn test_inc() {
        // + - increment
        let mut arena = Arena::new();
        let program = code(&[(Op::Inc, 0)]);
        let mut vm = Vm::new(&mut arena, &program, Noun::imm(5));
        assert_eq!(vm.run().unwrap(), Noun::imm(6));
    }

    #[test]
    fn test_dup_cons() {
        // [ ] - dup then cons: 5 -> [5 5]
        let mut arena = Arena::new();
        let program = code(&[(Op::Dup, 0), (Op::Cons, 0)]);
        let mut vm = Vm::new(&mut arena, &program, Noun::imm(5));
        let result = vm.run().unwrap();
        let (car, cdr) = arena.get_cell(result.arena_index().unwrap()).unwrap();
        assert_eq!(car.as_immediate(), Some(5));
        assert_eq!(cdr.as_immediate(), Some(5));
    }

    #[test]
    fn test_exch() {
        // [ 1 . ] - dup, lit 1, exch, cons: x -> [1 x]
        // stack: x | x x | x 1 | 1 x | [1 x]
        let mut arena = Arena::new();
        let program = code(&[
            (Op::Dup, 0),
            (Op::Lit, 1),
            (Op::Exch, 0),
            (Op::Cons, 0),
        ]);
        let mut vm = Vm::new(&mut arena, &program, Noun::imm(5));
        let result = vm.run().unwrap();
        let (car, cdr) = arena.get_cell(result.arena_index().unwrap()).unwrap();
        assert_eq!(car.as_immediate(), Some(1));
        assert_eq!(cdr.as_immediate(), Some(5));
    }

    #[test]
    fn test_let() {
        // [ 1 .] - dup, lit 1, let: x -> [1 x]
        let mut arena = Arena::new();
        let program = code(&[
            (Op::Dup, 0),
            (Op::Lit, 1),
            (Op::Let, 0),
        ]);
        let mut vm = Vm::new(&mut arena, &program, Noun::imm(5));
        let result = vm.run().unwrap();
        let (car, cdr) = arena.get_cell(result.arena_index().unwrap()).unwrap();
        assert_eq!(car.as_immediate(), Some(1));
        assert_eq!(cdr.as_immediate(), Some(5));
    }

    #[test]
    fn test_read_cell() {
        // /2 - get car
        let mut arena = Arena::new();
        let cell = arena.alloc_cell(Noun::imm(1), Noun::imm(2));
        let program = code(&[(Op::Read, 2)]);
        let mut vm = Vm::new(&mut arena, &program, Noun::from_arena(cell));
        assert_eq!(vm.run().unwrap(), Noun::imm(1));
    }

    #[test]
    fn test_cellp_cell() {
        let mut arena = Arena::new();
        let cell = arena.alloc_cell(Noun::imm(1), Noun::imm(2));
        let program = code(&[(Op::CellP, 0)]);
        let mut vm = Vm::new(&mut arena, &program, Noun::from_arena(cell));
        assert_eq!(vm.run().unwrap(), Noun::YES); // 0 = yes, is cell
    }

    #[test]
    fn test_cellp_atom() {
        let mut arena = Arena::new();
        let program = code(&[(Op::CellP, 0)]);
        let mut vm = Vm::new(&mut arena, &program, Noun::imm(42));
        assert_eq!(vm.run().unwrap(), Noun::NO); // 1 = no, not cell
    }

    #[test]
    fn test_eql_same() {
        let mut arena = Arena::new();
        let program = code(&[
            (Op::Dup, 0),
            (Op::Eql, 0),
        ]);
        let mut vm = Vm::new(&mut arena, &program, Noun::imm(42));
        assert_eq!(vm.run().unwrap(), Noun::YES);
    }

    #[test]
    fn test_eql_diff() {
        let mut arena = Arena::new();
        let program = code(&[
            (Op::Dup, 0),
            (Op::Lit, 99),
            (Op::Eql, 0),
        ]);
        let mut vm = Vm::new(&mut arena, &program, Noun::imm(42));
        assert_eq!(vm.run().unwrap(), Noun::NO);
    }

    #[test]
    fn test_if_true() {
        // subject=99, [ [ 0 ]?{ 't }{ 'f } ]
        // dup, dup, lit 0, if(skip 2 on false), lit 't', then(skip 1), lit 'f'
        // When cond=0 (true): fall through to 't'
        let mut arena = Arena::new();
        let program = code(&[
            (Op::Dup, 0),   // 99 99
            (Op::Lit, 0),   // 99 0 (true)
            (Op::If, 2),    // 99, skip 2 if false
            (Op::Lit, 116), // 't'
            (Op::Then, 1),  // skip else
            (Op::Lit, 102), // 'f'
        ]);
        let mut vm = Vm::new(&mut arena, &program, Noun::imm(99));
        assert_eq!(vm.run().unwrap(), Noun::imm(116)); // 't'
    }

    #[test]
    fn test_if_false() {
        // Same but with cond=1 (false)
        let mut arena = Arena::new();
        let program = code(&[
            (Op::Dup, 0),   // 99 99
            (Op::Lit, 1),   // 99 1 (false)
            (Op::If, 2),    // 99, skip 2 if false -> skip to lit 'f'
            (Op::Lit, 116), // 't' - skipped
            (Op::Then, 1),  // skip else - skipped
            (Op::Lit, 102), // 'f'
        ]);
        let mut vm = Vm::new(&mut arena, &program, Noun::imm(99));
        assert_eq!(vm.run().unwrap(), Noun::imm(102)); // 'f'
    }

    #[test]
    fn test_then() {
        let mut arena = Arena::new();
        let program = code(&[
            (Op::Then, 1),  // skip 1
            (Op::Lit, 42),  // skipped
            (Op::Lit, 99),
        ]);
        let mut vm = Vm::new(&mut arena, &program, Noun::imm(0));
        assert_eq!(vm.run().unwrap(), Noun::imm(99));
    }

    #[test]
    fn test_crash() {
        let mut arena = Arena::new();
        let program = code(&[(Op::Call, 0)]); // !0 = crash
        let mut vm = Vm::new(&mut arena, &program, Noun::imm(0));
        assert_eq!(vm.run(), Err(VmError::Crash));
    }
}
