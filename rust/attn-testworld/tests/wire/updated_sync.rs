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

/// A machine with the data that the release left on it, and this attn not started yet. What it noted of the other machines
/// still names their folders of then.
fn machine(release: &str, name: &str) -> World {
    let world = World::not_started();
    let manifest =
        std::env::var_os("CARGO_MANIFEST_DIR").unwrap_or_else(|| env!("CARGO_MANIFEST_DIR").into());
    let archive = format!("testdata/synced-by-{release}.tar.gz");
    let unpacked = Command::new("tar")
        .arg("-xzf")
        .arg(Path::new(&manifest).join(archive))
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
    let state = world.data().join("notebook-sync/state.json");
    let text = fs::read_to_string(&state).unwrap();
    fs::write(state, text.replace(&from, to)).unwrap();
    world
}

/// The way from a home to its outpost, and the user's folder in that one's copy of the Notebook.
fn paired(home: &World, name: &str, outpost: &World) -> (PairedOutpost, PathBuf) {
    let enrolled = fs::read(outpost.data().join("enrollment.json")).unwrap();
    let enrolled: Value = serde_json::from_slice(&enrolled).unwrap();
    let id = enrolled["machine_id"].as_str().unwrap();
    let copy = fs::read_dir(outpost.data()).unwrap().find_map(|entry| {
        let entry = entry.unwrap();
        let name = entry.file_name().into_string().unwrap();
        name.starts_with("notebook-notebook-").then(|| entry.path())
    });
    let link = home.outpost_paired_before(id, name, outpost);
    (link, copy.unwrap().join("work"))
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
    /// The texts that must all be there, of each file that has conflict copies. By the start of their names.
    kept_beside: BTreeMap<String, Vec<String>>,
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
        let (link, at_outpost) = paired(&home, "outpost", &outpost);
        let at_home = home.data().join("notebook/work");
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
            kept_beside: BTreeMap::new(),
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
        let texts = ["the home's side", "the outpost's side"];
        fs::write(self.at_home.join("both.md"), texts[0]).unwrap();
        fs::write(self.at_outpost.join("both.md"), texts[1]).unwrap();
        self.keep_beside("both", &texts);
    }

    fn keep_beside(&mut self, name: &str, texts: &[&str]) {
        self.expected.remove(&format!("{name}.md"));
        let texts = texts.iter().map(|text| (*text).to_owned()).collect();
        self.kept_beside.insert(format!("{name}."), texts);
    }

    /// Changes at the outpost alone while its attn is stopped for the update. Nobody can tell any more what the outpost had,
    /// so an edit stands beside the home's text, and what was deleted there comes back.
    fn change_at_the_stopped_outpost(&mut self) {
        let edit = "edited at the outpost during its update";
        fs::write(self.at_outpost.join("from-outpost.md"), edit).unwrap();
        self.keep_beside("from-outpost", &["first text of from-outpost.md", edit]);
        fs::remove_file(self.at_outpost.join("gone-at-outpost-1.md")).unwrap();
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
        for (start, texts) in &self.kept_beside {
            let there = held.extract_if(.., |name, _| name.starts_with(start));
            let mut there: Vec<String> = there.map(|(_, text)| text).collect();
            let mut texts = texts.clone();
            there.sort();
            texts.sort();
            if there != texts {
                wrong.push(format!("{start}md and its copies: {there:?}"));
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
    for world in [&mut m.home, &mut m.outpost] {
        world.start_into_crash("notebook-sync-changed-over");
    }
    m.change_at_the_stopped_outpost();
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

#[test]
fn an_outpost_that_updates_last_keeps_what_the_others_did_meanwhile() {
    let mut m = Machines::updated_from("v0.20.0");
    let mut late = machine("v0.20.0", "late");
    m.write_at_home(
        "nested/note.md",
        "edited at the home before the first update",
    );
    m.delete_at_home("gone-at-home-0.md");
    m.home.start();
    m.outpost.start();
    let app = m.connect();
    m.await_same_everywhere(&app);

    m.stop();
    m.write_at_outpost("both.md", "edited at the outpost before the last update");
    m.delete_at_home("gone-at-home-1.md");
    m.outpost.start();
    late.start();
    m.home.start();
    let app = m.connect();
    let (link, at_late) = paired(&m.home, "late", &late);
    link.restore_link(&app);
    link.await_in_sync(&app, || {
        let sides = [&m.at_home, &m.at_outpost, &at_late];
        sides.iter().all(|side| m.wrong_in(&texts(side)).is_empty())
    });
}

#[test]
fn an_attn_that_is_updated_again_goes_by_what_the_older_one_synced_meanwhile() {
    let mut m = Machines::updated_from("v0.20.0");
    let machines = [&m.home, &m.outpost];
    let index = |world: &World| world.data().join("notebook-sync/index");
    let aside = |world: &World| world.data().join("index-of-the-older-attn");
    for world in machines {
        fs::rename(index(world), aside(world)).unwrap();
    }
    let text = "the user brings this very text back";
    m.write_at_home("gone-before.md", text);
    m.home.start();
    m.outpost.start();
    let app = m.connect();
    m.await_same_everywhere(&app);

    m.stop();
    for world in [&m.home, &m.outpost] {
        fs::rename(aside(world), index(world)).unwrap();
    }
    for side in [&m.at_home, &m.at_outpost] {
        fs::remove_file(side.join("gone-before.md")).unwrap();
    }
    m.write_at_home("gone-before.md", text);
    m.delete_at_home("gone-at-home-0.md");
    let left_by_go = m.go_indexes();
    m.outpost.start();
    m.home.start();
    let app = m.connect();
    m.await_same_everywhere(&app);
    assert_eq!(m.go_indexes(), left_by_go, "an older attn needs its index");
}
