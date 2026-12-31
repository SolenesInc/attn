//! A chat's provider set up in the model picker: a chat whose provider is not ready opens the
//! picker on the provider's setup, as a new chat and on Send or Continue, with the composer's
//! words kept. The setup signs in, in a shell on the chat's machine, or downloads the provider,
//! and lands on the provider's models.

use attn_app::{Action, Binding, Keymap};
use attn_protocol::{
    AttachResultMessage, ChatInstall, ChatInstallResultMessage, ChatProvider,
    ChatProvidersResultMessage, ChatSignIn, ChatSignInPlace, ChatSignInResultMessage, Desktop,
    OutpostInfo, OutpostsUpdatedMessage, Profile, ProfileArrangementChangedMessage, ProfileID,
    Session, SessionRegisteredMessage, SessionStateChangedMessage, SettingsUpdatedMessage,
    TerminalBinding, TerminalBindingsUpdatedMessage,
};
use attn_testkit::{Daemon, Target, World, key_event, message};
use rune::Key;
use serde_json::{Value, json};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;

use super::chat_tile::{
    change, chat_session, draft_saves, emit, idle, press, rows, start_as, timeline,
};
use crate::wire::terminal::output_frame_to;
use crate::wire::terminal_blocks::ran;

const CARD: &str = "settings.route-picker.setup";
const FILTER: &str = "settings.route-picker.filter";
const COMPOSER: &str = "tile.c.chat.composer";
const SHELL: &str = "sess-sign-in";

fn part(name: &str) -> String {
    format!("{CARD}.{name}")
}

fn script(status: &str) -> ChatProvider {
    ChatProvider {
        id: "script".into(),
        name: "Script".into(),
        kind: "script".into(),
        status: attn_protocol::ChatProviderStatus::from_wire(status),
        sign_in: vec!["terminal".into()],
        ..ChatProvider::default()
    }
}

fn account_of(id: &str, name: &str, status: &str) -> ChatProvider {
    ChatProvider {
        id: id.into(),
        name: name.into(),
        kind: id.into(),
        ..script(status)
    }
}

fn listed(provider: ChatProvider) -> Value {
    message(ChatProvidersResultMessage {
        host: String::new(),
        agent: "opencode".into(),
        provider: Some(provider),
        success: true,
        ..ChatProvidersResultMessage::new()
    })
}

pub(super) fn providers(status: &str) -> Value {
    listed(script(status))
}

pub(super) fn sign_in(phase: &str, message_words: Option<&str>) -> Value {
    message(ChatSignInResultMessage {
        sign_in: Some(ChatSignIn {
            provider: "script".into(),
            flow: "flow-1".into(),
            phase: attn_protocol::ChatSignInPhase::from_wire(phase),
            command: (phase == "waiting")
                .then(|| vec!["claude".into(), "auth".into(), "login".into()]),
            env: (phase == "waiting").then(|| {
                [(
                    "CLAUDE_CONFIG_DIR".to_owned(),
                    "/home/me/.claude two".to_owned(),
                )]
                .into()
            }),
            message: message_words.map(str::to_owned),
        }),
        success: true,
        ..ChatSignInResultMessage::new()
    })
}

fn on_outpost() -> Session {
    Session {
        host: Some("outpost-1".into()),
        ..chat_session(None)
    }
}

/// A chat on `session`'s machine whose provider answers `status`.
fn opened(daemon: Daemon, session: Session, status: &'static str) -> World {
    daemon.on("chat_providers", move |_| providers(status));
    let mut world = start_as(with_opencode(daemon), session);
    emit(&mut world, 1, true, timeline(rows(), idle()));
    world
}

/// Words typed in the chat's composer and sent, which open the setup while the provider needs it.
fn send_words(world: &mut World, words: &str) {
    click(world, COMPOSER);
    world.gesture(|app| app.type_text(words));
    world.settle();
    press(world, Key::Enter);
}

fn said(world: &World) -> Option<String> {
    named(world, &part("said"))
}

/// A daemon that offers OpenCode, the chat harness whose providers the picker lists.
pub(super) fn with_opencode(daemon: Daemon) -> Daemon {
    let mut harness = attn_testkit::built_in_harnesses()[0].clone();
    harness.id = "opencode".into();
    harness.name = "OpenCode".into();
    harness.terminal.as_mut().unwrap().options.discovery = true;
    harness.chat = harness.terminal.take();
    daemon.harnesses(vec![harness])
}

/// An OpenCode whose discovery lists `script/model-a` for the provider `script`, and a chat that
/// takes a picked model and words.
fn catalogued(daemon: Daemon) -> Daemon {
    let daemon = with_opencode(daemon);
    daemon.on("harness_models", |_| {
        message(attn_protocol::HarnessModelsResultMessage {
            success: true,
            models: vec![attn_protocol::HarnessModel {
                provider: "script".into(),
                tier_name: Some("model-a".into()),
                ..super::settings::harness_catalogs::model(
                    "opencode",
                    "script/model-a",
                    "Model A",
                    None,
                    &[],
                )
            }],
            ..attn_protocol::HarnessModelsResultMessage::new()
        })
    });
    daemon.on("chat_model", |_| super::chat_tile::talked());
    daemon.on("chat_send", |_| super::chat_tile::talked());
    daemon
}

fn models_picked(world: &World) -> Vec<Value> {
    (sent(world, "chat_model").iter())
        .map(|sent| sent["model"].clone())
        .collect()
}

fn named(world: &World, key: &str) -> Option<String> {
    world.screen().find(Target::key(key)).and_then(|n| n.name)
}

fn shows(world: &World, key: &str) -> bool {
    world.screen().find(Target::key(key)).is_some()
}

fn click(world: &mut World, key: &str) {
    let key = key.to_owned();
    world.gesture(|app| app.click(Target::key(key)));
    world.settle();
}

fn slots(world: &World, terminal: &str) -> usize {
    world
        .screen()
        .all(Target::key(format!("terminal.{terminal}")))
        .len()
}

pub(super) fn sent(world: &World, cmd: &str) -> Vec<Value> {
    world.daemon.sent_of(cmd)
}

fn shell_bound(world: &mut World, host: Option<&str>) {
    shell_bound_for(world, host);
}

/// The home answers the sign-in shell's spawn: the shell's session on `host`, then its binding
/// to OpenCode's sign-in.
pub(crate) fn shell_bound_for(world: &mut World, host: Option<&str>) {
    shell_bound_as(world, host, "opencode");
}

pub(crate) fn bind_shell(
    world: &mut World,
    host: Option<&str>,
    agent: &str,
    session_id: &str,
    terminal_id: &str,
) {
    world.daemon.emit(SessionRegisteredMessage {
        session: Session {
            id: attn_protocol::SessionID::new(session_id),
            label: session_id.into(),
            agent: "shell".into(),
            state: attn_protocol::SessionState::Idle,
            directory: "/home/me".into(),
            host: host.map(str::to_owned),
            profile_id: ProfileID::new("work"),
            ..Session::default()
        },
        ..SessionRegisteredMessage::new()
    });
    world.daemon.emit(TerminalBindingsUpdatedMessage {
        terminal_bindings: vec![TerminalBinding {
            ask_id: None,
            move_check: None,
            chat_sign_in: Some(ChatSignInPlace {
                agent: agent.into(),
            }),
            session_id: attn_protocol::SessionID::new(session_id),
            terminal_id: attn_protocol::TerminalID::new(terminal_id),
        }],
        ..TerminalBindingsUpdatedMessage::new()
    });
    world.settle();
}

/// The home answers the sign-in shell's spawn: the shell's session on `host`, then its binding
/// to the sign-in of `agent`.
pub(crate) fn shell_bound_as(world: &mut World, host: Option<&str>, agent: &str) {
    bind_shell(world, host, agent, SHELL, "rt-sign");
}

#[test]
fn a_new_chat_whose_provider_is_not_ready_opens_the_picker_on_its_setup_once() {
    let daemon = Daemon::scripted();
    daemon.on("chat_providers", |_| providers("signed_out"));
    let mut world = start_as(with_opencode(daemon), chat_session(None));
    emit(
        &mut world,
        1,
        true,
        timeline(
            json!([{"_tag": "notice", "id": "e1", "entry": 1, "event": "started", "author": {"id": "person:you", "name": "You"}, "text": "You started the conversation"}]),
            idle(),
        ),
    );
    assert_eq!(named(&world, &part("name")).as_deref(), Some("Script"));
    assert_eq!(
        said(&world).as_deref(),
        Some("Not connected on this machine")
    );
    assert_eq!(focused(&world).as_deref(), Some(FILTER));
    assert!(
        sent(&world, "chat_sign_in").is_empty(),
        "opening signs in to nothing"
    );
    assert!(
        world.runtime_is_at_rest(),
        "the setup draws nothing while it waits"
    );
    press(&mut world, Key::Escape);
    assert!(!shows(&world, CARD));
    emit(&mut world, 2, true, timeline(json!([]), idle()));
    assert!(
        !shows(&world, CARD),
        "a closed setup does not open again by itself"
    );
}

#[test]
fn send_on_a_signed_out_chat_opens_its_setup_and_keeps_the_words() {
    let mut world = opened(Daemon::scripted(), chat_session(None), "signed_out");
    let listed = sent(&world, "chat_providers");
    assert_eq!(listed.len(), 1, "the chat's provider is listed once");
    assert_eq!(listed[0]["agent"], "opencode");
    assert_eq!(listed[0]["host"], "");
    assert!(
        !shows(&world, CARD),
        "a chat with rows opens no setup by itself"
    );

    send_words(&mut world, "carry on");
    assert!(
        sent(&world, "chat_send").is_empty(),
        "Send waits for the account"
    );
    assert_eq!(
        said(&world).as_deref(),
        Some("Not connected on this machine")
    );
    draft_saves(&mut world);
    assert!(
        world.runtime_is_at_rest(),
        "the setup draws nothing while it waits"
    );
    press(&mut world, Key::Escape);
    assert_eq!(
        world.screen().get(Target::key(COMPOSER)).value.as_deref(),
        Some("carry on"),
        "the composer keeps the words"
    );
    press(&mut world, Key::Enter);
    press(&mut world, Key::Enter);
    assert_eq!(
        sent(&world, "chat_sign_in").len(),
        1,
        "Return in the setup signs in"
    );
}

#[test]
fn sign_in_runs_the_command_in_a_shell_on_the_chats_machine_and_its_exit_answers_the_sign_in() {
    let daemon = Daemon::scripted();
    daemon.on("chat_sign_in", |_| sign_in("waiting", None));
    daemon.on("attach_session", |r| {
        message(AttachResultMessage {
            id: attn_protocol::TerminalID::new(r["id"].as_str().unwrap()),
            success: true,
            running: Some(true),
            ..AttachResultMessage::new()
        })
    });
    let mut world = opened(daemon, on_outpost(), "signed_out");
    reached(&mut world, "reachable");
    send_words(&mut world, "carry on");
    assert_eq!(
        said(&world).as_deref(),
        Some("Not connected on studio"),
        "the setup names the outpost, not its id"
    );
    click(&mut world, &part("sign_in"));
    let asked = sent(&world, "chat_sign_in");
    assert_eq!(asked.len(), 1);
    assert_eq!(
        (&asked[0]["host"], &asked[0]["agent"]),
        (&json!("outpost-1"), &json!("opencode"))
    );
    let spawned = sent(&world, "spawn_session");
    assert_eq!(spawned.len(), 1, "one sign-in shell");
    let spawn = &spawned[0];
    assert_eq!(spawn["agent"], "shell");
    assert_eq!(
        spawn["host"], "outpost-1",
        "the shell runs on the chat's machine"
    );
    assert_eq!(
        spawn["typed"],
        "CLAUDE_CONFIG_DIR='/home/me/.claude two' claude auth login"
    );
    assert_eq!(
        spawn["placement"]["chat_sign_in"],
        json!({"agent": "opencode"})
    );
    assert!(spawn["placement"]["desktop_id"].is_null(), "{spawn}");

    shell_bound(&mut world, Some("outpost-1"));
    assert_eq!(
        slots(&world, "rt-sign"),
        1,
        "the setup draws the sign-in shell"
    );
    assert_eq!(
        named(&world, &part("command")).as_deref(),
        Some("claude auth login")
    );
    assert_eq!(named(&world, &part("machine")).as_deref(), Some("studio"));
    let in_shell = focused(&world);
    assert!(
        in_shell
            .as_deref()
            .is_some_and(|key| key.starts_with("chat.sign_in.terminal")),
        "the shell holds the keyboard: {in_shell:?}"
    );
    assert_eq!(sent(&world, "spawn_session").len(), 1);

    world.daemon.on("chat_sign_in_answer", |_| {
        sign_in("succeeded", Some("me@example.com"))
    });
    world.daemon.on("chat_providers", |_| providers("ready"));
    world
        .daemon
        .emit_frame(output_frame_to("rt-sign", 1, &ran("claude auth login", "")));
    world.settle();
    let answered = sent(&world, "chat_sign_in_answer");
    assert_eq!(answered.len(), 1);
    assert_eq!(answered[0]["flow"], "flow-1");
    assert_eq!(answered[0]["exited"], true);
    assert_eq!(answered[0]["host"], "outpost-1");
    let listed = sent(&world, "chat_providers");
    assert_eq!(
        listed.last().unwrap()["refresh"],
        true,
        "the account is read again"
    );
    assert!(!shows(&world, CARD), "a ready provider needs no setup");
    assert!(
        sent(&world, "unregister").iter().any(|r| r["id"] == SHELL),
        "the sign-in shell ends"
    );
}

#[test]
fn a_sign_in_in_the_terminal_lands_on_the_models_and_return_sends_the_words_that_waited() {
    let daemon = catalogued(Daemon::scripted());
    daemon.on("chat_sign_in", |_| sign_in("waiting", None));
    daemon.on("attach_session", |r| {
        message(AttachResultMessage {
            id: attn_protocol::TerminalID::new(r["id"].as_str().unwrap()),
            success: true,
            running: Some(true),
            ..AttachResultMessage::new()
        })
    });
    let mut world = opened(daemon, chat_session(None), "signed_out");
    send_words(&mut world, "carry on");
    press(&mut world, Key::Enter);
    shell_bound(&mut world, None);
    assert_eq!(
        named(&world, &part("machine")).as_deref(),
        Some("this machine")
    );
    world.daemon.on("chat_sign_in_answer", |_| {
        sign_in("succeeded", Some("me@example.com"))
    });
    world.daemon.on("chat_providers", |_| providers("ready"));
    world
        .daemon
        .emit_frame(output_frame_to("rt-sign", 1, &ran("claude auth login", "")));
    world.settle();
    assert!(!shows(&world, CARD), "{}", world.screen());
    assert_eq!(focused(&world).as_deref(), Some(FILTER));
    press(&mut world, Key::Enter);
    assert_eq!(
        models_picked(&world),
        [json!("script/model-a")],
        "Return picks the first model:\n{}",
        world.screen()
    );
    assert_eq!(focused(&world).as_deref(), Some(COMPOSER));
    press(&mut world, Key::Enter);
    let sends = sent(&world, "chat_send");
    assert_eq!(sends.len(), 1, "{sends:?}");
    assert!(sends[0].to_string().contains("carry on"), "{}", sends[0]);
}

#[test]
fn a_sign_in_in_the_terminal_finishes_while_the_picker_is_closed() {
    let daemon = catalogued(Daemon::scripted());
    daemon.on("chat_sign_in", |_| sign_in("waiting", None));
    daemon.on("attach_session", |r| {
        message(AttachResultMessage {
            id: attn_protocol::TerminalID::new(r["id"].as_str().unwrap()),
            success: true,
            running: Some(true),
            ..AttachResultMessage::new()
        })
    });
    let mut world = opened(daemon, chat_session(None), "signed_out");
    send_words(&mut world, "carry on");
    press(&mut world, Key::Enter);
    shell_bound(&mut world, None);
    press(&mut world, Key::Escape);
    assert!(
        !shows(&world, CARD),
        "Escape closes the picker:\n{}",
        world.screen()
    );
    world.daemon.on("chat_sign_in_answer", |_| {
        sign_in("succeeded", Some("me@example.com"))
    });
    world.daemon.on("chat_providers", |_| providers("ready"));
    world
        .daemon
        .emit_frame(output_frame_to("rt-sign", 1, &ran("claude auth login", "")));
    world.settle();
    let answered = sent(&world, "chat_sign_in_answer");
    assert!(
        answered.iter().any(|a| a.get("exited").is_some()),
        "the shell's exit answers the sign-in with the picker closed: {answered:?}"
    );
    super::chat_tile::press_chord(&mut world, "mod+shift+m");
    assert!(
        !shows(&world, CARD),
        "the picker opens on the models once the provider signed in:\n{}",
        world.screen()
    );
}

#[test]
fn a_sign_in_that_failed_says_why_and_tries_again() {
    let daemon = Daemon::scripted();
    daemon.on("chat_sign_in", |_| sign_in("waiting", None));
    let mut world = opened(daemon, chat_session(None), "signed_out");
    send_words(&mut world, "carry on");
    click(&mut world, &part("sign_in"));
    shell_bound(&mut world, None);
    world.daemon.on("chat_sign_in_answer", |_| {
        sign_in("failed", Some("Claude Code exited before it signed in."))
    });
    world.daemon.emit_frame(output_frame_to(
        "rt-sign",
        1,
        b"\x1b]133;A\x07$ \x1b]133;B\x07claude auth login\r\n\x1b]133;C\x07\r\n\x1b]133;D;1\x07\x1b]133;A\x07$ ",
    ));
    world.settle();
    assert_eq!(sent(&world, "chat_sign_in_answer")[0]["exited"], false);
    assert_eq!(
        said(&world).as_deref(),
        Some("Claude Code exited before it signed in.")
    );
    click(&mut world, &part("retry"));
    assert_eq!(
        sent(&world, "chat_sign_in").len(),
        2,
        "Try again signs in again"
    );
}

#[test]
fn left_in_the_sign_in_shell_cancels_the_sign_in_and_ends_its_shell() {
    let daemon = Daemon::scripted();
    daemon.on("chat_sign_in", |_| sign_in("waiting", None));
    daemon.on("attach_session", |r| {
        message(AttachResultMessage {
            id: attn_protocol::TerminalID::new(r["id"].as_str().unwrap()),
            success: true,
            running: Some(true),
            ..AttachResultMessage::new()
        })
    });
    let mut world = opened(daemon, chat_session(None), "signed_out");
    send_words(&mut world, "carry on");
    press(&mut world, Key::Enter);
    shell_bound(&mut world, None);
    press(&mut world, Key::Left);
    let answered = sent(&world, "chat_sign_in_answer");
    assert_eq!(answered.len(), 1);
    assert_eq!(answered[0]["cancel"], true);
    assert!(sent(&world, "unregister").iter().any(|r| r["id"] == SHELL));
    assert!(
        shows(&world, &part("sign_in")),
        "the setup offers to sign in again"
    );
    assert_eq!(focused(&world).as_deref(), Some(FILTER));
}

#[test]
fn a_sign_in_shell_left_from_before_ends_and_signs_in_to_nothing() {
    let mut world = opened(Daemon::scripted(), chat_session(None), "signed_out");
    shell_bound(&mut world, None);
    assert!(
        sent(&world, "unregister").iter().any(|r| r["id"] == SHELL),
        "the shell of a sign-in no longer running ends"
    );
    assert!(sent(&world, "chat_sign_in").is_empty());
    assert!(world.runtime_is_at_rest());
}

#[test]
fn closing_the_chat_tile_cancels_its_sign_in_and_ends_the_shell() {
    let daemon = Daemon::scripted();
    daemon.on("chat_sign_in", |_| sign_in("waiting", None));
    let mut world = opened(daemon, chat_session(None), "signed_out");
    send_words(&mut world, "carry on");
    click(&mut world, &part("sign_in"));
    shell_bound(&mut world, None);
    world.daemon.emit(ProfileArrangementChangedMessage {
        profile: Profile {
            id: ProfileID::new("work"),
            name: "Work".into(),
            current_desktop_id: "work/desktop_1".into(),
            ..Profile::default()
        },
        desktops: vec![Desktop {
            id: "work/desktop_1".into(),
            profile_id: ProfileID::new("work"),
            name: "Desktop 1".into(),
            order_key: "1".into(),
            revision: 2,
            ..Desktop::default()
        }],
        ..ProfileArrangementChangedMessage::new()
    });
    world.settle();
    let answered = sent(&world, "chat_sign_in_answer");
    assert_eq!(answered.len(), 1, "{answered:?}");
    assert_eq!(answered[0]["cancel"], true);
    assert_eq!(answered[0]["flow"], "flow-1");
    assert!(sent(&world, "unregister").iter().any(|r| r["id"] == SHELL));
    assert!(!shows(&world, CARD), "{}", world.screen());
}

#[test]
fn a_run_the_provider_signed_out_reads_the_account_again_and_its_sign_in_opens_the_setup() {
    let daemon = Daemon::scripted();
    let mut world = opened(daemon, chat_session(None), "ready");
    world
        .daemon
        .on("chat_providers", |_| providers("signed_out"));
    let ended = json!({"_tag": "end", "id": "e5", "entry": 5, "outcome": "failed",
                       "failure": super::chat_tile::failure("signed_out", "The agent is signed out.", "Please run /login")});
    change(&mut world, 2, json!([["s", ["rows", 3], ended]]));
    world.daemon.emit(SessionStateChangedMessage {
        session: Session {
            failure: Some(attn_protocol::ChatFailureKind::SignedOut),
            ..chat_session(None)
        },
        ..SessionStateChangedMessage::new()
    });
    world.settle();
    let listed = sent(&world, "chat_providers");
    assert_eq!(listed.last().unwrap()["refresh"], true, "{listed:?}");
    assert!(!shows(&world, CARD), "the setup waits for the person");
    click(&mut world, "tile.c.chat.failed.e5.sign_in");
    assert!(
        sent(&world, "chat_continue").is_empty(),
        "the run waits for the account"
    );
    assert_eq!(
        said(&world).as_deref(),
        Some("Not connected on this machine")
    );
}

pub(super) fn settings_chord(world: &mut World) {
    let chord = match Keymap::from_setting(None, attn_testkit::platform())
        .binding(&Action::UiOpenSettings)
    {
        Some(Binding::Chord(chord)) => key_event(&chord),
        other => panic!("Settings has no single chord: {other:?}"),
    };
    world.gesture(|app| app.key(chord));
    world.settle();
}

#[test]
fn a_sign_in_from_settings_takes_the_keys_back_there_and_the_chat_s_setup_shows_it_after() {
    let daemon = Daemon::scripted();
    daemon.on("chat_sign_in", |_| sign_in("waiting", None));
    let mut world = opened(daemon, chat_session(None), "signed_out");
    world.daemon.emit(SettingsUpdatedMessage {
        settings: Some([("chat_agents_enabled".to_owned(), "true".to_owned())].into()),
        ..SettingsUpdatedMessage::new()
    });
    world.settle();
    settings_chord(&mut world);
    click(&mut world, "settings.nav.chat");
    let row = "settings.chat.home.opencode";
    world
        .automate(
            "press",
            json!({"target": {"key": format!("{row}.sign_in")}}),
        )
        .expect("Settings shows the row's Sign in");
    world.settle();
    shell_bound(&mut world, None);
    assert_eq!(
        named(&world, &format!("{row}.setup.machine")).as_deref(),
        Some("this machine")
    );
    settings_chord(&mut world);
    assert_eq!(
        focused(&world),
        Some(format!("{row}.cancel")),
        "the chord hands the keys to the row's Cancel, in Settings"
    );
    settings_chord(&mut world);
    assert!(
        !shows(&world, "settings.nav.chat"),
        "the chord closes Settings"
    );
    assert!(
        sent(&world, "chat_sign_in_answer").is_empty(),
        "the chat still asks for the sign-in"
    );
    send_words(&mut world, "carry on");
    assert_eq!(
        slots(&world, "rt-sign"),
        1,
        "the chat's setup draws the shell now"
    );
}

fn refused() -> Value {
    message(ChatProvidersResultMessage {
        host: "outpost-1".into(),
        agent: "opencode".into(),
        success: false,
        error: Some("outpost-1 is not reachable".into()),
        ..ChatProvidersResultMessage::new()
    })
}

fn reached(world: &mut World, reach: &str) {
    world.daemon.emit(OutpostsUpdatedMessage {
        outposts: vec![OutpostInfo {
            id: "outpost-1".into(),
            name: "studio".into(),
            destination: "studio:7777".into(),
            state: attn_protocol::OutpostState::Connected,
            reach: attn_protocol::OutpostReach::from_wire(reach),
            state_since: "2026-11-30T12:00:00Z".into(),
            ..OutpostInfo::default()
        }],
        ..OutpostsUpdatedMessage::new()
    });
    world.settle();
}

#[test]
fn a_chat_whose_listing_was_refused_opens_its_setup_once_its_outpost_is_reached_again() {
    let daemon = Daemon::scripted();
    let up = Arc::new(AtomicBool::new(false));
    let answers = up.clone();
    daemon.on("chat_providers", move |_| {
        if answers.load(Ordering::SeqCst) {
            providers("signed_out")
        } else {
            refused()
        }
    });
    let mut world = start_as(with_opencode(daemon), on_outpost());
    emit(&mut world, 1, true, timeline(rows(), idle()));
    reached(&mut world, "unreachable");
    let asked = sent(&world, "chat_providers").len();
    emit(&mut world, 2, true, timeline(rows(), idle()));
    assert_eq!(
        sent(&world, "chat_providers").len(),
        asked,
        "a refusal is not asked again while the outpost's reach stays"
    );
    up.store(true, Ordering::SeqCst);
    reached(&mut world, "reachable");
    assert_eq!(sent(&world, "chat_providers").len(), asked + 1);
    send_words(&mut world, "carry on");
    assert!(shows(&world, CARD), "{}", world.screen());
}

fn focused(world: &World) -> Option<String> {
    world.screen().focused().and_then(|n| n.key)
}

fn installed(phase: &str, status: &str, why: Option<&str>) -> Value {
    message(ChatInstallResultMessage {
        host: String::new(),
        agent: "opencode".into(),
        install: Some(ChatInstall {
            provider: "script".into(),
            phase: attn_protocol::ChatInstallPhase::from_wire(phase),
            message: why.map(str::to_owned),
        }),
        provider: Some(if status == "not_installed" {
            not_installed()
        } else {
            script(status)
        }),
        success: true,
        ..ChatInstallResultMessage::new()
    })
}

const REFUSED_CANCEL: &str = "Script is verifying its download and cannot stop now";

fn refused_cancel() -> Value {
    message(ChatInstallResultMessage {
        agent: "opencode".into(),
        success: false,
        error: Some(REFUSED_CANCEL.into()),
        ..ChatInstallResultMessage::new()
    })
}

fn not_installed() -> ChatProvider {
    ChatProvider {
        can_install: Some(true),
        ..script("not_installed")
    }
}

#[test]
fn a_provider_not_installed_downloads_in_the_setup_then_signs_in_and_lands_on_its_models() {
    let daemon = catalogued(Daemon::scripted());
    daemon.on("chat_providers", |_| listed(not_installed()));
    daemon.answer_in_turn("chat_install", [attn_testkit::Answer::Hold]);
    daemon.on("chat_sign_in", |_| {
        sign_in("succeeded", Some("me@example.com"))
    });
    let mut world = start_as(with_opencode(daemon), chat_session(None));
    emit(&mut world, 1, true, timeline(rows(), idle()));
    send_words(&mut world, "hello");
    assert!(sent(&world, "chat_send").is_empty(), "Send waits");
    assert_eq!(
        said(&world).as_deref(),
        Some("Not installed on this machine")
    );
    press(&mut world, Key::Enter);
    let asked = sent(&world, "chat_install");
    assert_eq!(asked.len(), 1, "Return downloads it");
    assert_eq!(
        (&asked[0]["agent"], &asked[0]["cancel"]),
        (&json!("opencode"), &Value::Null)
    );
    assert_eq!(
        said(&world).as_deref(),
        Some("Downloading to this machine…")
    );
    draft_saves(&mut world);
    assert!(
        world.runtime_is_at_rest(),
        "nothing repaints while it downloads"
    );
    let mut ended = installed("succeeded", "signed_out", None);
    ended["request_id"] = asked[0]["request_id"].clone();
    world.daemon.emit(ended);
    world.settle();
    assert_eq!(
        said(&world).as_deref(),
        Some("Not connected on this machine")
    );
    world.daemon.on("chat_providers", |_| providers("ready"));
    press(&mut world, Key::Enter);
    assert_eq!(
        sent(&world, "chat_sign_in").len(),
        1,
        "Return signs in next"
    );
    assert!(!shows(&world, CARD), "{}", world.screen());
    press(&mut world, Key::Enter);
    assert_eq!(models_picked(&world), [json!("script/model-a")]);
}

#[test]
fn a_download_names_the_version_it_fetches() {
    let daemon = catalogued(Daemon::scripted());
    daemon.on("chat_providers", |_| {
        listed(ChatProvider {
            version: Some("2.13.0".into()),
            ..not_installed()
        })
    });
    let mut world = start_as(with_opencode(daemon), chat_session(None));
    emit(&mut world, 1, true, timeline(rows(), idle()));
    send_words(&mut world, "hello");
    assert_eq!(
        named(&world, &part("install")).as_deref(),
        Some("Download 2.13.0")
    );
}

#[test]
fn a_cancelled_download_runs_until_its_install_ends_and_then_offers_it_again() {
    let daemon = Daemon::scripted();
    daemon.on("chat_providers", |_| listed(not_installed()));
    daemon.answer_in_turn(
        "chat_install",
        [
            attn_testkit::Answer::Hold,
            attn_testkit::Answer::Hold,
            attn_testkit::Answer::Reply(installed(
                "failed",
                "not_installed",
                Some("The download's checksum did not match."),
            )),
        ],
    );
    let mut world = start_as(with_opencode(daemon), chat_session(None));
    emit(&mut world, 1, true, timeline(rows(), idle()));
    send_words(&mut world, "hello");
    click(&mut world, &part("install"));
    click(&mut world, &part("cancel"));
    let asked = sent(&world, "chat_install");
    assert_eq!(asked.len(), 2);
    assert_eq!(asked[1]["cancel"], true);
    assert_eq!(
        said(&world).as_deref(),
        Some("Downloading to this machine…"),
        "the download runs until its install answers"
    );
    assert!(!shows(&world, &part("install")));
    for request in &asked {
        let mut ended = installed("cancelled", "not_installed", None);
        ended["request_id"] = request["request_id"].clone();
        world.daemon.emit(ended);
    }
    world.settle();
    assert!(shows(&world, &part("install")), "{}", world.screen());
    click(&mut world, &part("install"));
    assert_eq!(
        said(&world).as_deref(),
        Some("The download's checksum did not match.")
    );
    assert!(shows(&world, &part("retry")));
}

#[test]
fn a_cancel_the_home_refuses_leaves_the_download_running_and_says_why() {
    let daemon = Daemon::scripted();
    daemon.on("chat_providers", |_| listed(not_installed()));
    daemon.answer_in_turn(
        "chat_install",
        [
            attn_testkit::Answer::Hold,
            attn_testkit::Answer::Reply(refused_cancel()),
        ],
    );
    let mut world = start_as(with_opencode(daemon), chat_session(None));
    emit(&mut world, 1, true, timeline(rows(), idle()));
    send_words(&mut world, "hello");
    click(&mut world, &part("install"));
    click(&mut world, &part("cancel"));
    let words = said(&world).unwrap_or_default();
    assert!(words.contains(REFUSED_CANCEL), "{words}");
    assert!(shows(&world, &part("cancel")));
    assert!(!shows(&world, &part("install")), "{}", world.screen());
    let asked = sent(&world, "chat_install");
    let mut ended = installed("succeeded", "signed_out", None);
    ended["request_id"] = asked[0]["request_id"].clone();
    world.daemon.emit(ended);
    world.settle();
    assert!(shows(&world, &part("sign_in")), "{}", world.screen());
}

const OTHER: &str = "sess-other";
const OTHER_COMPOSER: &str = "tile.d.chat.composer";

/// Two chats on one desktop, `c` shelved and `d` shown, that ask the same provider on the
/// home, with words waiting in `d`'s composer.
fn two_chats_waiting(daemon: Daemon) -> World {
    waiting_on(with_opencode(daemon), idle())
}

fn waiting_on(daemon: Daemon, state: Value) -> World {
    let session = Session {
        agent: state["model"]["harness"].as_str().unwrap().into(),
        ..chat_session(None)
    };
    let mut world = start_as(daemon, session.clone());
    world.daemon.emit(SessionRegisteredMessage {
        session: Session {
            id: attn_protocol::SessionID::new(OTHER),
            label: "Other".into(),
            ..session
        },
        ..SessionRegisteredMessage::new()
    });
    world.daemon.emit(ProfileArrangementChangedMessage {
        profile: Profile {
            id: ProfileID::new("work"),
            name: "Work".into(),
            current_desktop_id: "work/desktop_1".into(),
            ..Profile::default()
        },
        desktops: vec![Desktop {
            id: "work/desktop_1".into(),
            profile_id: ProfileID::new("work"),
            name: "Desktop 1".into(),
            shortcut_slot: Some(1),
            order_key: "1".into(),
            tree_json: attn_testkit::tree::row(vec![
                attn_testkit::tree::pane("c"),
                attn_testkit::tree::pane("d"),
            ])
            .to_string(),
            active_pane_id: "d".into(),
            panes: ["c", "d"]
                .iter()
                .zip([super::chat_tile::SESSION, OTHER])
                .map(|(pane, session)| attn_protocol::DesktopPane {
                    desktop_id: "work/desktop_1".into(),
                    pane_id: (*pane).into(),
                    session_id: attn_protocol::SessionID::new(session),
                    kind: attn_protocol::LayoutPaneKind::Chat,
                    ..attn_protocol::DesktopPane::default()
                })
                .collect(),
            revision: 2,
            ..Desktop::default()
        }],
        ..ProfileArrangementChangedMessage::new()
    });
    world.settle();
    emit(&mut world, 1, true, timeline(rows(), state.clone()));
    world.daemon.deliver(
        &format!("wire-client/{OTHER}"),
        1,
        true,
        &timeline(rows(), state.clone()),
    );
    world.settle();
    click(&mut world, OTHER_COMPOSER);
    world.gesture(|app| app.type_text("words in d"));
    world.settle();
    world
}

fn signed_in_answer() -> Value {
    message(ChatSignInResultMessage {
        sign_in: Some(ChatSignIn {
            provider: "script".into(),
            flow: "flow-1".into(),
            phase: attn_protocol::ChatSignInPhase::Succeeded,
            message: Some("me@example.com".into()),
            ..ChatSignIn::default()
        }),
        success: true,
        ..ChatSignInResultMessage::new()
    })
}

/// A sign-in in a shell whose answer the home holds once the shell's command ran, with the
/// listing read after it held too.
fn shell_sign_in_held(daemon: &Daemon) {
    daemon.answer_in_turn(
        "chat_providers",
        [
            attn_testkit::Answer::Reply(providers("signed_out")),
            attn_testkit::Answer::Hold,
        ],
    );
    daemon.on("chat_sign_in", |_| sign_in("waiting", None));
    daemon.on("chat_sign_in_answer", |_| Vec::new());
    daemon.on("attach_session", attached);
}

fn attached(request: &Value) -> Value {
    message(AttachResultMessage {
        id: attn_protocol::TerminalID::new(request["id"].as_str().unwrap()),
        success: true,
        running: Some(true),
        ..AttachResultMessage::new()
    })
}

/// The sign-in shell's command ran and exited cleanly.
fn shell_ran(world: &mut World) {
    world
        .daemon
        .emit_frame(output_frame_to("rt-sign", 1, &ran("claude auth login", "")));
    world.settle();
}

#[test]
fn a_setup_send_opened_gives_the_keyboard_back_to_the_chat_whose_words_wait() {
    let daemon = Daemon::scripted();
    shell_sign_in_held(&daemon);
    let mut world = two_chats_waiting(daemon);
    press(&mut world, Key::Enter);
    press(&mut world, Key::Enter);
    shell_bound(&mut world, None);
    shell_ran(&mut world);
    assert_eq!(said(&world).as_deref(), Some("Checking your account…"));
    let held = sent(&world, "chat_sign_in_answer");
    world.daemon.reply_to(&held[0], signed_in_answer());
    world.settle();
    assert!(!shows(&world, CARD), "{}", world.screen());
    press(&mut world, Key::Escape);
    assert_eq!(focused(&world), Some(OTHER_COMPOSER.to_owned()));
    press(&mut world, Key::Enter);
    let sends = sent(&world, "chat_send");
    assert_eq!(sends.len(), 1, "{sends:?}");
    assert!(sends[0].to_string().contains("words in d"), "{}", sends[0]);
}

#[test]
fn a_sign_in_that_ends_after_the_person_moved_on_leaves_the_keyboard_where_they_put_it() {
    let daemon = Daemon::scripted();
    shell_sign_in_held(&daemon);
    let mut world = two_chats_waiting(daemon);
    press(&mut world, Key::Enter);
    press(&mut world, Key::Enter);
    shell_bound(&mut world, None);
    press(&mut world, Key::Escape);
    click(
        &mut world,
        &format!("sidebar.session.{}", super::chat_tile::SESSION),
    );
    let moved_to = focused(&world);
    assert_ne!(moved_to, Some(OTHER_COMPOSER.to_owned()));
    shell_ran(&mut world);
    let held = sent(&world, "chat_sign_in_answer");
    world.daemon.reply_to(&held[0], signed_in_answer());
    world.settle();
    assert_eq!(focused(&world), moved_to);
    assert!(sent(&world, "chat_send").is_empty());
}

/// A chat on OpenCode, ready, on a machine where Pi runs chats too and is signed out until its
/// sign-in's shell ran its command.
fn pi_signed_out() -> World {
    let chat_only = |id: &str, name: &str| {
        let mut harness = attn_testkit::built_in_harnesses()[0].clone();
        harness.id = id.into();
        harness.name = name.into();
        harness.terminal.as_mut().unwrap().options.discovery = true;
        harness.chat = harness.terminal.take();
        harness
    };
    let daemon = Daemon::scripted().harnesses(vec![
        chat_only("opencode", "OpenCode"),
        chat_only("pi", "Pi"),
    ]);
    daemon.on("harness_models", |request| {
        let harness = request["harness"].as_str().unwrap_or_default().to_owned();
        let (id, name) = if harness == "pi" {
            ("other/model-b", "Model B")
        } else {
            ("script/model-a", "Model A")
        };
        message(attn_protocol::HarnessModelsResultMessage {
            success: true,
            models: vec![super::settings::harness_catalogs::model(
                &harness,
                id,
                name,
                None,
                &[],
            )],
            ..attn_protocol::HarnessModelsResultMessage::new()
        })
    });
    let signed_in = Arc::new(AtomicBool::new(false));
    let reads = signed_in.clone();
    daemon.on("chat_providers", move |request| {
        let agent = request["agent"].as_str().unwrap_or_default();
        let account = match agent {
            "pi" if reads.load(Ordering::SeqCst) => account_of("pi", "Pi", "ready"),
            "pi" => account_of("pi", "Pi", "signed_out"),
            _ => script("ready"),
        };
        message(ChatProvidersResultMessage {
            host: String::new(),
            agent: agent.into(),
            provider: Some(account),
            success: true,
            ..ChatProvidersResultMessage::new()
        })
    });
    let pi_sign_in = |phase: &str| {
        message(ChatSignInResultMessage {
            sign_in: Some(ChatSignIn {
                provider: "pi".into(),
                flow: "flow-1".into(),
                phase: attn_protocol::ChatSignInPhase::from_wire(phase),
                command: (phase == "waiting").then(|| vec!["pi".into(), "login".into()]),
                message: (phase == "succeeded").then(|| "me@example.com".into()),
                ..ChatSignIn::default()
            }),
            success: true,
            ..ChatSignInResultMessage::new()
        })
    };
    daemon.on("chat_sign_in", move |_| pi_sign_in("waiting"));
    daemon.on(
        "chat_sign_in_answer",
        move |request| match request["exited"] {
            Value::Bool(true) => {
                signed_in.store(true, Ordering::SeqCst);
                vec![pi_sign_in("succeeded")]
            }
            _ => Vec::new(),
        },
    );
    daemon.on("attach_session", attached);
    daemon.on("chat_model", |_| super::chat_tile::talked());
    daemon.on("chat_send", |_| super::chat_tile::talked());
    let mut world = start_as(daemon, chat_session(None));
    emit(&mut world, 1, true, timeline(rows(), idle()));
    world
}

#[test]
fn the_model_picker_offers_to_download_a_harness_and_hides_one_that_cannot_be_installed() {
    let chat_only = |id: &str, name: &str| {
        let mut harness = attn_testkit::built_in_harnesses()[0].clone();
        harness.id = id.into();
        harness.name = name.into();
        harness.terminal.as_mut().unwrap().options.discovery = true;
        harness.chat = harness.terminal.take();
        harness
    };
    let daemon = Daemon::scripted().harnesses(vec![
        chat_only("opencode", "OpenCode"),
        chat_only("pi", "Pi"),
        chat_only("agy", "Agy"),
    ]);
    daemon.on("harness_models", |_| {
        message(attn_protocol::HarnessModelsResultMessage {
            success: true,
            models: vec![super::settings::harness_catalogs::model(
                "opencode",
                "script/model-a",
                "Model A",
                None,
                &[],
            )],
            ..attn_protocol::HarnessModelsResultMessage::new()
        })
    });
    daemon.on("chat_providers", |request| {
        let agent = request["agent"].as_str().unwrap_or_default();
        let account = match agent {
            "pi" => ChatProvider {
                can_install: Some(true),
                ..account_of("pi", "Pi", "not_installed")
            },
            "agy" => ChatProvider {
                can_install: Some(false),
                ..account_of("agy", "Agy", "not_installed")
            },
            _ => script("ready"),
        };
        message(ChatProvidersResultMessage {
            host: String::new(),
            agent: agent.into(),
            provider: Some(account),
            success: true,
            ..ChatProvidersResultMessage::new()
        })
    });
    let mut world = start_as(daemon, chat_session(None));
    emit(&mut world, 1, true, timeline(rows(), idle()));

    super::chat_tile::press_chord(&mut world, "mod+shift+m");
    let sources: Vec<String> = (super::settings::harness_catalogs::options(&world, "sources")
        .into_iter())
    .map(|(name, _, _)| name)
    .collect();
    assert_eq!(
        sources,
        ["OpenCode", "Pi"],
        "a harness that cannot be installed here is not offered"
    );
    assert_eq!(
        named(&world, "settings.route-picker.source.pi.setup").as_deref(),
        Some("Download")
    );
    super::chat_tile::press_chord(&mut world, "mod+down");
    press(&mut world, Key::Enter);
    let downloads: Vec<Value> = (sent(&world, "chat_install").iter())
        .map(|sent| sent["agent"].clone())
        .collect();
    assert_eq!(downloads, [json!("pi")], "Return downloads it");
    assert_eq!(
        said(&world).as_deref(),
        Some("Downloading to this machine…")
    );
}

#[test]
fn a_finished_download_asks_again_for_the_models_its_missing_program_could_not_list() {
    let chat_only = |id: &str, name: &str| {
        let mut harness = attn_testkit::built_in_harnesses()[0].clone();
        harness.id = id.into();
        harness.name = name.into();
        harness.terminal.as_mut().unwrap().options.discovery = true;
        harness.chat = harness.terminal.take();
        harness
    };
    let daemon = Daemon::scripted().harnesses(vec![
        chat_only("opencode", "OpenCode"),
        chat_only("pi", "Pi"),
    ]);
    let installed = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let models_installed = installed.clone();
    daemon.on("harness_models", move |request| {
        let pi = request["harness"] == "pi";
        if pi && !models_installed.load(std::sync::atomic::Ordering::SeqCst) {
            return message(attn_protocol::HarnessModelsResultMessage {
                success: false,
                error: Some(
                    "ask Pi for its models: exec: \"pi-acp\": executable file not found in $PATH"
                        .into(),
                ),
                ..attn_protocol::HarnessModelsResultMessage::new()
            });
        }
        let (harness, model) = if pi {
            ("pi", "pi/model-p")
        } else {
            ("opencode", "script/model-a")
        };
        message(attn_protocol::HarnessModelsResultMessage {
            success: true,
            models: vec![super::settings::harness_catalogs::model(
                harness,
                model,
                model,
                None,
                &[],
            )],
            ..attn_protocol::HarnessModelsResultMessage::new()
        })
    });
    let providers_installed = installed.clone();
    daemon.on("chat_providers", move |request| {
        let agent = request["agent"].as_str().unwrap_or_default();
        let account = match agent {
            "pi" if !providers_installed.load(std::sync::atomic::Ordering::SeqCst) => {
                ChatProvider {
                    can_install: Some(true),
                    ..account_of("pi", "Pi", "not_installed")
                }
            }
            "pi" => account_of("pi", "Pi", "ready"),
            _ => script("ready"),
        };
        message(ChatProvidersResultMessage {
            host: String::new(),
            agent: agent.into(),
            provider: Some(account),
            success: true,
            ..ChatProvidersResultMessage::new()
        })
    });
    daemon.answer_in_turn("chat_install", [attn_testkit::Answer::Hold]);
    let mut world = start_as(daemon, chat_session(None));
    emit(&mut world, 1, true, timeline(rows(), idle()));

    super::chat_tile::press_chord(&mut world, "mod+shift+m");
    super::chat_tile::press_chord(&mut world, "mod+down");
    assert!(
        (sent(&world, "harness_models").iter()).any(|r| r["harness"] == "pi"),
        "the picker asked Pi for its models before the download"
    );
    press(&mut world, Key::Enter);
    let asked = sent(&world, "chat_install");
    assert_eq!(asked.len(), 1, "Return downloads it");

    installed.store(true, std::sync::atomic::Ordering::SeqCst);
    world.daemon.emit(message(ChatInstallResultMessage {
        request_id: asked[0]["request_id"].as_str().unwrap_or_default().into(),
        agent: "pi".into(),
        install: Some(ChatInstall {
            provider: "pi".into(),
            phase: attn_protocol::ChatInstallPhase::Succeeded,
            message: None,
        }),
        provider: Some(account_of("pi", "Pi", "ready")),
        success: true,
        ..ChatInstallResultMessage::new()
    }));
    world.settle();

    let refreshed = (sent(&world, "harness_models").iter())
        .filter(|r| r["harness"] == "pi" && r["refresh"] == true)
        .count();
    assert_eq!(refreshed, 1, "the download asks for Pi's models again");
    assert!(
        !shows(&world, "settings.route-picker.error"),
        "{}",
        world.screen()
    );
    assert_eq!(
        named(&world, "settings.route-picker.source.pi.setup"),
        None,
        "a downloaded harness offers no download"
    );
}

#[test]
fn left_in_the_setup_stops_it_and_the_chat_s_own_ready_harness_sends() {
    let mut world = pi_signed_out();
    super::chat_tile::press_chord(&mut world, "mod+shift+m");
    super::chat_tile::press_chord(&mut world, "mod+down");
    press(&mut world, Key::Enter);
    shell_bound_as(&mut world, None, "pi");
    press(&mut world, Key::Left);
    let cancels = (sent(&world, "chat_sign_in_answer").iter())
        .filter(|a| a["cancel"] == true)
        .count();
    assert_eq!(cancels, 1, "Left in the shell cancels the sign-in");
    assert_eq!(focused(&world).as_deref(), Some(FILTER));
    assert!(shows(&world, &part("sign_in")), "{}", world.screen());
    press(&mut world, Key::Escape);
    send_words(&mut world, "hello");
    assert!(!shows(&world, CARD));
    assert_eq!(sent(&world, "chat_send").len(), 1);
    assert_eq!(
        sent(&world, "chat_sign_in").len(),
        1,
        "Send signs in to nothing"
    );
}

#[test]
fn a_provider_that_never_says_whether_it_is_signed_in_offers_its_models_and_its_sign_in() {
    let daemon = catalogued(Daemon::scripted());
    daemon.on("chat_providers", |_| providers("unconfirmed"));
    daemon.on("chat_sign_in", |_| sign_in("waiting", None));
    let mut world = start_as(with_opencode(daemon), chat_session(None));
    emit(&mut world, 1, true, timeline(rows(), idle()));
    send_words(&mut world, "hello");
    assert!(!shows(&world, CARD), "its chat does not wait on a setup");

    super::chat_tile::press_chord(&mut world, "mod+shift+m");
    let offered: Vec<String> = (super::settings::harness_catalogs::options(&world, "models")
        .into_iter())
    .map(|(name, _, _)| name)
    .collect();
    assert!(
        offered.iter().any(|name| name.starts_with("Model A")),
        "its models are offered: {offered:?}"
    );
    assert_eq!(
        named(&world, "settings.route-picker.unconfirmed").as_deref(),
        Some("Script does not say whether you are signed in")
    );
    click(&mut world, "settings.route-picker.sign_in");
    let asked: Vec<Value> = (sent(&world, "chat_sign_in").iter())
        .map(|sent| sent["agent"].clone())
        .collect();
    assert_eq!(asked, [json!("opencode")]);
    let spawned = sent(&world, "spawn_session");
    assert_eq!(spawned.len(), 1, "the sign-in runs in its shell");
    assert_eq!(
        spawned[0]["typed"],
        "CLAUDE_CONFIG_DIR='/home/me/.claude two' claude auth login"
    );
}

pub(super) mod connections;

fn picker_escaped_before_reply() -> (World, Value) {
    let daemon = Daemon::scripted();
    daemon.on("chat_sign_in", |_| Vec::new());
    daemon.on("attach_session", attached);
    let mut world = opened(daemon, chat_session(None), "signed_out");
    send_words(&mut world, "carry on");
    click(&mut world, &part("sign_in"));
    let reqs = sent(&world, "chat_sign_in");
    assert_eq!(reqs.len(), 1);
    press(&mut world, Key::Escape);
    assert!(!shows(&world, CARD));
    (world, reqs[0].clone())
}

fn late_waiting_reply() -> Value {
    let mut reply = sign_in("waiting", None);
    reply["sign_in"]["command"] = json!([
        "/home/me/My Tools/agent",
        "login",
        "--config",
        "/path/with space"
    ]);
    reply
}

fn picker_reply_after_escape() -> World {
    let (mut world, req) = picker_escaped_before_reply();
    world.daemon.reply_to(&req, late_waiting_reply());
    world.settle();
    assert!(!shows(&world, CARD));
    assert!(sent(&world, "spawn_session").is_empty());
    assert!(sent(&world, "chat_sign_in_answer").is_empty());
    assert!(sent(&world, "unregister").is_empty());
    world
}

fn remove_all_chat_panes(world: &mut World) {
    world.daemon.emit(ProfileArrangementChangedMessage {
        profile: Profile {
            id: ProfileID::new("work"),
            name: "Work".into(),
            current_desktop_id: "work/desktop_1".into(),
            ..Profile::default()
        },
        desktops: vec![Desktop {
            id: "work/desktop_1".into(),
            profile_id: ProfileID::new("work"),
            name: "Desktop 1".into(),
            order_key: "1".into(),
            revision: 2,
            ..Desktop::default()
        }],
        ..ProfileArrangementChangedMessage::new()
    });
    world.settle();
}

#[test]
fn closing_chat_after_late_sign_in_reply_cancels_without_spawning_or_unregistering() {
    let mut world = picker_reply_after_escape();
    remove_all_chat_panes(&mut world);
    let answers = sent(&world, "chat_sign_in_answer");
    assert_eq!(answers.len(), 1);
    assert_eq!(answers[0]["cancel"], true);
    assert_eq!(answers[0]["flow"], "flow-1");
    assert!(sent(&world, "spawn_session").is_empty());
    assert!(sent(&world, "unregister").is_empty());
    draft_saves(&mut world);
    assert!(world.runtime_is_at_rest());

    let (mut world, req) = picker_escaped_before_reply();
    remove_all_chat_panes(&mut world);
    assert!(sent(&world, "chat_sign_in_answer").is_empty());
    world.daemon.reply_to(&req, late_waiting_reply());
    world.settle();
    let answers = sent(&world, "chat_sign_in_answer");
    assert_eq!(
        answers.len(),
        1,
        "late Waiting reply after closing the last chat cancels immediately"
    );
    assert_eq!(answers[0]["cancel"], true);
    assert_eq!(answers[0]["flow"], "flow-1");
    assert!(sent(&world, "spawn_session").is_empty());
    assert!(sent(&world, "unregister").is_empty());
    draft_saves(&mut world);
    assert!(world.runtime_is_at_rest());
}

fn bind_latest_spawn(world: &mut World, host: Option<&str>, terminal_id: &str) -> String {
    let session_id = sent(world, "spawn_session")
        .last()
        .expect("spawn_session sent")["id"]
        .as_str()
        .unwrap()
        .to_owned();
    bind_shell(world, host, "opencode", &session_id, terminal_id);
    session_id
}

#[test]
fn reopening_picker_after_late_sign_in_reply_spawns_once_at_layout_size_with_short_command() {
    let mut world = picker_reply_after_escape();
    assert!(sent(&world, "spawn_session").is_empty());
    press(&mut world, Key::Enter);
    assert!(shows(&world, CARD));
    assert_eq!(sent(&world, "chat_sign_in").len(), 1);
    let spawns = sent(&world, "spawn_session");
    assert_eq!(spawns.len(), 1);
    assert_eq!(
        spawns[0]["typed"],
        "CLAUDE_CONFIG_DIR='/home/me/.claude two' '/home/me/My Tools/agent' login --config '/path/with space'"
    );
    bind_latest_spawn(&mut world, None, "rt-sign");
    assert_eq!(slots(&world, "rt-sign"), 1);
    assert_eq!(
        named(&world, &part("command")).as_deref(),
        Some("agent login --config /path/with space")
    );
    let (cols, rows) = world.terminal_size("rt-sign");
    assert_eq!(
        (&spawns[0]["cols"], &spawns[0]["rows"]),
        (&json!(cols), &json!(rows))
    );
    assert_eq!(sent(&world, "spawn_session").len(), 1);
    draft_saves(&mut world);
    assert!(world.runtime_is_at_rest());

    let (mut world, req) = picker_escaped_before_reply();
    press(&mut world, Key::Enter);
    assert!(shows(&world, CARD));
    assert_eq!(sent(&world, "chat_sign_in").len(), 1);
    assert!(sent(&world, "spawn_session").is_empty());
    world.daemon.reply_to(&req, late_waiting_reply());
    world.settle();
    assert_eq!(sent(&world, "chat_sign_in").len(), 1);
    let spawns = sent(&world, "spawn_session");
    assert_eq!(
        spawns.len(),
        1,
        "reopening picker before reply spawns once when Waiting arrives"
    );
    bind_latest_spawn(&mut world, None, "rt-sign");
    assert_eq!(slots(&world, "rt-sign"), 1);
    let (cols, rows) = world.terminal_size("rt-sign");
    assert_eq!(
        (&spawns[0]["cols"], &spawns[0]["rows"]),
        (&json!(cols), &json!(rows))
    );
    assert!(sent(&world, "chat_sign_in_answer").is_empty());
    draft_saves(&mut world);
    assert!(world.runtime_is_at_rest());
}

#[test]
fn short_window_keeps_picker_sign_in_terminal_and_hints_inside_popover_and_preserves_normal_height()
{
    let picker_world = |window: (f32, f32), ui_scale: Option<&str>| {
        let daemon = Daemon::scripted();
        daemon.on("chat_sign_in", |_| sign_in("waiting", None));
        daemon.on("attach_session", attached);
        let mut world = opened(daemon, chat_session(None), "signed_out");
        if let Some(scale) = ui_scale {
            world.daemon.emit(SettingsUpdatedMessage {
                settings: Some([("uiScale".into(), scale.into())].into()),
                ..SettingsUpdatedMessage::new()
            });
            world.settle();
        }
        world.resize(window);
        send_words(&mut world, "carry on");
        click(&mut world, &part("sign_in"));
        bind_latest_spawn(&mut world, None, "rt-sign");
        world
    };

    let mut wide = picker_world((1440.0, 900.0), None);
    let wide_setup = wide.runtime().presented(CARD).unwrap().0;
    assert!(
        (wide_setup[3] - 294.0).abs() <= 2.0,
        "normal window preserves COLUMNS_TALL (302 - 2*RING_REACH = 294 pt), got {wide_setup:?}"
    );
    draft_saves(&mut wide);
    assert!(wide.runtime_is_at_rest());

    let mut world = picker_world((800.0, 600.0), Some("1.5"));
    let bounds = |w: &World, k: &str| w.runtime().presented(k).expect(k).0;
    let window = bounds(&world, "window");
    let picker = bounds(&world, "settings.route-picker");
    let setup = bounds(&world, CARD);
    let terminal = bounds(&world, "terminal.rt-sign");
    let link_hint = bounds(&world, &part("hint"));
    let footer_hint = bounds(&world, "settings.route-picker.hint.0");
    let inside = |outer: [f32; 4], inner: [f32; 4]| {
        inner[0] >= outer[0] - 0.5
            && inner[1] >= outer[1] - 0.5
            && inner[0] + inner[2] <= outer[0] + outer[2] + 0.5
            && inner[1] + inner[3] <= outer[1] + outer[3] + 0.5
    };
    assert!(
        inside(window, picker),
        "short window keeps sign-in picker inside the window: window={window:?} picker={picker:?}"
    );
    assert!(
        setup[3] < wide_setup[3],
        "short window shrinks setup pane below normal height: setup={setup:?} wide={wide_setup:?}"
    );
    assert!(
        inside(picker, setup)
            && inside(picker, terminal)
            && inside(picker, link_hint)
            && inside(picker, footer_hint),
        "short window keeps terminal and hints inside popover: picker={picker:?} setup={setup:?} terminal={terminal:?} link_hint={link_hint:?} footer_hint={footer_hint:?}"
    );
    assert!(
        setup[1] + setup[3] <= footer_hint[1] + 0.5,
        "terminal sits above picker footer hints without overlap: setup={setup:?} footer_hint={footer_hint:?}"
    );
    let spawns = sent(&world, "spawn_session");
    let (cols, rows) = world.terminal_size("rt-sign");
    assert_eq!(
        (&spawns[0]["cols"], &spawns[0]["rows"]),
        (&json!(cols), &json!(rows)),
        "narrow picker spawns at its shrunk viewport size"
    );
    draft_saves(&mut world);
    assert!(world.runtime_is_at_rest());

    let mut ordinary = opened(catalogued(Daemon::scripted()), chat_session(None), "ready");
    ordinary.resize((1440.0, 900.0));
    super::chat_tile::press_chord(&mut ordinary, "mod+shift+m");
    let chip_key = format!("settings.route.chat.{}", super::chat_tile::SESSION);
    let wide_picker = bounds(&ordinary, "settings.route-picker");
    let chip = bounds(&ordinary, &chip_key);
    assert!(
        wide_picker[1] + wide_picker[3] <= chip[1] + 1.0
            || wide_picker[1] >= chip[1] + chip[3] - 1.0,
        "ordinary picker stays anchored beside its chip on a normal window: picker={wide_picker:?} chip={chip:?}"
    );
    press(&mut ordinary, Key::Escape);
    ordinary.daemon.emit(SettingsUpdatedMessage {
        settings: Some([("uiScale".into(), "1.5".into())].into()),
        ..SettingsUpdatedMessage::new()
    });
    ordinary.settle();
    ordinary.resize((800.0, 600.0));
    super::chat_tile::press_chord(&mut ordinary, "mod+shift+m");
    let picker = bounds(&ordinary, "settings.route-picker");
    let models = bounds(&ordinary, "settings.route-picker.models");
    let hint = bounds(&ordinary, "settings.route-picker.hint.0");
    let ord_window = bounds(&ordinary, "window");
    assert!(
        inside(ord_window, picker) && inside(picker, models) && inside(picker, hint),
        "ordinary picker fits cleanly inside short window: window={ord_window:?} picker={picker:?} models={models:?} hint={hint:?}"
    );
    assert!(
        models[1] + models[3] <= hint[1] + 0.5,
        "ordinary picker models sit above footer hints: models={models:?} hint={hint:?}"
    );
    assert!(ordinary.runtime_is_at_rest());
}

#[test]
fn retrying_sign_in_before_cancelled_shell_unbinds_spawns_a_new_shell_at_layout_size() {
    let daemon = Daemon::scripted();
    let mut second = sign_in("waiting", None);
    second["sign_in"]["flow"] = json!("flow-2");
    daemon.answer_in_turn(
        "chat_sign_in",
        [
            attn_testkit::Answer::Reply(sign_in("waiting", None)),
            attn_testkit::Answer::Reply(second),
        ],
    );
    daemon.on("chat_sign_in_answer", |_| Vec::new());
    daemon.on("attach_session", attached);
    let mut world = opened(daemon, on_outpost(), "signed_out");
    reached(&mut world, "reachable");
    send_words(&mut world, "carry on");
    click(&mut world, &part("sign_in"));

    let first_id = bind_latest_spawn(&mut world, Some("outpost-1"), "rt-first");
    assert_eq!(slots(&world, "rt-first"), 1);

    press(&mut world, Key::Left);
    let answers = sent(&world, "chat_sign_in_answer");
    assert_eq!(answers.len(), 1);
    assert_eq!(answers[0]["flow"], "flow-1");
    assert_eq!(answers[0]["cancel"], true);
    assert_eq!(sent(&world, "unregister")[0]["id"], first_id);
    assert!(shows(&world, &part("sign_in")));

    click(&mut world, &part("sign_in"));
    assert_eq!(sent(&world, "chat_sign_in").len(), 2);
    let spawns_before_unbind = sent(&world, "spawn_session");
    assert_eq!(
        spawns_before_unbind.len(),
        2,
        "retry spawns a second shell even while the cancelled shell is still unregistering"
    );
    let second_id = spawns_before_unbind[1]["id"].as_str().unwrap().to_owned();
    assert_ne!(second_id, first_id);

    world.daemon.emit(TerminalBindingsUpdatedMessage {
        terminal_bindings: Vec::new(),
        ..TerminalBindingsUpdatedMessage::new()
    });
    bind_shell(
        &mut world,
        Some("outpost-1"),
        "opencode",
        &second_id,
        "rt-second",
    );
    assert_eq!(slots(&world, "rt-second"), 1);
    let (cols, rows) = world.terminal_size("rt-second");
    assert_eq!(
        (
            &spawns_before_unbind[1]["cols"],
            &spawns_before_unbind[1]["rows"]
        ),
        (&json!(cols), &json!(rows))
    );

    let mut cancelled = sign_in("cancelled", None);
    cancelled["sign_in"]["flow"] = json!("flow-1");
    world.daemon.reply_to(&answers[0], cancelled);
    world.settle();
    assert_eq!(
        slots(&world, "rt-second"),
        1,
        "delayed cancellation receipt for flow-1 leaves flow-2's terminal open"
    );
    assert_eq!(sent(&world, "spawn_session").len(), 2);
    assert_eq!(sent(&world, "unregister").len(), 1);

    world.gesture(|app| app.type_text("x"));
    let typed = sent(&world, "pty_input");
    assert_eq!(
        typed.len(),
        1,
        "replacement shell still receives keyboard input after late cancel ack"
    );
    assert_eq!(typed[0]["id"], "rt-second");
    assert_eq!(typed[0]["data"], "x");
    draft_saves(&mut world);
    assert!(world.runtime_is_at_rest());
}
