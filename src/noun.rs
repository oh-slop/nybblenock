//! Noun representation: atoms and cells with 32-bit tagged pointers.
//!
//! Bit 31 = 0: immediate atom (31 bits)
//! Bit 31 = 1: arena index (negative interpretation)

use std::fmt;

/// A noun is either an atom (natural number) or a cell (pair of nouns).
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Noun(pub u32);

impl Noun {
    /// Maximum value for an immediate atom (2^31 - 1)
    pub const MAX_IMMEDIATE: u32 = 0x7FFF_FFFF;

    /// Create an immediate atom from a small value.
    /// Panics if value > MAX_IMMEDIATE.
    #[inline]
    pub fn imm(value: u32) -> Self {
        assert!(value <= Self::MAX_IMMEDIATE, "atom too large for immediate");
        Noun(value)
    }

    /// Create a noun from an arena index (for cells and large atoms).
    #[inline]
    pub fn from_arena(index: u32) -> Self {
        Noun(index | 0x8000_0000)
    }

    /// Check if this is an immediate atom.
    #[inline]
    pub fn is_immediate(self) -> bool {
        self.0 & 0x8000_0000 == 0
    }

    /// Check if this is an arena reference.
    #[inline]
    pub fn is_arena_ref(self) -> bool {
        self.0 & 0x8000_0000 != 0
    }

    /// Get the immediate atom value. Returns None if arena ref.
    #[inline]
    pub fn as_immediate(self) -> Option<u32> {
        if self.is_immediate() {
            Some(self.0)
        } else {
            None
        }
    }

    /// Get the arena index. Returns None if immediate.
    #[inline]
    pub fn arena_index(self) -> Option<u32> {
        if self.is_arena_ref() {
            Some(self.0 & 0x7FFF_FFFF)
        } else {
            None
        }
    }

    /// Loobean constants
    pub const YES: Noun = Noun(0);
    pub const NO: Noun = Noun(1);
}

impl fmt::Debug for Noun {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.is_immediate() {
            write!(f, "Noun::imm({})", self.0)
        } else {
            write!(f, "Noun::arena({})", self.0 & 0x7FFF_FFFF)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_immediate() {
        let n = Noun::imm(42);
        assert!(n.is_immediate());
        assert!(!n.is_arena_ref());
        assert_eq!(n.as_immediate(), Some(42));
        assert_eq!(n.arena_index(), None);
    }

    #[test]
    fn test_arena_ref() {
        let n = Noun::from_arena(100);
        assert!(!n.is_immediate());
        assert!(n.is_arena_ref());
        assert_eq!(n.as_immediate(), None);
        assert_eq!(n.arena_index(), Some(100));
    }

    #[test]
    fn test_max_immediate() {
        let n = Noun::imm(Noun::MAX_IMMEDIATE);
        assert!(n.is_immediate());
        assert_eq!(n.as_immediate(), Some(Noun::MAX_IMMEDIATE));
    }

    #[test]
    #[should_panic]
    fn test_overflow_immediate() {
        Noun::imm(0x8000_0000);
    }
}
