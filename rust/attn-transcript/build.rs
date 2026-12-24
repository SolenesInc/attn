#![allow(clippy::disallowed_methods)]

use std::fmt::Write;
use std::path::{Path, PathBuf};
use std::{env, fs};

/// Writes a table of every file that Go embeds from internal/prompts, so both languages read the same prompt texts.
fn main() {
    let prompts =
        Path::new(&env::var("CARGO_MANIFEST_DIR").unwrap()).join("../../internal/prompts");
    let prompts = prompts.canonicalize().unwrap();
    println!(
        "cargo::rerun-if-changed={}",
        prompts.join("content").display()
    );
    let mut files = Vec::new();
    collect(&prompts.join("content"), &mut files);
    files.sort();
    let mut table = String::from("&[\n");
    for file in files {
        let name = file.strip_prefix(&prompts).unwrap();
        writeln!(table, "    ({name:?}, include_bytes!({file:?})),").unwrap();
    }
    table.push_str("]\n");
    let out = Path::new(&env::var("OUT_DIR").unwrap()).join("content.rs");
    fs::write(out, table).unwrap();
}

fn collect(dir: &Path, files: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_str().unwrap();
        if name.starts_with(['.', '_']) {
            continue;
        }
        if path.is_dir() {
            collect(&path, files);
        } else {
            files.push(path);
        }
    }
}
