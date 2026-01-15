# Nybble Nock Specification

A concatenative bytecode VM inspired by Nock 5 (Urbit).

## Data Model

### Nouns

All data is a **noun**: either an **atom** (natural number) or a **cell** (ordered pair of nouns).

```
noun ::= atom | cell
atom ::= 0 | 1 | 2 | ...  (unbounded natural number)
cell ::= [noun noun]
```

Atoms are stored as bitstrings, LSB-first. Practical limit: 2^27 bits (16 MB).

### Loobeans

Boolean values use Nock convention: `0` = yes/true, `1` = no/false.

### Tree Addressing

Nouns are addressed as binary trees:
- `/1` = whole noun
- `/2` = head (car)
- `/3` = tail (cdr)  
- `/2n` = head of `/n`
- `/2n+1` = tail of `/n`

Examples: `/4` = head of head, `/5` = tail of head, `/6` = head of tail, `/7` = tail of tail.

## Operators

16 operators encoded as nybbles (0-f):

| Nybble | Sym | Name | Stack Effect | Description |
|--------|-----|------|--------------|-------------|
| 0 | /x | read | a -- b | Read address x from noun a |
| 1 | $x | lit | a -- x | Replace TOS with literal x |
| 2 | ]* | run | f a -- b | Pop formula f and subject a, run f(a) |
| 3 | ^? | cellp | a -- ? | Push 0 if cell, 1 if atom |
| 4 | + | inc | a -- a+1 | Increment atom |
| 5 | ]= | eql | a b -- ? | Deep equality, push loobean |
| 6 | ]?{a | if | ? -- | Pop loobean, jump +a bytes if false |
| 7 | ~; | thin | -- | End hinted region (no stack effect) |
| 8 | .] | let | a b -- [b a] | Cons in reverse order (pin) |
| 9 | !x | call | a -- b | Shorthand for `[ . /x ]*` |
| a | ]~x | hint | h -- | Consume hint value h, begin hint x |
| b | \x | sys | a -- b | System call x (interpreter-provided) |
| c | ] | cons | a b -- [a b] | Cons top two elements |
| d | [ | dup | a -- a a | Duplicate TOS |
| e | . | exch | a b -- b a | Exchange top two |
| f | }{a | then | -- | Unconditional forward jump +a bytes |

### Immediate Arguments

- **Address immediates** (relative byte offset): `]?{a`, `}{a`
- **Atom immediates**: `/x`, `$x`, `!x`, `]~x`, `\x`
- **No immediate**: `]*`, `^?`, `+`, `]=`, `~;`, `.]`, `]`, `[`, `.`

### Naming Convention

The `]` prefix indicates "reduces stack depth by one":
- `]` cons, `.]` let, `]=` eql, `]*` run: combine two stack elements into one
- `]?{` if, `]~` hint: consume TOS without producing output

### Special Cases

- `/0`: Return from current formula (not an error)
- `!0`: Intentional crash/abort
- Running off end of bytecode: implicit `/0` (return)

## Stack Model

### Execution Stacks

1. **Data stack**: operands and intermediate values
2. **Return stack**: call frames for `]*` and `!x`
3. **Hint stack**: active hints for tracing/debugging

### Invariants

- Every formula begins with exactly one noun (the subject) on its stack frame
- Every formula must return with exactly one noun (the product)
- Stack underflow is a fatal error
- All branches must converge at equal stack depth

### Call Semantics

On `]*` or `!x`:
1. Pop formula (for `]*`) or read formula at address x (for `!x`)
2. Pop subject
3. Execute formula with subject as sole stack element
4. Push result back to caller's stack

Since all jumps are forward-only, stack depth at every instruction is statically determinable.

## Control Flow

### Conditionals

```
[ cond ]?{ then-branch }{ else-branch }
```

- `]?{a`: Pop loobean. If 0 (true), fall through. If 1 (false), jump forward a bytes.
- `}{a`: Unconditional jump forward a bytes (skip else branch after then completes).

Type error if loobean is not 0 or 1.

### Loops

No backward jumps. Loops require self-reference via `!x`:

```
[ loop-body .] !2
```

Pin the loop formula, then call address 2 (the formula itself).

## Hints

```
[ hint-value ]~'type' body ~;
```

- `]~x`: Pop hint value, push hint of type x onto hint stack
- `~;`: Pop from hint stack, mark end of hinted region

Hint types are atoms. Common hints:
- `'out'`: printf/trace
- `'eql'`: memoization/identity hint
- Location hints for stack traces

Hints have no semantic effect on computation but may affect:
- Error reporting and stack traces
- Memoization behavior
- Jet matching

## Text Syntax

### Sugar Assembler

The sugar assembler computes jump addresses automatically:

```
]?{ ... }{ ... }   →   ]?{n ... }{m ...
```

where n and m are computed byte offsets to matching braces.

### Literals

| Syntax | Meaning |
|--------|--------|
| `123` | `$123` (decimal literal) |
| `0x4A` | `$0x4a` (hex literal) |
| `'ABC'` | `$0x434241` (string, LSB-first: A=0x41, B=0x42, C=0x43) |
| `(foo bar)` | Compile `foo bar`, emit pointer literal to result |

### Whitespace

- Whitespace between symbols is optional
- Longest matching operator wins
- Whitespace before numbers may be required: `11` ≠ `1 1`

### Comments

Lines starting with `#` are comments.

## Binary Encoding

### Simple Encoding

Array of `u32` words, each containing:
- Bits 0-3: opcode (4 bits)
- Bits 4-31: immediate (28 bits)

Immediate must be 0 for operators without immediates.

### Compact Encoding

Interleaved `(code: [u8; 4], aux: u32)` bundles:

- Each code byte packs two operators: low nybble first, high nybble second
- Immediate bytes follow their operators in the code array (first op's immediate, then second op's)
- `0xff` immediate byte signals "use aux constant"
- If a code byte would need more immediate bytes than space remaining in bundle, pad with `. .` (0xee) nops
- If two operators both need immediates and only space for first, insert `. .` between them

Bundle structure:
```
[op_byte, imm1?, imm2?, ...] up to 4 bytes
```

Examples:
- `$9 /0` → `([0x01, 0x09, 0x00, ...], 0)` — byte 0x01 = lit|ret, imm 0x09 for lit, imm 0x00 for ret
- `$' ' /0` → `([0x01, 0x20, 0x00, ...], 0)` — lit(32), ret(0)
- `$'DD' /0` → `([0x01, 0xff, 0x00, ...], 0x4444)` — lit needs aux (>254), ret(0)

### Zero Semantics

Reading past end of bytecode yields zeros → `/0` → return.
Program `b"\x04"` encodes "increment and return".

## Memory Layout

### Noun Representation

32-bit tagged pointers:
- Non-negative (bit 31 = 0): immediate atom (31 bits)
- Negative (bit 31 = 1): arena index

### Arena

Heap of `[u32; 4]` cells, union of:

```rust
// Cons cell
struct Cell { rc: u32, hash: u32, car: u32, cdr: u32 }

// Indirect atom (large)
struct Atom { rc: u32, hash: u32, len: u32, ptr: u32 }

// Free list entry
struct Free { rc: 0, _pad: 0, prev: u32, next: u32 }
```

- Atoms and cells in separate halves
- Circular free list, null index always free
- Reference counting for cells
- Large atoms interned in separate hashmap (currently leaked)

### Hash

Every noun has a hash slot for:
- Fast equality comparison
- Memoization keys
- Interning

## Errors

Fatal errors abort execution:

- `!0`: Intentional crash
- Type errors: increment non-atom, cellp type mismatch, loobean not 0/1
- Stack underflow
- Invalid tree address
- Unbalanced branches (static validation)

Error format:
```
! error message
  source context
  ^^^  pointer to location
```

## Test Format

### Interpreter Tests

Tests are separated by blank lines. Each test has three consecutive sections:

1. Input noun
2. Nybble Nock program
3. Expected output: noun or `!` + error message

**Layout rule (off-side rule):** An unindented line starts a new section. Indented lines (starting with space) continue the current section.

```
5
+
6

99
[ [ 99 ]= ]?{ 't' }{ 'f' }
't'

[1 2]
/3
2

[1
 2]
+
! atom expected, got: [1 2]
  +
  ^
```

Multi-line nouns use continuation indent: `[1\n 2]`

### Pretty-Print Tests

One file per test:
- Line 1: JSON (serde format)
- Remaining lines: human-readable representation

Verify bidirectional conversion.

## Implementation Plan

### Phase 1: Data Structures
- [ ] Noun type (atom/cell)
- [ ] Arena allocator
- [ ] Tree addressing
- [ ] Noun serialization (text)
- [ ] Hash computation

### Phase 2: Encoding
- [ ] Sugar assembler parser
- [ ] Explicit jump assembler
- [ ] Simple binary encoding
- [ ] Compact binary encoding

### Phase 3: Interpreter

Operators in order of complexity:
1. `$x` lit, `/x` read
2. `[` dup, `.` exch, `]` cons, `.]` let
3. `+` inc, `^?` cellp, `]=` eql
4. `]?{` if, `}{` then (conditionals)
5. `]*` run, `!x` call
6. `]~` hint, `~;` thin
7. `\x` sys

### Phase 4: Validation
- [ ] Stack depth analysis
- [ ] Branch convergence checking
- [ ] Formula validation on `]*`

### Future Work
- [ ] Niche-optimized small atoms (compact_str style)
- [ ] Escape analysis for pin allocations
- [ ] Demand-zeroed anonymous mmap for arena (virtual memory until touched)
- [ ] JIT compilation
- [ ] Jet matching
- [ ] Async `\x` sys calls

## References

- [Nock specification](https://developers.urbit.org/reference/nock/definition)
- [Urbit noun representation](https://developers.urbit.org/reference/runtime/nouns)
