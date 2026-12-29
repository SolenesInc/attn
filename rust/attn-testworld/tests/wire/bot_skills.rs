#![allow(clippy::disallowed_methods, clippy::disallowed_types)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use attn_protocol::go_values::{STATE_IDLE, STATE_WORKING};
use attn_protocol::{
    BotSkillChange, BotSkillChangeGetMessage, BotSkillChangeMessage, BotSkillShown,
    BotSkillsGetMessage, BotSkillsMessage,
};
use attn_testworld::{App, CODEX, Client, Gate, World, queried_session};
use serde_json::{Value, json};
use uuid::Uuid;

struct Flats {
    bot: String,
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
    let bot = bot["id"].as_str().unwrap().to_owned();
    Flats { bot, chat, folder }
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

/// What the app's page of the bot does.
struct Page<'a> {
    app: &'a App,
    bot: String,
}

impl Page<'_> {
    /// Sends a change of the skill. The error is why the home refused it.
    fn change(&self, cmd: &str, args: Value) -> Result<(), String> {
        let request = Uuid::new_v4().to_string();
        let mut message = json!({"cmd": cmd, "request_id": request, "bot": self.bot});
        let args = args.as_object().unwrap().clone();
        message.as_object_mut().unwrap().extend(args);
        let answered = |ended: &Value| ended["request_id"] == request[..];
        let ended: Value = self.app.request(&message, "command_outcome", answered);
        match ended["reason"].as_str() {
            Some(why) => Err(why.to_owned()),
            None => Ok(()),
        }
    }

    fn skills(&self) -> Vec<BotSkillShown> {
        let get = BotSkillsGetMessage {
            bot: self.bot.clone(),
            ..BotSkillsGetMessage::new()
        };
        let read: BotSkillsMessage = self.app.request(&get, "bot_skills", |_| true);
        read.skills
    }

    fn change_shown(&self, version: i64) -> BotSkillChange {
        let get = BotSkillChangeGetMessage {
            bot: self.bot.clone(),
            skill: "compare-a-flat".into(),
            version,
            ..BotSkillChangeGetMessage::new()
        };
        let read: BotSkillChangeMessage = self.app.request(&get, "bot_skill_change", |_| true);
        read.change.unwrap()
    }
}

#[test]
fn the_page_makes_a_skill_changes_it_with_its_files_and_removes_it() {
    let mut w = World::new(&[CODEX]);
    let (app, cli) = (w.app(), w.client());
    let flats = a_bot(&app, &cli);
    let page = Page {
        app: &app,
        bot: flats.bot.clone(),
    };
    let new = json!({"title": "Compare a flat", "description": "When the user sends a flat", "steps": "1. Read the listing."});
    page.change("bot_skill_new", new).unwrap();
    assert_eq!(flats.read("SKILL.md"), steps("Read the listing."));

    flats.put(
        "SKILL.md",
        &steps("Read the listing.").replace("metadata", "license: MIT\nmetadata"),
    );
    flats.put("scripts/fee.py", "print(1)");
    fs::write(flats.folder.join("plan.png"), [0, 159, 146, 150]).unwrap();
    let late = json!({"skill": "compare-a-flat", "version": 1, "steps": "1. Compare the fee."});
    let refused = page.change("bot_skill_set", late).unwrap_err();
    assert!(refused.contains("not the newest"), "{refused}");

    let set = json!({"skill": "compare-a-flat", "version": 2, "title": "Weigh a flat", "steps": "1. Compare the fee."});
    page.change("bot_skill_set", set).unwrap();
    let text = steps("Compare the fee.").replace("Compare a flat", "Weigh a flat");
    assert_eq!(
        flats.read("SKILL.md"),
        text.replace("metadata", "license: MIT\nmetadata")
    );
    let file =
        json!({"skill": "compare-a-flat", "file": {"path": "scripts/fee.py", "text": "print(2)"}});
    page.change("bot_skill_set", file).unwrap();
    assert_eq!(flats.read("scripts/fee.py"), "print(2)");
    let outside =
        json!({"skill": "compare-a-flat", "file": {"path": "../../note.md", "text": "x"}});
    page.change("bot_skill_set", outside).unwrap_err();

    let skills = page.skills();
    assert_eq!(skills.len(), 1);
    assert_eq!((&*skills[0].title, skills[0].version), ("Weigh a flat", 4));
    let shown = skills[0]
        .files
        .iter()
        .map(|file| (&*file.path, file.text.as_deref()));
    assert_eq!(
        shown.collect::<Vec<_>>(),
        [("plan.png", None), ("scripts/fee.py", Some("print(2)"))]
    );

    let third = page.change_shown(3);
    assert!(!third.newest && !third.reverted && !third.removed);
    let after = third.files[0].after.as_deref();
    assert_eq!(
        after,
        Some("Weigh a flat · When the user sends a flat\n1. Compare the fee.")
    );
    let fourth = page.change_shown(4);
    let files = fourth
        .files
        .iter()
        .map(|file| (&*file.path, file.before.as_deref(), file.after.as_deref()));
    assert_eq!(
        files.collect::<Vec<_>>(),
        [("scripts/fee.py", Some("print(1)"), Some("print(2)"))]
    );
    page.change(
        "bot_skill_revert",
        json!({"skill": "compare-a-flat", "version": 4}),
    )
    .unwrap();
    assert!(page.change_shown(4).reverted);

    let picture = json!({"skill": "compare-a-flat", "file": "plan.png"});
    page.change("bot_skill_remove", picture).unwrap();
    assert!(!flats.folder.join("plan.png").exists());
    page.change("bot_skill_remove", json!({"skill": "compare-a-flat"}))
        .unwrap();
    assert!(!flats.folder.exists());
    assert!(page.skills().is_empty());
    assert!(page.change_shown(7).removed);
    assert_eq!(flats.cards(&app, 7)[6].0, "Removed the skill Weigh a flat");
}
