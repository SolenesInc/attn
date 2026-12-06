//! A chat's provider set up in the model picker: a chat whose provider is not ready opens the
//! picker on the provider's setup, as a new chat and on Send or Continue, with the composer's
//! words kept. The setup signs in, in a shell on the chat's machine or on a page, or downloads
//! the provider, and lands on the provider's models.

use attn_app::{Action, Binding, Keymap};
use attn_protocol::{
    AttachResultMessage, ChatInstall, ChatInstallResultMessage, ChatProvider,
    ChatProvidersResultMessage, ChatSignIn, ChatSignInPlace, ChatSignInResultMessage, Desktop,
    OutpostInfo, OutpostsUpdatedMessage, Profile, ProfileArrangementChangedMessage, Session,
    SessionRegisteredMessage, TerminalBinding, TerminalBindingsUpdatedMessage,
};
use attn_testkit::{Daemon, Target, World, key_event, message};
use rune::Key;
use serde_json::{Value, json};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;

use super::chat_tile::{change, emit, idle, press, rows, sigma, start_as, timeline};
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
        status: status.into(),
        sign_in: vec!["terminal".into()],
        ..ChatProvider::default()
    }
}

fn listed(provider: ChatProvider) -> Value {
    message(ChatProvidersResultMessage {
        host: String::new(),
        agent: "sigma".into(),
        providers: Some(vec![provider]),
        success: true,
        ..ChatProvidersResultMessage::new()
    })
}

pub(super) fn providers(status: &str) -> Value {
    listed(script(status))
}

fn sign_in(phase: &str, message_words: Option<&str>) -> Value {
    message(ChatSignInResultMessage {
        sign_in: Some(ChatSignIn {
            provider: "script".into(),
            flow: "flow-1".into(),
            phase: phase.into(),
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
            ..ChatSignIn::default()
        }),
        success: true,
        ..ChatSignInResultMessage::new()
    })
}

fn on_outpost() -> Session {
    Session {
        host: Some("outpost-1".into()),
        ..sigma(None)
    }
}

/// A chat on `session`'s machine whose provider answers `status`.
fn opened(daemon: Daemon, session: Session, status: &'static str) -> World {
    daemon.on("chat_providers", move |_| providers(status));
    let mut world = start_as(with_sigma(daemon), session);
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

/// A daemon that offers Sigma, the chat harness whose providers the picker lists.
pub(super) fn with_sigma(daemon: Daemon) -> Daemon {
    let mut harness = attn_testkit::built_in_harnesses()[0].clone();
    harness.id = "sigma".into();
    harness.name = "Sigma".into();
    harness.options.discovery = true;
    harness.chat = true;
    harness.offered = true;
    daemon.harnesses(vec![harness])
}

/// A Sigma whose discovery lists `script/model-a` for the provider `script`, and a chat that
/// takes a picked model and words.
fn catalogued(daemon: Daemon) -> Daemon {
    let daemon = with_sigma(daemon);
    daemon.on("harness_models", |_| {
        message(attn_protocol::HarnessModelsResultMessage {
            success: true,
            models: vec![attn_protocol::HarnessModel {
                provider: "script".into(),
                family: Some("model-a".into()),
                ..super::settings::harness_catalogs::model(
                    "sigma",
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
    shell_bound_for(world, host, "script");
}

/// The home answers the sign-in shell's spawn: the shell's session on `host`, then its binding
/// to the sign-in of `provider`.
pub(crate) fn shell_bound_for(world: &mut World, host: Option<&str>, provider: &str) {
    world.daemon.emit(SessionRegisteredMessage {
        session: Session {
            id: SHELL.into(),
            label: SHELL.into(),
            agent: "shell".into(),
            state: "idle".into(),
            directory: "/home/me".into(),
            host: host.map(str::to_owned),
            profile_id: "work".into(),
            ..Session::default()
        },
        ..SessionRegisteredMessage::new()
    });
    world.daemon.emit(TerminalBindingsUpdatedMessage {
        terminal_bindings: vec![TerminalBinding {
            ask_id: None,
            move_check: None,
            chat_sign_in: Some(ChatSignInPlace {
                agent: "sigma".into(),
                provider: provider.into(),
            }),
            session_id: SHELL.into(),
            terminal_id: "rt-sign".into(),
        }],
        ..TerminalBindingsUpdatedMessage::new()
    });
    world.settle();
}

pub(super) fn browser_sign_in(phase: &str) -> Value {
    message(ChatSignInResultMessage {
        sign_in: Some(ChatSignIn {
            provider: "script".into(),
            flow: "flow-1".into(),
            phase: phase.into(),
            url: (phase == "waiting").then(|| "https://auth.example.com/authorize?state=s1".into()),
            ..ChatSignIn::default()
        }),
        success: true,
        ..ChatSignInResultMessage::new()
    })
}

#[test]
fn a_new_chat_whose_provider_is_not_ready_opens_the_picker_on_its_setup_once() {
    let daemon = Daemon::scripted();
    daemon.on("chat_providers", |_| providers("signed_out"));
    let mut world = start_as(with_sigma(daemon), sigma(None));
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
        Some("Not signed in on this machine")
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
    let mut world = opened(Daemon::scripted(), sigma(None), "signed_out");
    let listed = sent(&world, "chat_providers");
    assert_eq!(listed.len(), 1, "the chat's provider is listed once");
    assert_eq!(listed[0]["agent"], "sigma");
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
        Some("Not signed in on this machine")
    );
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
fn a_ready_provider_opens_no_setup_and_send_sends() {
    let mut world = opened(Daemon::scripted(), sigma(None), "ready");
    send_words(&mut world, "carry on");
    assert!(!shows(&world, CARD));
    assert_eq!(sent(&world, "chat_send").len(), 1);
}

#[test]
fn a_chat_whose_provider_answers_nothing_opens_no_setup_and_sends() {
    let mut world = start_as(with_sigma(Daemon::scripted()), sigma(None));
    emit(&mut world, 1, true, timeline(rows(), idle()));
    send_words(&mut world, "carry on");
    assert!(!shows(&world, CARD));
    assert_eq!(sent(&world, "chat_send").len(), 1);
}

#[test]
fn sign_in_runs_the_command_in_a_shell_on_the_chats_machine_and_its_exit_answers_the_sign_in() {
    let daemon = Daemon::scripted();
    daemon.on("chat_sign_in", |_| sign_in("waiting", None));
    daemon.on("attach_session", |r| {
        message(AttachResultMessage {
            id: r["id"].as_str().unwrap().into(),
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
        Some("Not signed in on studio"),
        "the setup names the outpost, not its id"
    );
    click(&mut world, &part("sign_in"));
    let asked = sent(&world, "chat_sign_in");
    assert_eq!(asked.len(), 1);
    assert_eq!(
        (&asked[0]["host"], &asked[0]["agent"], &asked[0]["provider"]),
        (&json!("outpost-1"), &json!("sigma"), &json!("script"))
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
        json!({"agent": "sigma", "provider": "script"})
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
            id: r["id"].as_str().unwrap().into(),
            success: true,
            running: Some(true),
            ..AttachResultMessage::new()
        })
    });
    let mut world = opened(daemon, sigma(None), "signed_out");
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
            id: r["id"].as_str().unwrap().into(),
            success: true,
            running: Some(true),
            ..AttachResultMessage::new()
        })
    });
    let mut world = opened(daemon, sigma(None), "signed_out");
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
    let mut world = opened(daemon, sigma(None), "signed_out");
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
            id: r["id"].as_str().unwrap().into(),
            success: true,
            running: Some(true),
            ..AttachResultMessage::new()
        })
    });
    let mut world = opened(daemon, sigma(None), "signed_out");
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
    let mut world = opened(Daemon::scripted(), sigma(None), "signed_out");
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
    let mut world = opened(daemon, sigma(None), "signed_out");
    send_words(&mut world, "carry on");
    click(&mut world, &part("sign_in"));
    shell_bound(&mut world, None);
    world.daemon.emit(ProfileArrangementChangedMessage {
        profile: Profile {
            id: "work".into(),
            name: "Work".into(),
            current_desktop_id: "work/desktop_1".into(),
            ..Profile::default()
        },
        desktops: vec![Desktop {
            id: "work/desktop_1".into(),
            profile_id: "work".into(),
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
fn a_run_the_provider_signed_out_reads_the_account_again_and_continue_opens_the_setup() {
    let daemon = Daemon::scripted();
    let mut world = opened(daemon, sigma(None), "ready");
    world
        .daemon
        .on("chat_providers", |_| providers("signed_out"));
    let ended = json!({"_tag": "end", "id": "e5", "entry": 5, "outcome": "failed",
                       "reason": "signed_out", "provider": "script"});
    change(&mut world, 2, json!([["s", ["rows", 3], ended]]));
    let listed = sent(&world, "chat_providers");
    assert_eq!(listed.last().unwrap()["refresh"], true, "{listed:?}");
    assert!(!shows(&world, CARD), "the setup waits for the person");
    click(&mut world, "tile.c.chat.continue");
    assert!(
        sent(&world, "chat_continue").is_empty(),
        "Continue waits for the account too"
    );
    assert_eq!(
        said(&world).as_deref(),
        Some("Not signed in on this machine")
    );
}

#[test]
fn a_sign_in_with_a_page_opens_it_on_this_machine_and_waits_for_its_end() {
    let daemon = Daemon::scripted();
    daemon.on("chat_sign_in", |_| browser_sign_in("waiting"));
    let mut world = opened(daemon, on_outpost(), "signed_out");
    send_words(&mut world, "carry on");
    click(&mut world, &part("sign_in"));
    assert_eq!(
        world.opened_links(),
        vec!["https://auth.example.com/authorize?state=s1".to_owned()],
        "the page opens in the browser on the app's machine"
    );
    assert!(
        sent(&world, "spawn_session").is_empty(),
        "a page needs no shell"
    );
    let waiting = sent(&world, "chat_sign_in_answer");
    assert_eq!(waiting.len(), 1, "the app waits for the sign-in's end");
    assert_eq!(waiting[0]["host"], "outpost-1");
    assert!(
        waiting[0]["exited"].is_null() && waiting[0]["cancel"].is_null(),
        "{}",
        waiting[0]
    );
    assert_eq!(
        said(&world).as_deref(),
        Some("Finish signing in in your browser")
    );
    click(&mut world, &part("open"));
    assert_eq!(
        world.opened_links().len(),
        1,
        "Open again opens the page again"
    );
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_page_sign_in_that_ends_reads_the_account_again_and_the_setup_goes() {
    let daemon = Daemon::scripted();
    daemon.on("chat_sign_in", |_| browser_sign_in("waiting"));
    daemon.answer_in_turn("chat_sign_in_answer", [attn_testkit::Answer::Hold]);
    let mut world = opened(daemon, sigma(None), "signed_out");
    send_words(&mut world, "carry on");
    click(&mut world, &part("sign_in"));
    world.daemon.on("chat_providers", |_| providers("ready"));
    let request = sent(&world, "chat_sign_in_answer")[0]["request_id"].clone();
    let mut ended = browser_sign_in("succeeded");
    ended["request_id"] = request;
    world.daemon.emit(ended);
    world.settle();
    assert_eq!(
        sent(&world, "chat_providers").last().unwrap()["refresh"],
        true
    );
    assert!(!shows(&world, CARD));
}

#[test]
fn a_sign_in_shell_left_for_a_provider_that_reads_ready_ends_and_signs_in_to_nothing() {
    let mut world = opened(Daemon::scripted(), sigma(None), "ready");
    shell_bound(&mut world, None);
    assert!(
        sent(&world, "chat_sign_in").is_empty(),
        "nothing to pick up"
    );
    assert!(
        sent(&world, "unregister").iter().any(|r| r["id"] == SHELL),
        "the shell of a ready provider ends"
    );
}

#[test]
fn a_sign_in_the_home_cancelled_offers_to_try_again() {
    let daemon = Daemon::scripted();
    daemon.on("chat_sign_in", |_| browser_sign_in("waiting"));
    daemon.answer_in_turn(
        "chat_sign_in_answer",
        [attn_testkit::Answer::Hold, attn_testkit::Answer::Hold],
    );
    let mut world = opened(daemon, sigma(None), "signed_out");
    send_words(&mut world, "carry on");
    click(&mut world, &part("sign_in"));
    let request = sent(&world, "chat_sign_in_answer")[0]["request_id"].clone();
    let mut ended = browser_sign_in("cancelled");
    ended["request_id"] = request;
    world.daemon.emit(ended);
    world.settle();
    assert!(shows(&world, &part("retry")), "{}", world.screen());
    click(&mut world, &part("retry"));
    assert_eq!(sent(&world, "chat_sign_in").len(), 2);
}

fn settings_chord(world: &mut World) {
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
    let mut world = opened(daemon, sigma(None), "signed_out");
    settings_chord(&mut world);
    click(&mut world, "settings.nav.agents");
    let row = "settings.accounts.home.sigma.script";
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
        !shows(&world, "settings.nav.agents"),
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
        agent: "sigma".into(),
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
            state: "connected".into(),
            reach: reach.into(),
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
    let mut world = start_as(with_sigma(daemon), on_outpost());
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

#[test]
fn a_chat_harness_that_lists_no_providers_is_not_asked_again() {
    let daemon = Daemon::scripted();
    daemon.on("chat_providers", |_| {
        message(ChatProvidersResultMessage {
            host: "outpost-1".into(),
            agent: "sigma".into(),
            providers: Some(Vec::new()),
            success: true,
            ..ChatProvidersResultMessage::new()
        })
    });
    let mut world = start_as(with_sigma(daemon), on_outpost());
    emit(&mut world, 1, true, timeline(rows(), idle()));
    reached(&mut world, "unreachable");
    reached(&mut world, "reachable");
    assert_eq!(sent(&world, "chat_providers").len(), 1);
    assert!(!shows(&world, CARD));
}

const PAGE: &str = "https://auth.example.com/authorize?state=s1";
const ELSEWHERE: &str = "https://auth.example.com/callback?state=s9&code=c9";

fn focused(world: &World) -> Option<String> {
    world.screen().focused().and_then(|n| n.key)
}

fn pasted(world: &World) -> Vec<String> {
    (sent(world, "chat_sign_in_answer").iter())
        .filter_map(|r| r["pasted"].as_str().map(str::to_owned))
        .collect()
}

#[test]
fn a_page_sign_in_takes_a_paste_and_a_picker_closed_mid_setup_opens_on_the_same_step() {
    let daemon = Daemon::scripted();
    daemon.on("chat_sign_in", |_| browser_sign_in("waiting"));
    daemon.on("chat_sign_in_answer", |request| {
        match request["pasted"].as_str() {
            None => Vec::new(),
            Some(ELSEWHERE) => vec![message(ChatSignInResultMessage {
                sign_in: Some(ChatSignIn {
                    provider: "script".into(),
                    flow: "flow-1".into(),
                    phase: "waiting".into(),
                    url: Some(PAGE.into()),
                    message: Some("That address is from another sign-in.".into()),
                    ..ChatSignIn::default()
                }),
                success: true,
                ..ChatSignInResultMessage::new()
            })],
            Some(_) => vec![browser_sign_in("succeeded")],
        }
    });
    let mut world = opened(daemon, sigma(None), "signed_out");
    send_words(&mut world, "carry on");
    press(&mut world, Key::Enter);
    assert_eq!(
        focused(&world),
        Some(part("paste")),
        "the keyboard waits in the paste field"
    );
    world.gesture(|app| app.type_text(ELSEWHERE));
    world.settle();
    press(&mut world, Key::Enter);
    assert_eq!(pasted(&world), vec![ELSEWHERE.to_owned()]);
    assert_eq!(
        named(&world, &part("refused")).as_deref(),
        Some("That address is from another sign-in.")
    );
    assert!(shows(&world, &part("open")) && shows(&world, &part("copy")));
    assert_eq!(
        focused(&world),
        Some(part("paste")),
        "the emptied field takes the next paste"
    );

    press(&mut world, Key::Escape);
    assert!(!shows(&world, CARD), "Escape closes the picker");
    assert_eq!(focused(&world), Some(COMPOSER.to_owned()));
    assert!(
        (sent(&world, "chat_sign_in_answer").iter()).all(|r| r["cancel"].is_null()),
        "the sign-in runs on"
    );
    press(&mut world, Key::Enter);
    assert_eq!(
        named(&world, &part("refused")).as_deref(),
        Some("That address is from another sign-in."),
        "the setup opens again on the step it was at"
    );
    assert_eq!(focused(&world), Some(part("paste")));

    world.daemon.on("chat_providers", |_| providers("ready"));
    world.gesture(|app| app.type_text("  code-1 "));
    world.settle();
    press(&mut world, Key::Enter);
    assert_eq!(
        pasted(&world),
        vec![ELSEWHERE.to_owned(), "code-1".to_owned()]
    );
    assert!(
        (sent(&world, "chat_sign_in_answer").iter()).all(|r| r["flow"] == "flow-1"),
        "each answer goes to the sign-in's flow"
    );
    assert_eq!(
        sent(&world, "chat_providers").last().unwrap()["refresh"],
        true
    );
    assert!(!shows(&world, CARD), "{}", world.screen());
}

#[test]
fn copy_link_copies_the_sign_in_page_to_open_it_elsewhere() {
    let daemon = Daemon::scripted();
    daemon.on("chat_sign_in", |_| browser_sign_in("waiting"));
    daemon.answer_in_turn("chat_sign_in_answer", [attn_testkit::Answer::Hold]);
    let mut world = opened(daemon, on_outpost(), "signed_out");
    send_words(&mut world, "carry on");
    click(&mut world, &part("sign_in"));
    click(&mut world, &part("copy"));
    assert_eq!(
        world.clipboard.text().map(|t| t.to_string()).as_deref(),
        Some(PAGE)
    );
}

fn installed(phase: &str, status: &str, why: Option<&str>) -> Value {
    message(ChatInstallResultMessage {
        host: String::new(),
        agent: "sigma".into(),
        install: Some(ChatInstall {
            provider: "script".into(),
            phase: phase.into(),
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
        agent: "sigma".into(),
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
    let mut world = start_as(with_sigma(daemon), sigma(None));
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
        (
            &asked[0]["agent"],
            &asked[0]["provider"],
            &asked[0]["cancel"]
        ),
        (&json!("sigma"), &json!("script"), &Value::Null)
    );
    assert_eq!(
        said(&world).as_deref(),
        Some("Downloading to this machine…")
    );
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
        Some("Not signed in on this machine")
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
    let mut world = start_as(with_sigma(daemon), sigma(None));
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
fn a_provider_attn_cannot_install_says_so_without_a_download() {
    let daemon = Daemon::scripted();
    daemon.on("chat_providers", |_| {
        listed(ChatProvider {
            message: Some("Install Script from its site.".into()),
            ..script("not_installed")
        })
    });
    let mut world = start_as(with_sigma(daemon), sigma(None));
    emit(&mut world, 1, true, timeline(rows(), idle()));
    send_words(&mut world, "hello");
    assert_eq!(
        said(&world).as_deref(),
        Some("Install Script from its site.")
    );
    assert!(!shows(&world, &part("install")));
}

#[test]
fn try_again_after_a_paste_the_home_could_not_answer_starts_with_an_empty_field() {
    let daemon = Daemon::scripted();
    daemon.on("chat_sign_in", |_| browser_sign_in("waiting"));
    daemon.on("chat_sign_in_answer", |request| {
        match request["pasted"].as_str() {
            None => Vec::new(),
            Some(_) => vec![message(ChatSignInResultMessage {
                success: false,
                error: Some("the sign-in is no longer running".into()),
                ..ChatSignInResultMessage::new()
            })],
        }
    });
    let mut world = opened(daemon, sigma(None), "signed_out");
    send_words(&mut world, "carry on");
    press(&mut world, Key::Enter);
    world.gesture(|app| app.type_text("code-1"));
    world.settle();
    press(&mut world, Key::Enter);
    assert!(shows(&world, &part("retry")), "{}", world.screen());
    click(&mut world, &part("retry"));
    assert_eq!(
        world
            .screen()
            .get(Target::key(part("paste")))
            .value
            .as_deref(),
        Some(""),
        "a new sign-in does not offer the old paste again"
    );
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
    let mut world = start_as(with_sigma(daemon), sigma(None));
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

#[test]
fn a_chat_signs_in_with_a_pasted_code_by_keyboard_alone_and_sends_the_words_that_waited() {
    let daemon = catalogued(Daemon::scripted());
    daemon.answer_in_turn(
        "chat_providers",
        [
            attn_testkit::Answer::Reply(providers("signed_out")),
            attn_testkit::Answer::Reply(providers("ready")),
        ],
    );
    daemon.on("chat_sign_in", |_| {
        message(ChatSignInResultMessage {
            sign_in: Some(ChatSignIn {
                provider: "script".into(),
                flow: "flow-1".into(),
                phase: "waiting".into(),
                url: Some(PAGE.into()),
                paste: Some("code".into()),
                ..ChatSignIn::default()
            }),
            success: true,
            ..ChatSignInResultMessage::new()
        })
    });
    daemon.on("chat_sign_in_answer", |request| {
        match request["pasted"].as_str() {
            None => Vec::new(),
            Some(_) => vec![signed_in_answer()],
        }
    });
    let mut world = start_as(with_sigma(daemon), sigma(None));
    emit(&mut world, 1, true, timeline(rows(), idle()));
    send_words(&mut world, "carry on");
    assert_eq!(focused(&world).as_deref(), Some(FILTER));
    press(&mut world, Key::Enter);
    assert_eq!(
        said(&world).as_deref(),
        Some("Paste the code Script's page shows you")
    );
    assert_eq!(focused(&world), Some(part("paste")));
    world.gesture(|app| app.type_text("code-1"));
    world.settle();
    press(&mut world, Key::Enter);
    assert_eq!(pasted(&world), ["code-1"]);
    assert!(!shows(&world, CARD), "{}", world.screen());
    press(&mut world, Key::Enter);
    assert_eq!(models_picked(&world), [json!("script/model-a")]);
    assert_eq!(focused(&world), Some(COMPOSER.to_owned()));
    press(&mut world, Key::Enter);
    let sends = sent(&world, "chat_send");
    assert_eq!(sends.len(), 1, "{sends:?}");
    assert!(sends[0].to_string().contains("carry on"), "{}", sends[0]);
}

const OTHER: &str = "sess-other";
const OTHER_COMPOSER: &str = "tile.d.chat.composer";

/// Two chats on one desktop, `c` shelved and `d` shown, that ask the same provider on the
/// home, with words waiting in `d`'s composer.
fn two_chats_waiting(daemon: Daemon) -> World {
    let mut world = start_as(with_sigma(daemon), sigma(None));
    world.daemon.emit(SessionRegisteredMessage {
        session: Session {
            id: OTHER.into(),
            label: "Other".into(),
            ..sigma(None)
        },
        ..SessionRegisteredMessage::new()
    });
    world.daemon.emit(ProfileArrangementChangedMessage {
        profile: Profile {
            id: "work".into(),
            name: "Work".into(),
            current_desktop_id: "work/desktop_1".into(),
            ..Profile::default()
        },
        desktops: vec![Desktop {
            id: "work/desktop_1".into(),
            profile_id: "work".into(),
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
                    session_id: session.into(),
                    kind: "chat".into(),
                    ..attn_protocol::DesktopPane::default()
                })
                .collect(),
            revision: 2,
            ..Desktop::default()
        }],
        ..ProfileArrangementChangedMessage::new()
    });
    world.settle();
    emit(&mut world, 1, true, timeline(rows(), idle()));
    world.daemon.deliver(
        &format!("wire-client/{OTHER}"),
        1,
        true,
        &timeline(rows(), idle()),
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
            phase: "succeeded".into(),
            message: Some("me@example.com".into()),
            ..ChatSignIn::default()
        }),
        success: true,
        ..ChatSignInResultMessage::new()
    })
}

fn page_sign_in_held(daemon: &Daemon) {
    daemon.answer_in_turn(
        "chat_providers",
        [
            attn_testkit::Answer::Reply(providers("signed_out")),
            attn_testkit::Answer::Reply(providers("ready")),
        ],
    );
    daemon.on("chat_sign_in", |_| browser_sign_in("waiting"));
    daemon.on("chat_sign_in_answer", |request| {
        match request["pasted"].as_str() {
            None => Vec::new(),
            Some(_) => vec![browser_sign_in("verifying")],
        }
    });
}

#[test]
fn a_setup_send_opened_gives_the_keyboard_back_to_the_chat_whose_words_wait() {
    let daemon = Daemon::scripted();
    page_sign_in_held(&daemon);
    let mut world = two_chats_waiting(daemon);
    press(&mut world, Key::Enter);
    press(&mut world, Key::Enter);
    assert_eq!(focused(&world), Some(part("paste")));
    world.gesture(|app| app.type_text("code-1"));
    world.settle();
    press(&mut world, Key::Enter);
    assert_eq!(said(&world).as_deref(), Some("Checking your account…"));
    let held = sent(&world, "chat_sign_in_answer");
    let waiting = held.iter().find(|a| a["pasted"].is_null()).unwrap().clone();
    world.daemon.reply_to(&waiting, signed_in_answer());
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
    page_sign_in_held(&daemon);
    let mut world = two_chats_waiting(daemon);
    press(&mut world, Key::Enter);
    press(&mut world, Key::Enter);
    press(&mut world, Key::Escape);
    click(
        &mut world,
        &format!("sidebar.session.{}", super::chat_tile::SESSION),
    );
    let moved_to = focused(&world);
    assert_ne!(moved_to, Some(OTHER_COMPOSER.to_owned()));
    let held = sent(&world, "chat_sign_in_answer");
    world.daemon.reply_to(&held[0], signed_in_answer());
    world.settle();
    assert_eq!(focused(&world), moved_to);
    assert!(sent(&world, "chat_send").is_empty());
}

#[test]
fn the_model_picker_opens_on_the_chat_s_provider_setup_and_lands_on_its_models() {
    let mut harness = attn_testkit::built_in_harnesses()[0].clone();
    harness.id = "sigma".into();
    harness.name = "Sigma".into();
    harness.options.discovery = true;
    let daemon = Daemon::scripted().harnesses(vec![harness]);
    let model_a = attn_protocol::HarnessModel {
        provider: "script".into(),
        family: Some("model-a".into()),
        ..super::settings::harness_catalogs::model("sigma", "script/model-a", "Model A", None, &[])
    };
    let models = |listed: Vec<attn_protocol::HarnessModel>| {
        attn_testkit::Answer::Reply(message(attn_protocol::HarnessModelsResultMessage {
            success: true,
            models: listed,
            ..attn_protocol::HarnessModelsResultMessage::new()
        }))
    };
    daemon.answer_in_turn(
        "harness_models",
        [models(Vec::new()), models(vec![model_a])],
    );
    daemon.answer_in_turn(
        "chat_providers",
        [
            attn_testkit::Answer::Reply(providers("signed_out")),
            attn_testkit::Answer::Reply(providers("ready")),
        ],
    );
    daemon.on("chat_sign_in", |_| {
        sign_in("succeeded", Some("me@example.com"))
    });
    daemon.on("chat_model", |_| super::chat_tile::talked());
    let mut world = start_as(with_sigma(daemon), sigma(None));
    emit(&mut world, 1, true, timeline(rows(), idle()));

    super::chat_tile::press_chord(&mut world, "mod+shift+m");
    assert!(
        !shows(&world, "settings.route-picker.models"),
        "a signed-out provider lists no models"
    );
    assert_eq!(
        named(&world, "settings.route-picker.source.sigma.script.setup").as_deref(),
        Some("Sign in")
    );
    assert_eq!(
        said(&world).as_deref(),
        Some("Not signed in on this machine")
    );
    press(&mut world, Key::Enter);
    assert!(!shows(&world, CARD), "the sign-in ended");
    press(&mut world, Key::Enter);
    assert_eq!(models_picked(&world), [json!("script/model-a")]);
}

/// A chat on `script`, ready, on a harness whose provider `other` is signed out until its page
/// sign-in takes a pasted code; `other`'s model is listed once it signed in.
fn other_signed_out() -> World {
    let mut harness = attn_testkit::built_in_harnesses()[0].clone();
    harness.id = "sigma".into();
    harness.name = "Sigma".into();
    harness.options.discovery = true;
    let daemon = Daemon::scripted().harnesses(vec![harness]);
    let model = |provider: &str, id: &str, name: &str| attn_protocol::HarnessModel {
        provider: provider.into(),
        family: Some(id.rsplit('/').next().unwrap_or(id).into()),
        ..super::settings::harness_catalogs::model("sigma", id, name, None, &[])
    };
    let models = |listed: Vec<attn_protocol::HarnessModel>| {
        attn_testkit::Answer::Reply(message(attn_protocol::HarnessModelsResultMessage {
            success: true,
            models: listed,
            ..attn_protocol::HarnessModelsResultMessage::new()
        }))
    };
    daemon.answer_in_turn(
        "harness_models",
        [
            models(vec![model("script", "script/model-a", "Model A")]),
            models(vec![
                model("script", "script/model-a", "Model A"),
                model("other", "other/model-b", "Model B"),
            ]),
        ],
    );
    let both = |other: &str| {
        let other = ChatProvider {
            id: "other".into(),
            name: "Other".into(),
            kind: "other".into(),
            status: other.into(),
            sign_in: vec!["browser".into()],
            ..ChatProvider::default()
        };
        attn_testkit::Answer::Reply(message(ChatProvidersResultMessage {
            host: String::new(),
            agent: "sigma".into(),
            providers: Some(vec![script("ready"), other]),
            success: true,
            ..ChatProvidersResultMessage::new()
        }))
    };
    daemon.answer_in_turn("chat_providers", [both("signed_out"), both("ready")]);
    let other_sign_in = |phase: &str| {
        message(ChatSignInResultMessage {
            sign_in: Some(ChatSignIn {
                provider: "other".into(),
                flow: "flow-1".into(),
                phase: phase.into(),
                url: (phase == "waiting").then(|| "https://auth.example.com/authorize".into()),
                message: (phase == "succeeded").then(|| "me@example.com".into()),
                ..ChatSignIn::default()
            }),
            success: true,
            ..ChatSignInResultMessage::new()
        })
    };
    daemon.on("chat_sign_in", move |_| other_sign_in("waiting"));
    daemon.on(
        "chat_sign_in_answer",
        move |request| match request["pasted"].as_str() {
            None => Vec::new(),
            Some(_) => vec![other_sign_in("succeeded")],
        },
    );
    daemon.on("chat_model", |_| super::chat_tile::talked());
    daemon.on("chat_send", |_| super::chat_tile::talked());
    let mut world = start_as(with_sigma(daemon), sigma(None));
    emit(&mut world, 1, true, timeline(rows(), idle()));
    world
}

#[test]
fn the_model_picker_offers_to_download_a_provider_and_hides_one_that_cannot_be_installed() {
    let mut harness = attn_testkit::built_in_harnesses()[0].clone();
    harness.id = "sigma".into();
    harness.name = "Sigma".into();
    harness.options.discovery = true;
    let daemon = Daemon::scripted().harnesses(vec![harness]);
    daemon.on("harness_models", |_| {
        message(attn_protocol::HarnessModelsResultMessage {
            success: true,
            models: vec![attn_protocol::HarnessModel {
                provider: "script".into(),
                family: Some("model-a".into()),
                ..super::settings::harness_catalogs::model(
                    "sigma",
                    "script/model-a",
                    "Model A",
                    None,
                    &[],
                )
            }],
            ..attn_protocol::HarnessModelsResultMessage::new()
        })
    });
    let missing = |id: &str, name: &str, can_install: bool| ChatProvider {
        id: id.into(),
        name: name.into(),
        kind: id.into(),
        can_install: Some(can_install),
        ..script("not_installed")
    };
    daemon.on("chat_providers", move |_| {
        message(ChatProvidersResultMessage {
            host: String::new(),
            agent: "sigma".into(),
            providers: Some(vec![
                script("ready"),
                missing("other", "Other", true),
                missing("locked", "Locked", false),
            ]),
            success: true,
            ..ChatProvidersResultMessage::new()
        })
    });
    let mut world = start_as(with_sigma(daemon), sigma(None));
    emit(&mut world, 1, true, timeline(rows(), idle()));

    super::chat_tile::press_chord(&mut world, "mod+shift+m");
    let sources: Vec<String> = (super::settings::harness_catalogs::options(&world, "sources")
        .into_iter())
    .map(|(name, _, _)| name)
    .collect();
    assert_eq!(
        sources,
        ["Script", "Other"],
        "a provider that cannot be installed here is not offered"
    );
    assert_eq!(
        named(&world, "settings.route-picker.source.sigma.other.setup").as_deref(),
        Some("Download")
    );
    super::chat_tile::press_chord(&mut world, "mod+down");
    press(&mut world, Key::Enter);
    let downloads: Vec<Value> = (sent(&world, "chat_install").iter())
        .map(|sent| sent["provider"].clone())
        .collect();
    assert_eq!(downloads, [json!("other")], "Return downloads it");
    assert_eq!(
        said(&world).as_deref(),
        Some("Downloading to this machine…")
    );
}

#[test]
fn the_model_picker_signs_in_to_a_provider_that_has_no_models_yet_and_then_offers_them() {
    let mut world = other_signed_out();

    super::chat_tile::press_chord(&mut world, "mod+shift+m");
    let sources: Vec<String> = (super::settings::harness_catalogs::options(&world, "sources")
        .into_iter())
    .map(|(name, _, _)| name)
    .collect();
    assert_eq!(sources, ["Script", "Other"], "each provider is a source");
    assert_eq!(
        named(&world, "settings.route-picker.source.sigma.other.setup").as_deref(),
        Some("Sign in"),
        "a signed-out provider is offered to sign in to"
    );
    let offered: Vec<String> = (super::settings::harness_catalogs::options(&world, "models")
        .into_iter())
    .map(|(name, _, _)| name)
    .collect();
    assert!(!offered.iter().any(|name| name.starts_with("Model B")));

    super::chat_tile::press_chord(&mut world, "mod+down");
    assert_eq!(
        said(&world).as_deref(),
        Some("Not signed in on this machine")
    );
    assert!(!shows(&world, "settings.route-picker.models"));
    press(&mut world, Key::Enter);
    let asked: Vec<Value> = (sent(&world, "chat_sign_in").iter())
        .map(|sent| sent["provider"].clone())
        .collect();
    assert_eq!(asked, [json!("other")]);
    assert_eq!(
        said(&world).as_deref(),
        Some("Finish signing in in your browser")
    );
    assert_eq!(focused(&world), Some(part("paste")));

    world.gesture(|app| app.type_text("code-1"));
    press(&mut world, Key::Enter);
    assert!(!shows(&world, CARD), "the sign-in ended");

    press(&mut world, Key::Enter);
    assert_eq!(
        models_picked(&world),
        [json!("other/model-b")],
        "{}",
        world.screen()
    );
}

#[test]
fn left_in_the_setup_stops_it_and_the_chat_s_own_ready_provider_sends() {
    let mut world = other_signed_out();
    super::chat_tile::press_chord(&mut world, "mod+shift+m");
    super::chat_tile::press_chord(&mut world, "mod+down");
    press(&mut world, Key::Enter);
    assert_eq!(focused(&world), Some(part("paste")));
    world.gesture(|app| app.type_text("c"));
    press(&mut world, Key::Left);
    let cancels = |world: &World| {
        (sent(world, "chat_sign_in_answer").iter())
            .filter(|a| a["cancel"] == true)
            .count()
    };
    assert_eq!(
        cancels(&world),
        0,
        "Left in a field that holds text moves its cursor and leaves the sign-in running"
    );
    assert_eq!(focused(&world), Some(part("paste")));
    press(&mut world, Key::Delete);
    press(&mut world, Key::Left);
    assert_eq!(
        cancels(&world),
        1,
        "Left in the empty field cancels the sign-in"
    );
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
fn a_page_sign_in_asks_for_what_its_page_gives_back() {
    for (paste, words, label) in [
        ("code", "Paste the code Script's page shows you", "Code"),
        (
            "address",
            "Finish signing in in your browser",
            "Page didn’t load? Paste its address",
        ),
    ] {
        let daemon = Daemon::scripted();
        daemon.on("chat_sign_in", move |_| {
            message(ChatSignInResultMessage {
                sign_in: Some(ChatSignIn {
                    provider: "script".into(),
                    flow: "flow-1".into(),
                    phase: "waiting".into(),
                    url: Some("https://auth.example.com/authorize".into()),
                    paste: Some(paste.into()),
                    ..ChatSignIn::default()
                }),
                success: true,
                ..ChatSignInResultMessage::new()
            })
        });
        let mut world = opened(daemon, sigma(None), "signed_out");
        send_words(&mut world, "carry on");
        click(&mut world, &part("sign_in"));
        assert_eq!(said(&world).as_deref(), Some(words), "{paste}");
        assert_eq!(named(&world, &part("paste")).as_deref(), Some(label));
    }
}

#[test]
fn a_code_pasted_after_the_picker_closed_shows_in_the_field_and_is_sent_once() {
    let daemon = Daemon::scripted();
    daemon.on("chat_sign_in", |_| browser_sign_in("waiting"));
    daemon.on("chat_sign_in_answer", |_| Vec::new());
    let mut world = opened(daemon, sigma(None), "signed_out");
    send_words(&mut world, "carry on");
    click(&mut world, &part("sign_in"));
    press(&mut world, Key::Escape);
    press(&mut world, Key::Enter);
    click(&mut world, &part("paste"));
    world.clipboard.set_text("code-1");
    super::chat_tile::press_chord(&mut world, "mod+v");
    assert_eq!(
        world
            .screen()
            .get(Target::key(part("paste")))
            .value
            .as_deref(),
        Some("code-1")
    );
    press(&mut world, Key::Enter);
    assert_eq!(pasted(&world), ["code-1"]);
}
