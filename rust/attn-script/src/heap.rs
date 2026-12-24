use std::cell::Cell;
use std::rc::Rc;

use rquickjs::allocator::Allocator;

/// What the allocator keeps beside each block, as QuickJS counts it (MALLOC_OVERHEAD in quickjs.c).
const BLOCK_OVERHEAD: usize = if cfg!(target_os = "macos") { 0 } else { 8 };

pub struct Heap {
    size: Cell<usize>,
    limit: Cell<usize>,
    refused: Cell<bool>,
}

impl Heap {
    pub fn new(limit: usize) -> Rc<Heap> {
        Rc::new(Heap {
            size: Cell::new(0),
            limit: Cell::new(limit),
            refused: Cell::new(false),
        })
    }

    pub fn raise_limit(&self, limit: usize) {
        self.limit.set(limit);
    }

    pub fn was_refused(&self) -> bool {
        self.refused.get()
    }

    fn over(&self, more: usize) -> bool {
        if self.size.get().saturating_add(more) < self.limit.get() {
            return false;
        }
        self.refused.set(true);
        true
    }

    fn took(&self, block: *mut libc::c_void) -> *mut u8 {
        if !block.is_null() {
            let taken = unsafe { usable(block) } + BLOCK_OVERHEAD;
            self.size.set(self.size.get() + taken);
        }
        block.cast()
    }
}

unsafe fn usable(block: *mut libc::c_void) -> usize {
    #[cfg(target_os = "macos")]
    unsafe {
        libc::malloc_size(block)
    }
    #[cfg(not(target_os = "macos"))]
    unsafe {
        libc::malloc_usable_size(block)
    }
}

pub struct LimitedAllocator(pub Rc<Heap>);

unsafe impl Allocator for LimitedAllocator {
    fn alloc(&mut self, size: usize) -> *mut u8 {
        if self.0.over(size) {
            return std::ptr::null_mut();
        }
        self.0.took(unsafe { libc::malloc(size) })
    }

    fn calloc(&mut self, count: usize, size: usize) -> *mut u8 {
        if self.0.over(count.saturating_mul(size)) {
            return std::ptr::null_mut();
        }
        self.0.took(unsafe { libc::calloc(count, size) })
    }

    unsafe fn dealloc(&mut self, block: *mut u8) {
        let had = unsafe { usable(block.cast()) } + BLOCK_OVERHEAD;
        self.0.size.set(self.0.size.get() - had);
        unsafe { libc::free(block.cast()) };
    }

    unsafe fn realloc(&mut self, block: *mut u8, size: usize) -> *mut u8 {
        if block.is_null() {
            return self.alloc(size);
        }
        let had = unsafe { usable(block.cast()) };
        if size > had && self.0.over(size - had) {
            return std::ptr::null_mut();
        }
        let grown = unsafe { libc::realloc(block.cast(), size) };
        if !grown.is_null() {
            let has = unsafe { usable(grown) };
            self.0.size.set(self.0.size.get() - had + has);
        }
        grown.cast()
    }

    unsafe fn usable_size(block: *mut u8) -> usize {
        unsafe { usable(block.cast()) }
    }
}
