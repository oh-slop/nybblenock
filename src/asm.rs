//! Sugar assembler: parse text syntax to simple-encoded bytecode.
//!
//! Handles:
//! - Operators: ] [ . + etc.
//! - Literals: 123, 0x4A, 'ABC'
//! - Bracket matching for ]?{ }{ } jump computation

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
    Number(u32),
    Eof,
}

/// Assemble sugar syntax to simple-encoded instructions.
pub fn assemble(input: &str) -> Result<Vec<u32>, AsmError> {
    let tokens = tokenize(input)?;
    let instrs = parse_tokens(&tokens)?;
    Ok(instrs.into_iter().map(|i| i.to_simple()).collect())
}

fn tokenize(input: &str) -> Result<Vec<Token>, AsmError> {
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
                    // Emit Then first, then close the If's brace, then open Then's brace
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
                tokens.push(Token::Number(n));
            }
            '$' => {
                chars.next();
                let n = parse_number(&mut chars)?;
                tokens.push(Token::Op(Op::Lit));
                tokens.push(Token::Number(n));
            }
            '!' => {
                chars.next();
                let n = parse_number(&mut chars)?;
                tokens.push(Token::Op(Op::Call));
                tokens.push(Token::Number(n));
            }
            '\\' => {
                chars.next();
                let n = parse_number(&mut chars)?;
                tokens.push(Token::Op(Op::Sys));
                tokens.push(Token::Number(n));
            }
            '\'' => {
                chars.next();
                let n = parse_string(&mut chars)?;
                tokens.push(Token::Number(n));
            }
            '0'..='9' => {
                let n = parse_number(&mut chars)?;
                // Bare number is sugar for $n
                tokens.push(Token::Op(Op::Lit));
                tokens.push(Token::Number(n));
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

fn parse_string(chars: &mut std::iter::Peekable<std::str::Chars>) -> Result<u32, AsmError> {
    // 'ABC' -> 0x434241 (LSB first)
    let mut val: u32 = 0;
    let mut shift = 0;
    
    while let Some(&c) = chars.peek() {
        if c == '\'' {
            chars.next();
            return Ok(val);
        }
        chars.next();
        if shift >= 32 {
            return Err(AsmError::InvalidNumber("string too long".to_string()));
        }
        val |= (c as u32) << shift;
        shift += 8;
    }
    
    Err(AsmError::UnterminatedString)
}

/// Convert tokens to instructions, resolving brace jumps.
fn parse_tokens(tokens: &[Token]) -> Result<Vec<Instr>, AsmError> {
    let mut instrs: Vec<Instr> = Vec::new();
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
                        Some(Token::Number(n)) => *n,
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
                            // This happens with }{ which produces Then, CloseBrace, OpenBrace
                            let if_instr = brace_stack.pop()
                                .ok_or(AsmError::UnmatchedBrace)?;
                            // If jumps to current position (after Then)
                            let jump_dist = instrs.len() - if_instr - 1;
                            instrs[if_instr].imm = jump_dist as u32;
                            
                            // Now expect OpenBrace for Then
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
                // Pop brace stack, compute jump distance
                let jump_instr = brace_stack.pop()
                    .ok_or(AsmError::UnmatchedBrace)?;
                let jump_dist = instrs.len() - jump_instr - 1;
                instrs[jump_instr].imm = jump_dist as u32;
            }
            Token::Number(n) => {
                instrs.push(Instr::new(Op::Lit, *n));
            }
            Token::Eof => break,
        }
        i += 1;
    }
    
    if !brace_stack.is_empty() {
        return Err(AsmError::UnmatchedBrace);
    }
    
    Ok(instrs)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::arena::Arena;
    use crate::noun::Noun;
    use crate::vm::Vm;

    fn run(code: &str, subject: u32) -> Result<Noun, crate::vm::VmError> {
        let program = assemble(code).expect("assemble failed");
        let mut arena = Arena::new();
        let mut vm = Vm::new(&mut arena, &program, Noun::imm(subject));
        vm.run()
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
        let program = assemble("[ ]").unwrap();
        let mut arena = Arena::new();
        let mut vm = Vm::new(&mut arena, &program, Noun::imm(5));
        let result = vm.run().unwrap();
        let (car, cdr) = arena.get_cell(result.arena_index().unwrap()).unwrap();
        assert_eq!(car.as_immediate(), Some(5));
        assert_eq!(cdr.as_immediate(), Some(5));
    }

    #[test]
    fn test_asm_if_true() {
        // [ [ 0 ]?{ 't' }{ 'f' } ]
        // When subject is anything, we dup it, push 0 (true), test
        let program = assemble("[ 0 ]?{ 't' }{ 'f' }").unwrap();
        let mut arena = Arena::new();
        let mut vm = Vm::new(&mut arena, &program, Noun::imm(99));
        assert_eq!(vm.run().unwrap().as_immediate(), Some(b't' as u32));
    }

    #[test]
    fn test_asm_if_false() {
        let program = assemble("[ 1 ]?{ 't' }{ 'f' }").unwrap();
        let mut arena = Arena::new();
        let mut vm = Vm::new(&mut arena, &program, Noun::imm(99));
        assert_eq!(vm.run().unwrap().as_immediate(), Some(b'f' as u32));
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
        let program = assemble("[ ]=").unwrap();
        let mut arena = Arena::new();
        let mut vm = Vm::new(&mut arena, &program, Noun::imm(42));
        assert_eq!(vm.run().unwrap(), Noun::YES);
    }

    #[test]
    fn test_asm_cellp() {
        assert_eq!(run("^?", 42).unwrap(), Noun::NO); // atom -> 1
    }
}
