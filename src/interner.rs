//! Global interner for indirect atoms.
//!
//! Atoms are stored in a contiguous 128MB buffer that is leaked on first use.
//! Once interned, atoms live forever and can be referenced as &'static [u8].

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

/// Size of the global atom buffer (128 MB)
const BUFFER_SIZE: usize = 128 * 1024 * 1024;

/// Global atom buffer - allocated once, carved up for indirect atoms.
static BUFFER: OnceLock<AtomBuffer> = OnceLock::new();

struct AtomBuffer {
    /// Base pointer of the buffer (for offset calculation)
    base: *const u8,
    /// Mutex protecting the bump allocator state
    state: Mutex<AtomBufferState>,
}

struct AtomBufferState {
    /// Remaining unallocated portion of the buffer
    remaining: &'static mut [u8],
    /// Deduplication map: hash -> (offset, len)
    interned: HashMap<u64, (u32, u32)>,
}

// SAFETY: AtomBuffer only hands out &'static [u8] (immutable) references
// to already-written regions, and the mutable remaining slice is only
// accessed under the mutex.
unsafe impl Send for AtomBuffer {}
unsafe impl Sync for AtomBuffer {}

impl AtomBuffer {
    fn new() -> Self {
        let boxed = vec![0u8; BUFFER_SIZE].into_boxed_slice();
        let leaked: &'static mut [u8] = Box::leak(boxed);
        let base = leaked.as_ptr();
        AtomBuffer {
            base,
            state: Mutex::new(AtomBufferState {
                remaining: leaked,
                interned: HashMap::new(),
            }),
        }
    }

    fn intern(&self, bytes: &[u8]) -> (u32, u32) {
        let len = bytes.len();
        assert!(len <= u32::MAX as usize, "atom too large");

        let hash = Self::hash_bytes(bytes);
        let mut state = self.state.lock().unwrap();

        // Check if already interned
        if let Some(&(offset, existing_len)) = state.interned.get(&hash) {
            // Verify it's actually the same bytes (hash collision check)
            if self.get_slice(offset, existing_len) == bytes {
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

    fn get_slice(&self, offset: u32, len: u32) -> &'static [u8] {
        // SAFETY: This region was previously split off from remaining and is now immutable
        unsafe { std::slice::from_raw_parts(self.base.add(offset as usize), len as usize) }
    }

    fn hash_bytes(bytes: &[u8]) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        bytes.hash(&mut hasher);
        hasher.finish()
    }
}

fn buffer() -> &'static AtomBuffer {
    BUFFER.get_or_init(AtomBuffer::new)
}

/// Intern bytes, returning (offset, len) for storage.
/// Allocations are 8-byte aligned.
pub fn intern(bytes: &[u8]) -> (u32, u32) {
    buffer().intern(bytes)
}

/// Get an interned slice from offset and length.
pub fn get(offset: u32, len: u32) -> &'static [u8] {
    buffer().get_slice(offset, len)
}
