//! Count successful allocation requests on the calling thread, using the same
//! system allocator as the native-frame-bench client and the comparison DLLs.
use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::Cell,
};

thread_local! {
    static LOCAL: Cell<[u64;2]> = const { Cell::new([0;2]) };
}

pub(super) fn snapshot() -> [u64; 2] {
    LOCAL.get()
}

fn counted(ptr: *mut u8, size: usize) -> *mut u8 {
    if !ptr.is_null() {
        let _ = LOCAL.try_with(|slot| {
            let [n, bytes] = slot.get();
            slot.set([n.wrapping_add(1), bytes.wrapping_add(size as u64)]);
        });
    }
    ptr
}

#[global_allocator]
static HEAP: Meter = Meter;

struct Meter;

// SAFETY: every operation forwards the unchanged caller layout and allocation
// to System. The counters use constant, destructor-free TLS and never allocate.
unsafe impl GlobalAlloc for Meter {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        counted(unsafe { System.alloc(layout) }, layout.size())
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        counted(unsafe { System.alloc_zeroed(layout) }, layout.size())
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new: usize) -> *mut u8 {
        counted(unsafe { System.realloc(ptr, layout, new) }, new)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn requests_include_zeroed_and_growing_storage() {
        let before = snapshot();
        let mut bytes = std::hint::black_box(vec![0u8; 128]);
        bytes.reserve_exact(128);
        std::hint::black_box(&bytes);
        let after = snapshot();
        assert_eq!(after[0] - before[0], 2);
        assert_eq!(after[1] - before[1], 384);
    }
}
