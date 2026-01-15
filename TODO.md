# Nybble Nock TODO

## High Priority

### Formula literal syntax `(foo bar)`

**DONE:** Formula literals compile code to bytecode stored as indirect atoms.

- [x] Parse `(...)` in assembler
- [x] Recursively compile contents to bytecode (including nested formulas)
- [x] Store bytecode as indirect atom
- [x] Emit Lit instruction with arena pointer

### Formula execution (`]*` and `!x`)

**DONE:** Formula execution via nested VM.

- [x] Bytecode stored as indirect atom (Vec<u64> as bytes)
- [x] `]*` pops formula and subject, runs nested VM
- [x] `!x` reads formula from subject at /x, runs with same subject
- [x] Tests: simple formula, conditional formula, formula reading /3
- [ ] Implement compilation cache (noun hash → bytecode) - future optimization
- [ ] Test: full recursion (increment to target) - WIP

### Reference counting

**DONE:** Implemented borrow/own tracking with shadow stack.

- [x] Add `Drop` impl for VM to free owned stack entries
- [x] Stack entries track borrow/own status
- [x] `dup` creates borrowed ref (no rc change)
- [x] `cons`/`let` convert to owned (inc_rc if borrowed)
- [x] `alloc_cell` takes ownership without inc_rc
- [x] Test: `99 [ ] [ ] /2 0` correctly peaks at max_rc=2
- [ ] Add `Arena::max_rc_below(index)` helper for debugging (not needed yet)
- [ ] Add `debug_assert!` in Arena::drop that all rc's are zero

### Hash computation

```rust
// src/arena.rs:78
hash: 0, // TODO: compute hash
```

Currently `deep_equal` is O(n) recursive. Should be O(1) with cached hashes.

- [ ] Compute hash on cell creation (hash of car hash + cdr hash)
- [ ] Use hash for fast equality short-circuit
- [ ] Use hash as memoization key

### System calls (`\x`)

```rust
// src/vm.rs:147-148
// \x - system call (unimplemented)
todo!("sys call {}", instr.imm);
```

- [ ] Define syscall interface trait
- [ ] Implement basic syscalls (print, etc.)

## Medium Priority

### Stack depth validation

Spec says all branches must converge at equal depth, and this is statically checkable since all jumps are forward-only.

- [ ] Track stack depth during assembly
- [ ] Verify branch convergence
- [ ] Error on underflow/mismatch

### Compact binary encoding

Need to convert simple-encoded (instruction-indexed) jumps to byte-indexed.

**Algorithm:**
1. Pair up instructions
2. For each pair, count immediates needed (0, 1, or 2 bytes)
3. Run prefix-sum to get byte offset of every instruction
4. Encoded jump distance = original jump + extra data bytes jumped over (difference in prefix-sum)

**Example:**
```
`!/ // [$ .. ..` is `2 2 1 0 0` immediates, prefix-sum `2 4 5 5 5` bytes

Instruction indices → byte offsets:
  0 (!/) → 0+1=1
  1 (?)  → ?
  2 (//) → 1+2=3  
  3 (?)  → ?
  4 ([$) → 2+4=6
  5 (?)  → ?
  6 (..) → 3+5=8
  7 (?)  → ?
  8 (..) → 4+5=9
```

**Subtleties:**
- Jump targets should be at byte boundaries; may need `/1` nop to bump destination to next byte
- For >254 jumps needing aux literal: process bundles back-to-front so you know final sizes
- Immediate collisions (two ops both need aux) require `.` nops to separate

- [ ] Implement simple→compact encoder
- [ ] Implement compact→simple decoder
- [ ] Update jump addresses during encoding
- [ ] Handle aux literal overflow (>254)

## Low Priority / Future Work

### Hints (`]~` and `~;`)

Basic implementation exists but hint stack not properly managed.

- [ ] Implement hint stack
- [ ] `'out'` hint for tracing
- [ ] `'eql'` hint for memoization
- [ ] Location hints for stack traces

### Performance

From SPEC.md future work:

- [ ] Niche-optimized small atoms (compact_str style, len<255 tag)
- [ ] Escape analysis for pin allocations (avoid rc for non-escaping cells)
- [ ] JIT compilation
- [ ] Jet matching
- [ ] Async `\x` sys calls
