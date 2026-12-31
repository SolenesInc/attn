use attn_protocol::{
    HarnessModelsChangedMessage, HarnessModelsMessage, HarnessModelsResultMessage, Profile,
    ProfileActionResultMessage, ProfileCreateMessage, ProfileSelectMessage, SessionKind,
    SessionState,
};
use attn_testworld::{App, CLAUDE, CODEX, World};
use serde_json::{Value, json};
use uuid::Uuid;

const OPUS: &str = "claude-opus-fake";
const SONNET: &str = "claude-sonnet-fake";

fn create_profile(app: &App, name: &str) -> Profile {
    let req = ProfileCreateMessage {
        name: name.into(),
        request_id: Uuid::new_v4().to_string(),
        ..ProfileCreateMessage::new()
    };
    let created = app.request(
        &req,
        "profile_action_result",
        |r: &ProfileActionResultMessage| r.request_id == req.request_id,
    );
    assert!(created.success, "{created:?}");
    created.profile.expect("created profile")
}

fn select_profile(app: &App, profile_id: &str) {
    let req = ProfileSelectMessage {
        profile_id: profile_id.into(),
        request_id: Uuid::new_v4().to_string(),
        ..ProfileSelectMessage::new()
    };
    let selected = app.request(
        &req,
        "profile_action_result",
        |r: &ProfileActionResultMessage| r.request_id == req.request_id,
    );
    assert!(selected.success, "{selected:?}");
}

#[test]
fn a_phone_reads_a_chats_models_and_moves_the_chat_to_another_agent() {
    let mut w = World::with_cloud(&[CLAUDE, CODEX]);
    let app = w.app();
    let chat = w.claude_chat(&app, SONNET);
    let phone = w.phone(&app);

    let initial = phone.request(
        &json!({
            "cmd": "chat_models",
            "request_id": "models-initial",
            "session_id": &chat,
        }),
        "chat_models_result",
        "models-initial",
    );
    assert!(initial.get("error").is_none(), "initial error: {initial}");
    assert_eq!(initial["agent"], CLAUDE);
    assert_eq!(initial["status"], "ready");
    assert!(
        initial["machine"]
            .as_str()
            .is_some_and(|name| !name.is_empty()),
        "machine missing: {initial}"
    );
    let agents = initial["agents"].as_array().expect("agents list");
    for expected in [CLAUDE, CODEX] {
        let entry = agents
            .iter()
            .find(|agent| agent["id"] == expected)
            .unwrap_or_else(|| panic!("expected agent {expected} in {initial}"));
        assert!(
            entry["name"].as_str().is_some_and(|name| !name.is_empty()),
            "{entry}"
        );
        assert!(
            entry["logo"].as_str().is_some_and(|hash| !hash.is_empty()),
            "{entry}"
        );
    }
    let claude_groups = initial["groups"].as_array().expect("claude groups");
    assert_eq!(claude_groups.len(), 1, "{initial}");
    assert!(claude_groups[0].get("name").is_none(), "{initial}");
    let claude_models = claude_groups[0]["models"]
        .as_array()
        .expect("claude models");
    assert!(
        claude_models.iter().any(|model| model["id"] == SONNET),
        "{initial}"
    );

    let codex_reply = phone.request(
        &json!({
            "cmd": "chat_models",
            "request_id": "models-codex",
            "session_id": &chat,
            "agent": CODEX,
        }),
        "chat_models_result",
        "models-codex",
    );
    assert!(codex_reply.get("error").is_none(), "{codex_reply}");
    assert_eq!(codex_reply["agent"], CODEX);
    assert_eq!(codex_reply["status"], "ready");
    let codex_models = codex_reply["groups"][0]["models"]
        .as_array()
        .expect("codex models");
    let picked = codex_models
        .iter()
        .find(|model| {
            model["efforts"]
                .as_array()
                .is_some_and(|efforts| efforts.iter().any(|e| e == "high"))
        })
        .unwrap_or_else(|| panic!("expected codex model with high effort in {codex_reply}"));
    let picked_id = picked["id"].as_str().expect("model id").to_string();

    let switched = phone.request(
        &json!({
            "cmd": "chat_model",
            "request_id": "pick-codex",
            "session_id": &chat,
            "agent": CODEX,
            "model": &picked_id,
            "effort": "high",
        }),
        "chat_result",
        "pick-codex",
    );
    assert!(switched.get("error").is_none(), "{switched}");

    let mut screen = app.watch_chat(&chat);
    screen.await_state(|state| {
        state.model.as_ref().is_some_and(|model| {
            model.harness == CODEX
                && model.model.as_deref() == Some(picked_id.as_str())
                && model.effort.as_deref() == Some("high")
        })
    });

    app.say_to_chat(&chat, "model");
    screen.await_row(|row| {
        row["_tag"] == "assistant" && row["text"] == format!("on {picked_id} at high")
    });
    screen.await_state(|state| state.status == attn_protocol::ChatStatus::Idle);

    // Renewal (F3): updating Claude's catalog causes the next phone read to renew in the background.
    let fresh_model = "claude-renewed-fake";
    w.claude_lists_json(&json!([
        {"value": "sonnet", "resolvedModel": SONNET, "displayName": "Sonnet Fake", "supportsEffort": true, "supportedEffortLevels": ["medium", "high"]},
        {"value": "renewed", "resolvedModel": fresh_model, "displayName": "Renewed Fake", "supportsEffort": false}
    ]));
    let stale = phone.request(
        &json!({
            "cmd": "chat_models",
            "request_id": "models-claude-stale",
            "session_id": &chat,
            "agent": CLAUDE,
        }),
        "chat_models_result",
        "models-claude-stale",
    );
    assert!(stale.get("error").is_none(), "{stale}");
    app.await_event(
        "harness_models_changed",
        |changed: &HarnessModelsChangedMessage| {
            changed.harness == CLAUDE && changed.kind == SessionKind::Chat
        },
    );
    let renewed = phone.request(
        &json!({
            "cmd": "chat_models",
            "request_id": "models-claude-renewed",
            "session_id": &chat,
            "agent": CLAUDE,
        }),
        "chat_models_result",
        "models-claude-renewed",
    );
    assert!(renewed.get("error").is_none(), "{renewed}");
    let renewed_models = renewed["groups"][0]["models"]
        .as_array()
        .expect("renewed models");
    assert!(
        renewed_models
            .iter()
            .any(|model| model["id"] == fresh_model),
        "expected {fresh_model} after background renewal: {renewed}"
    );
}

#[test]
fn a_phone_changes_only_the_effort_of_a_chat_whose_model_is_no_longer_listed() {
    let mut w = World::with_cloud(&[CLAUDE]);
    let app = w.app();
    let chat = w.claude_chat(&app, OPUS);
    let phone = w.phone(&app);
    let mut screen = app.watch_chat(&chat);

    let set_effort = phone.request(
        &json!({
            "cmd": "chat_model",
            "request_id": "effort-high",
            "session_id": &chat,
            "model": "",
            "effort": "high",
        }),
        "chat_result",
        "effort-high",
    );
    assert!(set_effort.get("error").is_none(), "{set_effort}");
    screen.await_state(|state| {
        state.model.as_ref().is_some_and(|model| {
            model.harness == CLAUDE
                && model.model.as_deref() == Some(OPUS)
                && model.effort.as_deref() == Some("high")
        })
    });

    // Retire OPUS from Claude's catalog so the chat runs an unlisted model.
    w.claude_lists_json(&json!([
        {"value": "sonnet", "resolvedModel": SONNET, "displayName": "Sonnet Fake", "supportsEffort": true, "supportedEffortLevels": ["medium", "high"]}
    ]));
    let refreshed: HarnessModelsResultMessage = app.request(
        &HarnessModelsMessage {
            request_id: "refresh-claude".into(),
            harness: CLAUDE.into(),
            kind: SessionKind::Chat,
            refresh: Some(true),
            ..HarnessModelsMessage::new()
        },
        "harness_models_result",
        |reply: &HarnessModelsResultMessage| reply.request_id == "refresh-claude",
    );
    assert!(refreshed.success, "{:?}", refreshed.error);
    assert!(
        !refreshed.models.iter().any(|model| model.id == OPUS),
        "OPUS should no longer be listed: {:?}",
        refreshed.models
    );

    // Changing only effort (empty model, omitted agent) keeps the unlisted model.
    let cleared = phone.request(
        &json!({
            "cmd": "chat_model",
            "request_id": "effort-default-unlisted",
            "session_id": &chat,
            "model": "",
        }),
        "chat_result",
        "effort-default-unlisted",
    );
    assert!(cleared.get("error").is_none(), "{cleared}");
    screen.await_state(|state| {
        state.model.as_ref().is_some_and(|model| {
            model.harness == CLAUDE
                && model.model.as_deref() == Some(OPUS)
                && model.effort.is_none()
        })
    });

    // Picking a different unlisted model is still refused.
    let refused = phone.request(
        &json!({
            "cmd": "chat_model",
            "request_id": "pick-bogus",
            "session_id": &chat,
            "model": "claude-never-existed",
        }),
        "chat_result",
        "pick-bogus",
    );
    assert!(
        refused["error"].as_str().is_some_and(|err| !err.is_empty()),
        "expected refusal for unlisted model: {refused}"
    );
}

#[test]
fn a_phone_reads_and_changes_no_chat_of_another_profile() {
    let mut w = World::with_cloud(&[CLAUDE, CODEX]);
    let app = w.app();
    let other = create_profile(&app, "Other");
    let other_app = w.app();
    select_profile(&other_app, &other.id);

    let other_chat = w.claude_chat(&other_app, SONNET);
    let phone = w.phone(&app);

    let models = phone.request(
        &json!({
            "cmd": "chat_models",
            "request_id": "cross-profile-models",
            "session_id": &other_chat,
        }),
        "chat_models_result",
        "cross-profile-models",
    );
    assert!(
        models["error"].as_str().is_some_and(|err| !err.is_empty()),
        "expected refusal reading another profile's chat: {models}"
    );
    assert!(models.get("groups").is_none(), "{models}");
    assert!(models.get("agents").is_none(), "{models}");

    let picked = phone.request(
        &json!({
            "cmd": "chat_model",
            "request_id": "cross-profile-pick",
            "session_id": &other_chat,
            "agent": CODEX,
            "model": "gpt-6.2-astra",
        }),
        "chat_result",
        "cross-profile-pick",
    );
    assert!(
        picked["error"].as_str().is_some_and(|err| !err.is_empty()),
        "expected refusal changing another profile's chat: {picked}"
    );

    let state = other_app.chat_state(&other_chat);
    let current = state.model.expect("chat model");
    assert_eq!(current.harness, CLAUDE);
    assert_eq!(current.model.as_deref(), Some(SONNET));
}

#[test]
fn a_phone_reads_the_models_of_the_machine_that_a_chat_runs_on() {
    let mut home = World::with_cloud(&[CLAUDE]);
    let outpost = World::new(&[CODEX]);
    let app = home.app();
    let paired = home.pair_outpost(&app, "studio", &outpost);

    let remote_chat = home.spawn(&app, CODEX, &outpost.path("shop"), |m| {
        m.host = Some(paired.id.clone());
        m.kind = Some(SessionKind::Chat);
    });
    app.await_session(&remote_chat, |s| s.state == SessionState::Idle);

    let phone = home.phone(&app);
    let reply = phone.request(
        &json!({
            "cmd": "chat_models",
            "request_id": "outpost-models",
            "session_id": &remote_chat,
        }),
        "chat_models_result",
        "outpost-models",
    );
    assert!(reply.get("error").is_none(), "{reply}");
    assert_eq!(reply["machine"], "studio");
    assert_eq!(reply["agent"], CODEX);
    assert_eq!(reply["status"], "ready");

    let agents = reply["agents"].as_array().expect("outpost agents");
    assert!(
        agents.iter().any(|agent| agent["id"] == CODEX),
        "expected outpost agent {CODEX} in {reply}"
    );
    assert!(
        !agents.iter().any(|agent| agent["id"] == CLAUDE),
        "home-only agent {CLAUDE} must not appear for an outpost chat: {reply}"
    );
    let models = reply["groups"][0]["models"]
        .as_array()
        .expect("outpost codex models");
    assert!(!models.is_empty(), "{reply}");

    let next_model = models
        .last()
        .and_then(|model| model["id"].as_str())
        .expect("model id")
        .to_string();
    let switched = phone.request(
        &json!({
            "cmd": "chat_model",
            "request_id": "outpost-pick",
            "session_id": &remote_chat,
            "model": &next_model,
        }),
        "chat_result",
        "outpost-pick",
    );
    assert!(switched.get("error").is_none(), "{switched}");

    let mut screen = app.watch_chat(&remote_chat);
    screen.await_state(|state| {
        state
            .model
            .as_ref()
            .is_some_and(|model| model.model.as_deref() == Some(next_model.as_str()))
    });
}

#[test]
fn a_phone_reads_attnx_payer_groups_and_unusable_connections() {
    let mut w = World::with_cloud_and_attnx_providers();
    let app = w.app();
    app.set("attnx_chat_enabled", "true");
    app.set("attnx.opencode_key", "sk-opencode");
    w.await_attnx_refreshed_with("OPENCODE_API_KEY=sk-opencode");
    w.settle();

    let chat = w.spawn(&app, "attnx", &w.path("shop"), |m| {
        m.kind = Some(SessionKind::Chat);
        m.model = Some("opencode-go/deepseek-v4.1-flash".into());
    });
    app.await_session(&chat, |s| s.state == SessionState::Idle);

    let phone = w.phone(&app);
    let reply = phone.request(
        &json!({
            "cmd": "chat_models",
            "request_id": "attnx-models",
            "session_id": &chat,
        }),
        "chat_models_result",
        "attnx-models",
    );
    assert!(reply.get("error").is_none(), "{reply}");
    assert_eq!(reply["agent"], "attnx");
    assert_eq!(reply["status"], "ready");

    let groups = reply["groups"].as_array().expect("attnx groups");
    let group = |name: &str| -> &Value {
        groups
            .iter()
            .find(|g| g["name"] == name)
            .unwrap_or_else(|| panic!("expected group {name:?} in {reply}"))
    };

    let anthropic = group("Anthropic");
    assert_eq!(anthropic["unusable"], "No key. Add it on your computer.");
    assert_eq!(anthropic["models"], json!([]));

    let go = group("OpenCode Go");
    assert!(go.get("unusable").is_none(), "{go}");
    assert!(
        go["models"].as_array().is_some_and(|models| models
            .iter()
            .any(|m| m["id"] == "opencode-go/deepseek-v4.1-flash")),
        "{go}"
    );

    let opencode = group("OpenCode");
    assert_eq!(opencode["detail"], "$ in / out per million");
    assert!(
        opencode["models"]
            .as_array()
            .is_some_and(|models| !models.is_empty()),
        "{opencode}"
    );
}
