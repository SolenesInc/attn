//! Lists the folders that Go embeds, so that a file added to one is in the Rust too.

use std::env;
use std::fmt::Write as _;
use std::fs;
use std::path::Path;

/// Starts from an empty folder, because a file of another commit there makes the crate differ from other worktrees'.
#[expect(
    clippy::disallowed_methods,
    reason = "build script runs at compile time outside the daemon runtime"
)]
fn main() {
    let repo = Path::new("../..");
    let out = Path::new(&env::var("OUT_DIR").expect("cargo sets it")).to_path_buf();
    fs::remove_dir_all(&out).expect("the output folder can be emptied");
    fs::create_dir(&out).expect("the output folder can be made");
    embed(repo, "internal/modules/builtin", &out.join("builtin.rs"));
    embed(
        repo,
        "internal/catalog/content",
        &out.join("catalog_content.rs"),
    );
    guide(repo, &out.join("guide.rs"));
}

/// Copies `file` below the output folder, so that no compiled crate names the checkout it was built in.
#[expect(
    clippy::disallowed_methods,
    reason = "build script runs at compile time outside the daemon runtime"
)]
fn copy(file: &Path, name: &Path) {
    let to = Path::new(&env::var("OUT_DIR").expect("cargo sets it")).join(name);
    fs::create_dir_all(to.parent().expect("a copy has a folder")).expect("a folder can be made");
    fs::write(to, fs::read(file).expect("an embedded file can be read"))
        .expect("a copy can be written");
}

/// Writes the guide's pages and diagram texts as a list of (path, content), by path, as Go's patterns pick them.
#[expect(
    clippy::disallowed_methods,
    reason = "build script runs at compile time outside the daemon runtime"
)]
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
        copy(&path, &Path::new("guide").join(&name));
        let _ = writeln!(
            list,
            "    ({name:?}, include_str!(concat!(env!(\"OUT_DIR\"), \"/guide/\", {name:?}))),"
        );
    }
    list.push_str("]\n");
    fs::write(to, list).expect("the output folder can be written");
}

/// Writes `folder`'s files as a list of (path, content), by path. As go:embed, it leaves out names that start with a dot
/// or an underscore.
#[expect(
    clippy::disallowed_methods,
    reason = "build script runs at compile time outside the daemon runtime"
)]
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
        let copied = Path::new(folder).join(name);
        copy(&path, &copied);
        let _ = writeln!(
            list,
            "    ({:?}, include_bytes!(concat!(env!(\"OUT_DIR\"), \"/\", {copied:?})).as_slice()),",
            name.to_string_lossy()
        );
    }
    list.push_str("]\n");
    fs::write(to, list).expect("the output folder can be written");
}
