#![allow(clippy::disallowed_methods, clippy::disallowed_types)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use attn_protocol::go_values::{STATE_IDLE, STATE_WORKING};
use attn_testworld::{App, CODEX, Client, Gate, World, queried_session};
use serde_json::{Value, json};

struct Flats {
    chat: String,
    folder: PathBuf,
}

fn a_bot(app: &App, cli: &Client) -> Flats {
    for setting in ["chat_agents_enabled", "modules_enabled", "bots_enabled"] {
        app.set(setting, "true");
    }
    app.set("new_chat_harness", CODEX);
    let bot: Value = cli.run("bot new", json!({"name": "Flats"}));
    let chat = bot["session_id"].as_str().unwrap().to_owned();
    app.await_session(&chat, |s| s.state == STATE_IDLE);
    let folder = Path::new(bot["folder"].as_str().unwrap()).join("skills/compare-a-flat");
    Flats { chat, folder }
}

fn steps(step: &str) -> String {
    format!(
        "---\nname: compare-a-flat\ndescription: When the user sends a flat\nmetadata:\n  title: Compare a flat\n---\n\n1. {step}\n"
    )
}

impl Flats {
    fn put(&self, path: &str, content: &str) {
        let at = self.folder.join(path);
        fs::create_dir_all(at.parent().unwrap()).unwrap();
        fs::write(at, content).unwrap();
    }

    fn read(&self, path: &str) -> String {
        fs::read_to_string(self.folder.join(path)).unwrap()
    }

    /// Does the work while the bot's agent is in a run, then lets the run end.
    fn in_a_run(&self, w: &World, app: &App, name: &str, work: impl FnOnce()) {
        let rested = queried_session(&w.client(), &self.chat);
        let gate = Gate::new(w, name);
        app.say_to_chat(&self.chat, &gate.words());
        let working = app.await_state_after(&rested, |s| s.state == STATE_WORKING);
        w.await_chat_prompt(&gate.words());
        work();
        w.advance(Duration::from_secs(1));
        gate.open();
        app.await_state_after(&working, |s| s.state == STATE_IDLE);
    }

    /// The cards of the chat's skills, once there are so many.
    fn cards(&self, app: &App, count: usize) -> Vec<(String, Value)> {
        let skills = |rows: &[Value]| -> Vec<(String, Value)> {
            let cards = rows.iter().filter(|row| row["_tag"] == "card");
            let cards = cards.filter(|card| card["subject"]["what"] == "skill");
            cards
                .map(|card| {
                    let text = card["text"].as_str().unwrap().to_owned();
                    (text, card["subject"].clone())
                })
                .collect()
        };
        let mut screen = app.watch_chat(&self.chat);
        skills(&screen.await_rows(|rows| skills(rows).len() >= count))
    }
}

#[test]
fn a_run_shows_what_it_changed_in_a_skill_as_one_card_and_revert_brings_the_folder_back() {
    let mut w = World::new(&[CODEX]);
    let (app, cli) = (w.app(), w.client());
    let flats = a_bot(&app, &cli);
    flats.in_a_run(&w, &app, "making", || {
        flats.put("scripts/fee.py", "print(1)");
        let runs = fs::Permissions::from_mode(0o755);
        fs::set_permissions(flats.folder.join("scripts/fee.py"), runs).unwrap();
        flats.put("SKILL.md", &steps("Read the listing."));
    });
    flats.in_a_run(&w, &app, "changing", || {
        flats.put("SKILL.md", &steps("Compare the fee."));
        fs::remove_dir_all(flats.folder.join("scripts")).unwrap();
        flats.put("fees.md", "Oslo");
    });
    flats.in_a_run(&w, &app, "resting", || {});
    let cards = flats.cards(&app, 2);
    let said: Vec<&str> = cards.iter().map(|(text, _)| &**text).collect();
    assert_eq!(
        said,
        [
            "Made the skill Compare a flat",
            "Changed the skill Compare a flat"
        ]
    );
    assert_eq!(
        cards[1].1["files"],
        json!(["SKILL.md", "fees.md", "scripts/fee.py"])
    );

    let revert = json!({"skill": "compare-a-flat", "version": 1, "bot": "Flats"});
    let refused = cli.refusal("bot skill revert", revert);
    assert!(refused.contains("not the newest"), "{refused}");
    let revert = json!({"skill": "compare-a-flat", "bot": "Flats"});
    let _: Value = cli.run("bot skill revert", revert.clone());
    assert_eq!(flats.read("SKILL.md"), steps("Read the listing."));
    let script = fs::metadata(flats.folder.join("scripts/fee.py")).unwrap();
    assert_eq!(script.permissions().mode() & 0o777, 0o755);
    assert!(!flats.folder.join("fees.md").exists());

    let _: Value = cli.run("bot skill revert", revert);
    assert_eq!(flats.read("fees.md"), "Oslo");
    w.advance(Duration::from_secs(1));
    assert_eq!(flats.cards(&app, 4).len(), 4);
}

#[test]
fn a_change_outside_a_run_gets_its_card_and_so_does_one_made_while_attn_is_off() {
    let mut w = World::new(&[CODEX]);
    let (app, cli) = (w.app(), w.client());
    let flats = a_bot(&app, &cli);
    w.change_watched_files(|| flats.put("SKILL.md", &steps("Read the listing.")));
    assert_eq!(flats.cards(&app, 1)[0].0, "Made the skill Compare a flat");

    w.stop();
    fs::remove_dir_all(&flats.folder).unwrap();
    let broken = flats.folder.with_file_name("broken");
    fs::create_dir(&broken).unwrap();
    fs::write(broken.join("SKILL.md"), "1. No name.").unwrap();
    w.start();
    let (app, cli) = (w.app(), w.client());
    let cards = flats.cards(&app, 2);
    assert_eq!(cards.len(), 2);
    assert_eq!(cards[1].0, "Removed the skill Compare a flat");

    let listed: Value = cli.run("bot skill ls", json!({"bot": "Flats"}));
    assert_eq!(listed["skills"], json!([]));
    assert_eq!(listed["unreadable"][0]["path"], broken.to_str().unwrap());

    let revert = json!({"skill": "compare-a-flat", "bot": "Flats"});
    let _: Value = cli.run("bot skill revert", revert);
    assert_eq!(flats.read("SKILL.md"), steps("Read the listing."));
    assert_eq!(
        flats.cards(&app, 3)[2].0,
        "Restored the skill Compare a flat"
    );
}
