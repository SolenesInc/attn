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
    let out = PathBuf::from(env::var("OUT_DIR").expect("Cargo sets OUT_DIR for build scripts"));
    fs::remove_dir_all(&out).expect("Cargo OUT_DIR is removable before regeneration");
    fs::create_dir(&out).expect("Cargo OUT_DIR can be recreated");
    let mut table = String::from("&[\n");
    for file in files {
        let name = file
            .strip_prefix(PROMPTS)
            .expect("collected prompt path lies under PROMPTS");
        fs::create_dir_all(
            out.join(name)
                .parent()
                .expect("relative prompt path under OUT_DIR has a parent directory"),
        )
        .expect("prompt parent directory in OUT_DIR is creatable");
        fs::write(
            out.join(name),
            fs::read(&file).expect("collected prompt file is readable"),
        )
        .expect("prompt copy path in OUT_DIR is writable");
        writeln!(
            table,
            "    ({name:?}, include_bytes!(concat!(env!(\"OUT_DIR\"), \"/\", {name:?}))),"
        )
        .expect("writing to a String is infallible");
    }
    table.push_str("]\n");
    fs::write(out.join("content.rs"), table).expect("content.rs in OUT_DIR is writable");
}

fn collect(dir: &Path, files: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).expect("prompts content directory exists and is readable") {
        let path = entry.expect("prompts directory entry is readable").path();
        let name = path
            .file_name()
            .expect("directory entry path has a file name")
            .to_str()
            .expect("prompt filename is valid UTF-8");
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
