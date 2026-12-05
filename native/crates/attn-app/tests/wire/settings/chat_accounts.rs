//! Settings → Agents' chat accounts: a row per machine and provider of each chat harness, Sign
//! in and Sign out there, and the provider's setup under a row while it signs in or downloads.

use attn_protocol::{
    ChatInstall, ChatInstallResultMessage, ChatProvider, ChatProvidersResultMessage, ChatSignIn,
    ChatSignInResultMessage, Harness, OutpostInfo, OutpostsUpdatedMessage,
};
use attn_testkit::{Daemon, Target, World, message};
use serde_json::Value;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use super::harness_catalogs::{harness, serve};
use super::{accepting, click, named, open, press_close, state};
use crate::wire::chat_sign_in::shell_bound_for;

const WORK: &str = "settings.accounts.home.sigma.work";
const SCRIPT: &str = "settings.accounts.home.sigma.script";
const STUDIO_WORK: &str = "settings.accounts.outpost-1.sigma.work";

fn provider(id: &str, status: &str, account: Option<&str>) -> ChatProvider {
    let mut name = id.to_owned();
    name[..1].make_ascii_uppercase();
    ChatProvider {
        id: id.into(),
        name,
        kind: id.into(),
        status: status.into(),
        account: account.map(str::to_owned),
        sign_in: vec!["terminal".into()],
        ..ChatProvider::default()
    }
}

fn listed(host: &str, providers: Vec<ChatProvider>) -> Value {
    message(ChatProvidersResultMessage {
        host: host.into(),
        agent: "sigma".into(),
        providers: Some(providers),
        success: true,
        ..ChatProvidersResultMessage::new()
    })
}

fn home_providers() -> Vec<ChatProvider> {
    vec![
        provider("work", "ready", Some("me@example.com")),
        provider("script", "signed_out", None),
    ]
}

fn chats() -> Vec<Harness> {
    vec![
        harness("claude", "Claude"),
        Harness {
            chat: true,
            ..harness("sigma", "Sigma")
        },
    ]
}

/// Settings → Agents on a home with Sigma and a reachable outpost, each listing its providers.
fn on_accounts(daemon: Daemon) -> World {
    daemon.on("chat_providers", |request| match request["host"].as_str() {
        Some("outpost-1") => listed("outpost-1", vec![provider("work", "signed_out", None)]),
        _ => listed("", home_providers()),
    });
    accounts_page(daemon)
}

fn outpost(world: &mut World, reach: &str) {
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

/// Settings → Agents on a home with Sigma and a reachable outpost, its providers as the daemon
/// answers them.
fn accounts_page(daemon: Daemon) -> World {
    let (_, stored) = accepting(&[]);
    serve(&daemon, &stored, chats());
    let mut world = World::start(daemon);
    outpost(&mut world, "reachable");
    open(&mut world);
    click(&mut world, "settings.nav.agents");
    assert_eq!(state(&mut world)["activeSection"], "agents");
    world.settle();
    world
}

fn shows(world: &World, key: &str) -> bool {
    world.screen().find(Target::key(key)).is_some()
}

fn sent(world: &World, cmd: &str) -> Vec<Value> {
    world.daemon.sent_of(cmd)
}

#[test]
fn each_machine_lists_its_chat_accounts_with_sign_in_or_sign_out() {
    let world = on_accounts(Daemon::scripted());
    let asked: Vec<(String, String)> = (sent(&world, "chat_providers").iter())
        .map(|r| {
            (
                r["host"].as_str().unwrap().to_owned(),
                r["agent"].as_str().unwrap().to_owned(),
            )
        })
        .collect();
    assert_eq!(
        asked,
        vec![
            ("".into(), "sigma".into()),
            ("outpost-1".into(), "sigma".into())
        ],
        "only the chat harness is asked, once on each machine"
    );
    assert_eq!(
        named(&world, &format!("{WORK}.status")).as_deref(),
        Some("me@example.com")
    );
    assert!(shows(&world, &format!("{WORK}.sign_out")));
    assert_eq!(
        named(&world, &format!("{SCRIPT}.status")).as_deref(),
        Some("Not signed in")
    );
    assert!(shows(&world, &format!("{SCRIPT}.sign_in")));
    assert!(!shows(&world, &format!("{SCRIPT}.sign_out")));
    assert!(
        shows(&world, &format!("{STUDIO_WORK}.sign_in")),
        "{}",
        world.screen()
    );
    assert!(world.runtime_is_at_rest());
}

#[test]
fn sign_out_signs_the_provider_out_on_its_machine_and_its_row_offers_sign_in() {
    let daemon = Daemon::scripted();
    daemon.on("chat_sign_out", |_| {
        listed(
            "",
            vec![
                provider("work", "signed_out", None),
                provider("script", "signed_out", None),
            ],
        )
    });
    let mut world = on_accounts(daemon);
    click(&mut world, &format!("{WORK}.sign_out"));
    world.settle();
    let out = sent(&world, "chat_sign_out");
    assert_eq!(out.len(), 1);
    assert_eq!(out[0]["host"], "");
    assert_eq!(out[0]["agent"], "sigma");
    assert_eq!(out[0]["provider"], "work");
    assert_eq!(
        named(&world, &format!("{WORK}.status")).as_deref(),
        Some("Not signed in")
    );
    assert!(shows(&world, &format!("{WORK}.sign_in")));
}

#[test]
fn a_sign_out_the_home_refuses_says_why_on_its_row_and_offers_sign_out_again() {
    let why = "Work is still signed in: its account comes from an Anthropic profile (ANTHROPIC_CONFIG_DIR, or ~/.config/anthropic), which `claude auth logout` does not clear";
    let daemon = Daemon::scripted();
    daemon.on("chat_sign_out", move |_| {
        message(ChatProvidersResultMessage {
            agent: "sigma".into(),
            error: Some(why.into()),
            ..ChatProvidersResultMessage::new()
        })
    });
    let mut world = on_accounts(daemon);
    click(&mut world, &format!("{WORK}.sign_out"));
    world.settle();
    assert_eq!(sent(&world, "chat_sign_out").len(), 1);
    assert_eq!(
        named(&world, &format!("{WORK}.status")),
        Some(format!("Sign out failed: {why}"))
    );
    click(&mut world, &format!("{WORK}.sign_out"));
    world.settle();
    assert_eq!(sent(&world, "chat_sign_out").len(), 2);
}

fn waiting() -> Value {
    message(ChatSignInResultMessage {
        sign_in: Some(ChatSignIn {
            provider: "script".into(),
            flow: "flow-1".into(),
            phase: "waiting".into(),
            command: Some(vec!["script-login".into()]),
            ..ChatSignIn::default()
        }),
        success: true,
        ..ChatSignInResultMessage::new()
    })
}

#[test]
fn sign_in_from_a_row_draws_the_setup_with_its_shell_under_the_row() {
    let daemon = Daemon::scripted();
    daemon.on("chat_sign_in", |_| waiting());
    let mut world = on_accounts(daemon);
    click(&mut world, &format!("{SCRIPT}.sign_in"));
    world.settle();
    let asked = sent(&world, "chat_sign_in");
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0]["provider"], "script");
    let spawned = sent(&world, "spawn_session");
    assert_eq!(spawned.len(), 1);
    assert_eq!(spawned[0]["typed"], "script-login");
    shell_bound_for(&mut world, None, "script");
    assert_eq!(
        named(&world, &format!("{SCRIPT}.status")).as_deref(),
        Some("Signing in")
    );
    assert!(
        (world.screen().all(Target::key("terminal.rt-sign"))).len() == 1,
        "the setup under the row draws the sign-in shell:\n{}",
        world.screen()
    );
    assert_eq!(
        named(&world, &format!("{SCRIPT}.setup.command")).as_deref(),
        Some("script-login")
    );
    assert_eq!(
        named(&world, &format!("{SCRIPT}.setup.machine")).as_deref(),
        Some("this machine")
    );
    click(&mut world, &format!("{SCRIPT}.cancel"));
    world.settle();
    let answered = sent(&world, "chat_sign_in_answer");
    assert_eq!(answered.len(), 1);
    assert_eq!(answered[0]["cancel"], true);
}

#[test]
fn a_row_signs_in_through_its_setup_and_then_names_the_account() {
    let daemon = Daemon::scripted();
    let signed_in = Arc::new(AtomicBool::new(false));
    let reads = signed_in.clone();
    daemon.on("chat_providers", move |_| {
        let script = if reads.load(Ordering::SeqCst) {
            provider("script", "ready", Some("me@example.com"))
        } else {
            provider("script", "signed_out", None)
        };
        listed("", vec![script])
    });
    daemon.on("chat_sign_in", |_| {
        message(ChatSignInResultMessage {
            sign_in: Some(ChatSignIn {
                provider: "script".into(),
                flow: "flow-1".into(),
                phase: "waiting".into(),
                url: Some("https://auth.example.com/authorize".into()),
                ..ChatSignIn::default()
            }),
            success: true,
            ..ChatSignInResultMessage::new()
        })
    });
    let marks = signed_in.clone();
    daemon.on("chat_sign_in_answer", move |request| {
        if request["pasted"].is_null() {
            return Vec::new();
        }
        marks.store(true, Ordering::SeqCst);
        vec![message(ChatSignInResultMessage {
            sign_in: Some(ChatSignIn {
                provider: "script".into(),
                flow: "flow-1".into(),
                phase: "succeeded".into(),
                message: Some("me@example.com".into()),
                ..ChatSignIn::default()
            }),
            success: true,
            ..ChatSignInResultMessage::new()
        })]
    });
    let mut world = accounts_page(daemon);
    click(&mut world, &format!("{SCRIPT}.sign_in"));
    world.settle();
    assert_eq!(
        named(&world, &format!("{SCRIPT}.setup.said")).as_deref(),
        Some("Finish signing in in your browser")
    );
    click(&mut world, &format!("{SCRIPT}.setup.paste"));
    world.gesture(|app| app.type_text("code-1"));
    world.gesture(|app| app.key(rune::KeyEvent::from(rune::Key::Enter)));
    world.settle();
    assert!(
        !shows(&world, &format!("{SCRIPT}.setup")),
        "{}",
        world.screen()
    );
    assert_eq!(
        named(&world, &format!("{SCRIPT}.status")).as_deref(),
        Some("me@example.com")
    );
}

#[test]
fn closing_settings_cancels_a_sign_in_it_started() {
    let daemon = Daemon::scripted();
    daemon.on("chat_sign_in", |_| waiting());
    let mut world = on_accounts(daemon);
    click(&mut world, &format!("{SCRIPT}.sign_in"));
    world.settle();
    shell_bound_for(&mut world, None, "script");
    assert!(sent(&world, "chat_sign_in_answer").is_empty());
    press_close(&mut world);
    world.settle();
    let answered = sent(&world, "chat_sign_in_answer");
    assert_eq!(answered.len(), 1, "{answered:?}");
    assert_eq!(answered[0]["cancel"], true);
    assert!(
        sent(&world, "unregister")
            .iter()
            .any(|r| r["id"] == "sess-sign-in")
    );
}

#[test]
fn an_outpost_whose_listing_was_refused_lists_its_accounts_once_it_is_reached_again() {
    let daemon = Daemon::scripted();
    let up = Arc::new(AtomicBool::new(false));
    let answers = up.clone();
    daemon.on("chat_providers", move |request| {
        match request["host"].as_str() {
            Some("outpost-1") if !answers.load(Ordering::SeqCst) => {
                message(ChatProvidersResultMessage {
                    host: "outpost-1".into(),
                    agent: "sigma".into(),
                    success: false,
                    error: Some("outpost-1 is not reachable".into()),
                    ..ChatProvidersResultMessage::new()
                })
            }
            Some("outpost-1") => listed("outpost-1", vec![provider("work", "signed_out", None)]),
            _ => listed("", home_providers()),
        }
    });
    let mut world = accounts_page(daemon);
    let asked = |world: &World| {
        (sent(world, "chat_providers").iter())
            .filter(|r| r["host"] == "outpost-1")
            .count()
    };
    assert_eq!(asked(&world), 1);
    assert!(!shows(&world, STUDIO_WORK));
    outpost(&mut world, "reachable");
    assert_eq!(
        asked(&world),
        1,
        "a refusal is not asked again while nothing changed"
    );
    outpost(&mut world, "unreachable");
    up.store(true, Ordering::SeqCst);
    outpost(&mut world, "reachable");
    assert_eq!(asked(&world), 2);
    assert_eq!(
        named(&world, &format!("{STUDIO_WORK}.status")).as_deref(),
        Some("Not signed in")
    );
}

#[test]
fn a_row_names_its_provider_as_the_harness_does() {
    let daemon = Daemon::scripted();
    daemon.on("chat_providers", |request| match request["host"].as_str() {
        Some("outpost-1") => listed("outpost-1", vec![provider("work", "signed_out", None)]),
        _ => listed(
            "",
            vec![
                provider("work", "ready", Some("me@example.com")),
                provider("script", "signed_out", None),
            ],
        ),
    });
    let world = accounts_page(daemon);
    assert!(
        world.screen().to_string().contains("\"name\": \"Work\""),
        "the row is named as the harness names its provider:\n{}",
        world.screen()
    );
}

#[test]
fn download_from_a_row_draws_the_setup_under_it_until_the_install_ends() {
    let daemon = Daemon::scripted();
    daemon.on("chat_providers", |request| match request["host"].as_str() {
        Some("outpost-1") => listed(
            "outpost-1",
            vec![ChatProvider {
                can_install: Some(true),
                ..provider("work", "not_installed", None)
            }],
        ),
        _ => listed("", home_providers()),
    });
    daemon.answer_in_turn("chat_install", [attn_testkit::Answer::Hold]);
    let mut world = accounts_page(daemon);
    assert_eq!(
        named(&world, &format!("{STUDIO_WORK}.status")).as_deref(),
        Some("Not installed")
    );
    click(&mut world, &format!("{STUDIO_WORK}.install"));
    world.settle();
    let asked = sent(&world, "chat_install");
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0]["host"], "outpost-1");
    assert_eq!(
        named(&world, &format!("{STUDIO_WORK}.status")).as_deref(),
        Some("Installing")
    );
    assert_eq!(
        named(&world, &format!("{STUDIO_WORK}.setup.said")).as_deref(),
        Some("Downloading to studio…")
    );
    let mut ended = message(ChatInstallResultMessage {
        host: "outpost-1".into(),
        agent: "sigma".into(),
        install: Some(ChatInstall {
            provider: "work".into(),
            phase: "succeeded".into(),
            message: None,
        }),
        provider: Some(provider("work", "signed_out", None)),
        success: true,
        ..ChatInstallResultMessage::new()
    });
    ended["request_id"] = asked[0]["request_id"].clone();
    world.daemon.emit(ended);
    world.settle();
    assert_eq!(
        named(&world, &format!("{STUDIO_WORK}.status")).as_deref(),
        Some("Not signed in")
    );
    assert!(!shows(&world, &format!("{STUDIO_WORK}.setup")));
}

#[test]
fn a_cancel_refused_under_a_row_keeps_it_installing_and_says_why() {
    let why = "Work is verifying its download and cannot stop now";
    let daemon = Daemon::scripted();
    daemon.on("chat_providers", |request| match request["host"].as_str() {
        Some("outpost-1") => listed(
            "outpost-1",
            vec![ChatProvider {
                can_install: Some(true),
                ..provider("work", "not_installed", None)
            }],
        ),
        _ => listed("", home_providers()),
    });
    daemon.answer_in_turn(
        "chat_install",
        [
            attn_testkit::Answer::Hold,
            attn_testkit::Answer::Reply(message(ChatInstallResultMessage {
                host: "outpost-1".into(),
                agent: "sigma".into(),
                success: false,
                error: Some(why.into()),
                ..ChatInstallResultMessage::new()
            })),
        ],
    );
    let mut world = accounts_page(daemon);
    click(&mut world, &format!("{STUDIO_WORK}.install"));
    world.settle();
    click(&mut world, &format!("{STUDIO_WORK}.setup.cancel"));
    world.settle();
    assert_eq!(
        named(&world, &format!("{STUDIO_WORK}.status")).as_deref(),
        Some("Installing")
    );
    let said = named(&world, &format!("{STUDIO_WORK}.setup.said")).unwrap_or_default();
    assert!(said.contains(why), "{said}");
    assert!(!shows(&world, &format!("{STUDIO_WORK}.install")));
}

fn refused_outpost_listing() -> ChatProvidersResultMessage {
    ChatProvidersResultMessage {
        host: "outpost-1".into(),
        agent: "sigma".into(),
        success: false,
        error: Some("outpost-1 is not reachable".into()),
        ..ChatProvidersResultMessage::new()
    }
}

/// A home that holds the outpost's first listing for the test to answer, refuses the next ones
/// until `back`, and lists it after.
fn outpost_listing_held_until(back: &Arc<AtomicBool>) -> Daemon {
    let daemon = Daemon::scripted();
    let back = back.clone();
    let asked = AtomicBool::new(false);
    daemon.on("chat_providers", move |request| {
        match request["host"].as_str() {
            Some("outpost-1") if !asked.swap(true, Ordering::SeqCst) => vec![],
            Some("outpost-1") if !back.load(Ordering::SeqCst) => {
                vec![message(refused_outpost_listing())]
            }
            Some("outpost-1") => vec![listed(
                "outpost-1",
                vec![provider("work", "signed_out", None)],
            )],
            _ => vec![listed("", home_providers())],
        }
    });
    daemon
}

#[test]
fn a_listing_refused_while_its_outpost_is_away_is_asked_again_once_it_is_back() {
    let ready = Arc::new(AtomicBool::new(false));
    let mut world = accounts_page(outpost_listing_held_until(&ready));
    let requests = sent(&world, "chat_providers");
    let request = requests.iter().find(|r| r["host"] == "outpost-1").unwrap();
    outpost(&mut world, "unreachable");
    world.daemon.reply_to(request, refused_outpost_listing());
    world.settle();
    ready.store(true, Ordering::SeqCst);
    outpost(&mut world, "reachable");
    assert!(shows(&world, STUDIO_WORK), "{}", world.screen());
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_listing_refused_after_its_outpost_left_and_came_back_is_asked_again() {
    let ready = Arc::new(AtomicBool::new(false));
    let mut world = accounts_page(outpost_listing_held_until(&ready));
    let requests = sent(&world, "chat_providers");
    let request = requests.iter().find(|r| r["host"] == "outpost-1").unwrap();
    outpost(&mut world, "unreachable");
    outpost(&mut world, "reachable");
    ready.store(true, Ordering::SeqCst);
    world.daemon.reply_to(request, refused_outpost_listing());
    world.settle();
    assert!(shows(&world, STUDIO_WORK), "{}", world.screen());
    assert!(world.runtime_is_at_rest());
}

#[test]
fn an_outpost_that_lists_no_providers_is_not_asked_again_when_it_is_reached_again() {
    let daemon = Daemon::scripted();
    daemon.on("chat_providers", |request| match request["host"].as_str() {
        Some("outpost-1") => listed("outpost-1", vec![]),
        _ => listed("", home_providers()),
    });
    let mut world = accounts_page(daemon);
    outpost(&mut world, "unreachable");
    outpost(&mut world, "reachable");
    let asked = sent(&world, "chat_providers");
    assert_eq!(asked.iter().filter(|r| r["host"] == "outpost-1").count(), 1);
    assert!(shows(&world, WORK));
}
