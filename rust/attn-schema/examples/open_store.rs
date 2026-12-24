//! Opens a folder's databases as the daemon or a command does, for `scripts/schema-compare`.

use std::collections::HashSet;
use std::path::PathBuf;
use std::process::ExitCode;

use attn_schema::{
    SchemaUpgrade, backup, migrations, open_current_store, open_upgraded_store, sqlite,
};

fn report(upgrade: &SchemaUpgrade, error: Option<String>) -> ExitCode {
    let failed = error.is_some();
    println!(
        "{}",
        serde_json::json!({
            "from": upgrade.from,
            "to": upgrade.to,
            "backup": upgrade.backup_path,
            "error": error.unwrap_or_default(),
        })
    );
    ExitCode::from(u8::from(failed))
}

#[allow(clippy::disallowed_methods)]
fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [mode, path] = &args[..] else {
        eprintln!(
            "usage: open_store upgraded|current|check|copy|to:N|prune:N|prune-premigration:N <home.db>"
        );
        return ExitCode::from(2);
    };
    let path = PathBuf::from(path);
    let nothing = SchemaUpgrade::default();
    attn_rt::files::here(|fs| match mode.as_str() {
        "upgraded" => match open_upgraded_store(fs, &path) {
            Ok(store) => report(&store.upgrade, None),
            Err(failure) => report(&failure.upgrade, Some(failure.error.to_string())),
        },
        "current" => match open_current_store(fs, &path) {
            Ok(store) => report(&store.upgrade, None),
            Err(error) => report(&nothing, Some(error.to_string())),
        },
        "check" => report(
            &nothing,
            migrations::check_schema(fs, &path)
                .err()
                .map(|error| error.to_string()),
        ),
        "copy" => match open_current_store(fs, &path).and_then(|store| {
            backup::copy_to_file(fs, &store.home, &path.with_file_name("copy.db"))
        }) {
            Ok(()) => report(&nothing, None),
            Err(error) => report(&nothing, Some(error.to_string())),
        },
        other if other.starts_with("prune") => {
            let dir = backup::directory_for(&path);
            let (which, keep) = other.split_once(':').unwrap_or((other, "0"));
            let keep = keep.parse().unwrap_or(0);
            let protected = HashSet::from([dir.join("attn-20200101-000001.db")]);
            let pruned = if which == "prune" {
                backup::prune(fs, &dir, keep, &protected)
            } else {
                backup::prune_premigration(fs, &dir, keep, &protected)
            };
            report(&nothing, pruned.err().map(|error| error.to_string()))
        }
        other if other.starts_with("to:") => {
            let through = other.trim_start_matches("to:").parse().unwrap_or(0);
            let opened = migrations::open_db_at_schema_version(fs, &path, through)
                .and_then(|conn| sqlite::close(fs, conn, &path));
            report(&nothing, opened.err().map(|error| error.to_string()))
        }
        other => {
            eprintln!("unknown mode {other}");
            ExitCode::from(2)
        }
    })
}
