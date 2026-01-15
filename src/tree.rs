//! Tree addressing for nouns.
//!
//! /1 = whole noun
//! /2 = head (car)
//! /3 = tail (cdr)
//! /2n = head of /n
//! /2n+1 = tail of /n

use crate::arena::Arena;
use crate::noun::Noun;

/// Error when addressing into a noun.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TreeError {
    /// Tried to read /0
    AddressZero,
    /// Tried to read car/cdr of an atom
    AtomNotCell,
}

/// Read address `addr` from noun `n` using the arena.
pub fn read(arena: &Arena, n: Noun, addr: u32) -> Result<Noun, TreeError> {
    if addr == 0 {
        return Err(TreeError::AddressZero);
    }
    if addr == 1 {
        return Ok(n);
    }

    // Find the path: decompose addr into binary
    // addr = 1xxx in binary, we follow x bits from MSB to LSB
    // 0 = head, 1 = tail
    let mut current = n;
    let bits = 32 - addr.leading_zeros() - 1; // number of bits after leading 1
    
    for i in (0..bits).rev() {
        let go_tail = (addr >> i) & 1 == 1;
        current = step(arena, current, go_tail)?;
    }
    
    Ok(current)
}

/// Take one step: car (go_tail=false) or cdr (go_tail=true)
fn step(arena: &Arena, n: Noun, go_tail: bool) -> Result<Noun, TreeError> {
    if let Some(index) = n.arena_index() {
        if let Some((car, cdr)) = arena.get_cell(index) {
            return Ok(if go_tail { cdr } else { car });
        }
    }
    Err(TreeError::AtomNotCell)
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::arena::NounRef;

    fn make_tree(arena: &Arena) -> Noun {
        // [[1 2] [3 4]]
        let left = arena.alloc_cell(
            NounRef::borrow(arena, Noun::imm(1)),
            NounRef::borrow(arena, Noun::imm(2)),
        );
        let right = arena.alloc_cell(
            NounRef::borrow(arena, Noun::imm(3)),
            NounRef::borrow(arena, Noun::imm(4)),
        );
        let root = arena.alloc_cell(
            NounRef::owned(arena, Noun::from_arena(left)),
            NounRef::owned(arena, Noun::from_arena(right)),
        );
        Noun::from_arena(root)
    }

    #[test]
    fn test_read_1() {
        let arena = Arena::new();
        let tree = make_tree(&arena);
        let result = read(&arena, tree, 1).unwrap();
        assert_eq!(result, tree);
    }

    #[test]
    fn test_read_2_3() {
        let arena = Arena::new();
        let tree = make_tree(&arena);
        
        // /2 = head = [1 2]
        let head = read(&arena, tree, 2).unwrap();
        assert!(head.is_arena_ref());
        
        // /3 = tail = [3 4]
        let tail = read(&arena, tree, 3).unwrap();
        assert!(tail.is_arena_ref());
    }

    #[test]
    fn test_read_deep() {
        let arena = Arena::new();
        let tree = make_tree(&arena);
        
        // /4 = head of head = 1
        assert_eq!(read(&arena, tree, 4).unwrap().as_immediate(), Some(1));
        // /5 = tail of head = 2
        assert_eq!(read(&arena, tree, 5).unwrap().as_immediate(), Some(2));
        // /6 = head of tail = 3
        assert_eq!(read(&arena, tree, 6).unwrap().as_immediate(), Some(3));
        // /7 = tail of tail = 4
        assert_eq!(read(&arena, tree, 7).unwrap().as_immediate(), Some(4));
    }

    #[test]
    fn test_read_atom_error() {
        let arena = Arena::new();
        let atom = Noun::imm(42);
        assert_eq!(read(&arena, atom, 2), Err(TreeError::AtomNotCell));
    }

    #[test]
    fn test_read_zero_error() {
        let arena = Arena::new();
        let atom = Noun::imm(42);
        assert_eq!(read(&arena, atom, 0), Err(TreeError::AddressZero));
    }
}
