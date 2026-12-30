//! What becomes of a Notebook that two machines synced with an older attn, whose sync engine was another one.
#![expect(
    clippy::disallowed_methods,
    clippy::print_stderr,
    reason = "test code exercises runtime and filesystem primitives directly"
)]

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use attn_testworld::{App, PairedOutpost, World};
use rusqlite::Connection;
use serde_json::Value;

const RELEASES: [&str; 2] = ["v0.18.0", "v0.20.0"];

type Texts = BTreeMap<String, String>;

/// Everything the user wrote below `dir`, by its name there.
fn texts(dir: &Path) -> Texts {
    let mut found = Texts::new();
    let mut folders = vec![dir.to_owned()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(folder).unwrap() {
            let entry = entry.unwrap();
            if entry.file_type().unwrap().is_dir() {
                folders.push(entry.path());
                continue;
            }
            let name = entry.path().strip_prefix(dir).unwrap().to_owned();
            if let Ok(text) = fs::read_to_string(entry.path()) {
                found.insert(name.to_str().unwrap().into(), text);
            }
        }
    }
    found
}

/// Replaces the folder that the older attn had its data in, wherever the database has it.
fn move_paths(database: &Path, from: &str, to: &str) {
    let db = Connection::open(database).unwrap();
    let columns = "SELECT t.name, c.name FROM sqlite_schema t, pragma_table_info(t.name) c WHERE t.type = 'table'";
    let mut columns = db.prepare(columns).unwrap();
    let columns = columns.query_map((), |row| Ok((row.get(0)?, row.get(1)?)));
    let columns: Vec<(String, String)> = columns.unwrap().map(Result::unwrap).collect();
    for (table, column) in columns {
        let holds = format!("typeof(\"{column}\") = 'text' AND instr(\"{column}\", ?1)");
        let has = format!("SELECT EXISTS (SELECT 1 FROM \"{table}\" WHERE {holds})");
        if db.query_row(&has, [from], |row| row.get(0)).unwrap() {
            let change = format!(
                "UPDATE \"{table}\" SET \"{column}\" = replace(\"{column}\", ?1, ?2) WHERE {holds}"
            );
            db.execute(&change, [from, to]).unwrap();
        }
    }
}

/// A machine with the data that the release left on it, and this attn not started yet.
fn machine(release: &str, name: &str) -> World {
    let world = World::not_started();
    let archive = format!("testdata/synced-by-{release}.tar.gz");
    let unpacked = Command::new("tar")
        .arg("-xzf")
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join(archive))
        .arg("-C")
        .arg(world.data())
        .args(["--strip-components", "1", name])
        .status();
    assert!(unpacked.unwrap().success());
    let (from, to) = (format!("/made-by/{name}"), world.data());
    let to = to.to_str().unwrap();
    for entry in fs::read_dir(world.data()).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|extension| extension == "db") {
            move_paths(&path, &from, to);
        }
    }
    world
}

/// A home and its outpost, both stopped.
struct Machines {
    home: World,
    outpost: World,
    link: PairedOutpost,
    at_home: PathBuf,
    at_outpost: PathBuf,
    /// What both sides must have once they are in sync, without the conflict copies.
    expected: Texts,
    /// The texts of `both.md`, once both sides changed it.
    both_wrote: Vec<String>,
}

impl Drop for Machines {
    fn drop(&mut self) {
        if std::thread::panicking() {
            let (home, outpost) = (texts(&self.at_home), texts(&self.at_outpost));
            for (side, held) in [("home", home), ("outpost", outpost)] {
                let names: Vec<_> = held.keys().collect();
                eprintln!(
                    "the {side} is wrong in {:?} and has {names:?}",
                    self.wrong_in(&held)
                );
            }
        }
    }
}

impl Machines {
    fn updated_from(release: &str) -> Machines {
        let (home, outpost) = (machine(release, "home"), machine(release, "outpost"));
        for world in [&home, &outpost] {
            let state = world.data().join("notebook-sync/state.json");
            let mut text = fs::read_to_string(&state).unwrap();
            for (name, world) in [("home", &home), ("outpost", &outpost)] {
                text = text.replace(&format!("/made-by/{name}"), world.data().to_str().unwrap());
            }
            fs::write(state, text).unwrap();
        }
        let enrolled = fs::read(outpost.data().join("enrollment.json")).unwrap();
        let enrolled: Value = serde_json::from_slice(&enrolled).unwrap();
        let link = home.outpost_paired_before(
            enrolled["machine_id"].as_str().unwrap(),
            "outpost",
            &outpost,
        );
        let copy = fs::read_dir(outpost.data()).unwrap().find_map(|entry| {
            let entry = entry.unwrap();
            let name = entry.file_name().into_string().unwrap();
            name.starts_with("notebook-notebook-").then(|| entry.path())
        });
        let (at_home, at_outpost) = (
            home.data().join("notebook/work"),
            copy.unwrap().join("work"),
        );
        let expected = texts(&at_home);
        assert_eq!(expected, texts(&at_outpost), "{release} left them in sync");
        assert!(!expected.contains_key("gone-before.md"));
        Machines {
            home,
            outpost,
            link,
            at_home,
            at_outpost,
            expected,
            both_wrote: Vec::new(),
        }
    }

    fn write_at_home(&mut self, name: &str, text: &str) {
        fs::write(self.at_home.join(name), text).unwrap();
        self.expected.insert(name.into(), text.into());
    }

    fn write_at_outpost(&mut self, name: &str, text: &str) {
        fs::write(self.at_outpost.join(name), text).unwrap();
        self.expected.insert(name.into(), text.into());
    }

    fn write_both_at_both(&mut self) {
        for (side, dir) in [("home", &self.at_home), ("outpost", &self.at_outpost)] {
            let text = format!("the {side}'s side");
            fs::write(dir.join("both.md"), &text).unwrap();
            self.both_wrote.push(text);
        }
        self.expected.remove("both.md");
    }

    fn delete_at_home(&mut self, name: &str) {
        fs::remove_file(self.at_home.join(name)).unwrap();
        self.expected.remove(name);
    }

    fn delete_at_outpost(&mut self, name: &str) {
        fs::remove_file(self.at_outpost.join(name)).unwrap();
        self.expected.remove(name);
    }

    /// What a side has too much, too little or otherwise than it should. Empty when all is right.
    fn wrong_in(&self, held: &Texts) -> Vec<String> {
        let (mut held, mut wrong) = (held.clone(), Vec::new());
        if !self.both_wrote.is_empty() {
            let of_both = held.extract_if(.., |name, _| name.starts_with("both."));
            let mut of_both: Vec<String> = of_both.map(|(_, text)| text).collect();
            let mut both_wrote = self.both_wrote.clone();
            of_both.sort();
            both_wrote.sort();
            if of_both != both_wrote {
                wrong.push(format!("both.md and its copies: {of_both:?}"));
            }
        }
        let names = held.keys().chain(self.expected.keys());
        let differs = names.filter(|name| held.get(*name) != self.expected.get(*name));
        wrong.extend(differs.cloned());
        wrong
    }

    fn await_same_everywhere(&self, app: &App) {
        self.link.await_in_sync(app, || {
            let sides = [&self.at_home, &self.at_outpost];
            sides
                .iter()
                .all(|side| self.wrong_in(&texts(side)).is_empty())
        });
    }

    fn stop(&mut self) {
        self.home.stop();
        self.outpost.stop();
    }

    fn connect(&mut self) -> App {
        let app = self.home.app();
        self.link.restore_link(&app);
        app
    }

    fn go_indexes(&self) -> Vec<BTreeMap<PathBuf, Vec<u8>>> {
        let index = |world: &World| {
            let files = fs::read_dir(world.data().join("notebook-sync/index")).unwrap();
            let files = files.map(|file| file.unwrap().path());
            files
                .map(|file| (file.clone(), fs::read(file).unwrap()))
                .collect()
        };
        vec![index(&self.home), index(&self.outpost)]
    }
}

fn updates(release: &str, home_first: bool) {
    let mut m = Machines::updated_from(release);
    let left_by_go = m.go_indexes();
    if home_first {
        m.home.start();
    } else {
        m.outpost.start();
    }
    m.write_at_home("nested/note.md", "edited at the home between the updates");
    m.write_at_home("home.md", "new at the home between the updates");
    m.delete_at_home("gone-at-home-0.md");
    m.write_at_outpost("outpost.md", "new at the outpost between the updates");
    m.write_both_at_both();
    if home_first {
        m.outpost.start();
    } else {
        m.home.start();
    }
    let app = m.connect();
    m.await_same_everywhere(&app);

    m.stop();
    m.write_at_home(
        "nested/untouched.md",
        "edited at the home after the updates",
    );
    m.write_at_outpost("café/menu.md", "edited at the outpost after the updates");
    m.delete_at_home("gone-at-home-1.md");
    m.delete_at_outpost("gone-at-outpost-0.md");
    m.outpost.start();
    m.home.start();
    let app = m.connect();
    m.await_same_everywhere(&app);
    assert_eq!(m.go_indexes(), left_by_go, "an older attn needs its index");
}

#[test]
fn a_notebook_is_the_same_on_both_machines_after_an_update_that_begins_at_the_home() {
    for release in RELEASES {
        updates(release, true);
    }
}

#[test]
fn a_notebook_is_the_same_on_both_machines_after_an_update_that_begins_at_the_outpost() {
    for release in RELEASES {
        updates(release, false);
    }
}

#[test]
fn a_deletion_stays_one_after_the_index_of_the_older_attn_is_removed() {
    let mut m = Machines::updated_from("v0.20.0");
    m.outpost.start();
    m.home.start();
    let app = m.connect();
    m.await_same_everywhere(&app);

    m.stop();
    for world in [&m.home, &m.outpost] {
        fs::remove_dir_all(world.data().join("notebook-sync/index")).unwrap();
    }
    m.write_at_outpost(
        "nested/note.md",
        "edited at the outpost while both were stopped",
    );
    m.delete_at_outpost("gone-at-outpost-0.md");
    m.delete_at_home("gone-at-home-0.md");
    m.outpost.start();
    m.home.start();
    let app = m.connect();
    m.await_same_everywhere(&app);
}
