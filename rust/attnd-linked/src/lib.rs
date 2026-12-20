mod border;

use border::{Buf, Reader, Writer};

#[unsafe(no_mangle)]
unsafe extern "C" fn attn_linked_echo(input: *const u8, len: usize) -> Buf {
    unsafe {
        border::call(input, len, |r: &mut Reader, w: &mut Writer| {
            let text = r.str();
            w.str(&text);
        })
    }
}
