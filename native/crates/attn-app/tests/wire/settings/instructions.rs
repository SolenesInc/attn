use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use attn_protocol::go_values::PROFILE_INSTRUCTIONS_MAX_BYTES;
use attn_protocol::{
    FsChangedMessage, Profile, ProfileArrangementChangedMessage, ProfileID, SettingsUpdatedMessage,
};
use attn_testkit::{Daemon, Target, World};
use serde_json::{Value, json};

use super::{accepting, click, open, press_close, rest, value, writes};

const ROOT: &str = "/Users/me/attn-notebook";
const EDITOR: &str = "settings.instructions.editor";
const PAUSE: Duration = Duration::from_secs(1);

#[derive(Clone, Default)]
struct Disk(Arc<Mutex<BTreeMap<String, String>>>);

fn path(profile: &str) -> String {
    format!("profiles/{profile}/INSTRUCTIONS.md")
}

fn hash(text: &str) -> String {
    format!("hash of {text}")
}

impl Disk {
    fn put(&self, profile: &str, text: &str) {
        self.0.lock().unwrap().insert(path(profile), text.into());
    }

    fn get(&self, profile: &str) -> Option<String> {
        self.0.lock().unwrap().get(&path(profile)).cloned()
    }

    fn serve(&self, daemon: &Daemon) {
        let files = self.0.clone();
        daemon.on("fs_exists", move |r| {
            let path = r["path"].as_str().unwrap();
            let exists = files.lock().unwrap().contains_key(path);
            json!({"event": "fs_exists_result", "success": true, "result": {"path": path, "exists": exists}})
        });
        let files = self.0.clone();
        daemon.on("fs_read", move |r| {
            let path = r["path"].as_str().unwrap();
            let text = files.lock().unwrap()[path].clone();
            json!({"event": "fs_read_result", "success": true, "result": {"path": path, "hash": hash(&text), "content": text}})
        });
        let files = self.0.clone();
        daemon.on("fs_write", move |r| {
            let (path, text) = (r["path"].as_str().unwrap(), r["content"].as_str().unwrap());
            let mut files = files.lock().unwrap();
            let now = files.get(path).map(|text| hash(text));
            let conflict = now.as_deref() != r.get("base_hash").and_then(Value::as_str);
            let result = match conflict {
                true => json!({"path": path, "conflict": true, "current_hash": now}),
                false => {
                    files.insert(path.into(), text.into());
                    json!({"path": path, "conflict": false, "hash": hash(text)})
                }
            };
            json!({"event": "fs_write_result", "success": true, "result": result})
        });
    }
}

fn settings_of(profile: &str, switch: &str) -> BTreeMap<String, String> {
    [
        ("profile.instructions".into(), switch.into()),
        (
            "profile.instructions.file".into(),
            format!("{ROOT}/{}", path(profile)),
        ),
        ("notebook.root.effective".into(), ROOT.into()),
    ]
    .into()
}

fn start(disk: &Disk, switch: &str) -> World {
    let settings = settings_of("work", switch);
    let settings: Vec<_> = settings
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    let (daemon, _) = accepting(&settings);
    disk.serve(&daemon);
    let mut world = World::start(daemon);
    open(&mut world);
    click(&mut world, "settings.nav.profiles");
    world
}

fn shows(world: &World, key: &str) -> bool {
    world.screen().find(Target::key(key)).is_some()
}

fn type_at_end(world: &mut World, text: &str) {
    click(world, EDITOR);
    world.gesture(|app| app.press("mod+down"));
    world.gesture(|app| app.type_text(text));
}

fn changed_on_disk(world: &mut World) {
    world.daemon.emit(FsChangedMessage {
        paths: vec![path("work")],
        origin: "agent".into(),
        root: ROOT.into(),
        ..FsChangedMessage::new()
    });
    world.settle();
}

#[test]
fn a_profile_gets_a_text_of_its_own_that_saves_after_a_pause_and_follows_the_file() {
    let disk = Disk::default();
    let mut world = start(&disk, "");
    assert!(
        !shows(&world, EDITOR),
        "a profile starts with the shared instructions"
    );

    click(&mut world, "segment1");
    assert_eq!(
        writes(&world),
        [("profile.instructions".to_owned(), "own".to_owned())]
    );
    assert_eq!(value(&world, EDITOR), "");

    type_at_end(&mut world, "Be brief.");
    assert_eq!(disk.get("work"), None);
    world.advance(PAUSE);
    assert_eq!(disk.get("work").as_deref(), Some("Be brief."));

    disk.put("work", "Be brief, said an agent.");
    changed_on_disk(&mut world);
    assert_eq!(value(&world, EDITOR), "Be brief, said an agent.");

    click(&mut world, "segment0");
    assert!(!shows(&world, EDITOR));
    assert_eq!(
        disk.get("work").as_deref(),
        Some("Be brief, said an agent.")
    );
    rest(&mut world);
}

#[test]
fn an_edit_over_a_file_that_changed_meanwhile_asks_which_one_stays() {
    let disk = Disk::default();
    disk.put("work", "Mine");
    let mut world = start(&disk, "own");
    assert_eq!(value(&world, EDITOR), "Mine");

    disk.put("work", "Theirs");
    type_at_end(&mut world, "!");
    world.advance(PAUSE);
    assert_eq!(disk.get("work").as_deref(), Some("Theirs"));
    assert_eq!(value(&world, EDITOR), "Mine!");
    assert!(shows(&world, "settings.instructions.conflict"));

    click(&mut world, "settings.instructions.keep-mine");
    assert_eq!(disk.get("work").as_deref(), Some("Mine!"));

    disk.put("work", "Theirs again");
    type_at_end(&mut world, "?");
    world.advance(PAUSE);
    click(&mut world, "settings.instructions.use-file");
    assert_eq!(value(&world, EDITOR), "Theirs again");
    assert_eq!(disk.get("work").as_deref(), Some("Theirs again"));
    rest(&mut world);
}

#[test]
fn an_edit_is_saved_for_the_profile_it_was_typed_in_after_a_switch_and_after_a_close() {
    let disk = Disk::default();
    disk.put("work", "Work");
    disk.put("side", "Side");
    let mut world = start(&disk, "own");
    type_at_end(&mut world, " hard");
    world.daemon.emit(ProfileArrangementChangedMessage {
        profile: Profile {
            id: ProfileID::new("side"),
            name: "Side".into(),
            ..Profile::default()
        },
        ..ProfileArrangementChangedMessage::new()
    });
    world.settle();
    assert!(!shows(&world, EDITOR));
    world.daemon.emit(SettingsUpdatedMessage {
        settings: Some(settings_of("side", "own")),
        ..SettingsUpdatedMessage::new()
    });
    world.settle();
    world.advance(PAUSE);

    assert_eq!(value(&world, EDITOR), "Side");
    assert_eq!(world.daemon.sent_of("fs_write")[0]["profile_id"], "work");
    assert_eq!(disk.get("work").as_deref(), Some("Work hard"));

    type_at_end(&mut world, " quests");
    press_close(&mut world);
    world.advance(PAUSE);
    assert_eq!(disk.get("side").as_deref(), Some("Side quests"));
    assert_eq!(disk.get("work").as_deref(), Some("Work hard"));
}

#[test]
fn a_text_longer_than_agents_are_given_says_so() {
    let disk = Disk::default();
    disk.put("work", &"a".repeat(PROFILE_INSTRUCTIONS_MAX_BYTES as usize));
    let mut world = start(&disk, "own");
    assert!(!shows(&world, "settings.instructions.long"));
    type_at_end(&mut world, "b");
    assert!(shows(&world, "settings.instructions.long"));
}
