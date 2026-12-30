#![expect(
    clippy::disallowed_methods,
    reason = "build script runs at compile time outside the daemon runtime"
)]

use std::fmt::Write;
use std::path::{Path, PathBuf};
use std::{env, fs};

const PROMPTS: &str = "../../internal/prompts";

/// Writes a table of every file that internal/prompts embeds, so both languages read the same prompt texts. It starts
/// from an empty folder, because a file of another commit there makes the crate differ from other worktrees'.
fn main() {
    println!("cargo::rerun-if-changed={PROMPTS}/content");
    let mut files = Vec::new();
    collect(&Path::new(PROMPTS).join("content"), &mut files);
    files.sort();
    let out = PathBuf::from(env::var("OUT_DIR").unwrap());
    fs::remove_dir_all(&out).unwrap();
    fs::create_dir(&out).unwrap();
    let mut table = String::from("&[\n");
    for file in files {
        let name = file.strip_prefix(PROMPTS).unwrap();
        fs::create_dir_all(out.join(name).parent().unwrap()).unwrap();
        fs::write(out.join(name), fs::read(&file).unwrap()).unwrap();
        writeln!(
            table,
            "    ({name:?}, include_bytes!(concat!(env!(\"OUT_DIR\"), \"/\", {name:?}))),"
        )
        .unwrap();
    }
    table.push_str("]\n");
    fs::write(out.join("content.rs"), table).unwrap();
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
