//! What a corpus that Macs run cannot hold: a folder whose name is not UTF-8.
#![cfg(target_os = "linux")]
#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]

use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::symlink;

use attn_git::git::same_bytes;
use attn_rt::files;

#[tokio::test]
async fn a_file_never_vouches_for_itself() {
    let root = tempfile::tempdir().unwrap();
    let checkout = root.path().join("checkout");
    let inner = checkout.join(std::ffi::OsStr::from_bytes(b"caf\xe9"));
    std::fs::create_dir_all(&inner).unwrap();
    std::fs::write(checkout.join(".env"), "TOKEN=only-copy").unwrap();
    symlink(&inner, root.path().join("link")).unwrap();
    let source = root.path().join("link/../.env");
    assert!(source.exists());
    let (file, source, checkout) = (
        checkout.join(".env"),
        source.to_str().unwrap().to_string(),
        checkout.to_str().unwrap().to_string(),
    );
    let vouched = files::run(move |fs| same_bytes(fs, &file, &source, &checkout)).await;
    let refusal = vouched.unwrap_err().to_string();
    assert!(refusal.ends_with("is inside the checkout"), "{refusal}");
}
