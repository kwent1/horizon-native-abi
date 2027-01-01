//! Count successful allocation and reallocation requests, and live bytes, separately in each image.
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicU64, Ordering};

struct Count;
static ALLOCATIONS: AtomicU64 = AtomicU64::new(0);

static LIVE: AtomicU64 = AtomicU64::new(0);

/// Counts a request that succeeded: `size` bytes in place of `freed`.
fn count(ptr: *mut u8, freed: usize, size: usize) -> *mut u8 {
    if !ptr.is_null() {
        ALLOCATIONS.fetch_add(1, Ordering::Relaxed);
        LIVE.fetch_add(size as u64, Ordering::Relaxed);
        LIVE.fetch_sub(freed as u64, Ordering::Relaxed);
    }
    ptr
}

// SAFETY: forward every allocation unchanged to the same System allocator.
unsafe impl GlobalAlloc for Count {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        count(unsafe { System.alloc(layout) }, 0, layout.size())
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        count(unsafe { System.alloc_zeroed(layout) }, 0, layout.size())
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        count(
            unsafe { System.realloc(ptr, layout, size) },
            layout.size(),
            size,
        )
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        LIVE.fetch_sub(layout.size() as u64, Ordering::Relaxed);
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static GLOBAL: Count = Count;

#[unsafe(no_mangle)]
pub extern "C" fn probe_allocations() -> u64 {
    ALLOCATIONS.load(Ordering::Relaxed)
}

/// Bytes this image has requested and not freed.
#[unsafe(no_mangle)]
pub extern "C" fn probe_live_bytes() -> u64 {
    LIVE.load(Ordering::Relaxed)
}
