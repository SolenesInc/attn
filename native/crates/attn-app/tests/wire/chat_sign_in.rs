//! The sign-in card a chat's dock shows while the chat's provider has no account on the chat's
//! machine: Send waits, the sign-in shell runs the provider's command there, and its exit
//! answers the sign-in.

use attn_app::{Action, Binding, Keymap};
use attn_protocol::{
    AttachResultMessage, ChatInstall, ChatInstallResultMessage, ChatProvider,
    ChatProvidersResultMessage, ChatSignIn, ChatSignInPlace, ChatSignInResultMessage, Desktop,
    Harness, OutpostInfo, OutpostsUpdatedMessage, Profile, ProfileArrangementChangedMessage,
    Session, SessionRegisteredMessage, TerminalBinding, TerminalBindingsUpdatedMessage,
};
use attn_testkit::{Daemon, Target, World, key_event, message};
use rune::Key;
use serde_json::{Value, json};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use super::chat_tile::{change, emit, idle, press, rows, sigma, start_as, timeline};
use crate::wire::terminal::output_frame_to;
use crate::wire::terminal_blocks::ran;

const CARD: &str = "tile.c.chat.sign_in";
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

fn providers(status: &str) -> Value {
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
    let mut world = start_as(daemon, session);
    emit(&mut world, 1, true, timeline(rows(), idle()));
    world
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

fn sent(world: &World, cmd: &str) -> Vec<Value> {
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

fn browser_sign_in(phase: &str) -> Value {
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
fn a_signed_out_provider_shows_the_card_and_send_waits_with_the_words_kept() {
    let mut world = opened(Daemon::scripted(), sigma(None), "signed_out");
    let listed = sent(&world, "chat_providers");
    assert_eq!(listed.len(), 1, "the chat's provider is listed once");
    assert_eq!(listed[0]["agent"], "sigma");
    assert_eq!(listed[0]["host"], "");
    assert_eq!(
        named(&world, &part("title")).as_deref(),
        Some("Sign in to Script")
    );
    assert!(shows(&world, &part("sign_in")), "{}", world.screen());
    assert!(
        world.runtime_is_at_rest(),
        "the card draws nothing while it waits"
    );

    click(&mut world, COMPOSER);
    world.gesture(|app| app.type_text("carry on"));
    press(&mut world, Key::Enter);
    assert_eq!(
        sent(&world, "chat_sign_in").len(),
        1,
        "Return presses the card's Sign in"
    );
    click(&mut world, "tile.c.chat.send");
    assert!(
        sent(&world, "chat_send").is_empty(),
        "Send waits for the account"
    );
    assert_eq!(
        world.screen().get(Target::key(COMPOSER)).value.as_deref(),
        Some("carry on"),
        "the composer keeps the words"
    );
}

#[test]
fn a_ready_provider_shows_no_card_and_send_sends() {
    let mut world = opened(Daemon::scripted(), sigma(None), "ready");
    assert!(!shows(&world, CARD));
    click(&mut world, COMPOSER);
    world.gesture(|app| app.type_text("carry on"));
    press(&mut world, Key::Enter);
    assert_eq!(sent(&world, "chat_send").len(), 1);
}

#[test]
fn a_chat_whose_provider_answers_nothing_shows_no_card_and_sends() {
    let mut world = start_as(Daemon::scripted(), sigma(None));
    emit(&mut world, 1, true, timeline(rows(), idle()));
    assert!(!shows(&world, CARD));
    click(&mut world, COMPOSER);
    world.gesture(|app| app.type_text("carry on"));
    press(&mut world, Key::Enter);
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
    world.daemon.emit(OutpostsUpdatedMessage {
        outposts: vec![OutpostInfo {
            id: "outpost-1".into(),
            name: "studio".into(),
            destination: "studio:7777".into(),
            state: "connected".into(),
            reach: "reachable".into(),
            state_since: "2026-11-30T12:00:00Z".into(),
            ..OutpostInfo::default()
        }],
        ..OutpostsUpdatedMessage::new()
    });
    world.settle();
    assert_eq!(
        named(&world, &part("title")).as_deref(),
        Some("Sign in to Script on studio"),
        "the card names the outpost, not its id"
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
        "the card draws the sign-in shell"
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
    assert!(!shows(&world, CARD), "a ready provider shows no card");
    assert!(
        sent(&world, "unregister").iter().any(|r| r["id"] == SHELL),
        "the sign-in shell ends"
    );
}

#[test]
fn a_sign_in_that_failed_says_why_and_tries_again() {
    let daemon = Daemon::scripted();
    daemon.on("chat_sign_in", |_| sign_in("waiting", None));
    let mut world = opened(daemon, sigma(None), "signed_out");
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
        named(&world, &part("said")).as_deref(),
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
fn cancel_ends_the_sign_in_and_its_shell() {
    let daemon = Daemon::scripted();
    daemon.on("chat_sign_in", |_| sign_in("waiting", None));
    let mut world = opened(daemon, sigma(None), "signed_out");
    click(&mut world, &part("sign_in"));
    shell_bound(&mut world, None);
    click(&mut world, &part("cancel"));
    let answered = sent(&world, "chat_sign_in_answer");
    assert_eq!(answered.len(), 1);
    assert_eq!(answered[0]["cancel"], true);
    assert!(sent(&world, "unregister").iter().any(|r| r["id"] == SHELL));
    assert!(
        shows(&world, &part("sign_in")),
        "the card offers to sign in again"
    );
}

#[test]
fn a_sign_in_shell_left_from_before_ends_and_the_card_offers_to_sign_in() {
    let mut world = opened(Daemon::scripted(), sigma(None), "signed_out");
    shell_bound(&mut world, None);
    assert!(
        sent(&world, "unregister").iter().any(|r| r["id"] == SHELL),
        "the shell of a sign-in no longer running ends"
    );
    assert!(sent(&world, "chat_sign_in").is_empty());
    assert!(shows(&world, &part("sign_in")));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn closing_the_chat_tile_cancels_its_sign_in_and_ends_the_shell() {
    let daemon = Daemon::scripted();
    daemon.on("chat_sign_in", |_| sign_in("waiting", None));
    let mut world = opened(daemon, sigma(None), "signed_out");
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
}

#[test]
fn a_run_the_provider_signed_out_reads_the_account_again_and_brings_the_card_back() {
    let daemon = Daemon::scripted();
    let mut world = opened(daemon, sigma(None), "ready");
    assert!(!shows(&world, CARD));
    world
        .daemon
        .on("chat_providers", |_| providers("signed_out"));
    let ended = json!({"_tag": "end", "id": "e5", "entry": 5, "outcome": "failed",
                       "reason": "signed_out", "provider": "script"});
    change(&mut world, 2, json!([["s", ["rows", 3], ended]]));
    let listed = sent(&world, "chat_providers");
    assert_eq!(listed.last().unwrap()["refresh"], true, "{listed:?}");
    assert_eq!(
        named(&world, &part("title")).as_deref(),
        Some("Script signed you out")
    );
    click(&mut world, "tile.c.chat.continue");
    assert!(
        sent(&world, "chat_continue").is_empty(),
        "Continue waits for the account too"
    );
}

#[test]
fn a_sign_in_with_a_page_opens_it_on_this_machine_and_waits_for_its_end() {
    let daemon = Daemon::scripted();
    daemon.on("chat_sign_in", |_| browser_sign_in("waiting"));
    let mut world = opened(daemon, on_outpost(), "signed_out");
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
    click(&mut world, &part("open"));
    assert_eq!(
        world.opened_links().len(),
        1,
        "Open the page again opens it again"
    );
    assert!(shows(&world, &part("cancel")));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_page_sign_in_that_ends_reads_the_account_again_and_the_card_goes() {
    let daemon = Daemon::scripted();
    daemon.on("chat_sign_in", |_| browser_sign_in("waiting"));
    daemon.answer_in_turn("chat_sign_in_answer", [attn_testkit::Answer::Hold]);
    let mut world = opened(daemon, sigma(None), "signed_out");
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
    assert!(!shows(&world, CARD));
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
fn a_sign_in_from_settings_takes_the_keys_back_there_and_outlives_settings_while_a_chat_asks() {
    let daemon = Daemon::scripted();
    daemon.set_harnesses(vec![Harness {
        id: "sigma".into(),
        name: "Sigma".into(),
        installation: "installed".into(),
        offered: true,
        chat: true,
        ..Harness::default()
    }]);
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
    assert!(
        shows(&world, &format!("{row}.card.cancel")),
        "{}",
        world.screen()
    );
    settings_chord(&mut world);
    assert_eq!(
        world.screen().focused().and_then(|n| n.key),
        Some(format!("{row}.card.cancel")),
        "the chord hands the keys to the Cancel on screen, in Settings"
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
    assert_eq!(
        slots(&world, "rt-sign"),
        1,
        "the chat's card draws the shell now"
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
fn a_chat_whose_listing_was_refused_shows_its_card_once_its_outpost_is_reached_again() {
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
    let mut world = start_as(daemon, on_outpost());
    emit(&mut world, 1, true, timeline(rows(), idle()));
    reached(&mut world, "unreachable");
    let asked = sent(&world, "chat_providers").len();
    assert!(!shows(&world, CARD));
    emit(&mut world, 2, true, timeline(rows(), idle()));
    assert_eq!(
        sent(&world, "chat_providers").len(),
        asked,
        "a refusal is not asked again while the outpost's reach stays"
    );
    up.store(true, Ordering::SeqCst);
    reached(&mut world, "reachable");
    assert_eq!(sent(&world, "chat_providers").len(), asked + 1);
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
    let mut world = start_as(daemon, on_outpost());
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
fn a_page_sign_in_takes_what_the_person_pastes_and_a_refused_paste_asks_again() {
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
    click(&mut world, &part("sign_in"));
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
    click(&mut world, COMPOSER);
    emit(&mut world, 2, true, timeline(rows(), idle()));
    assert_eq!(
        focused(&world),
        Some(COMPOSER.to_owned()),
        "the field does not take the keyboard back"
    );
    click(&mut world, &part("paste"));
    world.daemon.on("chat_providers", |_| providers("ready"));
    world.gesture(|app| app.type_text("  code-1 "));
    world.settle();
    click(&mut world, &part("continue"));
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
fn a_provider_not_installed_downloads_from_the_card_and_then_offers_to_sign_in() {
    let daemon = Daemon::scripted();
    daemon.on("chat_providers", |_| listed(not_installed()));
    daemon.answer_in_turn("chat_install", [attn_testkit::Answer::Hold]);
    let mut world = start_as(daemon, sigma(None));
    emit(&mut world, 1, true, timeline(rows(), idle()));
    assert_eq!(
        named(&world, &part("title")).as_deref(),
        Some("Script is not installed")
    );
    world.gesture(|app| app.type_text("hello"));
    world.settle();
    click(&mut world, "tile.c.chat.send");
    assert!(sent(&world, "chat_send").is_empty(), "Send waits");
    click(&mut world, &part("install"));
    let asked = sent(&world, "chat_install");
    assert_eq!(asked.len(), 1);
    assert_eq!(
        (
            &asked[0]["agent"],
            &asked[0]["provider"],
            &asked[0]["cancel"]
        ),
        (&json!("sigma"), &json!("script"), &Value::Null)
    );
    assert_eq!(
        named(&world, &part("title")).as_deref(),
        Some("Installing Script")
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
        named(&world, &part("title")).as_deref(),
        Some("Sign in to Script")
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
    let mut world = start_as(daemon, sigma(None));
    emit(&mut world, 1, true, timeline(rows(), idle()));
    click(&mut world, &part("install"));
    click(&mut world, &part("cancel"));
    let asked = sent(&world, "chat_install");
    assert_eq!(asked.len(), 2);
    assert_eq!(asked[1]["cancel"], true);
    assert_eq!(
        named(&world, &part("title")).as_deref(),
        Some("Installing Script"),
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
        named(&world, &part("said")).as_deref(),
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
    let mut world = start_as(daemon, sigma(None));
    emit(&mut world, 1, true, timeline(rows(), idle()));
    assert_eq!(
        named(&world, &part("said")).as_deref(),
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
    click(&mut world, &part("sign_in"));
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
    let mut world = start_as(daemon, sigma(None));
    emit(&mut world, 1, true, timeline(rows(), idle()));
    click(&mut world, &part("install"));
    click(&mut world, &part("cancel"));
    assert_eq!(
        named(&world, &part("title")).as_deref(),
        Some("Installing Script")
    );
    let said = named(&world, &part("said")).unwrap_or_default();
    assert!(said.contains(REFUSED_CANCEL), "{said}");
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
fn a_chat_signs_in_by_keyboard_alone_and_one_return_sends_the_words_that_waited() {
    let daemon = Daemon::scripted();
    daemon.answer_in_turn(
        "chat_providers",
        [
            attn_testkit::Answer::Reply(providers("signed_out")),
            attn_testkit::Answer::Hold,
        ],
    );
    daemon.on("chat_sign_in", |_| browser_sign_in("waiting"));
    daemon.on("chat_sign_in_answer", |request| {
        match request["pasted"].as_str() {
            None => Vec::new(),
            Some(_) => vec![message(ChatSignInResultMessage {
                sign_in: Some(ChatSignIn {
                    provider: "script".into(),
                    flow: "flow-1".into(),
                    phase: "succeeded".into(),
                    message: Some("me@example.com".into()),
                    ..ChatSignIn::default()
                }),
                success: true,
                ..ChatSignInResultMessage::new()
            })],
        }
    });
    let mut world = start_as(daemon, sigma(None));
    emit(&mut world, 1, true, timeline(rows(), idle()));
    click(&mut world, COMPOSER);
    world.gesture(|app| app.type_text("carry on"));
    world.settle();
    press(&mut world, Key::Enter);
    assert_eq!(focused(&world), Some(part("paste")));
    world.gesture(|app| app.type_text("code-1"));
    world.settle();
    press(&mut world, Key::Enter);
    assert!(
        !shows(&world, CARD),
        "the card goes once the sign-in succeeds, before the listing is read again:\n{}",
        world.screen()
    );
    assert_eq!(focused(&world), Some(COMPOSER.to_owned()));
    press(&mut world, Key::Enter);
    let sends = sent(&world, "chat_send");
    assert_eq!(sends.len(), 1, "{sends:?}");
    assert!(sends[0].to_string().contains("carry on"), "{}", sends[0]);
}

const OTHER: &str = "sess-other";
const OTHER_COMPOSER: &str = "tile.d.chat.composer";
const OTHER_CARD: &str = "tile.d.chat.sign_in";

/// Two chats on one desktop, `c` shelved and `d` shown, that ask the same provider on the
/// home, with words waiting in `d`'s composer.
fn two_chats_waiting(daemon: Daemon) -> World {
    let mut world = start_as(daemon, sigma(None));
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
fn a_sign_in_that_ends_while_checking_gives_the_keyboard_back_to_the_chat_that_started_it() {
    let daemon = Daemon::scripted();
    page_sign_in_held(&daemon);
    let mut world = two_chats_waiting(daemon);
    press(&mut world, Key::Enter);
    assert_eq!(focused(&world), Some(format!("{OTHER_CARD}.paste")));
    world.gesture(|app| app.type_text("code-1"));
    world.settle();
    press(&mut world, Key::Enter);
    let held = sent(&world, "chat_sign_in_answer");
    let waiting = held.iter().find(|a| a["pasted"].is_null()).unwrap().clone();
    world.daemon.reply_to(&waiting, signed_in_answer());
    world.settle();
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
    click(
        &mut world,
        &format!("sidebar.session.{}", super::chat_tile::SESSION),
    );
    let moved_to = focused(&world);
    assert_ne!(moved_to, Some(format!("{OTHER_CARD}.paste")));
    let held = sent(&world, "chat_sign_in_answer");
    world.daemon.reply_to(&held[0], signed_in_answer());
    world.settle();
    assert_eq!(focused(&world), moved_to);
    assert!(sent(&world, "chat_send").is_empty());
}

#[test]
fn a_sign_in_shell_that_exits_gives_the_keyboard_back_to_the_chat_that_started_it() {
    let daemon = Daemon::scripted();
    daemon.answer_in_turn(
        "chat_providers",
        [
            attn_testkit::Answer::Reply(providers("signed_out")),
            attn_testkit::Answer::Reply(providers("ready")),
        ],
    );
    daemon.on("chat_sign_in", |_| sign_in("waiting", None));
    daemon.on("chat_sign_in_answer", |_| {
        sign_in("succeeded", Some("me@example.com"))
    });
    daemon.on("attach_session", |r| {
        message(AttachResultMessage {
            id: r["id"].as_str().unwrap().into(),
            success: true,
            running: Some(true),
            ..AttachResultMessage::new()
        })
    });
    let mut world = two_chats_waiting(daemon);
    press(&mut world, Key::Enter);
    shell_bound(&mut world, None);
    let in_shell = focused(&world);
    assert!(
        in_shell
            .as_deref()
            .is_some_and(|key| !key.ends_with(".composer")),
        "the shell holds the keyboard: {in_shell:?}"
    );
    world
        .daemon
        .emit_frame(output_frame_to("rt-sign", 1, &ran("claude auth login", "")));
    world.settle();
    assert_eq!(focused(&world), Some(OTHER_COMPOSER.to_owned()));
    press(&mut world, Key::Enter);
    let sends = sent(&world, "chat_send");
    assert_eq!(sends.len(), 1, "{sends:?}");
    assert!(sends[0].to_string().contains("words in d"), "{}", sends[0]);
}

/// `c` and `d` side by side in a window wide enough to show both, asking the same provider on
/// the home, with words waiting in `d`'s composer.
fn two_chats_shown(daemon: Daemon) -> World {
    let chat = |id: &str, label: &str| Session {
        id: id.into(),
        label: label.into(),
        ..sigma(None)
    };
    let daemon = daemon.state(attn_protocol::InitialStateMessage {
        selected_profile_id: Some("work".into()),
        profiles: Some(vec![Profile {
            id: "work".into(),
            name: "Work".into(),
            current_desktop_id: "work/desktop_1".into(),
            ..Profile::default()
        }]),
        sessions: Some(vec![
            chat(super::chat_tile::SESSION, "Chat"),
            chat(OTHER, "Other"),
        ]),
        desktops: Some(vec![Desktop {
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
            revision: 1,
            ..Desktop::default()
        }]),
        ..attn_protocol::InitialStateMessage::new()
    });
    let mut world = World::start_sized(daemon, (2600.0, 900.0));
    world.open_desktop();
    emit(&mut world, 1, true, timeline(rows(), idle()));
    world.daemon.deliver(
        &format!("wire-client/{OTHER}"),
        1,
        true,
        &timeline(rows(), idle()),
    );
    world.settle();
    assert!(
        shows(&world, COMPOSER),
        "both chats show:\n{}",
        world.screen()
    );
    click(&mut world, OTHER_COMPOSER);
    world.gesture(|app| app.type_text("words in d"));
    world.settle();
    world
}

fn terminal_sign_in(daemon: &Daemon) {
    daemon.answer_in_turn(
        "chat_providers",
        [
            attn_testkit::Answer::Reply(providers("signed_out")),
            attn_testkit::Answer::Reply(providers("ready")),
        ],
    );
    daemon.on("chat_sign_in", |_| sign_in("waiting", None));
    daemon.on("chat_sign_in_answer", |_| {
        sign_in("succeeded", Some("me@example.com"))
    });
    daemon.on("attach_session", |r| {
        message(AttachResultMessage {
            id: r["id"].as_str().unwrap().into(),
            success: true,
            running: Some(true),
            ..AttachResultMessage::new()
        })
    });
}

#[test]
fn a_sign_in_shell_shown_in_two_chats_that_exits_leaves_the_keyboard_where_it_is() {
    let daemon = Daemon::scripted();
    terminal_sign_in(&daemon);
    let mut world = two_chats_shown(daemon);
    press(&mut world, Key::Enter);
    shell_bound(&mut world, None);
    assert_eq!(
        slots(&world, "rt-sign"),
        2,
        "both chats' cards draw the shell"
    );
    let in_shell = focused(&world);
    assert!(
        in_shell
            .as_deref()
            .is_some_and(|key| key.starts_with("chat.sign_in.terminal")),
        "the shell holds the keyboard: {in_shell:?}"
    );
    world
        .daemon
        .emit_frame(output_frame_to("rt-sign", 1, &ran("claude auth login", "")));
    world.settle();
    assert_ne!(focused(&world), Some(OTHER_COMPOSER.to_owned()));
    press(&mut world, Key::Enter);
    assert!(
        sent(&world, "chat_send").is_empty(),
        "the keyboard may have been in the other chat's copy, so Return sends nothing"
    );
}

#[test]
fn a_provider_signed_in_from_the_card_offers_its_models_in_the_chat_s_picker() {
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
    let mut world = start_as(daemon, sigma(None));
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
    press(&mut world, Key::Escape);
    click(&mut world, &part("sign_in"));
    assert!(!shows(&world, CARD), "the sign-in ended");

    super::chat_tile::press_chord(&mut world, "mod+shift+m");
    super::settings::harness_catalogs::pick_model(&mut world, "Model A");
    let picked: Vec<Value> = (sent(&world, "chat_model").iter())
        .map(|sent| sent["model"].clone())
        .collect();
    assert_eq!(picked, [json!("script/model-a")]);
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
    let mut world = start_as(daemon, sigma(None));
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
    let mut world = start_as(daemon, sigma(None));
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
    press(&mut world, Key::Enter);
    let asked: Vec<Value> = (sent(&world, "chat_sign_in").iter())
        .map(|sent| sent["provider"].clone())
        .collect();
    assert_eq!(asked, [json!("other")]);
    assert_eq!(
        named(&world, &part("title")).as_deref(),
        Some("Sign in to Other")
    );
    assert_eq!(focused(&world), Some(part("paste")));

    world.gesture(|app| app.type_text("code-1"));
    press(&mut world, Key::Enter);
    assert!(!shows(&world, CARD), "the sign-in ended");

    press(&mut world, Key::Enter);
    let picked: Vec<Value> = (sent(&world, "chat_model").iter())
        .map(|sent| sent["model"].clone())
        .collect();
    assert_eq!(picked, [json!("other/model-b")], "{}", world.screen());
}

#[test]
fn a_card_the_model_picker_asked_for_is_left_with_not_now_and_send_sends_again() {
    let mut world = other_signed_out();
    super::chat_tile::press_chord(&mut world, "mod+shift+m");
    super::chat_tile::press_chord(&mut world, "mod+down");
    press(&mut world, Key::Enter);
    click(&mut world, &part("cancel"));
    assert_eq!(
        named(&world, &part("title")).as_deref(),
        Some("Sign in to Other")
    );

    click(&mut world, &part("not_now"));
    assert!(!shows(&world, CARD), "the chat's own provider is ready");
    click(&mut world, "tile.c.chat.composer");
    world.gesture(|app| app.type_text("hello"));
    press(&mut world, Key::Enter);
    assert_eq!(sent(&world, "chat_send").len(), 1);
    assert_eq!(
        sent(&world, "chat_sign_in").len(),
        1,
        "Send signs in to nothing"
    );
}

#[test]
fn a_page_sign_in_asks_for_what_its_page_gives_back() {
    for (paste, said, label) in [
        (
            "code",
            "it shows a code: copy it and paste it here",
            "Code from the page",
        ),
        (
            "address",
            "paste that page's address here",
            "Address of the page",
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
        click(&mut world, &part("sign_in"));
        let words = named(&world, &part("said")).unwrap_or_default();
        assert!(words.contains(said), "{paste}: {words}");
        assert_eq!(named(&world, &part("paste")).as_deref(), Some(label));
    }
}

#[test]
fn a_code_pasted_after_the_keyboard_left_the_field_shows_there_and_is_sent_once() {
    let daemon = Daemon::scripted();
    daemon.on("chat_sign_in", |_| browser_sign_in("waiting"));
    daemon.on("chat_sign_in_answer", |_| Vec::new());
    let mut world = opened(daemon, sigma(None), "signed_out");
    click(&mut world, &part("sign_in"));
    click(&mut world, "tile.c.chat.composer");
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
