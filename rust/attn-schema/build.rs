#![expect(
    clippy::disallowed_methods,
    reason = "build script runs at compile time outside the daemon runtime"
)]

use std::fmt::Write;
use std::path::Path;

const SQL: &str = "../../internal/store/migrations";

/// Starts from an empty folder, because a file of another commit there makes the crate differ from other worktrees'.
fn main() {
    println!("cargo::rerun-if-changed={SQL}");
    let mut names: Vec<String> = std::fs::read_dir(SQL)
        .unwrap_or_else(|err| panic!("read {SQL}: {err}"))
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    let out_dir = std::env::var("OUT_DIR").unwrap();
    let copies = Path::new(&out_dir).join("migrations");
    std::fs::remove_dir_all(&out_dir).unwrap();
    std::fs::create_dir_all(&copies).unwrap();
    let mut out = String::from("&[\n");
    for name in names {
        let Some(stem) = name.strip_suffix(".sql") else {
            continue;
        };
        let parts = stem.split_once('_').filter(|(version, slug)| {
            (version.len() == 14 || version.len() == 16)
                && version.bytes().all(|b| b.is_ascii_digit())
                && slug.split('_').all(|word| {
                    !word.is_empty()
                        && word
                            .bytes()
                            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
                })
        });
        let (version, slug) =
            parts.unwrap_or_else(|| panic!("malformed migration filename {name:?}"));
        std::fs::write(
            copies.join(&name),
            std::fs::read(format!("{SQL}/{name}")).unwrap(),
        )
        .unwrap();
        writeln!(
            out,
            "    ({version}, {:?}, include_str!(concat!(env!(\"OUT_DIR\"), {:?}))),",
            slug.replace('_', " "),
            format!("/migrations/{name}")
        )
        .unwrap();
    }
    out.push_str("]\n");
    let target = Path::new(&out_dir).join("sql_migrations.rs");
    std::fs::write(target, out).unwrap();
}
