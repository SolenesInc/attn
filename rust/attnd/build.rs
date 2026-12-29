use std::path::PathBuf;

fn main() {
    let os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if os == "linux" {
        println!("cargo::rustc-link-arg-bins=-no-pie");
    }
    if os == "macos" {
        println!("cargo::rerun-if-env-changed=ATTN_NOTEBOOK_SYNC_SECTION");
        if let Some(path) = std::env::var_os("ATTN_NOTEBOOK_SYNC_SECTION") {
            let manifest =
                PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
            let full = manifest.join(path);
            let full = full
                .to_str()
                .expect("ATTN_NOTEBOOK_SYNC_SECTION must be UTF-8");
            println!("cargo::rerun-if-changed={full}");
            println!("cargo::rustc-link-arg-bin=attnd=-Xlinker");
            println!("cargo::rustc-link-arg-bin=attnd=-sectcreate");
            println!("cargo::rustc-link-arg-bin=attnd=-Xlinker");
            println!("cargo::rustc-link-arg-bin=attnd=__DATA");
            println!("cargo::rustc-link-arg-bin=attnd=-Xlinker");
            println!("cargo::rustc-link-arg-bin=attnd=__attn_sync");
            println!("cargo::rustc-link-arg-bin=attnd=-Xlinker");
            println!("cargo::rustc-link-arg-bin=attnd={full}");
        }
    }
}
