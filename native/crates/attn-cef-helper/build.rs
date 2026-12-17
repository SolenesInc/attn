fn main() {
    let lock = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../internal/chromium/engine.lock"
    );
    println!("cargo::rerun-if-changed={lock}");
    let text = std::fs::read_to_string(lock).expect("read internal/chromium/engine.lock");
    let version: i32 = text
        .lines()
        .find_map(|line| line.trim().strip_prefix("api_version="))
        .and_then(|v| v.parse().ok())
        .expect("internal/chromium/engine.lock names a numeric api_version");
    let out =
        std::path::Path::new(&std::env::var("OUT_DIR").expect("OUT_DIR")).join("api_version.rs");
    std::fs::write(
        out,
        format!("const API_VERSION: std::ffi::c_int = {version};\n"),
    )
    .expect("write api_version.rs");
}
