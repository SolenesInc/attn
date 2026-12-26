fn main() {
    let flags = std::env::var("LIBSQLITE3_FLAGS").unwrap_or_default();
    for flag in ["-USQLITE_ENABLE_STAT4", "-DSQLITE_DEFAULT_MEMSTATUS=0"] {
        assert!(
            flags.split_whitespace().any(|given| given == flag),
            "SQLite would be built without {flag}: run cargo from inside rust/, where .cargo/config.toml gives it",
        );
    }
    println!("cargo:rerun-if-env-changed=LIBSQLITE3_FLAGS");
}
