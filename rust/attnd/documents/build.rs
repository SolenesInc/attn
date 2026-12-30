//! Packs the Notebook sync program, a Go program that scripts/build-notebook-sync.sh makes, into attnd. Without
//! ATTN_NOTEBOOK_SYNC_PROGRAM the build works, and that attnd says that it has no such program.

use std::path::PathBuf;

use sha2::{Digest, Sha256};

#[expect(
    clippy::disallowed_methods,
    reason = "build script runs at compile time outside the daemon runtime"
)]
fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os == "macos") {
        return;
    }
    println!("cargo::rerun-if-env-changed=ATTN_NOTEBOOK_SYNC_PROGRAM");
    let program = match std::env::var_os("ATTN_NOTEBOOK_SYNC_PROGRAM") {
        Some(path) => {
            println!("cargo::rerun-if-changed={}", path.display());
            std::fs::read(&path).unwrap_or_else(|err| panic!("read {}: {err}", path.display()))
        }
        None => Vec::new(),
    };
    let packed = match program.is_empty() {
        true => Vec::new(),
        false => zstd::encode_all(&program[..], 19).expect("compress the Notebook sync program"),
    };
    let sum: String = Sha256::digest(&program)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    println!("cargo::rustc-env=ATTN_NOTEBOOK_SYNC_SHA256={sum}");
    let out = PathBuf::from(std::env::var_os("OUT_DIR").expect("cargo sets OUT_DIR"));
    std::fs::write(out.join("attn-notebook-sync.zst"), packed).expect("write the packed program");
}
