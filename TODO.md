# Nybble Nock TODO

## High Priority

### Formula execution (`]*` and `!x`)

Formula execution via nested VM.

- [x] Bytecode stored as indirect atom (Vec<u64> as bytes)
- [x] `]*` pops formula and subject, runs nested VM
- [x] `!x` reads formula from subject at /x, runs with same subject
- [x] Tests: simple formula, conditional formula, formula reading /3
- [ ] Implement compilation cache (noun hash → bytecode) - future optimization
- [x] Test: full recursion (increment to target) - WIP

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
- [ ] Do we really _need_ the interner OnceLock
