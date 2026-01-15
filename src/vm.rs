//! Nybble Nock virtual machine.

use crate::arena::{Arena, NounRef};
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

impl StackNoun {
    /// Convert to NounRef for rc operations.
    fn to_ref<'a>(self, arena: &'a Arena) -> NounRef<'a> {
        NounRef::new(arena, self.noun, self.owned)
    }
}

/// Maximum iterations before panic (prevents infinite loops)
const MAX_ITERATIONS: usize = 1_000_000;

/// A running VM instance.
pub struct Vm<'a> {
    arena: &'a Arena,
    stack: Vec<StackNoun>,
    /// Simple-encoded program (u64 words)
    code: &'a [u64],
    pc: usize,
    /// Execution trace (if tracing enabled)
    trace: Option<Vec<String>>,
}

impl Drop for Vm<'_> {
    fn drop(&mut self) {
        // Create NounRefs to handle rc cleanup
        for entry in self.stack.drain(..) {
            drop(entry.to_ref(self.arena));
        }
    }
}

/// Convert bytecode to code slice.
/// For &'static [u8], returns &'static [u64] without copying.
fn bytecode_to_code(bytecode: &[u8]) -> &[u64] {
    // SAFETY: bytecode came from the atom buffer which is aligned,
    // and was written as u64s (see asm.rs formula compilation)
    let (prefix, code, suffix) = unsafe { bytecode.align_to::<u64>() };
    assert!(prefix.is_empty() && suffix.is_empty(), "bytecode misaligned");
    code
}

impl<'a> Vm<'a> {
    pub fn new(arena: &'a Arena, code: &'a [u64], subject: Noun) -> Self {
        // Subject is borrowed from caller
        Vm {
            arena,
            stack: vec![StackNoun::borrowed(subject)],
            code,
            pc: 0,
            trace: None,
        }
    }

    /// Enable tracing - records each instruction and stack state.
    pub fn enable_trace(&mut self) {
        self.trace = Some(Vec::new());
    }

    /// Get the trace (if enabled).
    pub fn get_trace(&self) -> Option<&[String]> {
        self.trace.as_deref()
    }

    /// Run until completion or error.
    /// Returns an owned NounRef.
    pub fn run(&mut self) -> Result<NounRef<'a>, VmError> {
        let mut iterations = 0;
        loop {
            iterations += 1;
            if iterations > MAX_ITERATIONS {
                panic!("VM exceeded {} iterations (infinite loop?)", MAX_ITERATIONS);
            }

            let instr = self.fetch();
            
            // Record trace before execution
            if self.trace.is_some() {
                self.record_trace(instr);
            }

            if instr.op == Op::Read && instr.imm == 0 {
                // /0 = return
                let entry = self.pop_entry()?;
                return Ok(entry.to_ref(self.arena).into_owned());
            }
            self.execute(instr)?;
        }
    }

    fn record_trace(&mut self, instr: Instr) {
        use crate::parse::pretty;
        let stack_str: Vec<String> = self.stack.iter()
            .map(|e| pretty(self.arena, e.noun))
            .collect();
        let trace_line = format!("{:?}({}) | {}", instr.op, instr.imm, stack_str.join(" | "));
        if let Some(ref mut trace) = self.trace {
            trace.push(trace_line);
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
                // ]* - pop formula (TOS) and subject, eval
                let formula_entry = self.pop_entry()?;
                let subject_entry = self.pop_entry()?;
                
                // Formula must be an indirect atom containing bytecode
                let formula_idx = formula_entry.noun.arena_index()
                    .ok_or(VmError::CellExpected(formula_entry.noun))?;
                
                // Get bytecode as &'static [u8], convert to &'static [u64]
                let bytecode = self.arena.get_indirect_atom(formula_idx)
                    .ok_or(VmError::CellExpected(formula_entry.noun))?;
                let code = bytecode_to_code(bytecode);
                
                // Run nested VM (code is 'static, no lifetime issues)
                let mut nested = Vm::new(self.arena, code, subject_entry.noun);
                if self.trace.is_some() {
                    nested.enable_trace();
                }
                let result = nested.run()?;
                // Merge nested trace
                if let (Some(our_trace), Some(nested_trace)) = (&mut self.trace, nested.get_trace()) {
                    our_trace.push("  --- nested VM ---".to_string());
                    our_trace.extend(nested_trace.iter().map(|s| format!("  {}", s)));
                    our_trace.push("  --- end nested ---".to_string());
                }
                
                // Clean up our refs
                drop(formula_entry.to_ref(self.arena));
                drop(subject_entry.to_ref(self.arena));
                
                // Push result (owned from nested.run())
                self.push_owned(result.into_noun());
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
                // alloc_cell converts to owned and takes ownership
                let b_ref = b_entry.to_ref(self.arena);
                let a_ref = a_entry.to_ref(self.arena);
                let cell = self.arena.alloc_cell(b_ref, a_ref);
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
                // alloc_cell converts to owned and takes ownership
                let b_ref = b_entry.to_ref(self.arena);
                let a_ref = a_entry.to_ref(self.arena);
                let cell = self.arena.alloc_cell(a_ref, b_ref);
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
        // Formula must be an indirect atom containing bytecode
        let formula_idx = formula.arena_index()
            .ok_or(VmError::CellExpected(formula))?;
        
        // Get bytecode as &'static, convert to &'static [u64]
        let bytecode = self.arena.get_indirect_atom(formula_idx)
            .ok_or(VmError::CellExpected(formula))?;
        let code = bytecode_to_code(bytecode);
        
        // Run nested VM (code is 'static, no lifetime issues)
        let mut nested = Vm::new(self.arena, code, subject);
        if self.trace.is_some() {
            nested.enable_trace();
        }
        let result = nested.run()?.into_noun();
        // Merge nested trace
        if let (Some(our_trace), Some(nested_trace)) = (&mut self.trace, nested.get_trace()) {
            our_trace.push("  --- !x nested VM ---".to_string());
            our_trace.extend(nested_trace.iter().map(|s| format!("  {}", s)));
            our_trace.push("  --- end !x nested ---".to_string());
        }
        Ok(result)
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
        drop(entry.to_ref(self.arena));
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
        assert_eq!(vm.run().unwrap().noun(), Noun::imm(42));
    }

    #[test]
    fn test_lit() {
        // $99 - replace with literal
        let arena = Arena::new();
        let program = code(&[(Op::Lit, 99)]);
        let mut vm = Vm::new(&arena, &program, Noun::imm(0));
        assert_eq!(vm.run().unwrap().noun(), Noun::imm(99));
    }

    #[test]
    fn test_inc() {
        // + - increment
        let arena = Arena::new();
        let program = code(&[(Op::Inc, 0)]);
        let mut vm = Vm::new(&arena, &program, Noun::imm(5));
        assert_eq!(vm.run().unwrap().noun(), Noun::imm(6));
    }

    #[test]
    fn test_dup_cons() {
        // [ ] - dup then cons: 5 -> [5 5]
        let arena = Arena::new();
        let program = code(&[(Op::Dup, 0), (Op::Cons, 0)]);
        let mut vm = Vm::new(&arena, &program, Noun::imm(5));
        let result = vm.run().unwrap();
        let (car, cdr) = arena.get_cell(result.noun().arena_index().unwrap()).unwrap();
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
        let (car, cdr) = arena.get_cell(result.noun().arena_index().unwrap()).unwrap();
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
        let (car, cdr) = arena.get_cell(result.noun().arena_index().unwrap()).unwrap();
        assert_eq!(car.as_immediate(), Some(1));
        assert_eq!(cdr.as_immediate(), Some(5));
    }

    #[test]
    fn test_read_cell() {
        // /2 - get car
        let arena = Arena::new();
        let cell = arena.alloc_cell(
            NounRef::imm(&arena, 1),
            NounRef::imm(&arena, 2),
        );
        let program = code(&[(Op::Read, 2)]);
        let mut vm = Vm::new(&arena, &program, Noun::from_arena(cell));
        assert_eq!(vm.run().unwrap().noun(), Noun::imm(1));
    }

    #[test]
    fn test_cellp_cell() {
        let arena = Arena::new();
        let cell = arena.alloc_cell(
            NounRef::imm(&arena, 1),
            NounRef::imm(&arena, 2),
        );
        let program = code(&[(Op::CellP, 0)]);
        let mut vm = Vm::new(&arena, &program, Noun::from_arena(cell));
        assert_eq!(vm.run().unwrap().noun(), Noun::YES); // 0 = yes, is cell
    }

    #[test]
    fn test_cellp_atom() {
        let arena = Arena::new();
        let program = code(&[(Op::CellP, 0)]);
        let mut vm = Vm::new(&arena, &program, Noun::imm(42));
        assert_eq!(vm.run().unwrap().noun(), Noun::NO); // 1 = no, not cell
    }

    #[test]
    fn test_eql_same() {
        let arena = Arena::new();
        let program = code(&[
            (Op::Dup, 0),
            (Op::Eql, 0),
        ]);
        let mut vm = Vm::new(&arena, &program, Noun::imm(42));
        assert_eq!(vm.run().unwrap().noun(), Noun::YES);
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
        assert_eq!(vm.run().unwrap().noun(), Noun::NO);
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
        assert_eq!(vm.run().unwrap().noun(), Noun::imm(116)); // 't'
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
        assert_eq!(vm.run().unwrap().noun(), Noun::imm(102)); // 'f'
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
        assert_eq!(vm.run().unwrap().noun(), Noun::imm(99));
    }

    #[test]
    fn test_crash() {
        let arena = Arena::new();
        let program = code(&[(Op::Call, 0)]); // !0 = crash
        let mut vm = Vm::new(&arena, &program, Noun::imm(0));
        assert!(matches!(vm.run(), Err(VmError::Crash)));
    }

    #[test]
    fn test_run_formula() {
        // Test ]* - execute a formula
        // Formula: (+ +) increments twice
        // Program: push formula, ]* to execute on subject 5
        // Expected: 7
        use crate::asm::assemble;
        
        let arena = Arena::new();
        // Assemble the formula
        let formula_asm = assemble(&arena, "(+ +)").unwrap();
        // The formula code is a single Lit with the bytecode pointer
        let formula_lit = formula_asm.code[0];
        
        // Now make a program that pushes this formula and runs it
        // Subject will be 5, we dup it, push formula, run
        // [ (formula) ]*  =  5 5 | 5 formula | 7
        let program = vec![
            Instr::new(Op::Dup, 0).to_simple(),   // 5 5
            formula_lit,                           // 5 formula
            Instr::new(Op::Run, 0).to_simple(),   // 7
        ];
        
        let mut vm = Vm::new(&arena, &program, Noun::imm(5));
        assert_eq!(vm.run().unwrap().noun(), Noun::imm(7));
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
            assert!(result.noun().arena_index().is_some());
            assert_eq!(arena.allocated_cells(), 1);
            // Manually dec_rc to free
            arena.dec_rc(result.noun().arena_index().unwrap());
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
            arena.dec_rc(result.noun().arena_index().unwrap());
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
        assert_eq!(arena.allocated_cells(), 2);
        
        // Get inner cell via /2
        let inner = crate::tree::read(&arena, result.noun(), 2).unwrap();
        assert!(inner.arena_index().is_some());
        
        // Drop result - should dec outer, then dec inner twice, freeing both
        drop(result);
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
        if let Some(idx) = result.noun().arena_index() {
            arena.dec_rc(idx);
        }
        assert_eq!(arena.max_rc(), 0, "all freed");
        assert_eq!(arena.allocated_cells(), 0);
    }


}
