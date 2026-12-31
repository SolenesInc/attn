use attn_protocol::{ChatSlashCommand, ChatState};
use attn_testworld::{AGY, App, CLAUDE, CODEX, OPENCODE, PI, World};

const OPUS: &str = "claude-opus-fake";
const SONNET: &str = "claude-sonnet-fake";
const HAIKU: &str = "claude-haiku-fake";

fn command_summaries(state: &ChatState) -> Vec<(String, String)> {
    state
        .commands
        .as_deref()
        .unwrap_or_default()
        .iter()
        .map(|cmd: &ChatSlashCommand| {
            (
                cmd.name.clone(),
                cmd.hint.as_deref().unwrap_or_default().to_string(),
            )
        })
        .collect()
}

fn refused_message(
    app: &App,
    chat: &str,
    text: &str,
    pictures: Vec<String>,
    place: Option<i64>,
) -> String {
    let reply = app.try_say_with(chat, text, |m| {
        if !pictures.is_empty() {
            m.pictures = Some(pictures);
        }
        m.place = place;
    });
    assert!(!reply.success, "expected {text:?} to be refused");
    let failure = reply.failure.unwrap();
    failure.details.unwrap_or(failure.text)
}

#[test]
fn chat_state_commands_reflect_harness_capabilities_and_deduplicate_builtins() {
    let mut w = World::with_attnx_providers_beside(&[CLAUDE, CODEX, AGY, OPENCODE]);
    let app = w.app();

    let claude = w.claude_chat(&app, OPUS);
    let mut claude_screen = app.watch_chat(&claude);
    let initial = claude_screen.await_state(|s| s.commands.is_some());
    let initial_cmds = command_summaries(&initial);
    assert!(initial_cmds.len() >= 3, "{initial_cmds:?}");
    assert_eq!(
        &initial_cmds[..3],
        &[
            ("compact".into(), "".into()),
            ("effort".into(), "[low|medium|high|max]".into()),
            ("model".into(), "[id]".into()),
        ]
    );

    app.say_to_chat(&claude, "hello");
    claude_screen.await_row(|row| row["text"] == "done: hello");
    let after_init = claude_screen.await_state(|s| {
        s.status == attn_protocol::ChatStatus::Idle
            && s.commands
                .as_deref()
                .is_some_and(|cmds| cmds.iter().any(|c| c.name == "clear"))
    });
    assert_eq!(
        command_summaries(&after_init),
        vec![
            ("compact".into(), "".into()),
            ("effort".into(), "[low|medium|high|max]".into()),
            ("model".into(), "[id]".into()),
            ("clear".into(), "[name]".into()),
        ]
    );

    app.say_to_chat(&claude, &format!("/model {SONNET}"));
    let on_sonnet = claude_screen
        .await_state(|s| s.model.as_ref().and_then(|m| m.model.as_deref()) == Some(SONNET));
    assert_eq!(
        command_summaries(&on_sonnet),
        vec![
            ("compact".into(), "".into()),
            ("effort".into(), "[medium|high]".into()),
            ("model".into(), "[id]".into()),
            ("clear".into(), "[name]".into()),
        ]
    );

    app.say_to_chat(&claude, &format!("/model {HAIKU}"));
    let on_haiku = claude_screen
        .await_state(|s| s.model.as_ref().and_then(|m| m.model.as_deref()) == Some(HAIKU));
    assert_eq!(
        command_summaries(&on_haiku),
        vec![
            ("compact".into(), "".into()),
            ("model".into(), "[id]".into()),
            ("clear".into(), "[name]".into()),
        ]
    );

    let codex = w.codex_chat(&app);
    let codex_cmds = command_summaries(&app.chat_state(&codex));
    assert_eq!(codex_cmds.len(), 3, "{codex_cmds:?}");
    assert_eq!(codex_cmds[0], ("compact".into(), "".into()));
    assert_eq!(codex_cmds[1].0, "effort");
    assert!(codex_cmds[1].1.contains("low"), "{codex_cmds:?}");
    assert_eq!(codex_cmds[2], ("model".into(), "[id]".into()));

    let agy = w.agy_chat(&app);
    let agy_cmds = command_summaries(&app.chat_state(&agy));
    assert_eq!(agy_cmds.len(), 3, "{agy_cmds:?}");
    assert_eq!(agy_cmds[0], ("compact".into(), "".into()));
    assert_eq!(agy_cmds[1].0, "effort");
    assert!(agy_cmds[1].1.contains("low"), "{agy_cmds:?}");
    assert_eq!(agy_cmds[2], ("model".into(), "[id]".into()));

    let opencode = w.opencode_chat(&app);
    assert_eq!(
        command_summaries(&app.chat_state(&opencode)),
        vec![
            ("compact".into(), "".into()),
            ("model".into(), "[id]".into()),
        ]
    );

    app.set("attnx_chat_enabled", "true");
    app.set("attnx.opencode_key", "sk-opencode");
    w.await_attnx_refreshed_with("OPENCODE_API_KEY=sk-opencode");
    w.settle();
    let attnx = w.spawn(&app, "attnx", &w.path("shop"), |m| {
        m.kind = Some(attn_protocol::SessionKind::Chat);
        m.model = Some("opencode-go/deepseek-v4.1-flash".into());
    });
    let mut attnx_screen = app.watch_chat(&attnx);
    app.await_session(&attnx, |s| s.state == attn_protocol::SessionState::Idle);
    let attnx_initial = attnx_screen.await_state(|s| {
        s.commands
            .as_deref()
            .is_some_and(|cmds| cmds.iter().any(|c| c.name == "review"))
    });
    assert_eq!(
        command_summaries(&attnx_initial),
        vec![
            ("compact".into(), "".into()),
            ("effort".into(), "[low|medium|high]".into()),
            ("model".into(), "[id]".into()),
            ("review".into(), "".into()),
        ]
    );
    app.set("attnx.opencode_key", "sk-opencode-refreshed");
    w.await_attnx_refreshed_with("OPENCODE_API_KEY=sk-opencode-refreshed");
    w.settle();
    assert_eq!(
        command_summaries(&app.chat_state(&attnx)),
        vec![
            ("compact".into(), "".into()),
            ("effort".into(), "[low|medium|high]".into()),
            ("model".into(), "[id]".into()),
            ("review".into(), "".into()),
        ]
    );
}

#[test]
fn attnx_skills_populate_update_clear_and_reset_on_harness_switch() {
    let mut w = World::with_attnx_providers_beside(&[CODEX]);
    w.attnx_lists_skills(&serde_json::json!([
        {"name": " /verify-harness ", "description": " Verify the harness contract "},
        {"name": "", "description": "ignored"},
        {"name": " / ", "description": "also ignored"},
        {"name": "deploy"},
    ]));
    let app = w.app();

    let attnx = w.attnx_chat(&app);
    let mut screen = app.watch_chat(&attnx);
    let skill_entries = |state: &ChatState| -> Vec<(String, String, String, String)> {
        state
            .commands
            .as_deref()
            .unwrap_or_default()
            .iter()
            .filter(|cmd| cmd.kind == Some(attn_protocol::ChatSlashCommandKind::Skill))
            .map(|cmd| {
                (
                    cmd.name.clone(),
                    cmd.kind
                        .as_ref()
                        .map(|k| k.as_str().to_owned())
                        .unwrap_or_default(),
                    cmd.description.clone().unwrap_or_default(),
                    cmd.hint.clone().unwrap_or_default(),
                )
            })
            .collect()
    };

    let initial = screen.await_state(|s| {
        s.commands
            .as_deref()
            .is_some_and(|cmds| cmds.iter().any(|c| c.name == "verify-harness"))
    });
    assert_eq!(
        &command_summaries(&initial)[..3],
        &[
            ("compact".into(), "".into()),
            ("effort".into(), "[low|medium|high]".into()),
            ("model".into(), "[id]".into()),
        ]
    );
    assert_eq!(
        skill_entries(&initial),
        vec![
            (
                "verify-harness".into(),
                "skill".into(),
                "Verify the harness contract".into(),
                "".into(),
            ),
            ("deploy".into(), "skill".into(), "".into(), "".into()),
        ]
    );

    w.attnx_lists_skills(&serde_json::json!([
        {"name": "verify-harness", "description": "Verify the harness contract"},
        {"name": "land-on-main", "description": "Land on main"},
    ]));
    app.say_to_chat(&attnx, "/effort high");
    let updated = screen.await_state(|s| {
        s.commands
            .as_deref()
            .is_some_and(|cmds| cmds.iter().any(|c| c.name == "land-on-main"))
    });
    assert_eq!(
        skill_entries(&updated),
        vec![
            (
                "verify-harness".into(),
                "skill".into(),
                "Verify the harness contract".into(),
                "".into(),
            ),
            (
                "land-on-main".into(),
                "skill".into(),
                "Land on main".into(),
                "".into(),
            ),
        ]
    );

    app.say_to_chat(&attnx, "hello");
    screen.await_row(|row| {
        row["_tag"] == "assistant"
            && row["text"]
                .as_str()
                .is_some_and(|text| text.contains("you said: hello"))
    });
    let after_same = screen.await_state(|s| s.status == attn_protocol::ChatStatus::Idle);
    assert_eq!(skill_entries(&after_same), skill_entries(&updated));

    w.attnx_lists_skills(&serde_json::json!([]));
    app.say_to_chat(&attnx, "/effort low");
    let cleared = screen.await_state(|s| {
        s.model.as_ref().and_then(|m| m.effort.as_deref()) == Some("low")
            && skill_entries(s).is_empty()
    });
    assert_eq!(
        command_summaries(&cleared),
        vec![
            ("compact".into(), "".into()),
            ("effort".into(), "[low|medium|high]".into()),
            ("model".into(), "[id]".into()),
        ]
    );

    w.attnx_lists_skills(&serde_json::json!([
        {"name": "review", "description": "Review a change"},
    ]));
    app.say_to_chat(&attnx, "/effort high");
    screen.await_state(|s| {
        s.commands
            .as_deref()
            .is_some_and(|cmds| cmds.iter().any(|c| c.name == "review"))
    });

    app.pick_for_chat(&attnx, CODEX, "gpt-6.2-astra");
    let switched = screen.await_state(|s| {
        s.model.as_ref().map(|m| m.harness.as_str()) == Some(CODEX) && skill_entries(s).is_empty()
    });
    let switched_names: Vec<_> = switched
        .commands
        .as_deref()
        .unwrap_or_default()
        .iter()
        .map(|cmd| cmd.name.as_str())
        .collect();
    assert_eq!(switched_names, vec!["compact", "effort", "model"]);
}

#[test]
fn effort_and_model_slash_commands_switch_validate_and_refuse_without_llm_turns() {
    let mut w = World::with_attnx_providers_beside(&[CLAUDE, CODEX, OPENCODE]);
    let app = w.app();

    let claude = w.claude_chat(&app, OPUS);
    let mut claude_screen = app.watch_chat(&claude);
    claude_screen.await_state(|s| s.commands.is_some());

    let bare_effort = app.refused_words(&claude, "/effort");
    assert!(
        bare_effort.contains("Current effort: default")
            && bare_effort.contains("Use /effort <level>")
            && bare_effort.contains("low, medium, high, max"),
        "{bare_effort}"
    );
    let bare_model = app.refused_words(&claude, "/model");
    assert!(
        bare_model.contains(OPUS) && bare_model.contains("Use /model <id>."),
        "{bare_model}"
    );
    assert_eq!(w.chat_turns(), 0);

    app.say_to_chat(&claude, "/effort HIGH");
    let at_high = claude_screen
        .await_state(|s| s.model.as_ref().and_then(|m| m.effort.as_deref()) == Some("high"));
    assert_eq!(
        at_high.model.as_ref().and_then(|m| m.model.as_deref()),
        Some(OPUS)
    );
    assert_eq!(w.chat_turns(), 0);

    let bare_effort_after = app.refused_words(&claude, "/effort");
    assert!(
        bare_effort_after.contains("Current effort: high"),
        "{bare_effort_after}"
    );

    let invalid_effort = app.refused_words(&claude, "/effort bogus");
    assert!(
        invalid_effort.contains("invalid effort")
            && invalid_effort.contains("low, medium, high, max"),
        "{invalid_effort}"
    );
    for bad in ["/effort low extra", "/effort low\nextra"] {
        let refused = app.refused_words(&claude, bad);
        assert!(refused.contains("Use /effort <level>."), "{bad}: {refused}");
    }
    let with_pic = refused_message(&app, &claude, "/effort low", vec!["p1".into()], None);
    assert!(with_pic.contains("/effort takes no pictures"), "{with_pic}");
    let with_place = refused_message(&app, &claude, "/effort low", vec![], Some(0));
    assert!(
        with_place.contains("/effort goes on only from where the chat is"),
        "{with_place}"
    );
    assert_eq!(
        app.chat_state(&claude)
            .model
            .as_ref()
            .and_then(|m| m.effort.as_deref()),
        Some("high")
    );
    assert_eq!(w.chat_turns(), 0);

    app.say_to_chat(&claude, &format!("/model {SONNET}"));
    let kept = claude_screen
        .await_state(|s| s.model.as_ref().and_then(|m| m.model.as_deref()) == Some(SONNET));
    assert_eq!(
        kept.model.as_ref().and_then(|m| m.effort.as_deref()),
        Some("high")
    );
    assert_eq!(w.chat_turns(), 0);

    app.say_to_chat(&claude, &format!("/model {OPUS}"));
    claude_screen.await_state(|s| s.model.as_ref().and_then(|m| m.model.as_deref()) == Some(OPUS));
    app.say_to_chat(&claude, "/effort max");
    claude_screen
        .await_state(|s| s.model.as_ref().and_then(|m| m.effort.as_deref()) == Some("max"));
    app.say_to_chat(&claude, &format!("/model {SONNET}"));
    let cleared_effort = claude_screen
        .await_state(|s| s.model.as_ref().and_then(|m| m.model.as_deref()) == Some(SONNET));
    assert_eq!(
        cleared_effort
            .model
            .as_ref()
            .and_then(|m| m.effort.as_deref()),
        None
    );

    app.say_to_chat(&claude, "/effort high");
    claude_screen
        .await_state(|s| s.model.as_ref().and_then(|m| m.effort.as_deref()) == Some("high"));
    app.say_to_chat(&claude, &format!("/model {HAIKU}"));
    let haiku_state = claude_screen
        .await_state(|s| s.model.as_ref().and_then(|m| m.model.as_deref()) == Some(HAIKU));
    assert_eq!(
        haiku_state.model.as_ref().and_then(|m| m.effort.as_deref()),
        None
    );
    let haiku_effort = app.refused_words(&claude, "/effort low");
    assert!(
        haiku_effort.contains("does not support reasoning effort"),
        "{haiku_effort}"
    );
    let haiku_bare = app.refused_words(&claude, "/effort");
    assert!(
        haiku_bare.contains("not configurable") && haiku_bare.contains(HAIKU),
        "{haiku_bare}"
    );

    let invalid_model = app.refused_words(&claude, "/model nonexistent-model");
    assert!(
        invalid_model.contains("nonexistent-model"),
        "{invalid_model}"
    );
    for bad in ["/model a b", "/model a\nb"] {
        let refused = app.refused_words(&claude, bad);
        assert!(refused.contains("Use /model <id>."), "{bad}: {refused}");
    }
    let model_pic = refused_message(
        &app,
        &claude,
        &format!("/model {OPUS}"),
        vec!["p1".into()],
        None,
    );
    assert!(
        model_pic.contains("/model takes no pictures"),
        "{model_pic}"
    );
    let model_place = refused_message(&app, &claude, &format!("/model {OPUS}"), vec![], Some(0));
    assert!(
        model_place.contains("/model goes on only from where the chat is"),
        "{model_place}"
    );
    assert_eq!(
        app.chat_state(&claude)
            .model
            .as_ref()
            .and_then(|m| m.model.as_deref()),
        Some(HAIKU)
    );
    assert_eq!(w.chat_turns(), 0);

    let opencode = w.opencode_chat(&app);
    let oc_effort = app.refused_words(&opencode, "/effort high");
    assert!(
        oc_effort.contains("does not support reasoning effort"),
        "{oc_effort}"
    );
    let oc_bare = app.refused_words(&opencode, "/effort");
    assert!(
        oc_bare.contains("does not support reasoning effort"),
        "{oc_bare}"
    );
    assert_eq!(w.chat_prompts(), 0);

    let codex = w.codex_chat(&app);
    let mut codex_screen = app.watch_chat(&codex);
    app.say_to_chat(&codex, "/effort HIGH");
    codex_screen
        .await_state(|s| s.model.as_ref().and_then(|m| m.effort.as_deref()) == Some("high"));
    assert_eq!(w.chat_prompts(), 0);
    app.say_to_chat(&codex, "model");
    codex_screen.await_row(|row| {
        row["_tag"] == "assistant"
            && row["text"]
                .as_str()
                .is_some_and(|text| text.ends_with(" at high"))
    });
    codex_screen.await_state(|s| s.status == attn_protocol::ChatStatus::Idle);

    let prompts_before_attnx = w.chat_prompts();
    let attnx = w.attnx_chat(&app);
    let mut attnx_screen = app.watch_chat(&attnx);
    app.say_to_chat(&attnx, "/effort LOW");
    attnx_screen.await_state(|s| s.model.as_ref().and_then(|m| m.effort.as_deref()) == Some("low"));
    assert_eq!(w.chat_prompts(), prompts_before_attnx);
    app.say_to_chat(&attnx, "model");
    attnx_screen.await_row(|row| {
        row["_tag"] == "assistant"
            && row["text"]
                .as_str()
                .is_some_and(|text| text.ends_with(" at low"))
    });
    attnx_screen.await_state(|s| s.status == attn_protocol::ChatStatus::Idle);

    app.say_to_chat(&attnx, "/compact focus on tests");
    attnx_screen.await_row(|row| {
        row["_tag"] == "assistant"
            && row["text"]
                .as_str()
                .is_some_and(|text| text.contains("/compact focus on tests"))
    });
}

#[test]
fn cleared_effort_does_not_fall_back_to_applied_and_unverified_levels_are_refused() {
    let mut w = World::new(&[CLAUDE]);
    w.claude_lists_json(&serde_json::json!([
        {"value": "opus", "resolvedModel": OPUS, "supportsEffort": true, "supportedEffortLevels": ["low", "medium", "high", "max"]},
        {"value": "sonnet", "resolvedModel": SONNET, "supportsEffort": true, "supportedEffortLevels": ["medium", "high"]},
        {"value": "mystery", "resolvedModel": "claude-mystery-fake", "supportsEffort": true}
    ]));
    let app = w.app();

    let claude = w.claude_chat(&app, OPUS);
    let mut screen = app.watch_chat(&claude);
    app.say_to_chat(&claude, "/effort max");
    screen.await_state(|s| s.model.as_ref().and_then(|m| m.effort.as_deref()) == Some("max"));

    app.say_to_chat(&claude, "hello");
    screen.await_row(|row| row["text"] == "done: hello");
    screen.await_state(|s| s.status == attn_protocol::ChatStatus::Idle);

    app.say_to_chat(&claude, &format!("/model {SONNET}"));
    let on_sonnet =
        screen.await_state(|s| s.model.as_ref().and_then(|m| m.model.as_deref()) == Some(SONNET));
    assert_eq!(
        on_sonnet.model.as_ref().and_then(|m| m.effort.as_deref()),
        None,
        "switching to a model that does not support max must clear visible effort instead of falling back to applied effort"
    );
    let bare = app.refused_words(&claude, "/effort");
    assert!(bare.contains("Current effort: default"), "{bare}");

    app.say_to_chat(&claude, "/effort high");
    screen.await_state(|s| s.model.as_ref().and_then(|m| m.effort.as_deref()) == Some("high"));

    app.say_to_chat(&claude, "/model claude-mystery-fake");
    let on_mystery = screen.await_state(|s| {
        s.model.as_ref().and_then(|m| m.model.as_deref()) == Some("claude-mystery-fake")
    });
    assert_eq!(
        on_mystery.model.as_ref().and_then(|m| m.effort.as_deref()),
        None,
        "switching to a model with empty effort_levels must clear effort"
    );

    let refused = app.refused_words(&claude, "/effort high");
    assert!(
        refused.contains("unavailable"),
        "picked effort on a model with empty effort_levels must refuse: {refused}"
    );
    assert_eq!(
        app.chat_state(&claude)
            .model
            .as_ref()
            .and_then(|m| m.effort.as_deref()),
        None
    );
}

#[test]
fn pi_acp_projects_slash_commands_and_clears_them_on_harness_switch() {
    let mut w = World::new(&[PI, CODEX]);
    let app = w.app();
    let chat = w.pi_chat(&app);
    app.say_to_chat(&chat, "hello");
    let mut screen = app.watch_chat(&chat);
    let got = screen.await_state(|st| {
        st.commands
            .as_deref()
            .is_some_and(|cmds| cmds.iter().any(|c| c.name == "autocompact"))
    });
    let commands = got.commands.as_deref().unwrap_or_default();
    assert!(
        commands.iter().any(|c| {
            c.name == "autocompact"
                && c.kind == Some(attn_protocol::ChatSlashCommandKind::Command)
                && c.hint.as_deref().is_some_and(|h| !h.is_empty())
        }),
        "Pi ACP commands = {commands:?}, want autocompact as Pi's own command with hint"
    );
    let compacts: Vec<_> = commands.iter().filter(|c| c.name == "compact").collect();
    assert_eq!(
        compacts.len(),
        1,
        "Pi ACP commands contain {} compact entries, want 1: {commands:?}",
        compacts.len()
    );
    assert!(
        compacts[0].hint.as_deref().unwrap_or_default().is_empty(),
        "compact command on Pi = {:?}, want attn builtin without harness hint",
        compacts[0]
    );
    screen.await_state(|st| st.status == attn_protocol::ChatStatus::Idle);

    app.pick_for_chat(&chat, CODEX, "gpt-6.2-astra");
    let cleared = screen.await_state(|st| {
        st.model.as_ref().is_some_and(|m| m.harness == CODEX)
            && !st
                .commands
                .as_deref()
                .is_some_and(|cmds| cmds.iter().any(|c| c.name == "autocompact"))
    });
    let names: Vec<_> = cleared
        .commands
        .as_deref()
        .unwrap_or_default()
        .iter()
        .map(|c| c.name.as_str())
        .collect();
    assert_eq!(names, ["compact", "effort", "model"]);
}
