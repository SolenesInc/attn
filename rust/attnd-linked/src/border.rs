use std::panic::{AssertUnwindSafe, catch_unwind};

#[repr(C)]
pub struct Buf {
    pub(crate) ptr: *mut u8,
    pub(crate) len: usize,
}

pub struct Reader<'a>(pub(crate) &'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> &'a [u8] {
        let (head, rest) = self.0.split_at(n);
        self.0 = rest;
        head
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn u8(&mut self) -> u8 {
        self.take(1)[0]
    }

    pub fn u64(&mut self) -> u64 {
        u64::from_le_bytes(self.take(8).try_into().unwrap())
    }

    pub fn bytes(&mut self) -> &'a [u8] {
        let n = self.u32();
        self.take(n)
    }

    pub fn u32(&mut self) -> usize {
        u32::from_le_bytes(self.take(4).try_into().unwrap()) as usize
    }

    pub fn str(&mut self) -> String {
        let n = self.u32();
        String::from_utf8_lossy(self.take(n)).into_owned()
    }
}

pub struct Writer(Vec<u8>);

impl Writer {
    pub fn new() -> Self {
        Writer(Vec::new())
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }

    pub fn u8(&mut self, v: u8) {
        self.0.push(v);
    }

    pub fn u64(&mut self, v: u64) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }

    pub fn u32(&mut self, v: usize) {
        self.0.extend_from_slice(&(v as u32).to_le_bytes());
    }

    pub fn str(&mut self, v: &str) {
        self.u32(v.len());
        self.0.extend_from_slice(v.as_bytes());
    }
}

const ANSWERED: u8 = 0;
const PANICKED: u8 = 1;

fn panic_message(payload: Box<dyn std::any::Any + Send>) -> String {
    payload
        .downcast_ref::<&str>()
        .map(|s| s.to_string())
        .or_else(|| payload.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "panic with a non-text payload".to_string())
}

#[repr(C)]
pub struct Filled {
    pub(crate) len: usize,
    pub(crate) panicked: bool,
}

pub unsafe fn fill(
    input: *const u8,
    len: usize,
    out: *mut u8,
    cap: usize,
    f: impl FnOnce(&mut Reader, &mut [u8]) -> usize,
) -> Filled {
    let bytes = if len == 0 {
        &[][..]
    } else {
        unsafe { std::slice::from_raw_parts(input, len) }
    };
    let out: &mut [u8] = if cap == 0 {
        &mut []
    } else {
        unsafe { std::slice::from_raw_parts_mut(out, cap) }
    };
    match catch_unwind(AssertUnwindSafe(|| f(&mut Reader(bytes), &mut *out))) {
        Ok(len) => Filled {
            len,
            panicked: false,
        },
        Err(payload) => {
            let message = panic_message(payload);
            let len = message.len().min(out.len());
            out[..len].copy_from_slice(&message.as_bytes()[..len]);
            Filled {
                len,
                panicked: true,
            }
        }
    }
}

pub unsafe fn call(input: *const u8, len: usize, f: impl FnOnce(&mut Reader, &mut Writer)) -> Buf {
    let bytes = if len == 0 {
        &[][..]
    } else {
        unsafe { std::slice::from_raw_parts(input, len) }
    };
    let mut out = Writer(vec![ANSWERED]);
    let answered = catch_unwind(AssertUnwindSafe(|| f(&mut Reader(bytes), &mut out)));
    if let Err(payload) = answered {
        out = Writer(vec![PANICKED]);
        out.str(&panic_message(payload));
    }
    let boxed = out.0.into_boxed_slice();
    let len = boxed.len();
    Buf {
        ptr: Box::into_raw(boxed) as *mut u8,
        len,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn attn_linked_free(buf: Buf) {
    drop(unsafe { Box::from_raw(std::ptr::slice_from_raw_parts_mut(buf.ptr, buf.len)) });
}
