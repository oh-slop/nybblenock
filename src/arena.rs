//! Arena allocator for cells and indirect atoms.
//!
//! Each slot is [u32; 4], union of:
//! - Cell: { rc, hash, car, cdr }
//! - IndirectAtom: { rc, hash, len, ptr }
//! - FreeSlot: { 0, 0, prev, next }

use crate::noun::Noun;

/// A slot in the arena - 16 bytes.
#[derive(Clone, Copy)]
pub union Slot {
    pub cell: CellSlot,
    pub atom: IndirectAtomSlot,
    pub free: FreeSlot,
}

#[derive(Clone, Copy)]
#[repr(C)]
pub struct CellSlot {
    pub rc: u32,
    pub hash: u32,
    pub car: u32,  // Noun
    pub cdr: u32,  // Noun
}

#[derive(Clone, Copy)]
#[repr(C)]
pub struct IndirectAtomSlot {
    pub rc: u32,
    pub hash: u32,
    pub len: u32,   // length in bytes
    pub ptr: u32,   // index into atom buffer
}

#[derive(Clone, Copy)]
#[repr(C)]
pub struct FreeSlot {
    pub rc: u32,    // always 0 for free slots
    pub _pad: u32,
    pub prev: u32,
    pub next: u32,
}

/// The arena for allocating cells and indirect atoms.
pub struct Arena {
    slots: Vec<Slot>,
    free_head: u32,
    /// Separate buffer for large atom data
    atom_data: Vec<u8>,
}

impl Arena {
    pub fn new() -> Self {
        let mut arena = Arena {
            slots: Vec::with_capacity(1024),
            free_head: 0,
            atom_data: Vec::with_capacity(64 * 1024),
        };
        // Slot 0 is the null/sentinel, always free
        arena.slots.push(Slot {
            free: FreeSlot {
                rc: 0,
                _pad: 0,
                prev: 0,
                next: 0,
            },
        });
        arena
    }

    /// Allocate a new cell, returns arena index.
    pub fn alloc_cell(&mut self, car: Noun, cdr: Noun) -> u32 {
        let index = self.alloc_slot();
        self.slots[index as usize] = Slot {
            cell: CellSlot {
                rc: 1,
                hash: 0, // TODO: compute hash
                car: car.0,
                cdr: cdr.0,
            },
        };
        index
    }

    /// Get a cell's car and cdr.
    pub fn get_cell(&self, index: u32) -> Option<(Noun, Noun)> {
        if index == 0 || index as usize >= self.slots.len() {
            return None;
        }
        let slot = &self.slots[index as usize];
        // Check if it's actually a cell (rc > 0)
        unsafe {
            if slot.cell.rc == 0 {
                return None;
            }
            Some((Noun(slot.cell.car), Noun(slot.cell.cdr)))
        }
    }

    /// Check if an arena slot is a cell (not an indirect atom).
    /// Cells have car/cdr that could be anything.
    /// Indirect atoms have len < some threshold.
    /// For now, we track this separately or by convention.
    pub fn is_cell(&self, index: u32) -> bool {
        // TODO: need a tag bit or separate arenas
        // For now assume all arena refs are cells
        index != 0 && (index as usize) < self.slots.len()
    }

    /// Increment reference count.
    pub fn inc_rc(&mut self, index: u32) {
        if index == 0 {
            return;
        }
        unsafe {
            self.slots[index as usize].cell.rc += 1;
        }
    }

    /// Decrement reference count, free if zero.
    pub fn dec_rc(&mut self, index: u32) {
        if index == 0 {
            return;
        }
        unsafe {
            let slot = &mut self.slots[index as usize];
            slot.cell.rc -= 1;
            if slot.cell.rc == 0 {
                // Recursively dec children if cell
                let car = Noun(slot.cell.car);
                let cdr = Noun(slot.cell.cdr);
                self.free_slot(index);
                if let Some(i) = car.arena_index() {
                    self.dec_rc(i);
                }
                if let Some(i) = cdr.arena_index() {
                    self.dec_rc(i);
                }
            }
        }
    }

    fn alloc_slot(&mut self) -> u32 {
        unsafe {
            let head = &self.slots[self.free_head as usize].free;
            if head.next != self.free_head {
                // Pop from free list
                let index = head.next;
                let next_next = self.slots[index as usize].free.next;
                self.slots[self.free_head as usize].free.next = next_next;
                self.slots[next_next as usize].free.prev = self.free_head;
                index
            } else {
                // Allocate new slot
                let index = self.slots.len() as u32;
                self.slots.push(Slot {
                    free: FreeSlot {
                        rc: 0,
                        _pad: 0,
                        prev: 0,
                        next: 0,
                    },
                });
                index
            }
        }
    }

    fn free_slot(&mut self, index: u32) {
        unsafe {
            // Insert into free list after head
            let old_next = self.slots[self.free_head as usize].free.next;
            self.slots[index as usize].free = FreeSlot {
                rc: 0,
                _pad: 0,
                prev: self.free_head,
                next: old_next,
            };
            self.slots[self.free_head as usize].free.next = index;
            self.slots[old_next as usize].free.prev = index;
        }
    }
}

impl Default for Arena {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_alloc_cell() {
        let mut arena = Arena::new();
        let idx = arena.alloc_cell(Noun::imm(1), Noun::imm(2));
        assert!(idx > 0);
        let (car, cdr) = arena.get_cell(idx).unwrap();
        assert_eq!(car.as_immediate(), Some(1));
        assert_eq!(cdr.as_immediate(), Some(2));
    }

    #[test]
    fn test_nested_cells() {
        let mut arena = Arena::new();
        let inner = arena.alloc_cell(Noun::imm(1), Noun::imm(2));
        let outer = arena.alloc_cell(Noun::from_arena(inner), Noun::imm(3));
        
        let (car, cdr) = arena.get_cell(outer).unwrap();
        assert_eq!(cdr.as_immediate(), Some(3));
        
        let (inner_car, inner_cdr) = arena.get_cell(car.arena_index().unwrap()).unwrap();
        assert_eq!(inner_car.as_immediate(), Some(1));
        assert_eq!(inner_cdr.as_immediate(), Some(2));
    }

    #[test]
    fn test_refcount() {
        let mut arena = Arena::new();
        let idx = arena.alloc_cell(Noun::imm(1), Noun::imm(2));
        arena.inc_rc(idx);
        arena.dec_rc(idx); // rc = 1
        assert!(arena.get_cell(idx).is_some());
        arena.dec_rc(idx); // rc = 0, freed
        // Slot is now on free list
    }
}
