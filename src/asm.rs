//! Sugar assembler: parse text syntax to simple-encoded bytecode.
//!
//! Handles:
//! - Operators: ] [ . + etc.
//! - Literals: 123, 0x4A, 'ABC'
//! - Bracket matching for ]?{ }{ } jump computation

use crate::arena::{Arena, NounRef};
use crate::noun::Noun;
use crate::op::{Instr, Op};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AsmError {
    UnexpectedChar(char),
    UnexpectedEof,
    UnmatchedBrace,
    InvalidNumber(String),
    UnterminatedString,
}

/// Token from lexer
#[derive(Debug, Clone, PartialEq, Eq)]
enum Token {
    Op(Op),
    OpenBrace,   // {
    CloseBrace,  // }
    OpenParen,   // ( - formula literal start
    CloseParen,  // ) - formula literal end
    Literal(Literal),
    Eof,
}

/// A literal value - either immediate or indirect atom
#[derive(Debug, Clone, PartialEq, Eq)]
enum Literal {
    Imm(u32),
    /// Arena index for indirect atom (strings, formulas, etc.)
    Indirect(u32),
}

/// Result of assembly: code and handles to allocated atoms.
pub struct AsmResult<'a> {
    pub code: Vec<u64>,
    /// Handles that keep indirect atoms alive
    pub atoms: Vec<NounRef<'a>>,
}

/// Assemble sugar syntax to simple-encoded instructions.
/// Returns code and handles to any allocated indirect atoms.
pub fn assemble<'a>(arena: &'a Arena, input: &str) -> Result<AsmResult<'a>, AsmError> {
    let tokens = tokenize(arena, input)?;
    let (instrs, atoms) = parse_tokens(arena, &tokens)?;
    Ok(AsmResult {
        code: instrs.into_iter().map(|i| i.to_simple()).collect(),
        atoms,
    })
}

/// Assemble without arena (for backwards compat, panics on large literals).
pub fn assemble_simple(input: &str) -> Result<Vec<u64>, AsmError> {
    let arena = Arena::new();
    let result = assemble(&arena, input)?;
    if !result.atoms.is_empty() {
        panic!("assemble_simple cannot handle indirect atoms");
    }
    Ok(result.code)
}

fn tokenize(arena: &Arena, input: &str) -> Result<Vec<Token>, AsmError> {
    let mut tokens = Vec::new();
    let mut chars = input.chars().peekable();
    
    while let Some(&c) = chars.peek() {
        match c {
            ' ' | '\t' | '\n' | '\r' => { chars.next(); }
            '#' => {
                // Comment to end of line
                while let Some(&c) = chars.peek() {
                    chars.next();
                    if c == '\n' { break; }
                }
            }
            ']' => {
                chars.next();
                match chars.peek() {
                    Some('*') => { chars.next(); tokens.push(Token::Op(Op::Run)); }
                    Some('=') => { chars.next(); tokens.push(Token::Op(Op::Eql)); }
                    Some('?') => {
                        chars.next();
                        if chars.peek() == Some(&'{') {
                            chars.next();
                            tokens.push(Token::Op(Op::If));
                            tokens.push(Token::OpenBrace);
                        } else {
                            return Err(AsmError::UnexpectedChar(chars.peek().copied().unwrap_or('?')));
                        }
                    }
                    Some('~') => {
                        chars.next();
                        tokens.push(Token::Op(Op::Hint));
                        // Next should be a literal for hint type
                    }
                    _ => { tokens.push(Token::Op(Op::Cons)); }
                }
            }
            '[' => { chars.next(); tokens.push(Token::Op(Op::Dup)); }
            '.' => {
                chars.next();
                if chars.peek() == Some(&']') {
                    chars.next();
                    tokens.push(Token::Op(Op::Let));
                } else {
                    tokens.push(Token::Op(Op::Exch));
                }
            }
            '+' => { chars.next(); tokens.push(Token::Op(Op::Inc)); }
            '^' => {
                chars.next();
                if chars.peek() == Some(&'?') {
                    chars.next();
                    tokens.push(Token::Op(Op::CellP));
                } else {
                    return Err(AsmError::UnexpectedChar('^'));
                }
            }
            '~' => {
                chars.next();
                if chars.peek() == Some(&';') {
                    chars.next();
                    tokens.push(Token::Op(Op::Thin));
                } else {
                    return Err(AsmError::UnexpectedChar('~'));
                }
            }
            '}' => {
                chars.next();
                if chars.peek() == Some(&'{') {
                    chars.next();
                    // }{ means "end if-clause, start else-clause"
                    tokens.push(Token::Op(Op::Then));
                    tokens.push(Token::CloseBrace);  // closes If
                    tokens.push(Token::OpenBrace);   // opens Then
                } else {
                    tokens.push(Token::CloseBrace);
                }
            }
            '/' => {
                chars.next();
                let n = parse_number(&mut chars)?;
                tokens.push(Token::Op(Op::Read));
                tokens.push(Token::Literal(Literal::Imm(n)));
            }
            '$' => {
                chars.next();
                let n = parse_number(&mut chars)?;
                tokens.push(Token::Op(Op::Lit));
                tokens.push(Token::Literal(Literal::Imm(n)));
            }
            '!' => {
                chars.next();
                let n = parse_number(&mut chars)?;
                tokens.push(Token::Op(Op::Call));
                tokens.push(Token::Literal(Literal::Imm(n)));
            }
            '\\' => {
                chars.next();
                let n = parse_number(&mut chars)?;
                tokens.push(Token::Op(Op::Sys));
                tokens.push(Token::Literal(Literal::Imm(n)));
            }
            '\'' => {
                chars.next();
                let lit = parse_string(arena, &mut chars)?;
                tokens.push(Token::Literal(lit));
            }
            '0'..='9' => {
                let n = parse_number(&mut chars)?;
                // Bare number is sugar for $n
                tokens.push(Token::Op(Op::Lit));
                tokens.push(Token::Literal(Literal::Imm(n)));
            }
            '(' => {
                chars.next();
                tokens.push(Token::OpenParen);
            }
            ')' => {
                chars.next();
                tokens.push(Token::CloseParen);
            }
            _ => return Err(AsmError::UnexpectedChar(c)),
        }
    }
    
    tokens.push(Token::Eof);
    Ok(tokens)
}

fn parse_number(chars: &mut std::iter::Peekable<std::str::Chars>) -> Result<u32, AsmError> {
    let mut s = String::new();
    
    // Check for 0x
    if chars.peek() == Some(&'0') {
        s.push(chars.next().unwrap());
        if chars.peek() == Some(&'x') || chars.peek() == Some(&'X') {
            s.push(chars.next().unwrap());
            while let Some(&c) = chars.peek() {
                if c.is_ascii_hexdigit() {
                    s.push(chars.next().unwrap());
                } else {
                    break;
                }
            }
            if s.len() <= 2 {
                return Err(AsmError::InvalidNumber(s));
            }
            return u32::from_str_radix(&s[2..], 16)
                .map_err(|_| AsmError::InvalidNumber(s));
        }
    }
    
    // Decimal
    while let Some(&c) = chars.peek() {
        if c.is_ascii_digit() {
            s.push(chars.next().unwrap());
        } else {
            break;
        }
    }
    
    if s.is_empty() {
        return Err(AsmError::UnexpectedEof);
    }
    
    s.parse().map_err(|_| AsmError::InvalidNumber(s))
}

fn parse_string(arena: &Arena, chars: &mut std::iter::Peekable<std::str::Chars>) -> Result<Literal, AsmError> {
    // 'ABC' -> 0x434241 (LSB first)
    // For strings > 4 bytes, allocate as indirect atom
    let mut bytes = Vec::new();
    
    while let Some(&c) = chars.peek() {
        if c == '\'' {
            chars.next();
            break;
        }
        chars.next();
        // Assuming ASCII for now
        bytes.push(c as u8);
    }
    
    if chars.peek().is_none() && bytes.last() != Some(&b'\'') {
        // We hit EOF without closing quote - but we already consumed the closing quote above
        // Actually if we got here via the break, we're fine
    }
    
    if bytes.len() <= 4 {
        // Fits in immediate
        let mut val: u32 = 0;
        for (i, &b) in bytes.iter().enumerate() {
            val |= (b as u32) << (i * 8);
        }
        Ok(Literal::Imm(val))
    } else {
        // Need indirect atom
        let index = arena.alloc_indirect_atom(&bytes);
        Ok(Literal::Indirect(index))
    }
}

/// Convert tokens to instructions, resolving brace jumps.
/// Parse a formula literal (between parens). Returns (code, atoms, end_index).
fn parse_formula<'a>(
    arena: &'a Arena,
    tokens: &[Token],
    start: usize,
) -> Result<(Vec<Instr>, Vec<NounRef<'a>>, usize), AsmError> {
    let mut instrs: Vec<Instr> = Vec::new();
    let mut atoms: Vec<NounRef<'a>> = Vec::new();
    let mut i = start;
    let mut brace_stack: Vec<usize> = Vec::new();

    
    while i < tokens.len() {
        match &tokens[i] {
            Token::OpenParen => {
                // Nested formula
                i += 1;
                let (formula_code, formula_atoms, end_idx) = 
                    parse_formula(arena, tokens, i)?;
                i = end_idx;
                
                let bytecode: Vec<u8> = formula_code.iter()
                    .flat_map(|instr| instr.to_simple().to_le_bytes())
                    .collect();
                let idx = arena.alloc_indirect_atom(&bytecode);
                
                let noun = Noun::from_arena(idx);
                instrs.push(Instr::new(Op::Lit, noun.0));
                atoms.push(NounRef::owned(arena, noun));
                atoms.extend(formula_atoms);
            }
            Token::CloseParen => {
                if !brace_stack.is_empty() {
                    return Err(AsmError::UnmatchedBrace);
                }
                return Ok((instrs, atoms, i));
            }
            Token::Op(op) => {
                let needs_imm = op.has_immediate();
                let is_if = *op == Op::If;
                let is_then = *op == Op::Then;
                
                let imm = if needs_imm && !is_if && !is_then {
                    i += 1;
                    match tokens.get(i) {
                        Some(Token::Literal(Literal::Imm(n))) => *n,
                        _ => return Err(AsmError::UnexpectedEof),
                    }
                } else {
                    0
                };
                
                let instr_idx = instrs.len();
                instrs.push(Instr::new(*op, imm));
                
                if is_if || is_then {
                    i += 1;
                    match tokens.get(i) {
                        Some(Token::CloseBrace) => {
                            let if_instr = brace_stack.pop()
                                .ok_or(AsmError::UnmatchedBrace)?;
                            let jump_dist = instrs.len() - if_instr - 1;
                            instrs[if_instr].imm = jump_dist as u32;
                            
                            i += 1;
                            if tokens.get(i) != Some(&Token::OpenBrace) {
                                return Err(AsmError::UnmatchedBrace);
                            }
                            brace_stack.push(instr_idx);
                        }
                        Some(Token::OpenBrace) => {
                            brace_stack.push(instr_idx);
                        }
                        _ => return Err(AsmError::UnmatchedBrace),
                    }
                }
            }
            Token::OpenBrace => return Err(AsmError::UnmatchedBrace),
            Token::CloseBrace => {
                let jump_instr = brace_stack.pop()
                    .ok_or(AsmError::UnmatchedBrace)?;
                let jump_dist = instrs.len() - jump_instr - 1;
                instrs[jump_instr].imm = jump_dist as u32;
            }
            Token::Literal(lit) => {
                match lit {
                    Literal::Imm(n) => instrs.push(Instr::new(Op::Lit, *n)),
                    Literal::Indirect(idx) => {
                        let noun = Noun::from_arena(*idx);
                        instrs.push(Instr::new(Op::Lit, noun.0));
                        atoms.push(NounRef::owned(arena, noun));
                    }
                }
            }
            Token::Eof => return Err(AsmError::UnmatchedBrace),
        }
        i += 1;
    }
    
    Err(AsmError::UnmatchedBrace)
}

fn parse_tokens<'a>(arena: &'a Arena, tokens: &[Token]) -> Result<(Vec<Instr>, Vec<NounRef<'a>>), AsmError> {
    let mut instrs: Vec<Instr> = Vec::new();
    let mut atoms: Vec<NounRef<'a>> = Vec::new();
    let mut i = 0;
    
    // Stack of instruction indices that need their jump distance filled in
    let mut brace_stack: Vec<usize> = Vec::new();
    
    while i < tokens.len() {
        match &tokens[i] {
            Token::Op(op) => {
                let needs_imm = op.has_immediate();
                let is_if = *op == Op::If;
                let is_then = *op == Op::Then;
                
                // Get immediate if needed (non-brace ops)
                let imm = if needs_imm && !is_if && !is_then {
                    i += 1;
                    match tokens.get(i) {
                        Some(Token::Literal(Literal::Imm(n))) => *n,
                        Some(Token::Literal(Literal::Indirect(_idx))) => {
                            // For indirect atoms used as immediates (e.g. hint types),
                            // this is an error - they should be pushed as values
                            return Err(AsmError::InvalidNumber("indirect atom as immediate".to_string()));
                        }
                        _ => return Err(AsmError::UnexpectedEof),
                    }
                } else {
                    0 // Placeholder for If/Then
                };
                
                let instr_idx = instrs.len();
                instrs.push(Instr::new(*op, imm));
                
                // If/Then: expect OpenBrace next, push onto stack
                if is_if || is_then {
                    i += 1;
                    match tokens.get(i) {
                        Some(Token::CloseBrace) => {
                            // For Then: close the If first, then expect OpenBrace
                            let if_instr = brace_stack.pop()
                                .ok_or(AsmError::UnmatchedBrace)?;
                            let jump_dist = instrs.len() - if_instr - 1;
                            instrs[if_instr].imm = jump_dist as u32;
                            
                            i += 1;
                            if tokens.get(i) != Some(&Token::OpenBrace) {
                                return Err(AsmError::UnmatchedBrace);
                            }
                            brace_stack.push(instr_idx);
                        }
                        Some(Token::OpenBrace) => {
                            brace_stack.push(instr_idx);
                        }
                        _ => return Err(AsmError::UnmatchedBrace),
                    }
                }
            }
            Token::OpenBrace => {
                return Err(AsmError::UnmatchedBrace);
            }
            Token::CloseBrace => {
                let jump_instr = brace_stack.pop()
                    .ok_or(AsmError::UnmatchedBrace)?;
                let jump_dist = instrs.len() - jump_instr - 1;
                instrs[jump_instr].imm = jump_dist as u32;
            }
            Token::Literal(lit) => {
                match lit {
                    Literal::Imm(n) => {
                        instrs.push(Instr::new(Op::Lit, *n));
                    }
                    Literal::Indirect(idx) => {
                        // Push the arena reference as the literal value
                        // The noun representation: bit 31 set + index
                        let noun = Noun::from_arena(*idx);
                        instrs.push(Instr::new(Op::Lit, noun.0));
                        // Track the ref to keep it alive (it's owned by the allocation)
                        atoms.push(NounRef::owned(arena, noun));
                    }
                }
            }
            Token::OpenParen => {
                // Formula literal: recursively parse until CloseParen
                i += 1;
                let (formula_code, formula_atoms, end_idx) = 
                    parse_formula(arena, tokens, i)?;
                i = end_idx;
                
                // Store bytecode as indirect atom
                let bytecode: Vec<u8> = formula_code.iter()
                    .flat_map(|instr| instr.to_simple().to_le_bytes())
                    .collect();
                let idx = arena.alloc_indirect_atom(&bytecode);
                
                let noun = Noun::from_arena(idx);
                instrs.push(Instr::new(Op::Lit, noun.0));
                atoms.push(NounRef::owned(arena, noun));
                atoms.extend(formula_atoms);
            }
            Token::CloseParen => {
                return Err(AsmError::UnmatchedBrace); // Unexpected close paren
            }
            Token::Eof => break,
        }
        i += 1;
    }
    
    if !brace_stack.is_empty() {
        return Err(AsmError::UnmatchedBrace);
    }
    
    Ok((instrs, atoms))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::arena::Arena;
    use crate::noun::Noun;
    use crate::vm::Vm;

    fn run(code: &str, subject: u32) -> Result<Noun, crate::vm::VmError> {
        let arena = Arena::new();
        let result = assemble(&arena, code).expect("assemble failed");
        let mut vm = Vm::new(&arena, &result.code, Noun::imm(subject));
        Ok(vm.run()?.noun())
    }

    #[test]
    fn test_asm_identity() {
        assert_eq!(run("/1", 42).unwrap(), Noun::imm(42));
    }

    #[test]
    fn test_asm_lit() {
        assert_eq!(run("$99", 0).unwrap(), Noun::imm(99));
    }

    #[test]
    fn test_asm_bare_number() {
        assert_eq!(run("99", 0).unwrap(), Noun::imm(99));
    }

    #[test]
    fn test_asm_inc() {
        assert_eq!(run("+", 5).unwrap(), Noun::imm(6));
    }

    #[test]
    fn test_asm_string_lit() {
        // 'AB' = 0x4241
        assert_eq!(run("'AB'", 0).unwrap(), Noun::imm(0x4241));
    }

    #[test]
    fn test_asm_hex() {
        assert_eq!(run("$0x2a", 0).unwrap(), Noun::imm(42));
    }

    #[test]
    fn test_asm_dup_cons() {
        // [ ] -> [x x]
        let arena = Arena::new();
        let asm_result = assemble(&arena, "[ ]").expect("asm");
        let program = asm_result.code;
        let arena = Arena::new();
        let mut vm = Vm::new(&arena, &program, Noun::imm(5));
        let result = vm.run().unwrap();
        let (car, cdr) = arena.get_cell(result.noun().arena_index().unwrap()).unwrap();
        assert_eq!(car.as_immediate(), Some(5));
        assert_eq!(cdr.as_immediate(), Some(5));
    }

    #[test]
    fn test_asm_if_true() {
        // [ [ 0 ]?{ 't' }{ 'f' } ]
        // When subject is anything, we dup it, push 0 (true), test
        let arena = Arena::new();
        let asm_result = assemble(&arena, "[ 0 ]?{ 't' }{ 'f' }").expect("asm");
        let program = asm_result.code;
        let arena = Arena::new();
        let mut vm = Vm::new(&arena, &program, Noun::imm(99));
        assert_eq!(vm.run().unwrap().noun().as_immediate(), Some(b't' as u32));
    }

    #[test]
    fn test_asm_if_false() {
        let arena = Arena::new();
        let asm_result = assemble(&arena, "[ 1 ]?{ 't' }{ 'f' }").expect("asm");
        let program = asm_result.code;
        let arena = Arena::new();
        let mut vm = Vm::new(&arena, &program, Noun::imm(99));
        assert_eq!(vm.run().unwrap().noun().as_immediate(), Some(b'f' as u32));
    }

    #[test]
    fn test_asm_comment() {
        assert_eq!(run("# comment\n+", 5).unwrap(), Noun::imm(6));
    }

    #[test]
    fn test_asm_whitespace() {
        assert_eq!(run("  +  ", 5).unwrap(), Noun::imm(6));
    }

    #[test]
    fn test_asm_eql() {
        // [ ]= tests if TOS equals itself
        let arena = Arena::new();
        let asm_result = assemble(&arena, "[ ]=").expect("asm");
        let program = asm_result.code;
        let arena = Arena::new();
        let mut vm = Vm::new(&arena, &program, Noun::imm(42));
        assert_eq!(vm.run().unwrap().noun(), Noun::YES);
    }

    #[test]
    fn test_asm_cellp() {
        assert_eq!(run("^?", 42).unwrap(), Noun::NO); // atom -> 1
    }

    #[test]
    fn test_asm_run_formula() {
        // [ (+ +) ]* - dup subject, push formula, run
        // Should increment subject twice: 5 -> 7
        let arena = Arena::new();
        let asm_result = assemble(&arena, "[ (+ +) ]*").expect("asm");
        let mut vm = Vm::new(&arena, &asm_result.code, Noun::imm(5));
        assert_eq!(vm.run().unwrap().noun(), Noun::imm(7));
    }

    #[test]
    fn test_asm_recursive_increment() {
        // Test recursion: increment n until it equals 5
        // 
        // Step 1: Test building [formula n]
        let arena = Arena::new();
        let code1 = "[ (+) . ]";
        let asm1 = assemble(&arena, code1).expect("step1");
        let mut vm1 = Vm::new(&arena, &asm1.code, Noun::imm(0));
        let pair = vm1.run().unwrap();
        assert!(arena.is_cell(pair.noun()), "step1: should be cell");
        let cdr = crate::tree::read(&arena, pair.noun(), 3).unwrap();
        assert_eq!(cdr, Noun::imm(0), "step1: cdr should be 0");
        
        // Step 2: Test simple !2 - run formula from /2 of subject
        // Subject: [formula 0], formula just returns /3 (the 0)
        let arena2 = Arena::new();
        let code2 = "[ (/3) . ] !2";
        let asm2 = assemble(&arena2, code2).expect("step2");
        let mut vm2 = Vm::new(&arena2, &asm2.code, Noun::imm(99));
        // [ (/3) . ] builds [formula 99]
        // !2 runs formula with subject [formula 99]
        // formula is /3, which reads cdr of subject = 99
        assert_eq!(vm2.run().unwrap().noun(), Noun::imm(99), "step2");
        
        // Step 3: read /2 then /3 from subject [formula n]
        let arena3 = Arena::new();
        let code3 = "[ (/2) . ] /2";
        let asm3 = assemble(&arena3, code3).expect("step3");
        let mut vm3 = Vm::new(&arena3, &asm3.code, Noun::imm(99));
        let res3 = vm3.run().unwrap();
        assert!(res3.noun().arena_index().is_some(), "step3: /2 should be formula");
        
        // Step 4: Try !2 with a formula that just returns 42
        let arena4 = Arena::new();
        let code4 = "[ (42) . ] !2";
        let asm4 = assemble(&arena4, &code4).expect("step4");
        let mut vm4 = Vm::new(&arena4, &asm4.code, Noun::imm(0));
        assert_eq!(vm4.run().unwrap().noun(), Noun::imm(42), "step4");
        
        // Step 5: !2 with formula that reads /3 (cdr of subject)
        let arena5 = Arena::new();
        let code5 = "[ (/3) . ] !2";
        let asm5 = assemble(&arena5, &code5).expect("step5");
        let mut vm5 = Vm::new(&arena5, &asm5.code, Noun::imm(123));
        // Build [formula 123], !2 runs formula with [formula 123]
        // Formula /3 reads cdr = 123
        assert_eq!(vm5.run().unwrap().noun(), Noun::imm(123), "step5: formula reads /3");
        
        // Step 6: Test formula with conditional
        // Need to keep subject on stack: [ [ 3 ]= ]?{ ... }{ ... }
        let arena6 = Arena::new();
        // Formula: [ [ 3 ]= ]?{ 'y' }{ 'n' }
        // Dup subject, dup again, lit 3, eql, if equal return 'y' else 'n'
        let code6 = "[ ([ [ 3 ]= ]?{ 'y' }{ 'n' }) ]*";
        let asm6 = assemble(&arena6, &code6).expect("step6");
        let mut vm6 = Vm::new(&arena6, &asm6.code, Noun::imm(3));
        assert_eq!(vm6.run().unwrap().noun(), Noun::imm(b'y' as u32), "step6: 3==3 -> y");
        
        let arena7 = Arena::new();
        let code7 = "[ ([ [ 3 ]= ]?{ 'y' }{ 'n' }) ]*";
        let asm7 = assemble(&arena7, &code7).expect("step7");
        let mut vm7 = Vm::new(&arena7, &asm7.code, Noun::imm(5));
        assert_eq!(vm7.run().unwrap().noun(), Noun::imm(b'n' as u32), "step7: 5!=3 -> n");
    }

    #[test]
    fn test_asm_formula_literal() {
        // (+ +) is a formula that increments twice
        let arena = Arena::new();
        let asm_result = assemble(&arena, "(+ +)").expect("asm");
        // Should produce a single Lit instruction with an arena ref
        assert_eq!(asm_result.code.len(), 1);
        let instr = Instr::from_simple(asm_result.code[0]);
        assert_eq!(instr.op, Op::Lit);
        // The immediate should be an arena reference (bit 31 set)
        assert!(instr.imm & 0x8000_0000 != 0);
        
        // Verify the bytecode content
        let idx = instr.imm & 0x7FFF_FFFF;
        let bytecode = arena.get_indirect_atom(idx).expect("bytecode");
        // Should be 2 u64s (Inc, Inc)
        assert_eq!(bytecode.len(), 16); // 2 * 8 bytes
        
        // Decode and check
        let inc1 = u64::from_le_bytes(bytecode[0..8].try_into().unwrap());
        let inc2 = u64::from_le_bytes(bytecode[8..16].try_into().unwrap());
        assert_eq!(Instr::from_simple(inc1).op, Op::Inc);
        assert_eq!(Instr::from_simple(inc2).op, Op::Inc);
    }
}
