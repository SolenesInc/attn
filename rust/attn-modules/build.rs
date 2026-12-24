//! Lists the folders that Go embeds, so that a file added to one is in the Rust too.

use std::env;
use std::fmt::Write as _;
use std::fs;
use std::path::Path;

fn main() {
    let repo = Path::new(&env::var("CARGO_MANIFEST_DIR").expect("cargo sets it")).join("../..");
    let out = Path::new(&env::var("OUT_DIR").expect("cargo sets it")).to_path_buf();
    embed(&repo, "internal/modules/builtin", &out.join("builtin.rs"));
    embed(
        &repo,
        "internal/catalog/content",
        &out.join("catalog_content.rs"),
    );
    guide(&repo, &out.join("guide.rs"));
}

/// Writes the guide's pages and diagram texts as a list of (path, content), by path, as Go's patterns pick them.
#[allow(clippy::disallowed_methods)]
fn guide(repo: &Path, to: &Path) {
    let mut files = Vec::new();
    for (section, ending) in [
        ("diagrams", "txt"),
        ("reference", "md"),
        ("tutorials", "md"),
    ] {
        let folder = repo.join("docs/guide").join(section);
        println!("cargo::rerun-if-changed={}", folder.display());
        for entry in fs::read_dir(&folder).expect("a guide folder can be read") {
            let path = entry.expect("a guide folder can be read").path();
            if path.extension().is_some_and(|found| found == ending) {
                let name = path.file_name().expect("an entry has a name");
                files.push((format!("{section}/{}", name.to_string_lossy()), path));
            }
        }
    }
    files.sort();
    let mut list = String::from("&[\n");
    for (name, path) in files {
        let path = path.canonicalize().expect("a listed file exists");
        let _ = writeln!(list, "    ({name:?}, include_str!({path:?})),");
    }
    list.push_str("]\n");
    fs::write(to, list).expect("the output folder can be written");
}

/// Writes `folder`'s files as a list of (path, content), by path. As go:embed, it leaves out names that start with a dot
/// or an underscore.
#[allow(clippy::disallowed_methods)]
fn embed(repo: &Path, folder: &str, to: &Path) {
    let root = repo.join(folder);
    println!("cargo::rerun-if-changed={}", root.display());
    let mut files = Vec::new();
    let mut folders = vec![root.clone()];
    while let Some(folder) = folders.pop() {
        println!("cargo::rerun-if-changed={}", folder.display());
        for entry in fs::read_dir(&folder).expect("an embedded folder can be read") {
            let path = entry.expect("an embedded folder can be read").path();
            let name = path
                .file_name()
                .expect("an entry has a name")
                .to_string_lossy();
            if name.starts_with('.') || name.starts_with('_') {
                continue;
            }
            match path.is_dir() {
                true => folders.push(path),
                false => files.push(path),
            }
        }
    }
    files.sort();
    let mut list = String::from("&[\n");
    for path in files {
        let name = path.strip_prefix(&root).expect("under the folder");
        let _ = writeln!(
            list,
            "    ({:?}, include_bytes!({:?}).as_slice()),",
            name.to_string_lossy(),
            path.canonicalize().expect("a listed file exists")
        );
    }
    list.push_str("]\n");
    fs::write(to, list).expect("the output folder can be written");
}
