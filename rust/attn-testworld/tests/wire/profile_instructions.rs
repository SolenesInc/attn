#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]

use std::fs;
use std::path::Path;

use attn_protocol::go_values::PROFILE_INSTRUCTIONS_MAX_BYTES;
use attn_protocol::{
    ProfileActionResultMessage, ProfileCreateMessage, ProfileID, ProfileSelectMessage,
    SettingsUpdatedMessage,
};
use attn_testworld::{App, CLAUDE, CODEX, World};
use serde_json::{Value, json};
use uuid::Uuid;

const SWITCH: &str = "profile.instructions";
const FILE: &str = "profile.instructions.file";
const RULE: &str = "Merge nothing from 23:00 to 08:00.";

fn write(file: &str, text: &str) {
    fs::create_dir_all(Path::new(file).parent().unwrap()).unwrap();
    fs::write(file, text).unwrap();
}

fn file_of(app: &App) -> String {
    app.initial.settings.as_ref().unwrap()[FILE].clone()
}

fn told(w: &World, app: &App) -> String {
    let session = w.spawn(app, CLAUDE, &w.path("shop"), |_| {});
    w.launched(&session).instructions()
}

fn profile_action(
    app: &App,
    action: &impl serde::Serialize,
    id: &str,
) -> ProfileActionResultMessage {
    let done = app.request(
        action,
        "profile_action_result",
        |done: &ProfileActionResultMessage| done.request_id == id,
    );
    assert!(done.success, "{done:?}");
    done
}

/// An app that shows a new profile, and the file for the profile's instructions.
fn in_another_profile(w: &mut World) -> (App, String, String) {
    let app = w.app();
    let create = ProfileCreateMessage {
        name: "Side quests".into(),
        request_id: Uuid::new_v4().to_string(),
        ..ProfileCreateMessage::new()
    };
    let made = profile_action(&app, &create, &create.request_id);
    let id = made.profile.expect("the new profile").id;
    let select = ProfileSelectMessage {
        profile_id: id.clone(),
        request_id: Uuid::new_v4().to_string(),
        ..ProfileSelectMessage::new()
    };
    app.send(&select);
    let shown: SettingsUpdatedMessage = app
        .await_event("settings_updated", |shown: &SettingsUpdatedMessage| {
            shown.profile_id.as_ref() == Some(&id)
        });
    let file = shown.settings.unwrap()[FILE].clone();
    (app, id.into_inner(), file)
}

#[test]
fn every_kind_of_agent_in_a_profile_reads_the_instructions_of_that_profile_alone() {
    let mut w = World::new(&[CLAUDE, CODEX]);
    let (app, cli) = (w.app(), w.client());
    write(&file_of(&app), RULE);
    app.set(SWITCH, "own");

    let lead = w.spawn(&app, CLAUDE, &w.path("shop"), |_| {});
    let mut read = vec![("terminal", w.launched(&lead).instructions())];
    let chat = w.claude_chat(&app, "");
    app.say_to_chat(&chat, "Hello");
    read.push(("Claude chat", w.await_chat_turn("Hello").instructions));
    w.codex_chat(&app);
    read.push(("Codex chat", w.next_chat_instructions()));
    cli.delegate(
        &lead,
        CLAUDE,
        "terminal",
        &w.path("shop"),
        "Port the client",
    );
    read.push(("delegate", w.next_launched().instructions()));

    let keel = json!({"name": "Keel", "agent": CLAUDE});
    let _: Value = cli.run("crew create", keel);
    let started: Value = cli.run("crew start", json!({"member": "Keel"}));
    let member = started["session_id"].as_str().unwrap();
    read.push(("crew member", w.launched(member).instructions()));

    let sweep = format!(
        "api_version: attn.dev/automations/v1alpha1
name: Sweep
trigger: {{type: scheduled, schedule: {{cron: '0 0 1 1 *', time_zone: UTC}}, continuity: fresh, catch_up: latest}}
prompt: Sweep.
launch: {{driver: claude}}
location: {{type: directory, path: '{}'}}
",
        w.path("shop").display()
    );
    let made: Value = cli.run("automation apply", json!({"definition": sweep}));
    let _: Value = cli.run("automation run", json!({"id": made["id"]}));
    read.push(("automation", w.next_launched().instructions()));

    for setting in ["modules_enabled", "bots_enabled"] {
        app.set(setting, "true");
    }
    app.set("new_chat_harness", CODEX);
    let _: Value = cli.run("bot new", json!({"name": "Flats"}));
    read.push(("bot", w.next_chat_instructions()));

    for (who, instructions) in &read {
        assert_eq!(
            instructions.matches(RULE).count(),
            1,
            "{who}:\n{instructions}"
        );
    }

    let (other, id, file) = in_another_profile(&mut w);
    assert_ne!(
        file,
        file_of(&app),
        "two profiles on the default Notebook share a file"
    );
    let own = "Answer in Swedish.";
    write(&file, own);
    let in_other =
        |spawn: &mut attn_protocol::SpawnSessionMessage| spawn.profile_id = ProfileID::new(&id);
    let session = w.spawn(&other, CLAUDE, &w.path("shop"), in_other);
    let shared = w.launched(&session).instructions();
    assert!(!shared.contains(RULE) && !shared.contains(own), "{shared}");

    other.set(SWITCH, "own");
    let session = w.spawn(&other, CLAUDE, &w.path("shop"), in_other);
    let of_other = w.launched(&session).instructions();
    assert!(
        !of_other.contains(RULE) && of_other.contains(own),
        "{of_other}"
    );
}

#[test]
fn a_profile_that_shares_its_instructions_or_has_none_tells_agents_what_it_told_them_before() {
    let mut w = World::new(&[CLAUDE]);
    let app = w.app();
    let file = file_of(&app);
    let before = told(&w, &app);
    write(&file, RULE);
    assert_eq!(told(&w, &app), before, "a text that nobody turned on");
    app.set(SWITCH, "own");
    assert!(told(&w, &app).contains(RULE));

    app.set(SWITCH, "shared");
    assert_eq!(told(&w, &app), before, "a text that was turned off");
    app.set(SWITCH, "own");
    assert!(told(&w, &app).contains(RULE), "turned on again");

    write(&file, "Merge at any hour.");
    let edited = told(&w, &app);
    assert!(!edited.contains(RULE) && edited.contains("Merge at any hour."));

    write(&file, " \n");
    assert_eq!(told(&w, &app), before, "an empty text");
    fs::remove_file(&file).unwrap();
    assert_eq!(told(&w, &app), before, "no file");
}

#[test]
fn an_agent_reads_the_lines_that_fit_of_a_text_that_is_too_long_and_that_there_are_more() {
    let mut w = World::new(&[CLAUDE]);
    let app = w.app();
    let fits = format!(
        "{RULE}\n{}",
        "å".repeat(PROFILE_INSTRUCTIONS_MAX_BYTES as usize / 2 - 100)
    );
    write(&file_of(&app), &fits);
    app.set(SWITCH, "own");
    let whole = told(&w, &app);
    write(
        &file_of(&app),
        &format!("{fits}\nLeft {}", "out ".repeat(100)),
    );
    let cut = told(&w, &app);
    assert!(whole.contains(&fits) && cut.contains(&fits));
    assert!(!cut.contains("Left out"));
    assert_ne!(
        cut, whole,
        "the agent does not learn that lines are missing"
    );
}

#[test]
fn a_chat_that_goes_on_reads_the_changed_instructions_with_its_next_message() {
    let mut w = World::new(&[CLAUDE]);
    let app = w.app();
    write(&file_of(&app), RULE);
    app.set(SWITCH, "own");
    let chat = w.claude_chat(&app, "");
    app.say_to_chat(&chat, "Hello");
    assert!(w.await_chat_turn("Hello").instructions.contains(RULE));
    app.await_session(&chat, |session| {
        session.state == attn_protocol::SessionState::Idle
    });

    write(&file_of(&app), "Merge at any hour.");
    app.say_to_chat(&chat, "And now?");
    let reread = w.await_chat_turn("And now?").instructions;
    assert!(
        !reread.contains(RULE) && reread.contains("Merge at any hour."),
        "{reread}"
    );
}

#[test]
fn an_agent_on_an_outpost_reads_the_instructions_that_the_home_keeps() {
    let mut home = World::new(&[]);
    let outpost = World::new(&[CLAUDE, CODEX]);
    let app = home.app();
    write(&file_of(&app), RULE);
    app.set(SWITCH, "own");
    let paired = home.pair_outpost(&app, "studio", &outpost);
    let spawned = home.try_spawn(&app, CLAUDE, &outpost.path("shop"), |spawn| {
        spawn.host = Some(paired.id.clone());
    });
    assert!(spawned.success, "{:?}", spawned.error);
    let instructions = outpost.next_launched().instructions();
    assert!(instructions.contains(RULE), "{instructions}");

    app.set("chat_agents_enabled", "true");
    let chat = home.try_spawn(&app, CODEX, &outpost.path("shop"), |spawn| {
        spawn.host = Some(paired.id.clone());
        spawn.kind = Some(attn_protocol::SessionKind::Chat);
    });
    assert!(chat.success, "{:?}", chat.error);
    let instructions = outpost.next_chat_instructions();
    assert!(instructions.contains(RULE), "{instructions}");
}
