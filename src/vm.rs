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

/// Stack entry: noun + ownership flag, no arena ref.
#[derive(Clone, Copy)]
struct StackNoun {
    noun: Noun,
    owned: bool,
}

impl StackNoun {
    fn borrowed(noun: Noun) -> Self {
        StackNoun { noun, owned: false }
    }

    fn owned(noun: Noun) -> Self {
        StackNoun { noun, owned: true }
    }
}

/// Handle to a noun with arena ref for rc management.
struct NounRef<'a> {
    noun: Noun,
    owned: bool,
    arena: &'a Arena,
}

impl<'a> NounRef<'a> {
    /// Create from a stack entry.
    fn new(arena: &'a Arena, entry: StackNoun) -> Self {
        NounRef { noun: entry.noun, owned: entry.owned, arena }
    }

    /// Convert to owned, incrementing rc if currently borrowed.
    fn into_owned(self) -> Self {
        if !self.owned {
            if let Some(idx) = self.noun.arena_index() {
                self.arena.inc_rc(idx);
            }
        }
        let result = NounRef { noun: self.noun, owned: true, arena: self.arena };
        std::mem::forget(self);
        result
    }

    /// Consume without running Drop (transfer ownership out).
    fn into_noun(self) -> Noun {
        let noun = self.noun;
        std::mem::forget(self);
        noun
    }
}

impl Drop for NounRef<'_> {
    fn drop(&mut self) {
        if self.owned {
            if let Some(idx) = self.noun.arena_index() {
                self.arena.dec_rc(idx);
            }
        }
    }
}

/// A running VM instance.
pub struct Vm<'a> {
    arena: &'a Arena,
    stack: Vec<StackNoun>,
    /// Simple-encoded program (u64 words)
    code: &'a [u64],
    pc: usize,
}

impl Drop for Vm<'_> {
    fn drop(&mut self) {
        // Create NounRefs to handle rc cleanup
        for entry in self.stack.drain(..) {
            drop(NounRef::new(self.arena, entry));
        }
    }
}

impl<'a> Vm<'a> {
    pub fn new(arena: &'a Arena, code: &'a [u64], subject: Noun) -> Self {
        // Subject is borrowed from caller
        Vm {
            arena,
            stack: vec![StackNoun::borrowed(subject)],
            code,
            pc: 0,
        }
    }

    /// Run until completion or error.
    /// Returns an owned noun - caller is responsible for dec_rc.
    pub fn run(&mut self) -> Result<Noun, VmError> {
        loop {
            let instr = self.fetch();
            if instr.op == Op::Read && instr.imm == 0 {
                // /0 = return
                let entry = self.pop_entry()?;
                let noun_ref = NounRef::new(self.arena, entry).into_owned();
                return Ok(noun_ref.into_noun());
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
                let n = self.peek()?;
                let result = tree::read(self.arena, n, instr.imm)?;
                self.pop_discard()?;
                self.push_borrowed(result);
            }
            Op::Lit => {
                // $x - replace TOS with literal
                // The immediate can be either a direct atom or an arena reference
                self.pop_discard()?;
                // Literal is borrowed from the code/arena
                self.push_borrowed(Noun(instr.imm));
            }
            Op::Run => {
                // ]* - pop formula and subject, eval
                // For now, just discard both and panic (not implemented)
                self.pop_discard()?;
                self.pop_discard()?;
                todo!("formula execution not yet implemented");
            }
            Op::CellP => {
                // ^? - push 0 if cell, 1 if atom
                let n = self.peek()?;
                let is_cell = self.arena.is_cell(n);
                self.pop_discard()?;
                self.push_borrowed(if is_cell { Noun::YES } else { Noun::NO });
            }
            Op::Inc => {
                // + - increment
                let n = self.peek()?;
                let val = n.as_immediate().ok_or(VmError::AtomExpected(n))?;
                self.pop_discard()?;
                self.push_borrowed(Noun::imm(val.wrapping_add(1)));
            }
            Op::Eql => {
                // ]= - deep equality
                let b = self.peek()?;
                let a_idx = self.stack.len().checked_sub(2).ok_or(VmError::StackUnderflow)?;
                let a = self.stack[a_idx].noun;
                let equal = self.deep_equal(a, b);
                self.pop_discard()?;
                self.pop_discard()?;
                self.push_borrowed(if equal { Noun::YES } else { Noun::NO });
            }
            Op::If => {
                // ]?{a - conditional jump
                let cond = self.peek()?;
                let val = cond.as_immediate().ok_or(VmError::LoobeanExpected(cond))?;
                self.pop_discard()?;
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
                let b_entry = self.pop_entry()?;
                let a_entry = self.pop_entry()?;
                // Convert to owned refs - alloc_cell takes ownership
                let b_ref = NounRef::new(self.arena, b_entry).into_owned();
                let a_ref = NounRef::new(self.arena, a_entry).into_owned();
                let cell = self.arena.alloc_cell(b_ref.into_noun(), a_ref.into_noun());
                self.push_owned(Noun::from_arena(cell));
            }
            Op::Call => {
                // !x - shorthand for [ . /x ]*
                if instr.imm == 0 {
                    return Err(VmError::Crash);
                }
                let subject = self.peek()?;
                let formula = tree::read(self.arena, subject, instr.imm)?;
                let result = self.call_formula(formula, subject)?;
                self.pop_discard()?;
                self.push_owned(result); // result is owned by call_formula
            }
            Op::Hint => {
                // ]~x - consume hint value (ignore for now)
                self.pop_discard()?;
            }
            Op::Sys => {
                // \x - system call (unimplemented)
                todo!("sys call {}", instr.imm);
            }
            Op::Cons => {
                // ] - cons: a b -- [a b]
                let b_entry = self.pop_entry()?;
                let a_entry = self.pop_entry()?;
                // Convert to owned refs - alloc_cell takes ownership
                let b_ref = NounRef::new(self.arena, b_entry).into_owned();
                let a_ref = NounRef::new(self.arena, a_entry).into_owned();
                let cell = self.arena.alloc_cell(a_ref.into_noun(), b_ref.into_noun());
                self.push_owned(Noun::from_arena(cell));
            }
            Op::Dup => {
                // [ - duplicate TOS
                let n = self.peek()?;
                self.push_borrowed(n); // duplicate is borrowed, no rc change
            }
            Op::Exch => {
                // . - exchange top two (no rc changes, just swapping entries)
                let len = self.stack.len();
                if len < 2 {
                    return Err(VmError::StackUnderflow);
                }
                self.stack.swap(len - 1, len - 2);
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

    /// Push an owned noun (e.g., freshly allocated).
    /// Push an owned noun (e.g., freshly allocated).
    fn push_owned(&mut self, n: Noun) {
        self.stack.push(StackNoun::owned(n));
    }

    /// Push a borrowed noun (e.g., from tree::read).
    fn push_borrowed(&mut self, n: Noun) {
        self.stack.push(StackNoun::borrowed(n));
    }

    /// Pop a stack entry.
    fn pop_entry(&mut self) -> Result<StackNoun, VmError> {
        self.stack.pop().ok_or(VmError::StackUnderflow)
    }

    /// Pop and discard with proper rc handling.
    fn pop_discard(&mut self) -> Result<(), VmError> {
        let entry = self.stack.pop().ok_or(VmError::StackUnderflow)?;
        drop(NounRef::new(self.arena, entry));
        Ok(())
    }

    fn peek(&self) -> Result<Noun, VmError> {
        self.stack.last().map(|e| e.noun).ok_or(VmError::StackUnderflow)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::op::Op;

    fn code(instrs: &[(Op, u32)]) -> Vec<u64> {
        instrs.iter().map(|&(op, imm)| Instr::new(op, imm).to_simple()).collect()
    }

    #[test]
    fn test_identity() {
        // /1 - return the subject
        let arena = Arena::new();
        let program = code(&[(Op::Read, 1)]);
        let mut vm = Vm::new(&arena, &program, Noun::imm(42));
        assert_eq!(vm.run().unwrap(), Noun::imm(42));
    }

    #[test]
    fn test_lit() {
        // $99 - replace with literal
        let arena = Arena::new();
        let program = code(&[(Op::Lit, 99)]);
        let mut vm = Vm::new(&arena, &program, Noun::imm(0));
        assert_eq!(vm.run().unwrap(), Noun::imm(99));
    }

    #[test]
    fn test_inc() {
        // + - increment
        let arena = Arena::new();
        let program = code(&[(Op::Inc, 0)]);
        let mut vm = Vm::new(&arena, &program, Noun::imm(5));
        assert_eq!(vm.run().unwrap(), Noun::imm(6));
    }

    #[test]
    fn test_dup_cons() {
        // [ ] - dup then cons: 5 -> [5 5]
        let arena = Arena::new();
        let program = code(&[(Op::Dup, 0), (Op::Cons, 0)]);
        let mut vm = Vm::new(&arena, &program, Noun::imm(5));
        let result = vm.run().unwrap();
        let (car, cdr) = arena.get_cell(result.arena_index().unwrap()).unwrap();
        assert_eq!(car.as_immediate(), Some(5));
        assert_eq!(cdr.as_immediate(), Some(5));
    }

    #[test]
    fn test_exch() {
        // [ 1 . ] - dup, lit 1, exch, cons: x -> [1 x]
        // stack: x | x x | x 1 | 1 x | [1 x]
        let arena = Arena::new();
        let program = code(&[
            (Op::Dup, 0),
            (Op::Lit, 1),
            (Op::Exch, 0),
            (Op::Cons, 0),
        ]);
        let mut vm = Vm::new(&arena, &program, Noun::imm(5));
        let result = vm.run().unwrap();
        let (car, cdr) = arena.get_cell(result.arena_index().unwrap()).unwrap();
        assert_eq!(car.as_immediate(), Some(1));
        assert_eq!(cdr.as_immediate(), Some(5));
    }

    #[test]
    fn test_let() {
        // [ 1 .] - dup, lit 1, let: x -> [1 x]
        let arena = Arena::new();
        let program = code(&[
            (Op::Dup, 0),
            (Op::Lit, 1),
            (Op::Let, 0),
        ]);
        let mut vm = Vm::new(&arena, &program, Noun::imm(5));
        let result = vm.run().unwrap();
        let (car, cdr) = arena.get_cell(result.arena_index().unwrap()).unwrap();
        assert_eq!(car.as_immediate(), Some(1));
        assert_eq!(cdr.as_immediate(), Some(5));
    }

    #[test]
    fn test_read_cell() {
        // /2 - get car
        let arena = Arena::new();
        let cell = arena.alloc_cell(Noun::imm(1), Noun::imm(2));
        let program = code(&[(Op::Read, 2)]);
        let mut vm = Vm::new(&arena, &program, Noun::from_arena(cell));
        assert_eq!(vm.run().unwrap(), Noun::imm(1));
    }

    #[test]
    fn test_cellp_cell() {
        let arena = Arena::new();
        let cell = arena.alloc_cell(Noun::imm(1), Noun::imm(2));
        let program = code(&[(Op::CellP, 0)]);
        let mut vm = Vm::new(&arena, &program, Noun::from_arena(cell));
        assert_eq!(vm.run().unwrap(), Noun::YES); // 0 = yes, is cell
    }

    #[test]
    fn test_cellp_atom() {
        let arena = Arena::new();
        let program = code(&[(Op::CellP, 0)]);
        let mut vm = Vm::new(&arena, &program, Noun::imm(42));
        assert_eq!(vm.run().unwrap(), Noun::NO); // 1 = no, not cell
    }

    #[test]
    fn test_eql_same() {
        let arena = Arena::new();
        let program = code(&[
            (Op::Dup, 0),
            (Op::Eql, 0),
        ]);
        let mut vm = Vm::new(&arena, &program, Noun::imm(42));
        assert_eq!(vm.run().unwrap(), Noun::YES);
    }

    #[test]
    fn test_eql_diff() {
        let arena = Arena::new();
        let program = code(&[
            (Op::Dup, 0),
            (Op::Lit, 99),
            (Op::Eql, 0),
        ]);
        let mut vm = Vm::new(&arena, &program, Noun::imm(42));
        assert_eq!(vm.run().unwrap(), Noun::NO);
    }

    #[test]
    fn test_if_true() {
        // subject=99, [ [ 0 ]?{ 't }{ 'f } ]
        // dup, dup, lit 0, if(skip 2 on false), lit 't', then(skip 1), lit 'f'
        // When cond=0 (true): fall through to 't'
        let arena = Arena::new();
        let program = code(&[
            (Op::Dup, 0),   // 99 99
            (Op::Lit, 0),   // 99 0 (true)
            (Op::If, 2),    // 99, skip 2 if false
            (Op::Lit, 116), // 't'
            (Op::Then, 1),  // skip else
            (Op::Lit, 102), // 'f'
        ]);
        let mut vm = Vm::new(&arena, &program, Noun::imm(99));
        assert_eq!(vm.run().unwrap(), Noun::imm(116)); // 't'
    }

    #[test]
    fn test_if_false() {
        // Same but with cond=1 (false)
        let arena = Arena::new();
        let program = code(&[
            (Op::Dup, 0),   // 99 99
            (Op::Lit, 1),   // 99 1 (false)
            (Op::If, 2),    // 99, skip 2 if false -> skip to lit 'f'
            (Op::Lit, 116), // 't' - skipped
            (Op::Then, 1),  // skip else - skipped
            (Op::Lit, 102), // 'f'
        ]);
        let mut vm = Vm::new(&arena, &program, Noun::imm(99));
        assert_eq!(vm.run().unwrap(), Noun::imm(102)); // 'f'
    }

    #[test]
    fn test_then() {
        let arena = Arena::new();
        let program = code(&[
            (Op::Then, 1),  // skip 1
            (Op::Lit, 42),  // skipped
            (Op::Lit, 99),
        ]);
        let mut vm = Vm::new(&arena, &program, Noun::imm(0));
        assert_eq!(vm.run().unwrap(), Noun::imm(99));
    }

    #[test]
    fn test_crash() {
        let arena = Arena::new();
        let program = code(&[(Op::Call, 0)]); // !0 = crash
        let mut vm = Vm::new(&arena, &program, Noun::imm(0));
        assert_eq!(vm.run(), Err(VmError::Crash));
    }

    #[test]
    fn test_refcount_cleanup() {
        // Test that cells are freed when no longer referenced
        let arena = Arena::new();
        
        // [ ] - dup and cons: creates one cell
        let program = code(&[(Op::Dup, 0), (Op::Cons, 0)]);
        
        {
            let mut vm = Vm::new(&arena, &program, Noun::imm(5));
            let result = vm.run().unwrap();
            // Result is a cell, VM dropped but result still owns it
            assert!(result.arena_index().is_some());
            assert_eq!(arena.allocated_cells(), 1);
            // Manually dec_rc to free
            arena.dec_rc(result.arena_index().unwrap());
        }
        
        // Cell should be freed now
        assert_eq!(arena.allocated_cells(), 0);
    }

    #[test]
    fn test_refcount_nested() {
        // Test nested cells are freed properly
        let arena = Arena::new();
        
        // [ [ ] ] - creates two cells: inner [5 5] and outer [[5 5] [5 5]]
        let program = code(&[
            (Op::Dup, 0),   // 5 5
            (Op::Cons, 0),  // [5 5]
            (Op::Dup, 0),   // [5 5] [5 5]
            (Op::Cons, 0),  // [[5 5] [5 5]]
        ]);
        
        {
            let mut vm = Vm::new(&arena, &program, Noun::imm(5));
            let result = vm.run().unwrap();
            assert_eq!(arena.allocated_cells(), 2);
            arena.dec_rc(result.arena_index().unwrap());
        }
        
        // Both cells should be freed
        assert_eq!(arena.allocated_cells(), 0);
    }

    #[test]
    fn test_refcount_shared() {
        // Test that shared references work correctly
        let arena = Arena::new();
        
        // [ [ . ] - inner cell is shared as both car and cdr of outer
        // 5 -> [5 5] -> [[5 5] [5 5]] but inner cell has rc=2
        let program = code(&[
            (Op::Dup, 0),   // 5 5
            (Op::Cons, 0),  // [5 5]
            (Op::Dup, 0),   // [5 5] [5 5]
            (Op::Cons, 0),  // [[5 5] [5 5]]
        ]);
        
        let mut vm = Vm::new(&arena, &program, Noun::imm(5));
        let result = vm.run().unwrap();
        
        // Outer cell has rc=1, inner cell has rc=2 (referenced by outer's car and cdr)
        // But wait - with our new refcounting, let's check
        assert_eq!(arena.allocated_cells(), 2);
        
        // Get inner cell via /2
        let inner = crate::tree::read(&arena, result, 2).unwrap();
        assert!(inner.arena_index().is_some());
        
        // Dec outer - should dec inner twice, freeing both
        arena.dec_rc(result.arena_index().unwrap());
        assert_eq!(arena.allocated_cells(), 0);
    }

    #[test]
    fn test_refcount_trace() {
        // Test: 99 [ ] [ ] /2 /0
        // Expected max_rc: peaks at 2 (when inner cell is shared in outer)
        
        let arena = Arena::new();
        
        // Full program: 99 [ ] [ ] /2
        let program = code(&[
            (Op::Dup, 0),   // [
            (Op::Cons, 0),  // ]  -> creates inner cell, rc=1
            (Op::Dup, 0),   // [
            (Op::Cons, 0),  // ]  -> creates outer cell, inner rc=2
            (Op::Read, 2),  // /2 -> read inner, discard outer -> inner rc=1
        ]);
        
        let mut vm = Vm::new(&arena, &program, Noun::imm(99));
        let result = vm.run().unwrap();
        drop(vm);
        
        // After execution: inner cell returned, outer was freed
        // inner should have rc=1 (owned by result)
        assert_eq!(arena.max_rc(), 1, "result holds inner");
        assert_eq!(arena.allocated_cells(), 1, "only inner remains");
        
        // Free the result
        if let Some(idx) = result.arena_index() {
            arena.dec_rc(idx);
        }
        assert_eq!(arena.max_rc(), 0, "all freed");
        assert_eq!(arena.allocated_cells(), 0);
    }


}
