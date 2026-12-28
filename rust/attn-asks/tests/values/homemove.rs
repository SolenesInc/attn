use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt, symlink};
use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::process::Command;

use attn_asks::homemove::{self, ApplyHooks, Outcome, OwnDatabases, Record};
use attn_foundation::setting::DISABLED_PLUGINS;
use attn_rt::files::here;
use attn_rt::golang::quote;
use regex::Regex;
use rusqlite::Connection;
use serde::Deserialize;

use super::{Go, read};

const CHILD: &str = "HOME_MOVE_CHILD";

#[derive(Default, Deserialize)]
#[serde(default)]
struct Scene {
    files: Option<BTreeMap<String, String>>,
    steps: Vec<String>,
}

#[test]
fn homemove() {
    let mut go = Go::read("homemove");
    go.agrees("homemove roots", |question| {
        let roots: Vec<&str> = question.split(',').collect();
        homemove::check_roots(&roots).map_or_else(|err| err, |()| "<nil>".into())
    });
    go.agrees("homemove paths", |id| {
        [
            homemove::dir,
            homemove::staged_database,
            homemove::staged_mirror,
            homemove::snapshot,
            homemove::staged_chat_log,
            homemove::staged_chats,
            homemove::chats_snapshot,
            homemove::staged_files,
            homemove::pre_move_database,
            homemove::pre_move_mirror,
        ]
        .map(|path| path("/data", id))
        .join("\n")
    });
    go.agrees("homemove records", |question| {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_str().unwrap();
        let name = "home-move/m-1/move.json";
        build(root, &BTreeMap::from([(name.into(), question.into())]));
        here(|fs| {
            let Ok(mut record) = homemove::read(fs, root, "m-1") else {
                return "refused".into();
            };
            record.id = "m-1".into();
            homemove::write(fs, root, &record).unwrap();
            mask_times(&fs.read_to_string(format!("{root}/{name}")).unwrap())
        })
    });
    go.agrees("homemove scenes", |question| act(&read(question)));
    go.all_asked();
}

/// Runs in a process of its own, which dies at the point that its environment names.
#[test]
fn a_home_move_that_dies_at_its_crash_point() {
    let Ok(root) = std::env::var(CHILD) else {
        return;
    };
    let hooks = ApplyHooks {
        prepare_database: &|_, _| Ok(()),
        before_applied: &|_| Ok(()),
    };
    let db_path = format!("{root}/home.db");
    let undoes =
        std::env::var("ATTN_CRASH_AT").is_ok_and(|at| at.starts_with("home-move-rollback"));
    let passed = here(|fs| match undoes {
        true => homemove::rollback(fs, &root, &db_path, "m-1").map(Outcome::Applied),
        false => homemove::apply(fs, &root, &db_path, &hooks).map_err(|err| err.why),
    });
    println!("the move passed its crash point: {passed:?}");
}

fn crash(root: &str, point: &str) -> bool {
    let name = "homemove::a_home_move_that_dies_at_its_crash_point";
    let mut child = Command::new(std::env::current_exe().unwrap());
    child.args([name, "--exact", "--nocapture"]);
    child.env(CHILD, root).env("ATTN_CRASH_AT", point);
    let died = child.output().unwrap();
    let killed = died.status.signal() == Some(libc::SIGKILL);
    let said = String::from_utf8_lossy(&died.stdout).into_owned();
    assert!(killed || said.contains("passed its crash point"), "{said}");
    killed
}

fn act(scene: &Scene) -> String {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_str().unwrap();
    let db_path = format!("{root}/home.db");
    build(root, scene.files.as_ref().unwrap_or(&BTreeMap::new()));
    let told = RefCell::new(Vec::new());
    let say = |line: String| told.borrow_mut().push(line);
    let of = |record: &Record| format!("{} {}", quote(&record.id), quote(&record.step.to_string()));
    let nothing = || of(&Record::default());
    let failed = |why: String| format!("failed: {why}");
    for step in &scene.steps {
        say(format!("== {step}"));
        match step.as_str() {
            "latest" => {
                let latest = here(|fs| homemove::latest(fs, root));
                say(format!("found: {}", matches!(latest, Ok(Some(_)))));
                say(latest.map_or_else(failed, |found| found.as_ref().map_or_else(nothing, of)));
            }
            "abort" => {
                let aborted = here(|fs| homemove::abort(fs, root, "m-1"));
                say(aborted.map_or_else(failed, |()| nothing()));
            }
            "rollback" => {
                let back = here(|fs| homemove::rollback(fs, root, &db_path, "m-1"));
                say(back.map_or_else(failed, |record| of(&record)));
            }
            step if step.starts_with("crash at ") => {
                let killed = crash(root, &step["crash at ".len()..]);
                say(format!("killed: {killed}"));
            }
            step => {
                let hooks = ApplyHooks {
                    prepare_database: &|record, own: OwnDatabases| {
                        let [home, mirror] =
                            [own.home, own.mirror].map(|path| quote(path.unwrap_or_default()));
                        say(format!("prepare {}: {home} {mirror}", record.id));
                        match step {
                            "apply, database fails" => Err("the database fails".into()),
                            _ => Ok(()),
                        }
                    },
                    before_applied: &|record| {
                        say(format!("before applied: {}", record.step));
                        match step {
                            "apply, notebook fails" => Err("the notebook fails".into()),
                            _ => Ok(()),
                        }
                    },
                };
                let applied = here(|fs| homemove::apply(fs, root, &db_path, &hooks));
                say(format!(
                    "applied: {}",
                    matches!(applied, Ok(Outcome::Applied(_)))
                ));
                say(match applied {
                    Ok(Outcome::Applied(record) | Outcome::Waits(Some(record))) => of(&record),
                    Ok(Outcome::Waits(None)) => nothing(),
                    Err(err) => failed(err.why),
                });
            }
        }
        say(list(root));
    }
    let told = told.into_inner().join("\n");
    mask_times(&told.replace(root, "<root>"))
}

fn mask_times(text: &str) -> String {
    let now = r#""20(2[4-9]|[3-9]\d)-\d\d-\d\dT\d\d:\d\d:\d\d(\.\d*[1-9])?Z""#;
    let now = Regex::new(now).unwrap();
    now.replace_all(text, r#""<now>""#).into_owned()
}

fn write_private(path: &str, content: &[u8]) {
    use std::io::Write;
    let mut how = fs::OpenOptions::new();
    how.write(true).create_new(true).mode(0o600);
    how.open(path).unwrap().write_all(content).unwrap();
}

/// A database is `db:` and what it notes, or `wal:` when a process that died left the note in its log.
fn build(root: &str, files: &BTreeMap<String, String>) {
    for (name, content) in files {
        let path = format!("{root}/{name}");
        let folder = Path::new(&path).parent().unwrap();
        let mut folders = fs::DirBuilder::new();
        folders.recursive(true).mode(0o700);
        folders.create(folder).unwrap();
        if content == "folder:" {
            folders.create(&path).unwrap();
            continue;
        }
        if let Some(target) = content.strip_prefix("link:") {
            symlink(target, &path).unwrap();
            continue;
        }
        let (in_log, note) = match content.split_once(':') {
            Some(("db", note)) => (false, note),
            Some(("wal", note)) => (true, note),
            _ => {
                write_private(&path, content.as_bytes());
                continue;
            }
        };
        let dir = tempfile::tempdir().unwrap();
        let made = dir.path().join("made.db");
        let db = Connection::open(&made).unwrap();
        db.pragma_update(None, "journal_mode", "WAL").unwrap();
        db.pragma_update(None, "wal_autocheckpoint", 0).unwrap();
        if let Some(disabled) = note.strip_prefix("machine:") {
            let table = "CREATE TABLE machine_settings (key TEXT PRIMARY KEY, value TEXT)";
            db.execute(table, ()).unwrap();
            let rows = "INSERT INTO machine_settings VALUES (?, ?), ('other', 'kept')";
            db.execute(rows, (&*DISABLED_PLUGINS.key, disabled))
                .unwrap();
        } else {
            db.execute("CREATE TABLE notes (v TEXT)", ()).unwrap();
            db.execute("INSERT INTO notes VALUES (?)", [note]).unwrap();
        }
        let made = made.to_str().unwrap();
        if in_log {
            write_private(&path, &fs::read(made).unwrap());
            let log = fs::read(format!("{made}-wal")).unwrap();
            write_private(&format!("{path}-wal"), &log);
            continue;
        }
        db.close().unwrap();
        write_private(&path, &fs::read(made).unwrap());
    }
}

/// Everything under the root, with what each database holds.
fn list(root: &str) -> String {
    let mut listed = Vec::new();
    let mut folders = vec![root.to_string()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path().to_str().unwrap().to_string();
            let name = &path[root.len() + 1..];
            let about = fs::symlink_metadata(&path).unwrap();
            if about.is_symlink() {
                let target = fs::read_link(&path).unwrap();
                listed.push(format!("{name} -> {}", target.display()));
                continue;
            }
            let content = if about.is_dir() {
                "folder".to_string()
            } else if name.ends_with("-wal") {
                "a log".to_string()
            } else {
                let content = fs::read(&path).unwrap();
                match content.starts_with(b"SQLite format 3\0") {
                    true => read_database(&path),
                    false => String::from_utf8(content).unwrap(),
                }
            };
            let mode = about.permissions().mode() & 0o777;
            listed.push(format!("{name} {mode:o} {content}"));
            if about.is_dir() {
                folders.push(path);
            }
        }
    }
    listed.sort();
    listed.join("\n")
}

fn read_database(path: &str) -> String {
    let dir = tempfile::tempdir().unwrap();
    let copied = dir.path().join("copied.db").to_str().unwrap().to_string();
    fs::copy(path, &copied).unwrap();
    let _ = fs::copy(format!("{path}-wal"), format!("{copied}-wal"));
    let db = Connection::open(&copied).unwrap();
    let is_machine = "SELECT count(*) FROM sqlite_master WHERE name = 'machine_settings'";
    let query = match db.query_row(is_machine, (), |row| row.get(0)).unwrap() {
        0 => "SELECT group_concat(v) FROM notes",
        _ => {
            "SELECT group_concat(row) FROM (SELECT key || '=' || value AS row FROM machine_settings ORDER BY key)"
        }
    };
    let held: String = db.query_row(query, (), |row| row.get(0)).unwrap();
    format!("database of {held}")
}
