//! Arena allocator for cells and indirect atoms.
//!
//! Layout: alternating 16KB pages (1024 slots each)
//! - Even pages (0, 2, 4, ...): cells
//! - Odd pages (1, 3, 5, ...): indirect atoms
//!
//! Each slot is [u32; 4] = 16 bytes, union of:
//! - Cell: { rc, hash, car, cdr }
//! - IndirectAtom: { rc, hash, len, ptr }
//! - FreeSlot: { 0, 0, prev, next }

use crate::noun::Noun;
use std::cell::RefCell;

/// Slots per 16KB page
pub const SLOTS_PER_PAGE: u32 = 1024;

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
    pub ptr: u32,   // offset into global atom buffer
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
/// Uses interior mutability so multiple references can allocate.
pub struct Arena {
    inner: RefCell<ArenaInner>,
}

struct ArenaInner {
    slots: Vec<Slot>,
    /// Free list head for cells (slot 0 of page 0)
    cell_free_head: u32,
    /// Free list head for atoms (slot 0 of page 1)
    atom_free_head: u32,
}

/// Size of the global atom buffer (128 MB)
const ATOM_BUFFER_SIZE: usize = 128 * 1024 * 1024;

/// Global atom buffer - allocated once, carved up for indirect atoms.
/// Atoms are interned here permanently.
static ATOM_BUFFER: std::sync::OnceLock<AtomBuffer> = std::sync::OnceLock::new();

struct AtomBuffer {
    /// Base pointer of the buffer (for offset calculation)
    base: *const u8,
    /// Mutex protecting the bump allocator state
    state: std::sync::Mutex<AtomBufferState>,
}

struct AtomBufferState {
    /// Remaining unallocated portion of the buffer
    remaining: &'static mut [u8],
    /// Set for deduplication (stores offsets, not pointers)
    interned: std::collections::HashMap<u64, (u32, u32)>, // hash -> (offset, len)
}

// SAFETY: AtomBuffer only hands out &'static [u8] (immutable) references
// to already-written regions, and the mutable remaining slice is only
// accessed under the mutex.
unsafe impl Send for AtomBuffer {}
unsafe impl Sync for AtomBuffer {}

impl AtomBuffer {
    fn new() -> Self {
        // Allocate the buffer
        let boxed = vec![0u8; ATOM_BUFFER_SIZE].into_boxed_slice();
        let leaked: &'static mut [u8] = Box::leak(boxed);
        let base = leaked.as_ptr();
        AtomBuffer {
            base,
            state: std::sync::Mutex::new(AtomBufferState {
                remaining: leaked,
                interned: std::collections::HashMap::new(),
            }),
        }
    }

    /// Intern bytes, returning (offset, len) for storage in IndirectAtomSlot.
    /// The offset is relative to base pointer.
    /// Allocations are 8-byte aligned to allow casting to &[u64].
    fn intern(&self, bytes: &[u8]) -> (u32, u32) {
        let len = bytes.len();
        assert!(len <= u32::MAX as usize, "atom too large");
        
        // Simple hash for dedup lookup
        let hash = Self::hash_bytes(bytes);
        
        let mut state = self.state.lock().unwrap();
        
        // Check if already interned
        if let Some(&(offset, existing_len)) = state.interned.get(&hash) {
            // Verify it's actually the same bytes (hash collision check)
            let existing = self.get_slice(offset, existing_len);
            if existing == bytes {
                return (offset, existing_len);
            }
        }
        
        // Align by discarding up to 7 bytes from remaining
        let align_skip = state.remaining.as_ptr().align_offset(8).min(state.remaining.len());
        if align_skip > 0 {
            let remaining = std::mem::take(&mut state.remaining);
            state.remaining = &mut remaining[align_skip..];
        }
        
        assert!(state.remaining.len() >= len, "atom buffer exhausted");
        
        // Take remaining, split it, put back the rest
        let remaining = std::mem::take(&mut state.remaining);
        let (allocated, rest) = remaining.split_at_mut(len);
        allocated.copy_from_slice(bytes);
        state.remaining = rest;
        
        // Calculate offset from base
        let offset = allocated.as_ptr() as usize - self.base as usize;
        state.interned.insert(hash, (offset as u32, len as u32));
        
        (offset as u32, len as u32)
    }

    /// Reconstruct a slice from offset and length.
    fn get_slice(&self, offset: u32, len: u32) -> &'static [u8] {
        // SAFETY: This region was previously split off from remaining and is now immutable
        unsafe {
            std::slice::from_raw_parts(self.base.add(offset as usize), len as usize)
        }
    }

    fn hash_bytes(bytes: &[u8]) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        bytes.hash(&mut hasher);
        hasher.finish()
    }
}

fn atom_buffer() -> &'static AtomBuffer {
    ATOM_BUFFER.get_or_init(AtomBuffer::new)
}

/// Intern an indirect atom, returning (offset, len) for the slot.
fn intern_atom(bytes: &[u8]) -> (u32, u32) {
    atom_buffer().intern(bytes)
}

/// Get an interned atom slice from offset and length.
fn get_interned_atom(offset: u32, len: u32) -> &'static [u8] {
    atom_buffer().get_slice(offset, len)
}

/// A reference to a noun with borrow/own tracking.
/// Owned refs decrement rc on drop.
pub struct NounRef<'a> {
    arena: &'a Arena,
    noun: Noun,
    owned: bool,
}

impl std::fmt::Debug for NounRef<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NounRef")
            .field("noun", &self.noun)
            .field("owned", &self.owned)
            .finish()
    }
}

impl<'a> NounRef<'a> {
    /// Create a ref with explicit ownership flag.
    pub fn new(arena: &'a Arena, noun: Noun, owned: bool) -> Self {
        NounRef { arena, noun, owned }
    }

    /// Create a borrowed ref (no rc change).
    pub fn borrow(arena: &'a Arena, noun: Noun) -> Self {
        NounRef { arena, noun, owned: false }
    }

    /// Create an owned ref (no rc change - caller already owns it).
    pub fn owned(arena: &'a Arena, noun: Noun) -> Self {
        NounRef { arena, noun, owned: true }
    }

    /// Create a ref to an immediate (no rc needed, so ownership irrelevant).
    pub fn imm(arena: &'a Arena, value: u32) -> Self {
        NounRef { arena, noun: Noun::imm(value), owned: false }
    }

    /// Take the noun, marking self as borrowed so drop won't dec_rc.
    fn take_noun(&mut self) -> Noun {
        self.owned = false;
        self.noun
    }

    /// Convert to owned, incrementing rc if currently borrowed.
    pub fn into_owned(mut self) -> Self {
        if !self.owned {
            if let Some(idx) = self.noun.arena_index() {
                self.arena.inc_rc(idx);
            }
        }
        NounRef { arena: self.arena, noun: self.take_noun(), owned: true }
    }

    /// Get the noun.
    pub fn noun(&self) -> Noun {
        self.noun
    }

    /// Consume and return noun without running Drop.
    pub fn into_noun(mut self) -> Noun {
        self.take_noun()
    }
}

impl Drop for NounRef<'_> {
    fn drop(&mut self) {
        if self.owned {
            if let Some(idx) = self.noun.arena_index() {
                self.arena.dec_rc(idx);
            }
        }
    }
}

impl Arena {
    pub fn new() -> Self {
        // Start with 2 pages: page 0 for cells, page 1 for atoms
        let mut slots = Vec::with_capacity(2 * SLOTS_PER_PAGE as usize);
        
        // Initialize page 0 (cells) - slot 0 is free list sentinel
        for _ in 0..SLOTS_PER_PAGE {
            slots.push(Slot {
                free: FreeSlot { rc: 0, _pad: 0, prev: 0, next: 0 },
            });
        }
        // Cell free list: slot 0 points to itself (empty)
        slots[0] = Slot {
            free: FreeSlot { rc: 0, _pad: 0, prev: 0, next: 0 },
        };
        
        // Initialize page 1 (atoms) - slot 1024 is free list sentinel
        for _ in 0..SLOTS_PER_PAGE {
            slots.push(Slot {
                free: FreeSlot { rc: 0, _pad: 0, prev: SLOTS_PER_PAGE, next: SLOTS_PER_PAGE },
            });
        }
        // Atom free list: slot 1024 points to itself (empty)
        slots[SLOTS_PER_PAGE as usize] = Slot {
            free: FreeSlot { rc: 0, _pad: 0, prev: SLOTS_PER_PAGE, next: SLOTS_PER_PAGE },
        };
        
        Arena {
            inner: RefCell::new(ArenaInner {
                slots,
                cell_free_head: 0,
                atom_free_head: SLOTS_PER_PAGE,
            }),
        }
    }

    /// Check if an arena index refers to a cell (vs indirect atom).
    /// Even pages are cells, odd pages are atoms.
    #[inline]
    pub fn is_cell_index(&self, index: u32) -> bool {
        (index / SLOTS_PER_PAGE) % 2 == 0
    }

    /// Check if a noun is a cell.
    pub fn is_cell(&self, noun: Noun) -> bool {
        match noun.arena_index() {
            Some(index) => self.is_cell_index(index),
            None => false, // immediate atoms are atoms
        }
    }

    /// Allocate a new cell, returns arena index.
    /// Allocate a cell. Takes ownership of car and cdr refs (does NOT inc_rc them).
    /// Caller must ensure car/cdr refs are owned.
    /// Allocate a cell. Takes ownership of car and cdr NounRefs.
    pub fn alloc_cell(&self, car: NounRef, cdr: NounRef) -> u32 {
        // Convert to owned - this inc_rc's if they were borrowed
        let mut car = car.into_owned();
        let mut cdr = cdr.into_owned();
        
        let mut inner = self.inner.borrow_mut();
        let index = inner.alloc_cell_slot();
        inner.slots[index as usize] = Slot {
            cell: CellSlot {
                rc: 1,
                hash: 0, // TODO: compute hash
                car: car.take_noun().0,
                cdr: cdr.take_noun().0,
            },
        };
        // car/cdr are now borrowed (via take_noun), drop won't dec_rc
        index
    }

    /// Allocate an indirect atom for bytes that don't fit in 31 bits.
    pub fn alloc_indirect_atom(&self, bytes: &[u8]) -> u32 {
        // Intern the bytes in the global buffer
        let (ptr, len) = intern_atom(bytes);
        
        let mut inner = self.inner.borrow_mut();
        let index = inner.alloc_atom_slot();
        inner.slots[index as usize] = Slot {
            atom: IndirectAtomSlot {
                rc: 1,
                hash: 0, // TODO: compute hash
                len,
                ptr,
            },
        };
        index
    }

    /// Get a cell's car and cdr.
    pub fn get_cell(&self, index: u32) -> Option<(Noun, Noun)> {
        if !self.is_cell_index(index) {
            return None;
        }
        let inner = self.inner.borrow();
        if index == 0 || index as usize >= inner.slots.len() {
            return None;
        }
        unsafe {
            let slot = &inner.slots[index as usize];
            if slot.cell.rc == 0 {
                return None; // free slot
            }
            Some((Noun(slot.cell.car), Noun(slot.cell.cdr)))
        }
    }

    /// Get an indirect atom's bytes.
    pub fn get_indirect_atom(&self, index: u32) -> Option<&'static [u8]> {
        if self.is_cell_index(index) {
            return None;
        }
        let inner = self.inner.borrow();
        if index as usize >= inner.slots.len() {
            return None;
        }
        unsafe {
            let slot = &inner.slots[index as usize];
            if slot.atom.rc == 0 {
                return None; // free slot
            }
            Some(get_interned_atom(slot.atom.ptr, slot.atom.len))
        }
    }

    /// Increment reference count.
    pub fn inc_rc(&self, index: u32) {
        self.inner.borrow_mut().inc_rc(index);
    }

    /// Decrement reference count, free if zero.
    pub fn dec_rc(&self, index: u32) {
        self.inner.borrow_mut().dec_rc(index, self);
    }

    /// Get the maximum reference count of any allocated slot (for debugging).
    pub fn max_rc(&self) -> u32 {
        self.inner.borrow().max_rc()
    }

    /// Count allocated cells (rc > 0) for debugging.
    pub fn allocated_cells(&self) -> usize {
        self.inner.borrow().allocated_cells()
    }
}

impl ArenaInner {
    fn inc_rc(&mut self, index: u32) {
        // Skip free list sentinels
        if index == 0 || index == SLOTS_PER_PAGE {
            return;
        }
        unsafe {
            self.slots[index as usize].cell.rc += 1;
        }
    }

    fn dec_rc(&mut self, index: u32, arena: &Arena) {
        // Skip free list sentinels
        if index == 0 || index == SLOTS_PER_PAGE {
            return;
        }
        let is_cell = arena.is_cell_index(index);
        unsafe {
            let slot = &mut self.slots[index as usize];
            if slot.cell.rc == 0 {
                return; // already free
            }
            slot.cell.rc -= 1;
            if slot.cell.rc == 0 {
                if is_cell {
                    // Recursively dec children
                    let car = Noun(slot.cell.car);
                    let cdr = Noun(slot.cell.cdr);
                    self.free_cell_slot(index);
                    if let Some(i) = car.arena_index() {
                        self.dec_rc(i, arena);
                    }
                    if let Some(i) = cdr.arena_index() {
                        self.dec_rc(i, arena);
                    }
                } else {
                    // Indirect atom - just free the slot
                    // (bytes are interned globally and live forever)
                    self.free_atom_slot(index);
                }
            }
        }
    }

    fn max_rc(&self) -> u32 {
        let mut max = 0;
        for (i, slot) in self.slots.iter().enumerate() {
            // Skip free list sentinels
            if i == 0 || i == SLOTS_PER_PAGE as usize {
                continue;
            }
            unsafe {
                if slot.cell.rc > max {
                    max = slot.cell.rc;
                }
            }
        }
        max
    }

    fn allocated_cells(&self) -> usize {
        let mut count = 0;
        for (i, slot) in self.slots.iter().enumerate() {
            // Skip free list sentinels and atom pages
            if i == 0 || i == SLOTS_PER_PAGE as usize {
                continue;
            }
            // Only count cell pages (even pages)
            let page = i / SLOTS_PER_PAGE as usize;
            if page % 2 != 0 {
                continue;
            }
            unsafe {
                if slot.cell.rc > 0 {
                    count += 1;
                }
            }
        }
        count
    }

    fn alloc_cell_slot(&mut self) -> u32 {
        self.alloc_slot_from(self.cell_free_head, true)
    }

    fn alloc_atom_slot(&mut self) -> u32 {
        self.alloc_slot_from(self.atom_free_head, false)
    }

    fn alloc_slot_from(&mut self, free_head: u32, is_cell: bool) -> u32 {
        unsafe {
            let head = &self.slots[free_head as usize].free;
            if head.next != free_head {
                // Pop from free list
                let index = head.next;
                let next_next = self.slots[index as usize].free.next;
                self.slots[free_head as usize].free.next = next_next;
                self.slots[next_next as usize].free.prev = free_head;
                index
            } else {
                // Need to allocate from a new page
                self.grow_page(is_cell)
            }
        }
    }

    fn grow_page(&mut self, is_cell: bool) -> u32 {
        // Find next page of the right type
        let current_pages = self.slots.len() as u32 / SLOTS_PER_PAGE;
        let new_page = if is_cell {
            // Next even page
            if current_pages % 2 == 0 { current_pages } else { current_pages + 1 }
        } else {
            // Next odd page
            if current_pages % 2 == 1 { current_pages } else { current_pages + 1 }
        };
        
        // Ensure we have enough pages
        let needed_slots = (new_page + 1) * SLOTS_PER_PAGE;
        while (self.slots.len() as u32) < needed_slots {
            // Add a page
            let page_num = self.slots.len() as u32 / SLOTS_PER_PAGE;
            let free_head = if page_num % 2 == 0 { self.cell_free_head } else { self.atom_free_head };
            
            for _ in 0..SLOTS_PER_PAGE {
                self.slots.push(Slot {
                    free: FreeSlot { rc: 0, _pad: 0, prev: free_head, next: free_head },
                });
            }
            
            // Link all new slots into free list (except slot 0 of page)
            let page_start = page_num * SLOTS_PER_PAGE;
            let start_slot = if page_start == 0 || page_start == SLOTS_PER_PAGE {
                page_start + 1 // Skip sentinel
            } else {
                page_start
            };
            
            for i in start_slot..(page_start + SLOTS_PER_PAGE) {
                self.link_to_free_list(i, free_head);
            }
        }
        
        // Now allocate from the free list
        let free_head = if is_cell { self.cell_free_head } else { self.atom_free_head };
        unsafe {
            let head = &self.slots[free_head as usize].free;
            let index = head.next;
            let next_next = self.slots[index as usize].free.next;
            self.slots[free_head as usize].free.next = next_next;
            self.slots[next_next as usize].free.prev = free_head;
            index
        }
    }

    fn link_to_free_list(&mut self, index: u32, free_head: u32) {
        unsafe {
            let old_next = self.slots[free_head as usize].free.next;
            self.slots[index as usize].free = FreeSlot {
                rc: 0,
                _pad: 0,
                prev: free_head,
                next: old_next,
            };
            self.slots[free_head as usize].free.next = index;
            if old_next != free_head {
                self.slots[old_next as usize].free.prev = index;
            }
        }
    }

    fn free_cell_slot(&mut self, index: u32) {
        self.link_to_free_list(index, self.cell_free_head);
    }

    fn free_atom_slot(&mut self, index: u32) {
        self.link_to_free_list(index, self.atom_free_head);
    }
}

impl Default for Arena {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for Arena {
    fn drop(&mut self) {
        // In debug mode with NYBBLENOCK_DEBUG_RC=1, verify all slots are freed
        #[cfg(debug_assertions)]
        {
            if std::env::var("NYBBLENOCK_DEBUG_RC").is_ok() {
                let max = self.inner.borrow().max_rc();
                if max > 0 {
                    eprintln!("Warning: Arena dropped with max rc = {}", max);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_alloc_cell() {
        let arena = Arena::new();
        let idx = arena.alloc_cell(
            NounRef::imm(&arena, 1),
            NounRef::imm(&arena, 2),
        );
        assert!(idx > 0);
        assert!(arena.is_cell_index(idx));
        let (car, cdr) = arena.get_cell(idx).unwrap();
        assert_eq!(car.as_immediate(), Some(1));
        assert_eq!(cdr.as_immediate(), Some(2));
    }

    #[test]
    fn test_nested_cells() {
        let arena = Arena::new();
        let inner = arena.alloc_cell(
            NounRef::imm(&arena, 1),
            NounRef::imm(&arena, 2),
        );
        let outer = arena.alloc_cell(
            NounRef::owned(&arena, Noun::from_arena(inner)),
            NounRef::imm(&arena, 3),
        );
        
        let (car, cdr) = arena.get_cell(outer).unwrap();
        assert_eq!(cdr.as_immediate(), Some(3));
        
        let (inner_car, inner_cdr) = arena.get_cell(car.arena_index().unwrap()).unwrap();
        assert_eq!(inner_car.as_immediate(), Some(1));
        assert_eq!(inner_cdr.as_immediate(), Some(2));
    }

    #[test]
    fn test_indirect_atom() {
        let arena = Arena::new();
        let bytes = b"LARGE ATOM DATA";
        let idx = arena.alloc_indirect_atom(bytes);
        assert!(!arena.is_cell_index(idx));
        assert_eq!(&*arena.get_indirect_atom(idx).unwrap(), bytes);
    }

    #[test]
    fn test_is_cell() {
        let arena = Arena::new();
        let cell_idx = arena.alloc_cell(
            NounRef::imm(&arena, 1),
            NounRef::imm(&arena, 2),
        );
        let atom_idx = arena.alloc_indirect_atom(b"big");
        
        assert!(arena.is_cell(Noun::from_arena(cell_idx)));
        assert!(!arena.is_cell(Noun::from_arena(atom_idx)));
        assert!(!arena.is_cell(Noun::imm(42))); // immediate atom
    }

    #[test]
    fn test_refcount() {
        let arena = Arena::new();
        let idx = arena.alloc_cell(
            NounRef::imm(&arena, 1),
            NounRef::imm(&arena, 2),
        );
        assert_eq!(arena.max_rc(), 1);
        arena.inc_rc(idx);
        assert_eq!(arena.max_rc(), 2);
        arena.dec_rc(idx);
        assert_eq!(arena.max_rc(), 1);
        arena.dec_rc(idx);
        assert_eq!(arena.max_rc(), 0);
    }

    #[test]
    fn test_many_cells() {
        let arena = Arena::new();
        // Allocate more than one page worth
        for i in 0..2000 {
            let idx = arena.alloc_cell(
                NounRef::borrow(&arena, Noun::imm(i)),
                NounRef::borrow(&arena, Noun::imm(i + 1)),
            );
            assert!(arena.is_cell_index(idx));
        }
    }
}
