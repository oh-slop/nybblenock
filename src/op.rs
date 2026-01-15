//! Nybble Nock opcodes.

/// Opcodes (4 bits each)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Op {
    /// /x - read address x from TOS
    Read = 0x0,
    /// $x - replace TOS with literal x
    Lit = 0x1,
    /// ]* - pop formula and subject, run formula(subject)
    Run = 0x2,
    /// ^? - push 0 if cell, 1 if atom
    CellP = 0x3,
    /// + - increment TOS (must be atom)
    Inc = 0x4,
    /// ]= - pop two, push 0 if equal, 1 if not
    Eql = 0x5,
    /// ]?{a - pop loobean, jump +a bytes if false (1)
    If = 0x6,
    /// ~; - end hinted region
    Thin = 0x7,
    /// .] - cons in reverse order (pin): a b -- [b a]
    Let = 0x8,
    /// !x - shorthand for [ . /x ]*
    Call = 0x9,
    /// ]~x - consume hint value, begin hint of type x
    Hint = 0xA,
    /// \x - system call
    Sys = 0xB,
    /// ] - cons: a b -- [a b]
    Cons = 0xC,
    /// [ - dup TOS
    Dup = 0xD,
    /// . - exchange top two
    Exch = 0xE,
    /// }{a - unconditional forward jump +a bytes
    Then = 0xF,
}

impl Op {
    /// Decode from a nybble.
    pub fn from_nybble(n: u8) -> Self {
        match n & 0xF {
            0x0 => Op::Read,
            0x1 => Op::Lit,
            0x2 => Op::Run,
            0x3 => Op::CellP,
            0x4 => Op::Inc,
            0x5 => Op::Eql,
            0x6 => Op::If,
            0x7 => Op::Thin,
            0x8 => Op::Let,
            0x9 => Op::Call,
            0xA => Op::Hint,
            0xB => Op::Sys,
            0xC => Op::Cons,
            0xD => Op::Dup,
            0xE => Op::Exch,
            0xF => Op::Then,
            _ => unreachable!(),
        }
    }

    /// Does this op take an immediate argument?
    pub fn has_immediate(self) -> bool {
        matches!(self, Op::Read | Op::Lit | Op::If | Op::Call | Op::Hint | Op::Sys | Op::Then)
    }

    /// Is this an address immediate (vs atom immediate)?
    pub fn is_address_immediate(self) -> bool {
        matches!(self, Op::If | Op::Then)
    }
}

/// A decoded instruction with its immediate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Instr {
    pub op: Op,
    pub imm: u32,
}

impl Instr {
    pub fn new(op: Op, imm: u32) -> Self {
        Instr { op, imm }
    }

    /// Decode from simple encoding (u64 word).
    /// Format: 4-bit opcode in low bits, up to 32-bit immediate in high bits.
    pub fn from_simple(word: u64) -> Self {
        let op = Op::from_nybble((word & 0xF) as u8);
        let imm = (word >> 4) as u32;
        Instr { op, imm }
    }

    /// Encode to simple encoding (u64).
    pub fn to_simple(self) -> u64 {
        (self.op as u64) | ((self.imm as u64) << 4)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_roundtrip_simple() {
        for op_byte in 0..16u8 {
            let op = Op::from_nybble(op_byte);
            let instr = Instr::new(op, 0x123);
            let encoded = instr.to_simple();
            let decoded = Instr::from_simple(encoded);
            assert_eq!(decoded.op, op);
            assert_eq!(decoded.imm, 0x123);
        }
    }

    #[test]
    fn test_immediate_ops() {
        assert!(Op::Read.has_immediate());
        assert!(Op::Lit.has_immediate());
        assert!(Op::If.has_immediate());
        assert!(Op::Call.has_immediate());
        assert!(Op::Hint.has_immediate());
        assert!(Op::Sys.has_immediate());
        assert!(Op::Then.has_immediate());
        
        assert!(!Op::Run.has_immediate());
        assert!(!Op::CellP.has_immediate());
        assert!(!Op::Inc.has_immediate());
        assert!(!Op::Eql.has_immediate());
        assert!(!Op::Thin.has_immediate());
        assert!(!Op::Let.has_immediate());
        assert!(!Op::Cons.has_immediate());
        assert!(!Op::Dup.has_immediate());
        assert!(!Op::Exch.has_immediate());
    }
}
