#![allow(clippy::disallowed_methods)]

use std::fmt::Write;
use std::path::Path;

const STORE: &str = "../../internal/store";

fn version_and_slug(name: &str) -> Option<(u64, &str)> {
    let (version, slug) = name.split_once('_')?;
    let digits =
        (version.len() == 14 || version.len() == 16) && version.bytes().all(|b| b.is_ascii_digit());
    let words = !slug.is_empty()
        && slug.split('_').all(|word| {
            !word.is_empty()
                && word
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        });
    (digits && words).then(|| (version.parse().unwrap(), slug))
}

fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap_or_else(|err| panic!("read {}: {err}", dir.display()))
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

fn main() {
    let store = Path::new(STORE);
    let sql_dir = store.join("migrations");
    println!("cargo::rerun-if-changed={}", sql_dir.display());
    println!("cargo::rerun-if-changed={STORE}");
    println!("cargo::rerun-if-changed={STORE}/sqlite.go");
    let mut out = String::from("pub const SQL_MIGRATIONS: &[(i64, &str, &str)] = &[\n");
    for name in names(&sql_dir) {
        let Some(stem) = name.strip_suffix(".sql") else {
            continue;
        };
        let (version, slug) = version_and_slug(stem)
            .unwrap_or_else(|| panic!("malformed migration filename {name:?}"));
        let path = std::fs::canonicalize(sql_dir.join(&name)).unwrap();
        writeln!(
            out,
            "    ({version}, {slug:?}, include_str!({:?})),",
            path.display().to_string()
        )
        .unwrap();
    }
    out.push_str("];\n\npub const GO_MIGRATIONS: &[(i64, &str)] = &[\n");
    for name in names(store) {
        let Some(stem) = name
            .strip_prefix("migration_")
            .and_then(|name| name.strip_suffix(".go"))
        else {
            continue;
        };
        if stem.ends_with("_test") {
            continue;
        }
        let (version, slug) = version_and_slug(stem)
            .unwrap_or_else(|| panic!("malformed migration filename {name:?}"));
        writeln!(out, "    ({version}, {slug:?}),").unwrap();
    }
    out.push_str("];\n");
    let sqlite = std::fs::read_to_string(store.join("sqlite.go")).unwrap();
    let base = sqlite
        .split_once("const baseSchema = `")
        .and_then(|(_, rest)| rest.split_once('`'))
        .map(|(base, _)| base)
        .expect("internal/store/sqlite.go no longer has const baseSchema");
    writeln!(out, "\npub const BASE_SCHEMA: &str = {base:?};").unwrap();
    let target = Path::new(&std::env::var("OUT_DIR").unwrap()).join("migrations.rs");
    std::fs::write(target, out).unwrap();
}
