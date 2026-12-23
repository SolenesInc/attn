use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

use procwatch::alloc::Counting;

/// The system allocator, which counts requests for procwatch only once a run that reads the
/// counters starts it.
pub(crate) struct DormantAllocator {
    started: AtomicBool,
    counting: Counting,
}

impl DormantAllocator {
    pub(crate) const fn new() -> DormantAllocator {
        DormantAllocator {
            started: AtomicBool::new(false),
            counting: Counting::system(),
        }
    }

    pub(crate) fn start(&self) {
        self.started.store(true, Relaxed);
    }

    fn started(&self) -> bool {
        self.started.load(Relaxed)
    }
}

// SAFETY: `Counting::system` hands every request to `System`, so a block made before the start
// and freed after it goes back to the allocator that made it.
unsafe impl GlobalAlloc for DormantAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: the caller's contract is that of `System`, which serves the request either way.
        unsafe {
            if self.started() {
                self.counting.alloc(layout)
            } else {
                System.alloc(layout)
            }
        }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        // SAFETY: the caller's contract is that of `System`, which serves the request either way.
        unsafe {
            if self.started() {
                self.counting.alloc_zeroed(layout)
            } else {
                System.alloc_zeroed(layout)
            }
        }
    }

    unsafe fn dealloc(&self, block: *mut u8, layout: Layout) {
        // SAFETY: the caller's contract is that of `System`, which serves the request either way.
        unsafe {
            if self.started() {
                self.counting.dealloc(block, layout)
            } else {
                System.dealloc(block, layout)
            }
        }
    }

    unsafe fn realloc(&self, block: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        // SAFETY: the caller's contract is that of `System`, which serves the request either way.
        unsafe {
            if self.started() {
                self.counting.realloc(block, layout, size)
            } else {
                System.realloc(block, layout, size)
            }
        }
    }
}
