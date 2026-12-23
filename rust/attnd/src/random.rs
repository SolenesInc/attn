/// Hexadecimal text of random bytes from the kernel, which answers from memory and so may be asked anywhere.
pub fn hex(bytes: usize) -> String {
    let mut random = vec![0u8; bytes];
    let filled = unsafe { libc::getentropy(random.as_mut_ptr().cast(), random.len()) };
    assert!(
        filled == 0,
        "read random bytes: {}",
        std::io::Error::last_os_error()
    );
    random.iter().map(|byte| format!("{byte:02x}")).collect()
}
