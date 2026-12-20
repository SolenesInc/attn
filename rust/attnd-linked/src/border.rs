use std::panic::{AssertUnwindSafe, catch_unwind};

#[repr(C)]
pub struct Buf {
    ptr: *mut u8,
    len: usize,
}

pub struct Reader<'a>(&'a [u8]);

impl Reader<'_> {
    fn take(&mut self, n: usize) -> &[u8] {
        let (head, rest) = self.0.split_at(n);
        self.0 = rest;
        head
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

pub unsafe fn call(input: *const u8, len: usize, f: impl FnOnce(&mut Reader, &mut Writer)) -> Buf {
    let bytes = if len == 0 {
        &[][..]
    } else {
        unsafe { std::slice::from_raw_parts(input, len) }
    };
    let mut out = Writer(vec![ANSWERED]);
    let answered = catch_unwind(AssertUnwindSafe(|| f(&mut Reader(bytes), &mut out)));
    if let Err(payload) = answered {
        let message = payload
            .downcast_ref::<&str>()
            .map(|s| s.to_string())
            .or_else(|| payload.downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "panic with a non-text payload".to_string());
        out = Writer(vec![PANICKED]);
        out.str(&message);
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
