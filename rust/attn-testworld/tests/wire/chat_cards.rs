use attn_protocol::SeedPlantResult;
use attn_test_programs::write_program;
use attn_testworld::{App, CLAUDE, CODEX, World};
use serde_json::{Value, json};

use super::go_back::says;

const NOTES_MANIFEST: &str = r#"name  = "notes"
title = "Notes"

[screen.pinned]
script = "pinned.luau"
place  = "chat"

[screen.board]
script = "board.luau"
place  = "tile"
"#;

const NOTES_SCRIPT: &str = "local ui = require(\"@rune/ui\")\n\nreturn {\n\trender = function()\n\t\treturn ui.text(\"pinned\")\n\tend,\n}\n";

fn turn(w: &World, app: &App, chat: &str, words: &str) -> Vec<Value> {
    says(w, app, chat, words);
    app.watch_chat(chat).await_rows(|rows| !rows.is_empty())
}

#[test]
fn a_modules_card_is_placed_by_an_agent_in_its_own_chat_by_command_and_by_tool_and_nothing_else() {
    let checker_dir = tempfile::tempdir().unwrap();
    let checker = checker_dir.path().join("checker");
    write_program(&checker, "#!/bin/sh\nexit 0\n", 0o755);
    let checker = [("ATTN_MODULE_CHECK_BIN", checker.to_str().unwrap())];
    let mut w = World::with_env(&[CODEX, CLAUDE], &checker);
    let (app, cli) = (w.app(), w.client());
    let chat = w.codex_chat(&app);
    w.install_module(
        "notes",
        &[
            ("module.toml", NOTES_MANIFEST),
            ("pinned.luau", NOTES_SCRIPT),
            ("board.luau", NOTES_SCRIPT),
        ],
    );
    let planted: SeedPlantResult = cli.run_in(
        &chat,
        "seed plant",
        json!({"title": "Clean up the flaky tests"}),
    );
    let seed = planted.id;

    let rows = turn(
        &w,
        &app,
        &chat,
        &format!(
            "record return chat_place({{card: \"notes/pinned\", subject: {{seed: \"{seed}\"}}, text: \"Pinned by the tool\"}})"
        ),
    );
    let card = rows.last().unwrap();
    assert_eq!(
        (
            &card["_tag"],
            &card["module"],
            &card["screen"],
            &card["text"],
            &card["subject"]
        ),
        (
            &json!("card"),
            &json!("notes"),
            &json!("pinned"),
            &json!("Pinned by the tool"),
            &json!({"seed": seed})
        ),
        "{card}"
    );

    let place = |session: &str, card: &str, subject: Option<Value>, text: &str| {
        let mut args = json!({"card": card, "text": text});
        if let Some(subject) = subject {
            args["subject"] = subject;
        }
        let reply = cli.run_command_reply(Some(session), "chat place", args);
        let refusal = reply.command_refusal.map(|refusal| refusal.message);
        refusal.or(reply.error).filter(|_| !reply.ok)
    };
    for (card, subject, refusal) in [
        (
            "notes/board",
            None,
            "has place tile, and a card needs a screen with place chat",
        ),
        ("notes/gone", None, "the module notes has no screen gone"),
        ("ledger/pinned", None, "ledger"),
        (
            "notes/pinned",
            Some(json!({"seed": "s-zzzzzz"})),
            "your profile has no seed s-zzzzzz",
        ),
        (
            "notes/pinned",
            Some(json!({"ask": "a-zzzzzz"})),
            "your profile has no ask a-zzzzzz",
        ),
        (
            "notes/pinned",
            Some(json!({"bot": "b-1"})),
            "your profile has no bot b-1",
        ),
        ("notes/pinned", Some(json!({"seed": 3})), "the id of a seed"),
    ] {
        let answer = place(&chat, card, subject.clone(), "Refused");
        assert!(
            answer.as_deref().is_some_and(|e| e.contains(refusal)),
            "chat place {card} {subject:?} answered {answer:?}, want {refusal:?}"
        );
    }

    app.set("bots_enabled", "true");
    let ledger: Value = cli.run("bot new", json!({"name": "Ledger"}));
    let pinned = place(
        &chat,
        "notes/pinned",
        Some(json!({"bot": ledger["id"]})),
        "Pinned for Ledger",
    );
    assert_eq!(pinned, None, "for the profile's bot");

    let other = w.codex_chat(&app);
    let rows = turn(
        &w,
        &app,
        &chat,
        &format!("run attn chat place --session {other} notes/pinned --text 'Into another chat'"),
    );
    let answer = rows.iter().rev().find(|row| row["_tag"] == "assistant");
    assert!(
        answer.is_some_and(|a| a
            .to_string()
            .contains("flag provided but not defined: -session")),
        "placing into another chat answered {answer:?}"
    );
    let rows = turn(
        &w,
        &app,
        &chat,
        &format!(
            "record return chat_place({{session: \"{other}\", card: \"notes/pinned\", text: \"Into another chat\"}})"
        ),
    );
    let answer = rows.iter().rev().find(|row| row["_tag"] == "assistant");
    assert!(
        answer.is_some_and(|a| a["text"].as_str().unwrap_or_default().contains("session")),
        "placing into another chat by tool answered {answer:?}"
    );
    let theirs = app.watch_chat(&other).await_rows(|_| true);
    assert!(
        theirs.iter().all(|row| row["_tag"] != "card"),
        "another chat holds a card: {theirs:?}"
    );
    assert!(
        place("s1-not-a-chat", "notes/pinned", None, "Nowhere").is_some(),
        "chat place from a session that is no chat was not refused"
    );
    let guide: String = cli.run_in(&chat, "module guide", json!({}));
    assert!(
        guide.contains("attn chat place"),
        "the module guide does not teach attn chat place"
    );
    app.set("chat_agents_enabled", "false");
    let off = place(&chat, "notes/pinned", None, "Off");
    assert!(
        off.as_deref()
            .is_some_and(|e| e.contains("chat_agents_enabled")),
        "chat place with chats off answered {off:?}"
    );
}
