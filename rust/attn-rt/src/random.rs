/// Random bytes from the kernel, which answers from memory and so may be asked anywhere.
pub fn bytes(count: usize) -> Vec<u8> {
    let mut random = vec![0u8; count];
    let filled = unsafe { libc::getentropy(random.as_mut_ptr().cast(), random.len()) };
    assert!(
        filled == 0,
        "read random bytes: {}",
        std::io::Error::last_os_error()
    );
    random
}

/// Hexadecimal text of random bytes.
pub fn hex(count: usize) -> String {
    bytes(count).iter().map(|b| format!("{b:02x}")).collect()
}
