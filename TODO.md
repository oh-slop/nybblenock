# Nybble Nock TODO

## High Priority

### 1. Arena type tagging and large atoms

~~Currently can't distinguish cells from indirect atoms in arena. This will cause UB when we add large atom support.~~

**DONE:** Arena now uses alternating 16KB pages:
- Even pages (0, 2, 4, ...): cells
- Odd pages (1, 3, 5, ...): indirect atoms
- `is_cell_index()` checks `(index / 1024) % 2 == 0`
- Separate free lists for cells (slot 0) and atoms (slot 1024)

- [x] Restructure arena into alternating cell/atom pages
- [x] Update `is_cell` to check page type
- [x] Implement indirect atom allocation
- [x] Add tests for indirect atoms
- [x] Test `'ABCD' ^?` returns `1` (4-byte atoms work, still atoms)

**Remaining:** Large atom *literals* (>4 bytes / >32 bits) need assembler support to allocate indirect atoms. Currently 5+ char strings fail at assembly time.

**Future work (SPEC.md):** Use demand-zeroed anonymous mmap for the 4MB arena so it's just virtual memory until touched.

### 2. Formula literal syntax `(foo bar)`

Not implemented. Needed for storing compiled code as data.

- [ ] Parse `(...)` in assembler
- [ ] Compile contents to bytecode
- [ ] Store in arena, emit pointer literal

### 3. Formula execution (`]*` and `!x`)

Currently panics with `todo!`. This is the heart of Nock - enables recursion and loops.

```rust
// src/vm.rs:179
// TODO: support noun-as-formula compilation
todo!("formula execution not yet implemented")
```

- [ ] Define bytecode-as-noun representation
- [ ] Implement compilation cache (noun hash → bytecode)
- [ ] Execute compiled formulas
- [ ] Test: decrement via recursion

### 4. Reference counting

No Drop impls, no rc increments on stack operations. Need proper lifecycle management.

- [ ] Add `Drop` impl for VM/owned nouns
- [ ] Increment rc when duplicating references
- [ ] Add `Arena::max_rc_below(index)` helper for debugging
- [ ] Add `debug_assert!` in Arena::drop that all rc's are zero
- [ ] Test: `99 [ ] [ ] /2 0` should move rc: 0→0→1→1→2→1→0
  - Note: non-unique stack refs shouldn't count, so the pattern is about arena allocations

### 5. Hash computation

```rust
// src/arena.rs:78
hash: 0, // TODO: compute hash
```

Currently `deep_equal` is O(n) recursive. Should be O(1) with cached hashes.

- [ ] Compute hash on cell creation (hash of car hash + cdr hash)
- [ ] Use hash for fast equality short-circuit
- [ ] Use hash as memoization key

### 6. System calls (`\x`)

```rust
// src/vm.rs:147-148
// \x - system call (unimplemented)
todo!("sys call {}", instr.imm);
```

- [ ] Define syscall interface trait
- [ ] Implement basic syscalls (print, etc.)

## Medium Priority

### 7. Stack depth validation

Spec says all branches must converge at equal depth, and this is statically checkable since all jumps are forward-only.

- [ ] Track stack depth during assembly
- [ ] Verify branch convergence
- [ ] Error on underflow/mismatch

### 8. Compact binary encoding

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

### 9. Hints (`]~` and `~;`)

Basic implementation exists but hint stack not properly managed.

- [ ] Implement hint stack
- [ ] `'out'` hint for tracing
- [ ] `'eql'` hint for memoization
- [ ] Location hints for stack traces

### 10. Rust edition upgrade

~~Currently on Rust 1.75.0 (Dec 2023), edition 2021. Edition 2024 unavailable.~~

**DONE:** Upgraded to Rust 1.92.0, edition 2024.

- [x] Upgrade rustc when newer version available
- [x] Switch to `edition = "2024"` in Cargo.toml

### 11. Performance

From SPEC.md future work:

- [ ] Niche-optimized small atoms (compact_str style, len<255 tag)
- [ ] Escape analysis for pin allocations (avoid rc for non-escaping cells)
- [ ] JIT compilation
- [ ] Jet matching
- [ ] Async `\x` sys calls
