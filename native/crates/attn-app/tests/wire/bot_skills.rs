use std::sync::{Arc, Mutex};

use attn_protocol::{
    Bot, BotSkillChange, BotSkillChangeMessage, BotSkillFile, BotSkillFileChange, BotSkillShown,
    BotSkillsMessage, BotVersionsMessage, BotsUpdatedMessage, InitialStateMessage, Profile,
    ProfileID,
};
use attn_testkit::{Daemon, Target, World, message, push};
use serde_json::{Value, json};

use super::bots::{bot, bot_desktop, bot_session, the_bots_module, with_bots};

/// The skills of the bot at the home, and what the home answers to a change.
#[derive(Clone, Default)]
struct Home(Arc<Mutex<Held>>);

#[derive(Default)]
struct Held {
    skills: Vec<BotSkillShown>,
    changes: i64,
    refuses: Option<&'static str>,
}

const CHANGES: [&str; 4] = [
    "bot_skill_new",
    "bot_skill_set",
    "bot_skill_remove",
    "bot_skill_revert",
];

fn ledger(skills_version: i64) -> Bot {
    Bot {
        instructions: "Answer concisely.".into(),
        instructions_version: 1,
        skills_version,
        ..bot("ledger", "Ledger", "s-ledger")
    }
}

fn no_versions(_: &Value) -> Value {
    message(BotVersionsMessage {
        bot: "ledger".into(),
        ..BotVersionsMessage::new()
    })
}

fn updated(skills_version: i64) -> Value {
    message(BotsUpdatedMessage {
        profile_id: ProfileID::new("work"),
        bots: vec![ledger(skills_version)],
        ..BotsUpdatedMessage::new()
    })
}

impl Home {
    fn holding(skills: Vec<BotSkillShown>) -> Home {
        let home = Home::default();
        home.0.lock().unwrap().skills = skills;
        home
    }

    fn serve(&self, daemon: &Daemon) {
        daemon.on("bot_versions_get", no_versions);
        let home = self.clone();
        daemon.on("bot_skills_get", move |request| {
            message(BotSkillsMessage {
                bot: request["bot"].as_str().unwrap().into(),
                skills: home.0.lock().unwrap().skills.clone(),
                ..BotSkillsMessage::new()
            })
        });
        for change in CHANGES {
            let home = self.clone();
            daemon.on(change, move |request| {
                let mut held = home.0.lock().unwrap();
                let id = &request["request_id"];
                if let Some(why) = held.refuses.take() {
                    return vec![json!({"event": "command_outcome", "request_id": id, "outcome": "refused", "reason": why})];
                }
                held.changes += 1;
                vec![
                    push(updated(held.changes)),
                    json!({"event": "command_outcome", "request_id": id, "outcome": "ok"}),
                ]
            });
        }
    }

    fn holds(&self, skills: Vec<BotSkillShown>) {
        self.0.lock().unwrap().skills = skills;
    }

    fn refuses(&self, why: &'static str) {
        self.0.lock().unwrap().refuses = Some(why);
    }
}

fn file(path: &str, text: Option<&str>) -> BotSkillFile {
    BotSkillFile {
        path: path.into(),
        full_path: format!("/bots/ledger/skills/compare-a-flat/{path}"),
        size: 1204,
        text: text.map(str::to_owned),
    }
}

fn a_flat(version: i64, steps: &str) -> BotSkillShown {
    BotSkillShown {
        skill: "compare-a-flat".into(),
        title: "Compare a flat".into(),
        description: "When the user sends a flat that is for sale".into(),
        steps: steps.into(),
        version,
        files: vec![
            file("plan.pdf", None),
            file("scripts/check-fee.py", Some("print(1)")),
        ],
    }
}

fn start(home: &Home, cards: Value) -> World {
    let initial = with_bots(
        InitialStateMessage {
            selected_profile_id: Some(ProfileID::new("work")),
            profiles: Some(vec![Profile {
                id: ProfileID::new("work"),
                name: "Work".into(),
                current_desktop_id: "work/desktop_1".into(),
                ..Profile::default()
            }]),
            desktops: Some(vec![bot_desktop("s-ledger", "Ledger", &[page()], 1)]),
            sessions: Some(vec![bot_session("s-ledger", "ledger", "Ledger", "idle")]),
            bots: Some(vec![ledger(0)]),
            ..InitialStateMessage::new()
        },
        true,
    );
    let daemon = Daemon::scripted().state(initial);
    home.serve(&daemon);
    let mut world = World::start_sized(daemon, (1600.0, 1200.0));
    world.daemon.emit(the_bots_module());
    world.open_desktop();
    world.daemon.deliver(
        "wire-client/s-ledger",
        1,
        true,
        &json!([{"_tag": "timeline", "timeline": {"conversation": "c1", "rows": cards, "state": {"status": "idle"}}}]),
    );
    world.settle();
    world
}

fn page() -> Value {
    let params =
        json!({"module": "bots", "screen": "page", "subject": {"bot": "ledger"}}).to_string();
    json!({"type": "tile", "tile_id": "page-tile", "tile_kind": "module", "tile_params": params})
}

fn open_skills(home: &Home) -> World {
    let mut world = start(home, json!([]));
    world.settle_until("the bot's page draws", |world| has(world, "tab.skills"));
    click(&mut world, "tab.skills");
    world.settle_until("the skills are listed", |world| {
        has(world, "skills.none") || has(world, "skills.list")
    });
    world
}

fn has(world: &World, key: &str) -> bool {
    world.screen().find(Target::key(key)).is_some()
}

fn click(world: &mut World, key: &str) {
    world.gesture(|app| app.click(Target::key(key)));
    world.settle();
}

fn says(world: &World, key: &str) -> Option<String> {
    let node = world.screen().find(Target::key(key))?;
    node.value.or(node.name)
}

/// What the person can change in the field or editor of that name.
fn holds(world: &World, name: &str) -> Option<String> {
    let fields = ["text-input", "multiline-text-input"];
    let mut found = fields.iter().filter_map(|role| {
        let field = world.screen().find(Target::role(*role).name(name))?;
        Some(field.value.unwrap_or_default())
    });
    found.next()
}

fn words_in(world: &World, key: &str) -> Vec<String> {
    (world.screen().descendants(Target::key(key)).into_iter())
        .filter_map(|node| node.name.or(node.value))
        .collect()
}

fn draws(world: &World, key: &str, words: &str) -> bool {
    words_in(world, key).iter().any(|drawn| drawn == words)
}

fn fill(world: &mut World, name: &str, role: &str, text: &str) {
    world.gesture(|app| {
        app.click(Target::role(role).name(name));
        app.press("mod+a");
        app.press("backspace");
        app.type_text(text);
    });
    world.settle();
}

fn last(world: &World, command: &str) -> Value {
    let sent = world.daemon.sent_of(command);
    let sent = sent.last().unwrap_or_else(|| panic!("no {command} sent"));
    let mut sent = Value::clone(sent);
    sent.as_object_mut().unwrap().remove("request_id");
    sent.as_object_mut().unwrap().remove("cmd");
    sent
}

#[test]
fn a_person_makes_a_skill_and_a_refused_one_keeps_what_they_wrote() {
    let home = Home::default();
    let mut world = open_skills(&home);
    assert_eq!(
        says(&world, "skills.none").as_deref(),
        Some("No skills yet.")
    );

    click(&mut world, "skill.new");
    world.gesture(|app| app.type_text("Compare a flat"));
    world.settle();
    assert_eq!(holds(&world, "Name").as_deref(), Some("Compare a flat"));
    fill(
        &mut world,
        "When to use it",
        "text-input",
        "When I send a flat",
    );
    fill(
        &mut world,
        "Steps",
        "multiline-text-input",
        "Read **everything**.",
    );
    home.refuses("a skill compare-a-flat is there already");
    world.gesture(|app| app.press("mod+enter"));
    world.settle_until("the form says why", |world| {
        has(world, "skill.form.refused")
    });
    assert_eq!(
        holds(&world, "Steps").as_deref(),
        Some("Read **everything**.")
    );

    home.holds(vec![a_flat(1, "Read **everything**.")]);
    click(&mut world, "skill.save");
    world.settle_until("the new skill is listed", |world| {
        has(world, "skill.compare-a-flat.open")
    });
    assert_eq!(
        last(&world, "bot_skill_new"),
        json!({"bot": "ledger", "title": "Compare a flat", "description": "When I send a flat", "steps": "Read **everything**."})
    );
    assert_eq!(holds(&world, "Name"), None);
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_person_reads_a_skill_and_changes_its_steps_and_its_files() {
    let home = Home::holding(vec![a_flat(3, "Read **everything**.")]);
    let mut world = open_skills(&home);
    click(&mut world, "skill.compare-a-flat.open");
    assert!(draws(&world, "skill.shown.steps", "Read everything."));
    let listed = words_in(&world, "skill.files");
    for path in ["plan.pdf", "scripts/check-fee.py", "1,204 bytes"] {
        assert!(listed.iter().any(|word| word == path), "{path}: {listed:?}");
    }

    click(&mut world, "skill.edit");
    assert_eq!(
        holds(&world, "Steps").as_deref(),
        Some("Read **everything**.")
    );
    fill(
        &mut world,
        "Steps",
        "multiline-text-input",
        "Read the fee first.",
    );
    home.holds(vec![a_flat(4, "Read the fee first.")]);
    click(&mut world, "skill.save");
    world.settle_until("the new steps show", |world| {
        has(world, "skill.shown.steps") && draws(world, "skill.shown.steps", "Read the fee first.")
    });
    assert_eq!(
        last(&world, "bot_skill_set"),
        json!({"bot": "ledger", "skill": "compare-a-flat", "version": 3, "title": "Compare a flat",
            "description": "When the user sends a flat that is for sale", "steps": "Read the fee first."})
    );

    click(&mut world, "file.scripts/check-fee.py.open");
    assert!(draws(&world, "file.shown.text", "print(1)"));
    click(&mut world, "skill.edit");
    fill(
        &mut world,
        "scripts/check-fee.py",
        "multiline-text-input",
        "print(2)",
    );
    click(&mut world, "skill.save");
    assert_eq!(
        last(&world, "bot_skill_set"),
        json!({"bot": "ledger", "skill": "compare-a-flat", "version": 4,
            "file": {"path": "scripts/check-fee.py", "text": "print(2)"}})
    );
    click(&mut world, "skill.remove");
    assert_eq!(
        last(&world, "bot_skill_remove"),
        json!({"bot": "ledger", "skill": "compare-a-flat", "version": 4, "file": "scripts/check-fee.py"})
    );
    assert!(has(&world, "skill.shown.steps"), "the skill itself stays");

    home.holds(Vec::new());
    click(&mut world, "skill.remove");
    world.settle_until("the list has no skill", |world| has(world, "skills.none"));
    assert_eq!(
        last(&world, "bot_skill_remove"),
        json!({"bot": "ledger", "skill": "compare-a-flat", "version": 4})
    );
}

#[test]
fn escape_goes_back_from_a_file_to_its_skill_and_to_the_list() {
    let home = Home::holding(vec![a_flat(1, "Read it.")]);
    let mut world = open_skills(&home);
    click(&mut world, "skill.compare-a-flat.open");
    click(&mut world, "file.scripts/check-fee.py.open");
    click(&mut world, "skill.edit");
    for shown in ["file.shown.text", "skill.shown.steps", "skills.list"] {
        world.gesture(|app| app.press("escape"));
        world.settle();
        assert!(has(&world, shown), "{shown} does not show");
    }
}

fn changed(path: &str, before: Option<&str>, after: Option<&str>) -> BotSkillFileChange {
    BotSkillFileChange {
        path: path.into(),
        before: before.map(str::to_owned),
        after: after.map(str::to_owned),
    }
}

#[test]
fn a_changed_skill_shows_the_lines_of_each_file_in_the_chat_and_reverts_as_a_whole() {
    let home = Home::holding(vec![a_flat(2, "Read the fee.")]);
    let card = json!([{"_tag": "card", "id": "card/k1", "entry": 1, "module": "bots", "screen": "change",
        "subject": {"bot": "ledger", "what": "skill", "skill": "compare-a-flat", "name": "Compare a flat",
            "change": "changed", "version": 2},
        "text": "Changed the skill Compare a flat"}]);
    let mut world = start(&home, card);
    world.settle_until("the app asks for the change", |world| {
        world.daemon.sent_of("bot_skill_change_get").len() == 1
    });
    assert!(draws(
        &world,
        "tile.p-bot",
        "Changed the skill Compare a flat"
    ));
    world.daemon.emit(BotSkillChangeMessage {
        bot: "ledger".into(),
        skill: "compare-a-flat".into(),
        version: 2,
        change: Some(BotSkillChange {
            skill: "compare-a-flat".into(),
            version: 2,
            saved_at: "2026-12-22T09:00:00Z".into(),
            newest: true,
            files: vec![
                changed("SKILL.md", Some("Read it."), Some("Read the fee.")),
                changed("scripts/check-fee.py", None, Some("print(1)")),
            ],
            ..BotSkillChange::default()
        }),
        ..BotSkillChangeMessage::new()
    });
    world.settle_until("the changed lines draw", |world| {
        draws(world, "tile.p-bot", "Revert")
    });
    let said = words_in(&world, "tile.p-bot").join("\n");
    for line in [
        "SKILL.md",
        "− Read it.",
        "+ Read the fee.",
        "scripts/check-fee.py",
        "+ print(1)",
    ] {
        assert!(said.lines().any(|drawn| drawn == line), "{line}: {said}");
    }

    world.gesture(|app| app.click(Target::role("button").name("Open skill")));
    world.settle_until("the page shows the skill", |world| {
        says(world, "skill.shown.name").as_deref() == Some("Compare a flat")
    });

    world.gesture(|app| app.click(Target::role("button").name("Revert")));
    world.settle();
    assert_eq!(
        last(&world, "bot_skill_revert"),
        json!({"bot": "ledger", "skill": "compare-a-flat", "version": 2})
    );
}
