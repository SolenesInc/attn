//! Settings → Agents' chat accounts: a row per machine and provider of each chat harness, Sign
//! in and Sign out there, and the provider's setup under a row while it signs in or downloads.

use attn_protocol::{
    ChatInstallResultMessage, ChatProvider, ChatProvidersResultMessage, ChatSignIn,
    ChatSignInResultMessage, Harness, OutpostInfo, OutpostsUpdatedMessage,
};
use attn_testkit::{Daemon, Target, World, message};
use serde_json::Value;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use super::harness_catalogs::{harness, serve};
use super::{accepting, click, named, open, press_close, state};
use crate::wire::chat_sign_in::shell_bound_for;
use crate::wire::terminal::output_frame_to;
use crate::wire::terminal_blocks::ran;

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
        can_sign_out: (status == "ready").then_some(true),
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
fn sign_out_says_why_the_home_refused_and_then_signs_the_provider_out_on_its_machine() {
    let why = "Work is still signed in: its account comes from an Anthropic profile (ANTHROPIC_CONFIG_DIR, or ~/.config/anthropic), which `claude auth logout` does not clear";
    let daemon = Daemon::scripted();
    daemon.answer_in_turn(
        "chat_sign_out",
        [
            attn_testkit::Answer::Reply(message(ChatProvidersResultMessage {
                agent: "sigma".into(),
                error: Some(why.into()),
                ..ChatProvidersResultMessage::new()
            })),
            attn_testkit::Answer::Reply(listed(
                "",
                vec![
                    provider("work", "signed_out", None),
                    provider("script", "signed_out", None),
                ],
            )),
        ],
    );
    let mut world = on_accounts(daemon);
    click(&mut world, &format!("{WORK}.sign_out"));
    world.settle();
    assert_eq!(
        named(&world, &format!("{WORK}.status")),
        Some(format!("Sign out failed: {why}"))
    );
    assert!(shows(&world, &format!("{WORK}.sign_out")));
    click(&mut world, &format!("{WORK}.sign_out"));
    world.settle();
    let out = sent(&world, "chat_sign_out");
    assert_eq!(out.len(), 2);
    assert_eq!(out[1]["host"], "");
    assert_eq!(out[1]["agent"], "sigma");
    assert_eq!(out[1]["provider"], "work");
    assert_eq!(
        named(&world, &format!("{WORK}.status")).as_deref(),
        Some("Not signed in")
    );
    assert!(shows(&world, &format!("{WORK}.sign_in")));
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

fn sign_out_in_terminal() -> Value {
    message(ChatProvidersResultMessage {
        agent: "sigma".into(),
        providers: Some(home_providers()),
        sign_out: Some(ChatSignIn {
            provider: "work".into(),
            flow: "sign-out-1".into(),
            phase: "waiting".into(),
            command: Some(vec!["work-logout".into()]),
            ..ChatSignIn::default()
        }),
        success: true,
        ..ChatProvidersResultMessage::new()
    })
}

fn sign_out_ended(phase: &str, why: Option<&str>) -> Value {
    message(ChatSignInResultMessage {
        sign_in: Some(ChatSignIn {
            provider: "work".into(),
            flow: "sign-out-1".into(),
            phase: phase.into(),
            message: why.map(str::to_owned),
            ..ChatSignIn::default()
        }),
        success: true,
        ..ChatSignInResultMessage::new()
    })
}

#[test]
fn sign_out_runs_the_agents_logout_in_a_shell_under_the_row_and_its_exit_signs_the_row_out() {
    let daemon = Daemon::scripted();
    daemon.on("chat_sign_out", |_| sign_out_in_terminal());
    let mut world = on_accounts(daemon);
    click(&mut world, &format!("{WORK}.sign_out"));
    world.settle();
    let spawned = sent(&world, "spawn_session");
    assert_eq!(spawned.len(), 1, "one shell runs the logout");
    assert_eq!(spawned[0]["typed"], "work-logout");
    shell_bound_for(&mut world, None, "work");
    assert_eq!(
        named(&world, &format!("{WORK}.status")).as_deref(),
        Some("Signing out")
    );
    assert_eq!(
        (world.screen().all(Target::key("terminal.rt-sign"))).len(),
        1,
        "the setup under the row draws the logout's shell, which a ready listing leaves open:\n{}",
        world.screen()
    );
    assert!(sent(&world, "unregister").is_empty());

    world.daemon.on("chat_sign_in_answer", |_| {
        sign_out_ended("signed_out", None)
    });
    world.daemon.on("chat_providers", |_| {
        listed("", vec![provider("work", "signed_out", None)])
    });
    world
        .daemon
        .emit_frame(output_frame_to("rt-sign", 1, &ran("work-logout", "")));
    world.settle();
    let answered = sent(&world, "chat_sign_in_answer");
    assert_eq!(answered.len(), 1);
    assert_eq!(
        (&answered[0]["flow"], &answered[0]["exited"]),
        (&serde_json::json!("sign-out-1"), &serde_json::json!(true))
    );
    assert_eq!(
        named(&world, &format!("{WORK}.status")).as_deref(),
        Some("Not signed in")
    );
    assert!(shows(&world, &format!("{WORK}.sign_in")));
    assert!(!shows(&world, &format!("{WORK}.sign_out")));
    assert!(
        sent(&world, "unregister")
            .iter()
            .any(|r| r["id"] == "sess-sign-in"),
        "the logout's shell ends with it"
    );
}

#[test]
fn a_sign_out_that_leaves_the_agent_signed_in_says_why_on_its_row() {
    let daemon = Daemon::scripted();
    daemon.on("chat_sign_out", |_| sign_out_in_terminal());
    daemon.on("chat_sign_in_answer", |_| {
        sign_out_ended("failed", Some("Work still says you are signed in"))
    });
    let mut world = on_accounts(daemon);
    click(&mut world, &format!("{WORK}.sign_out"));
    world.settle();
    shell_bound_for(&mut world, None, "work");
    world
        .daemon
        .emit_frame(output_frame_to("rt-sign", 1, &ran("work-logout", "")));
    world.settle();
    assert_eq!(
        named(&world, &format!("{WORK}.status")).as_deref(),
        Some("Sign out failed: Work still says you are signed in")
    );
    assert!(shows(&world, &format!("{WORK}.sign_out")));
    assert!(
        !shows(&world, &format!("{WORK}.setup")),
        "{}",
        world.screen()
    );
}

#[test]
fn an_agent_that_never_says_whether_it_is_signed_in_offers_sign_in_and_sign_out() {
    let daemon = Daemon::scripted();
    daemon.on("chat_providers", |_| {
        let mut work = provider("work", "unconfirmed", None);
        work.can_sign_out = Some(true);
        listed("", vec![work])
    });
    let world = accounts_page(daemon);
    assert_eq!(
        named(&world, &format!("{WORK}.status")).as_deref(),
        Some("Work does not say whether you are signed in")
    );
    assert!(shows(&world, &format!("{WORK}.sign_in")));
    assert!(shows(&world, &format!("{WORK}.sign_out")));
}

#[test]
fn a_program_attn_downloaded_offers_update_and_remove_on_its_row() {
    let daemon = Daemon::scripted();
    daemon.on("chat_providers", |_| {
        let mut work = provider("work", "ready", Some("me@example.com"));
        work.update = Some("2.0.0".into());
        work.can_remove = Some(true);
        let mut script = provider("script", "signed_out", None);
        script.can_remove = Some(true);
        listed("", vec![work, script])
    });
    daemon.answer_in_turn(
        "chat_remove",
        [
            attn_testkit::Answer::Reply(message(ChatProvidersResultMessage {
                agent: "sigma".into(),
                error: Some("a download of Script is running".into()),
                ..ChatProvidersResultMessage::new()
            })),
            attn_testkit::Answer::Reply(listed(
                "",
                vec![
                    ChatProvider {
                        update: Some("2.0.0".into()),
                        can_remove: Some(true),
                        ..provider("work", "ready", Some("me@example.com"))
                    },
                    ChatProvider {
                        can_install: Some(true),
                        version: Some("2.0.0".into()),
                        ..provider("script", "not_installed", None)
                    },
                ],
            )),
        ],
    );
    let mut world = accounts_page(daemon);
    assert_eq!(
        named(&world, &format!("{WORK}.update")).as_deref(),
        Some("Update to 2.0.0")
    );
    assert!(shows(&world, &format!("{WORK}.remove")));
    assert!(!shows(&world, &format!("{SCRIPT}.update")));

    click(&mut world, &format!("{SCRIPT}.remove"));
    world.settle();
    assert_eq!(
        named(&world, &format!("{SCRIPT}.status")).as_deref(),
        Some("Remove failed: a download of Script is running")
    );
    click(&mut world, &format!("{SCRIPT}.remove"));
    world.settle();
    let removed = sent(&world, "chat_remove");
    assert_eq!(removed.len(), 2);
    assert_eq!(
        (&removed[1]["agent"], &removed[1]["provider"]),
        (&serde_json::json!("sigma"), &serde_json::json!("script"))
    );
    assert_eq!(
        named(&world, &format!("{SCRIPT}.status")).as_deref(),
        Some("Not installed")
    );
    assert!(shows(&world, &format!("{SCRIPT}.install")));

    click(&mut world, &format!("{WORK}.update"));
    world.settle();
    let installs = sent(&world, "chat_install");
    assert_eq!(installs.len(), 1);
    assert_eq!(installs[0]["provider"], "work");
    assert_eq!(
        named(&world, &format!("{WORK}.status")).as_deref(),
        Some("Updating")
    );
    assert!(shows(&world, &format!("{WORK}.cancel")));
}

fn downloaded(id: &str, status: &str) -> ChatProvider {
    ChatProvider {
        update: Some("2.0.0".into()),
        can_remove: Some(true),
        ..provider(id, status, Some("me@example.com"))
    }
}

#[test]
fn a_failed_update_says_why_on_its_row_and_leaves_the_agent_as_it_was() {
    let daemon = Daemon::scripted();
    daemon.on("chat_providers", |_| {
        listed("", vec![downloaded("work", "ready")])
    });
    daemon.on("chat_install", |_| {
        message(ChatInstallResultMessage {
            agent: "sigma".into(),
            error: Some("offline".into()),
            ..ChatInstallResultMessage::new()
        })
    });
    let mut world = accounts_page(daemon);
    click(&mut world, &format!("{WORK}.update"));
    world.settle();
    assert_eq!(sent(&world, "chat_install").len(), 1);
    assert_eq!(
        named(&world, &format!("{WORK}.status")).as_deref(),
        Some("Update failed: offline")
    );
    assert!(
        !shows(&world, &format!("{WORK}.setup")),
        "a ready agent whose update failed needs no setup, so its chats go on:\n{}",
        world.screen()
    );
    for action in ["update", "remove", "sign_out"] {
        assert!(
            shows(&world, &format!("{WORK}.{action}")),
            "{action}: {}",
            world.screen()
        );
    }
}

#[test]
fn an_agent_attn_downloaded_that_does_not_start_still_offers_update_and_remove() {
    let daemon = Daemon::scripted();
    daemon.on("chat_providers", |_| {
        listed(
            "",
            vec![ChatProvider {
                message: Some("Work did not start".into()),
                can_sign_out: None,
                ..downloaded("work", "unavailable")
            }],
        )
    });
    let world = accounts_page(daemon);
    assert_eq!(
        named(&world, &format!("{WORK}.status")).as_deref(),
        Some("Work did not start")
    );
    assert!(shows(&world, &format!("{WORK}.update")));
    assert!(shows(&world, &format!("{WORK}.remove")));
}
