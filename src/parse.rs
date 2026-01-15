//! Noun parsing and pretty-printing.
//!
//! Format: [a b] for cells, decimal/hex for atoms.
//! Multi-line with continuation indent.

use crate::arena::{Arena, NounRef};
use crate::noun::Noun;
use std::fmt::Write;

/// Parse error
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParseError {
    UnexpectedEof,
    UnexpectedChar(char),
    InvalidNumber(String),
    UnmatchedBracket,
}

/// Parse a noun from a string.
pub fn parse(arena: &Arena, input: &str) -> Result<Noun, ParseError> {
    let mut chars = input.chars().peekable();
    parse_noun(arena, &mut chars)
}

fn parse_noun(
    arena: &Arena,
    chars: &mut std::iter::Peekable<std::str::Chars>,
) -> Result<Noun, ParseError> {
    skip_whitespace(chars);
    
    match chars.peek() {
        None => Err(ParseError::UnexpectedEof),
        Some('[') => parse_cell(arena, chars),
        Some(c) if c.is_ascii_digit() => parse_atom(chars),
        Some(&c) => Err(ParseError::UnexpectedChar(c)),
    }
}

fn parse_cell(
    arena: &Arena,
    chars: &mut std::iter::Peekable<std::str::Chars>,
) -> Result<Noun, ParseError> {
    chars.next(); // consume '['
    
    let car = parse_noun(arena, chars)?;
    let cdr = parse_noun(arena, chars)?;
    
    skip_whitespace(chars);
    match chars.next() {
        Some(']') => {},
        Some(c) => return Err(ParseError::UnexpectedChar(c)),
        None => return Err(ParseError::UnmatchedBracket),
    }
    
    let index = arena.alloc_cell(
        NounRef::owned(arena, car),
        NounRef::owned(arena, cdr),
    );
    Ok(Noun::from_arena(index))
}

fn parse_atom(
    chars: &mut std::iter::Peekable<std::str::Chars>,
) -> Result<Noun, ParseError> {
    let mut s = String::new();
    
    // Check for 0x prefix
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
            let val = u32::from_str_radix(&s[2..], 16)
                .map_err(|_| ParseError::InvalidNumber(s.clone()))?;
            return Ok(Noun::imm(val));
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
    
    let val: u32 = s.parse()
        .map_err(|_| ParseError::InvalidNumber(s))?;
    Ok(Noun::imm(val))
}

fn skip_whitespace(chars: &mut std::iter::Peekable<std::str::Chars>) {
    while let Some(&c) = chars.peek() {
        if c.is_whitespace() {
            chars.next();
        } else {
            break;
        }
    }
}

/// Pretty-print a noun to a string.
pub fn pretty(arena: &Arena, noun: Noun) -> String {
    let mut out = String::new();
    pretty_into(arena, noun, &mut out).unwrap();
    out
}

fn pretty_into(arena: &Arena, noun: Noun, out: &mut String) -> std::fmt::Result {
    if let Some(val) = noun.as_immediate() {
        write!(out, "{}", val)
    } else if let Some(index) = noun.arena_index() {
        if let Some((car, cdr)) = arena.get_cell(index) {
            out.push('[');
            pretty_into(arena, car, out)?;
            out.push(' ');
            pretty_into(arena, cdr, out)?;
            out.push(']');
            Ok(())
        } else {
            write!(out, "<indirect-atom@{}>", index)
        }
    } else {
        write!(out, "<invalid>")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_atom() {
        let arena = Arena::new();
        let n = parse(&arena, "42").unwrap();
        assert_eq!(n.as_immediate(), Some(42));
    }

    #[test]
    fn test_parse_hex() {
        let arena = Arena::new();
        let n = parse(&arena, "0x2a").unwrap();
        assert_eq!(n.as_immediate(), Some(42));
    }

    #[test]
    fn test_parse_cell() {
        let arena = Arena::new();
        let n = parse(&arena, "[1 2]").unwrap();
        let (car, cdr) = arena.get_cell(n.arena_index().unwrap()).unwrap();
        assert_eq!(car.as_immediate(), Some(1));
        assert_eq!(cdr.as_immediate(), Some(2));
    }

    #[test]
    fn test_parse_nested() {
        let arena = Arena::new();
        let n = parse(&arena, "[[1 2] [3 4]]").unwrap();
        assert_eq!(pretty(&arena, n), "[[1 2] [3 4]]");
    }

    #[test]
    fn test_parse_whitespace() {
        let arena = Arena::new();
        let n = parse(&arena, "  [ 1   2 ]  ").unwrap();
        assert_eq!(pretty(&arena, n), "[1 2]");
    }

    #[test]
    fn test_roundtrip() {
        let arena = Arena::new();
        let inputs = vec!["0", "42", "[1 2]", "[[1 2] 3]", "[1 [2 3]]", "[[1 2] [3 4]]"];
        for input in inputs {
            let n = parse(&arena, input).unwrap();
            let output = pretty(&arena, n);
            let n2 = parse(&arena, &output).unwrap();
            let output2 = pretty(&arena, n2);
            assert_eq!(output, output2, "roundtrip failed for {}", input);
        }
    }
}
