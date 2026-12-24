#![allow(clippy::disallowed_methods)]

use std::fmt::Write;
use std::path::Path;

const SQL: &str = "../../internal/store/migrations";

fn main() {
    println!("cargo::rerun-if-changed={SQL}");
    let mut names: Vec<String> = std::fs::read_dir(SQL)
        .unwrap_or_else(|err| panic!("read {SQL}: {err}"))
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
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
        let path = std::fs::canonicalize(Path::new(SQL).join(&name)).unwrap();
        writeln!(
            out,
            "    ({version}, {:?}, include_str!({:?})),",
            slug.replace('_', " "),
            path.display().to_string()
        )
        .unwrap();
    }
    out.push_str("]\n");
    let target = Path::new(&std::env::var("OUT_DIR").unwrap()).join("sql_migrations.rs");
    std::fs::write(target, out).unwrap();
}
