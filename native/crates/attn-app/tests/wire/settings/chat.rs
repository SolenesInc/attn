//! Settings → Chat: the harness, model and effort new chats start on, your name, a row per machine
//! and harness that runs in a chat with its account and Sign in, Download, Update, Remove and Sign
//! out, the harness's setup under its row while it signs in or downloads, and the program each
//! harness runs in a chat.

use attn_protocol::{
    ChatInstall, ChatInstallResultMessage, ChatProvider, ChatProvidersResultMessage, ChatSignIn,
    ChatSignInResultMessage, Harness, HarnessModel, HarnessModelsChangedMessage, OutpostInfo,
    OutpostsUpdatedMessage, SettingEntry, SettingsListResult, SettingsReadResultMessage,
};
use attn_testkit::{Daemon, Target, World, message};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use super::harness_catalogs::{
    catalog, chat_harness, harness, open_route, options, pick_effort, pick_model, preview_harness,
    reported, route_value, serve,
};
use super::{accepting, click, field, named, nav, open, rest, retype, state, value, writes};
use crate::wire::chat_sign_in::{bind_shell, shell_bound_as};
use crate::wire::terminal::output_frame_to;
use crate::wire::terminal_blocks::ran;
use crate::wire::terminal_ids::held_accelerator;

const ON: (&str, &str) = ("chat_agents_enabled", "true");
const CLAUDE: &str = "settings.chat.home.claude";
const CODEX: &str = "settings.chat.home.codex";
const AGY: &str = "settings.chat.home.agy";
const STUDIO_CLAUDE: &str = "settings.chat.outpost-1.claude";
const START_ON: &str = "settings.route.new-chat";

/// `id` run in a terminal and in a chat.
fn both(id: &str, name: &str) -> Harness {
    let mut harness = harness(id, name);
    harness.chat = harness.terminal.clone();
    harness
}

/// The catalog sorted by id, as the daemon sends it.
fn chats() -> Vec<Harness> {
    vec![
        chat_harness("agy", "Agy"),
        both("claude", "Claude"),
        both("codex", "Codex"),
        harness("plug", "Plug"),
    ]
}

fn account(agent: &str, status: &str, signed_in_as: Option<&str>) -> ChatProvider {
    let mut name = agent.to_owned();
    name[..1].make_ascii_uppercase();
    ChatProvider {
        id: agent.into(),
        name,
        kind: agent.into(),
        status: attn_protocol::ChatProviderStatus::from_wire(status),
        account: signed_in_as.map(str::to_owned),
        sign_in: vec!["terminal".into()],
        can_sign_out: (status == "ready").then_some(true),
        ..ChatProvider::default()
    }
}

fn not_installed(agent: &str) -> ChatProvider {
    ChatProvider {
        can_install: Some(true),
        version: Some("1.5.27".into()),
        ..account(agent, "not_installed", None)
    }
}

fn listed(host: &str, account: ChatProvider) -> Value {
    message(ChatProvidersResultMessage {
        host: host.into(),
        agent: account.id.clone(),
        provider: Some(account),
        success: true,
        ..ChatProvidersResultMessage::new()
    })
}

/// The accounts the daemon answers, by machine and harness, which each action changes.
type Accounts = Arc<Mutex<HashMap<(String, String), ChatProvider>>>;

fn home_accounts() -> Vec<(&'static str, ChatProvider)> {
    vec![
        ("", account("claude", "ready", Some("me@example.com"))),
        ("", account("codex", "signed_out", None)),
        ("", not_installed("agy")),
        ("outpost-1", account("claude", "signed_out", None)),
        ("outpost-1", account("codex", "signed_out", None)),
        ("outpost-1", not_installed("agy")),
    ]
}

/// Accounts where both of the home's terminal harnesses are signed in to run chats.
fn signed_in() -> Accounts {
    let mut accounts = home_accounts();
    accounts[1].1 = account("codex", "ready", Some("me@example.com"));
    kept(accounts)
}

fn kept(accounts: Vec<(&str, ChatProvider)>) -> Accounts {
    Arc::new(Mutex::new(
        (accounts.into_iter())
            .map(|(host, account)| ((host.to_owned(), account.id.clone()), account))
            .collect(),
    ))
}

fn asked(request: &attn_testkit::Request) -> (String, String) {
    (
        request["host"].as_str().unwrap_or_default().to_owned(),
        request["agent"].as_str().unwrap_or_default().to_owned(),
    )
}

/// Answers each machine's harness with its account in `accounts`.
fn answer_accounts(daemon: &Daemon, accounts: &Accounts) {
    let read = accounts.clone();
    daemon.on("chat_providers", move |request| {
        let (host, agent) = asked(request);
        let account = read.lock().unwrap().get(&(host.clone(), agent)).cloned();
        listed(&host, account.expect("every chat harness has an account"))
    });
}

fn outpost(world: &mut World, reach: &str) {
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

/// Settings → Chat on a home with `settings` and a reachable outpost, each machine's harnesses
/// answering `daemon`'s accounts.
fn chat_page_with(daemon: Daemon, stored: &super::Settings) -> World {
    serve(&daemon, stored, chats());
    let mut world = World::start(daemon);
    outpost(&mut world, "reachable");
    open(&mut world);
    click(&mut world, "settings.nav.chat");
    assert_eq!(state(&mut world)["activeSection"], "chat");
    world.settle();
    world
}

/// A home that keeps `settings`, naming the harness new chats open on as the daemon does.
fn home(settings: &[(&str, &str)]) -> (Daemon, super::Settings) {
    let defaulted = settings.iter().any(|(key, _)| *key == "new_chat_harness");
    let default = (!defaulted).then_some(("new_chat_harness", "claude"));
    let settings: Vec<(&str, &str)> = settings.iter().copied().chain(default).collect();
    accepting(&settings)
}

fn chat_page(settings: &[(&str, &str)], accounts: &Accounts) -> World {
    let (daemon, stored) = home(settings);
    answer_accounts(&daemon, accounts);
    chat_page_with(daemon, &stored)
}

fn on_rows() -> World {
    chat_page(&[ON], &kept(home_accounts()))
}

fn shows(world: &World, key: &str) -> bool {
    world.screen().find(Target::key(key)).is_some()
}

fn sent(world: &World, cmd: &str) -> Vec<Value> {
    world.daemon.sent_of(cmd)
}

fn names(world: &World, list: &str) -> Vec<String> {
    (options(world, list).into_iter())
        .map(|(name, ..)| name)
        .collect()
}

fn selected(world: &World, list: &str) -> Vec<String> {
    (options(world, list).into_iter())
        .filter(|(_, selected, _)| *selected)
        .map(|(name, ..)| name)
        .collect()
}

#[test]
fn chat_is_a_section_only_while_chat_agents_are_on_and_agents_and_models_lists_no_chat() {
    let (daemon, stored) = home(&[]);
    answer_accounts(&daemon, &kept(home_accounts()));
    serve(&daemon, &stored, chats());
    let mut world = World::start(daemon);
    open(&mut world);
    assert!(
        !nav(&world).contains(&"Chat".to_owned()),
        "{:?}",
        nav(&world)
    );
    click(&mut world, "settings.nav.agents");
    assert!(sent(&world, "chat_providers").is_empty());
    assert!(
        !shows(&world, "settings.agent.agy.toggle"),
        "a harness that runs only in a chat"
    );
    assert!(shows(&world, "settings.agent.claude.toggle"));
    assert!(!shows(&world, CLAUDE));

    let world = on_rows();
    assert!(
        nav(&world).contains(&"Chat".to_owned()),
        "{:?}",
        nav(&world)
    );
}

#[test]
fn new_chats_start_on_claude_code_s_reported_default_with_no_row_named_default() {
    let mut world = on_rows();
    assert_eq!(
        route_value(&world, START_ON),
        "Claude › Opus 5.5 · medium",
        "out of the box a new chat starts on Claude Code's own default model"
    );
    open_route(&mut world, "New chats start on");
    assert_eq!(names(&world, "sources"), ["Agy", "Claude", "Codex"]);
    assert_eq!(selected(&world, "sources"), ["Claude"]);
    let models = names(&world, "models");
    assert!(
        !models.iter().any(|m| m.starts_with("Default")),
        "no row is named Default: {models:?}"
    );
    assert_eq!(selected(&world, "models"), ["Opus 5.5"]);
    assert!(writes(&world).is_empty(), "browsing writes nothing");
    pick_model(&mut world, "Opus 5.5");
    assert_eq!(
        writes(&world),
        [("new_chat_model".to_owned(), "claude-opus-5-5".to_owned())],
        "the default saves by its id"
    );
}

#[test]
fn a_signed_out_harness_offers_its_default_by_name_and_saves_that_model() {
    let mut world = on_rows();
    open_route(&mut world, "New chats start on");
    preview_harness(&mut world, "Codex");
    let offer = "settings.route-picker.setup.default";
    assert_eq!(named(&world, offer).as_deref(), Some("Use gpt-6.1-sol"));
    click(&mut world, offer);
    assert_eq!(
        writes(&world),
        [
            ("new_chat_harness".to_owned(), "codex".to_owned()),
            ("new_chat_model".to_owned(), "gpt-6.1-sol".to_owned()),
        ]
    );
}

#[test]
fn picking_a_harness_s_model_and_effort_sets_the_three_new_chat_settings_and_the_chip_reads_them() {
    let (daemon, stored) = home(&[ON]);
    answer_accounts(&daemon, &signed_in());
    let mut world = chat_page_with(daemon, &stored);
    open_route(&mut world, "New chats start on");
    preview_harness(&mut world, "Codex");
    assert_eq!(
        world
            .screen()
            .active_option()
            .and_then(|n| n.name)
            .as_deref(),
        Some("gpt-6.1-sol"),
        "picking Codex lands on its reported default"
    );
    pick_model(&mut world, "gpt-6-luna");
    world.settle();
    open_route(&mut world, "New chats start on");
    pick_effort(&mut world, "high");
    world.settle();
    let kept = stored.lock().unwrap().clone();
    assert_eq!(
        [MODEL_KEYS[0], MODEL_KEYS[1], MODEL_KEYS[2]]
            .map(|k| kept.get(k).cloned().unwrap_or_default()),
        [
            "codex".to_owned(),
            "gpt-6-luna".to_owned(),
            "high".to_owned()
        ]
    );
    assert_eq!(route_value(&world, START_ON), "Codex › gpt-6-luna · high");
    rest(&mut world);
}

#[test]
fn a_model_that_arrives_during_a_search_is_marked_and_keeps_the_mark_as_more_arrive() {
    let (daemon, stored) = home(&[ON]);
    answer_accounts(&daemon, &signed_in());
    serve(&daemon, &stored, chats());
    daemon.on("harness_models", |_| ());
    let mut world = World::start(daemon);
    open(&mut world);
    click(&mut world, "settings.nav.chat");
    open_route(&mut world, "New chats start on");
    preview_harness(&mut world, "Codex");
    world.gesture(|app| app.type_text("5."));
    assert_eq!(names(&world, "found"), [""; 0]);

    let arrive = |world: &mut World, harness: &str| {
        for asked in sent(world, "harness_models") {
            if asked["harness"] == harness {
                let models = reported(harness, &stored, catalog(harness));
                world.daemon.reply_to(&asked, models);
            }
        }
        world.settle();
    };
    let marked = |world: &World| world.screen().active_option().and_then(|n| n.name);
    arrive(&mut world, "codex");
    assert_eq!(marked(&world).as_deref(), Some("gpt-5.6-terra"));
    arrive(&mut world, "claude");
    assert_eq!(names(&world, "found")[0], "Opus 5.5");
    assert_eq!(marked(&world).as_deref(), Some("gpt-5.6-terra"));

    world.gesture(|app| app.press("enter"));
    let picked = [
        ("new_chat_harness".to_owned(), "codex".to_owned()),
        ("new_chat_model".to_owned(), "gpt-5.6-terra".to_owned()),
    ];
    let written = writes(&world);
    assert!(
        picked.iter().all(|write| written.contains(write)),
        "Enter picks the marked model: {written:?}"
    );
    rest(&mut world);
}

#[test]
fn a_search_keeps_the_stored_model_marked_when_its_harness_lists_it_under_a_provider() {
    let stored_model = [
        ON,
        ("new_chat_harness", "codex"),
        ("new_chat_model", "gpt-6-astra"),
    ];
    let (daemon, stored) = home(&stored_model);
    answer_accounts(&daemon, &signed_in());
    serve(&daemon, &stored, chats());
    daemon.on("harness_models", |_| ());
    let mut world = World::start(daemon);
    open(&mut world);
    click(&mut world, "settings.nav.chat");
    open_route(&mut world, "New chats start on");
    world.gesture(|app| app.type_text("gpt"));
    let marked = |world: &World| world.screen().active_option().and_then(|n| n.name);
    assert_eq!(marked(&world).as_deref(), Some("gpt-6-astra"));

    for asked in sent(&world, "harness_models") {
        if asked["harness"] == "codex" {
            let listed = catalog("codex")
                .into_iter()
                .map(|m| HarnessModel {
                    provider: "openai".into(),
                    ..m
                })
                .collect();
            world
                .daemon
                .reply_to(&asked, reported("codex", &stored, listed));
        }
    }
    world.settle();
    assert_eq!(names(&world, "found")[0], "gpt-6.1-sol");
    assert_eq!(marked(&world).as_deref(), Some("gpt-6-astra"));
    rest(&mut world);
}

#[test]
fn the_launcher_starts_clis_first_until_the_person_picks_otherwise() {
    let mut world = on_rows();
    let picked = |world: &World| {
        (world.screen())
            .descendants(Target::key("settings.choice.launcher_lists"))
            .into_iter()
            .filter(|n| n.role == "radio-button" && n.is("checked"))
            .filter_map(|n| n.name)
            .collect::<Vec<_>>()
    };
    assert_eq!(picked(&world), ["CLIs first"]);
    for (name, value) in [
        ("Chats first", "chats_first"),
        ("CLIs only", "clis"),
        ("Chats only", "chats"),
        ("CLIs first", "clis_first"),
    ] {
        world.gesture(|app| app.click(Target::role("radio-button").name(name)));
        world.settle();
        assert_eq!(picked(&world), [name]);
        let wrote = writes(&world);
        assert_eq!(
            wrote.last(),
            Some(&("launcher_lists".to_owned(), value.to_owned())),
            "{wrote:?}"
        );
    }
}

#[test]
fn idle_claude_chats_compact_by_one_switch_that_is_on_until_turned_off() {
    let mut world = chat_page(&[ON, ("chat_idle_compaction", "true")], &signed_in());
    let switch_is_on = |world: &World| {
        world
            .screen()
            .find(Target::key("settings.switch.chat_idle_compaction"))
            .expect("the Chat page shows the switch")
            .is("checked")
    };
    assert!(switch_is_on(&world));
    click(&mut world, "settings.switch.chat_idle_compaction");
    assert!(!switch_is_on(&world));
    click(&mut world, "settings.switch.chat_idle_compaction");
    assert!(switch_is_on(&world));
    assert_eq!(
        writes(&world),
        [
            ("chat_idle_compaction".to_owned(), "false".to_owned()),
            ("chat_idle_compaction".to_owned(), "true".to_owned()),
        ]
    );
    rest(&mut world);
}

const MODEL_KEYS: [&str; 3] = ["new_chat_harness", "new_chat_model", "new_chat_effort"];

#[test]
fn the_section_reads_the_three_new_chat_settings_back() {
    let world = chat_page(
        &[
            ON,
            ("new_chat_harness", "codex"),
            ("new_chat_model", "gpt-6-astra"),
            ("new_chat_effort", "low"),
        ],
        &signed_in(),
    );
    assert_eq!(route_value(&world, START_ON), "Codex › gpt-6-astra · low");
    let world = chat_page(&[ON, ("new_chat_harness", "codex")], &signed_in());
    assert_eq!(
        route_value(&world, START_ON),
        "Codex › gpt-6.1-sol · medium",
        "a harness with no model starts on its reported default"
    );
}

#[test]
fn each_machine_lists_its_chat_harnesses_with_their_accounts() {
    let world = on_rows();
    let mut asked: Vec<(String, String)> = (sent(&world, "chat_providers").iter())
        .map(|r| {
            (
                r["host"].as_str().unwrap().to_owned(),
                r["agent"].as_str().unwrap().to_owned(),
            )
        })
        .collect();
    asked.sort();
    assert_eq!(
        asked,
        [
            ("", "agy"),
            ("", "claude"),
            ("", "codex"),
            ("outpost-1", "agy"),
            ("outpost-1", "claude"),
            ("outpost-1", "codex"),
        ]
        .map(|(h, a)| (h.to_owned(), a.to_owned())),
        "each harness that runs in a chat is asked once on each machine, and Plug never"
    );
    let here = if attn_testkit::mac() {
        "this Mac"
    } else {
        "this machine"
    };
    assert_eq!(
        named(&world, "settings.chat.home"),
        Some(format!("Agents on {here}"))
    );
    assert_eq!(
        named(&world, "settings.chat.outpost-1").as_deref(),
        Some("Agents on studio")
    );
    assert_eq!(named(&world, CLAUDE).as_deref(), Some("Claude"));
    assert_eq!(
        named(&world, &format!("{CLAUDE}.status")).as_deref(),
        Some("me@example.com")
    );
    assert!(shows(&world, &format!("{CLAUDE}.sign_out")));
    assert_eq!(
        named(&world, &format!("{CODEX}.status")).as_deref(),
        Some("Not connected")
    );
    assert!(shows(&world, &format!("{CODEX}.sign_in")));
    assert_eq!(
        named(&world, &format!("{AGY}.install")).as_deref(),
        Some("Download 1.5.27")
    );
    assert!(shows(&world, &format!("{STUDIO_CLAUDE}.sign_in")));
    assert!(!shows(&world, "settings.chat.home.plug"));
    assert!(world.runtime_is_at_rest());
}

/// A daemon that keeps each machine's accounts and changes them as each action ends: a download
/// is one attn can remove.
fn acting(accounts: &Accounts) -> (Daemon, super::Settings) {
    let (daemon, stored) = home(&[ON]);
    answer_accounts(&daemon, accounts);
    let set = |accounts: &Accounts, request: &attn_testkit::Request, next: ChatProvider| {
        let (host, _) = asked(request);
        accounts
            .lock()
            .unwrap()
            .insert((host.clone(), next.id.clone()), next.clone());
        listed(&host, next)
    };
    let out = accounts.clone();
    daemon.on("chat_sign_out", move |r| {
        set(
            &out,
            r,
            account(r["agent"].as_str().unwrap(), "signed_out", None),
        )
    });
    let removed = accounts.clone();
    daemon.on("chat_remove", move |r| {
        set(&removed, r, not_installed(r["agent"].as_str().unwrap()))
    });
    let installed = accounts.clone();
    daemon.on("chat_install", move |r| {
        let (host, agent) = asked(r);
        let now = ChatProvider {
            can_remove: Some(true),
            ..account(&agent, "signed_out", None)
        };
        installed
            .lock()
            .unwrap()
            .insert((host.clone(), agent.clone()), now.clone());
        message(ChatInstallResultMessage {
            host,
            agent: agent.clone(),
            install: Some(ChatInstall {
                provider: agent,
                phase: attn_protocol::ChatInstallPhase::Succeeded,
                ..ChatInstall::default()
            }),
            provider: Some(now),
            success: true,
            ..ChatInstallResultMessage::new()
        })
    });
    daemon.on("chat_sign_in", |r| {
        message(ChatSignInResultMessage {
            sign_in: Some(ChatSignIn {
                provider: r["agent"].as_str().unwrap().into(),
                flow: "flow-1".into(),
                phase: attn_protocol::ChatSignInPhase::Waiting,
                command: Some(vec!["login".into()]),
                ..ChatSignIn::default()
            }),
            success: true,
            ..ChatSignInResultMessage::new()
        })
    });
    let signed = accounts.clone();
    daemon.on("chat_sign_in_answer", move |r| {
        if r["exited"] != true {
            return Vec::new();
        }
        let (host, agent) = asked(r);
        signed.lock().unwrap().insert(
            (host, agent.clone()),
            account(&agent, "ready", Some("me@example.com")),
        );
        vec![message(ChatSignInResultMessage {
            sign_in: Some(ChatSignIn {
                provider: agent,
                flow: "flow-1".into(),
                phase: attn_protocol::ChatSignInPhase::Succeeded,
                message: Some("me@example.com".into()),
                ..ChatSignIn::default()
            }),
            success: true,
            ..ChatSignInResultMessage::new()
        })]
    });
    (daemon, stored)
}

#[test]
fn a_harness_signs_in_downloads_removes_and_signs_out_from_its_row_on_the_home_and_on_an_outpost() {
    for (host, place, machine) in [
        ("", "home", "this machine"),
        ("outpost-1", "outpost-1", "studio"),
    ] {
        let accounts = kept(vec![
            (host, account("claude", "signed_out", None)),
            (host, account("codex", "signed_out", None)),
            (host, not_installed("agy")),
            (
                if host.is_empty() { "outpost-1" } else { "" },
                account("claude", "signed_out", None),
            ),
            (
                if host.is_empty() { "outpost-1" } else { "" },
                account("codex", "signed_out", None),
            ),
            (
                if host.is_empty() { "outpost-1" } else { "" },
                not_installed("agy"),
            ),
        ]);
        let (daemon, stored) = acting(&accounts);
        let mut world = chat_page_with(daemon, &stored);
        let claude = format!("settings.chat.{place}.claude");
        let agy = format!("settings.chat.{place}.agy");
        let on = |world: &World, cmd: &str| -> Vec<(String, String)> {
            (world.daemon.sent_of(cmd).iter()).map(asked).collect()
        };

        click(&mut world, &format!("{claude}.sign_in"));
        assert_eq!(
            on(&world, "chat_sign_in"),
            [(host.to_owned(), "claude".to_owned())]
        );
        let spawned = sent(&world, "spawn_session");
        assert_eq!(spawned.len(), 1);
        assert_eq!(spawned[0]["typed"], "login");
        assert_eq!(spawned[0]["host"].as_str().unwrap_or_default(), host);
        shell_bound_as(&mut world, Some(host).filter(|h| !h.is_empty()), "claude");
        assert_eq!(
            named(&world, &format!("{claude}.setup.machine")).as_deref(),
            Some(machine)
        );
        world
            .daemon
            .emit_frame(output_frame_to("rt-sign", 1, &ran("login", "")));
        world.settle();
        assert_eq!(
            on(&world, "chat_sign_in_answer"),
            [(host.to_owned(), "claude".to_owned())]
        );
        assert_eq!(
            named(&world, &format!("{claude}.status")).as_deref(),
            Some("me@example.com"),
            "{place}: {}",
            world.screen()
        );

        click(&mut world, &format!("{claude}.sign_out"));
        assert_eq!(
            on(&world, "chat_sign_out"),
            [(host.to_owned(), "claude".to_owned())]
        );
        assert_eq!(
            named(&world, &format!("{claude}.status")).as_deref(),
            Some("Not connected")
        );

        click(&mut world, &format!("{agy}.install"));
        assert_eq!(
            on(&world, "chat_install"),
            [(host.to_owned(), "agy".to_owned())]
        );
        assert_eq!(
            named(&world, &format!("{agy}.status")).as_deref(),
            Some("Not connected"),
            "{place}: the download lands"
        );

        click(&mut world, &format!("{agy}.remove"));
        assert_eq!(
            on(&world, "chat_remove"),
            [(host.to_owned(), "agy".to_owned())]
        );
        assert_eq!(
            named(&world, &format!("{agy}.status")).as_deref(),
            Some("Not installed")
        );
        assert!(shows(&world, &format!("{agy}.install")));
    }
}

#[test]
fn an_outpost_s_programs_read_from_that_machine_and_save_to_it() {
    let (daemon, stored) = home(&[ON]);
    answer_accounts(&daemon, &kept(home_accounts()));
    daemon.on("get_settings", |request| {
        assert_eq!(
            request["machine"], "outpost-1",
            "only the outpost is read: {request}"
        );
        message(SettingsReadResultMessage {
            machine: "outpost-1".into(),
            settings: Some(SettingsListResult {
                entries: vec![SettingEntry {
                    key: "agy_chat_executable".into(),
                    value: Some("/far/bin/agy".into()),
                    ..SettingEntry::default()
                }],
                ..SettingsListResult::default()
            }),
            success: true,
            ..SettingsReadResultMessage::new()
        })
    });
    let mut world = chat_page_with(daemon, &stored);
    let far = |key: &str| field(&format!("outpost-1.{key}"));
    assert_eq!(
        named(&world, "settings.chat.advanced.outpost-1").as_deref(),
        Some("Advanced on studio")
    );
    assert_eq!(value(&world, &far("agy_chat_executable")), "/far/bin/agy");
    assert_eq!(value(&world, &far("claude_chat_executable")), "");
    assert_eq!(
        value(&world, &field("agy_chat_executable")),
        "",
        "the home keeps its own program"
    );
    assert_eq!(sent(&world, "get_settings").len(), 1);

    retype(
        &mut world,
        &far("claude_chat_executable"),
        "/far/bin/claude",
    );
    click(&mut world, "settings.heading");
    let set: Vec<(Value, Value, Value)> = (sent(&world, "set_setting").iter())
        .map(|s| (s["key"].clone(), s["value"].clone(), s["machine"].clone()))
        .collect();
    assert_eq!(
        set,
        [(
            "claude_chat_executable".into(),
            "/far/bin/claude".into(),
            "outpost-1".into()
        )]
    );
    rest(&mut world);
}

/// The settings of `outpost-1`, whose Agy runs `/far/bin/agy` in a chat.
fn far_settings() -> Value {
    message(SettingsReadResultMessage {
        machine: "outpost-1".into(),
        settings: Some(SettingsListResult {
            entries: vec![SettingEntry {
                key: "agy_chat_executable".into(),
                value: Some("/far/bin/agy".into()),
                ..SettingEntry::default()
            }],
            ..SettingsListResult::default()
        }),
        success: true,
        ..SettingsReadResultMessage::new()
    })
}

#[test]
fn an_outpost_s_programs_unanswered_are_read_again_once_the_daemon_is_back() {
    let (daemon, stored) = home(&[ON]);
    answer_accounts(&daemon, &kept(home_accounts()));
    let reads = Arc::new(Mutex::new(0));
    let counted = reads.clone();
    daemon.on("get_settings", move |_| {
        let mut reads = counted.lock().unwrap();
        *reads += 1;
        (*reads > 1).then(far_settings)
    });
    let mut world = chat_page_with(daemon, &stored);
    let agy = field("outpost-1.agy_chat_executable");
    assert!(!shows(&world, &agy));

    world.reconnect();
    outpost(&mut world, "reachable");
    assert_eq!(value(&world, &agy), "/far/bin/agy");
    assert_eq!(*reads.lock().unwrap(), 2);
    rest(&mut world);
}

#[test]
fn an_outpost_s_programs_refused_are_read_again_once_its_reach_changes() {
    let (daemon, stored) = home(&[ON]);
    answer_accounts(&daemon, &kept(home_accounts()));
    let reads = Arc::new(Mutex::new(0));
    let counted = reads.clone();
    daemon.on("get_settings", move |_| {
        let mut reads = counted.lock().unwrap();
        *reads += 1;
        if *reads > 1 {
            return far_settings();
        }
        message(SettingsReadResultMessage {
            machine: "outpost-1".into(),
            error: Some("outpost-1 is not reachable".into()),
            ..SettingsReadResultMessage::new()
        })
    });
    let mut world = chat_page_with(daemon, &stored);
    let agy = field("outpost-1.agy_chat_executable");
    assert!(!shows(&world, &agy));
    world.settle();
    assert_eq!(
        *reads.lock().unwrap(),
        1,
        "a refusal is not asked again while the reach stays"
    );

    outpost(&mut world, "unreachable");
    outpost(&mut world, "reachable");
    assert_eq!(value(&world, &agy), "/far/bin/agy");
    assert_eq!(*reads.lock().unwrap(), 2);
    rest(&mut world);
}

#[test]
fn your_name_reads_from_the_home_and_saves_trimmed() {
    let mut world = chat_page(&[ON, ("your_name", "Victor")], &kept(home_accounts()));
    assert_eq!(value(&world, &field("your_name")), "Victor");
    retype(&mut world, &field("your_name"), "Vic ");
    click(&mut world, "settings.heading");
    assert_eq!(writes(&world), [("your_name".to_owned(), "Vic".to_owned())]);
    rest(&mut world);
}

#[test]
fn the_program_each_harness_runs_in_a_chat_saves_as_its_chat_executable() {
    let mut world = chat_page(
        &[ON, ("agy_chat_executable", "/opt/agy/bin/agy")],
        &kept(home_accounts()),
    );
    assert_eq!(
        value(&world, &field("agy_chat_executable")),
        "/opt/agy/bin/agy"
    );
    assert_eq!(value(&world, &field("claude_chat_executable")), "");
    assert!(!shows(&world, &field("plug_chat_executable")));
    retype(
        &mut world,
        &field("claude_chat_executable"),
        "/usr/local/bin/claude",
    );
    click(&mut world, "settings.heading");
    assert_eq!(
        writes(&world),
        [(
            "claude_chat_executable".to_owned(),
            "/usr/local/bin/claude".to_owned()
        )]
    );
    rest(&mut world);
}

/// Settings → Chat whose home Claude answers `claude` and every other account as `home_accounts`.
fn with_claude(daemon: Daemon, stored: &super::Settings, claude: ChatProvider) -> World {
    let accounts = kept(home_accounts());
    accounts
        .lock()
        .unwrap()
        .insert((String::new(), "claude".into()), claude);
    answer_accounts(&daemon, &accounts);
    chat_page_with(daemon, stored)
}

fn refusal(agent: &str, why: &str) -> attn_testkit::Answer {
    attn_testkit::Answer::Reply(message(ChatProvidersResultMessage {
        agent: agent.into(),
        error: Some(why.into()),
        ..ChatProvidersResultMessage::new()
    }))
}

#[test]
fn sign_out_says_why_the_home_refused_and_then_signs_the_harness_out_on_its_machine() {
    let why = "Claude is still signed in: its account comes from an Anthropic profile (ANTHROPIC_CONFIG_DIR, or ~/.config/anthropic), which `claude auth logout` does not clear";
    let (daemon, stored) = home(&[ON]);
    daemon.answer_in_turn(
        "chat_sign_out",
        [
            refusal("claude", why),
            attn_testkit::Answer::Reply(listed("", account("claude", "signed_out", None))),
        ],
    );
    let mut world = with_claude(
        daemon,
        &stored,
        account("claude", "ready", Some("me@example.com")),
    );
    click(&mut world, &format!("{CLAUDE}.sign_out"));
    assert_eq!(
        named(&world, &format!("{CLAUDE}.status")),
        Some(format!("Sign out failed: {why}"))
    );
    assert!(shows(&world, &format!("{CLAUDE}.sign_out")));
    click(&mut world, &format!("{CLAUDE}.sign_out"));
    let out = sent(&world, "chat_sign_out");
    assert_eq!(out.len(), 2);
    assert_eq!(out[1]["host"], "");
    assert_eq!(out[1]["agent"], "claude");
    assert!(out[1].get("provider").is_none(), "{}", out[1]);
    assert_eq!(
        named(&world, &format!("{CLAUDE}.status")).as_deref(),
        Some("Not connected")
    );
    assert!(shows(&world, &format!("{CLAUDE}.sign_in")));
}

fn waiting(agent: &str, command: &str) -> Value {
    message(ChatSignInResultMessage {
        sign_in: Some(ChatSignIn {
            provider: agent.into(),
            flow: "flow-1".into(),
            phase: attn_protocol::ChatSignInPhase::Waiting,
            command: Some(vec![command.into()]),
            ..ChatSignIn::default()
        }),
        success: true,
        ..ChatSignInResultMessage::new()
    })
}

#[test]
fn sign_in_from_a_row_draws_the_setup_with_its_shell_under_the_row_and_cancel_stops_it() {
    let (daemon, stored) = home(&[ON]);
    daemon.on("chat_sign_in", |_| waiting("codex", "codex-login"));
    answer_accounts(&daemon, &kept(home_accounts()));
    let mut world = chat_page_with(daemon, &stored);
    click(&mut world, &format!("{CODEX}.sign_in"));
    let asked = sent(&world, "chat_sign_in");
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0]["agent"], "codex");
    let spawned = sent(&world, "spawn_session");
    assert_eq!(spawned.len(), 1);
    assert_eq!(spawned[0]["typed"], "codex-login");
    shell_bound_as(&mut world, None, "codex");
    assert_eq!(
        named(&world, &format!("{CODEX}.status")).as_deref(),
        Some("Signing in")
    );
    assert_eq!(
        world.screen().all(Target::key("terminal.rt-sign")).len(),
        1,
        "the setup under the row draws the sign-in shell:\n{}",
        world.screen()
    );
    assert_eq!(
        named(&world, &format!("{CODEX}.setup.command")).as_deref(),
        Some("codex-login")
    );
    click(&mut world, &format!("{CODEX}.cancel"));
    let answered = sent(&world, "chat_sign_in_answer");
    assert_eq!(answered.len(), 1);
    assert_eq!(answered[0]["cancel"], true);
}

#[test]
fn closing_settings_cancels_a_sign_in_it_started() {
    let (daemon, stored) = home(&[ON]);
    daemon.on("chat_sign_in", |_| waiting("codex", "codex-login"));
    answer_accounts(&daemon, &kept(home_accounts()));
    let mut world = chat_page_with(daemon, &stored);
    click(&mut world, &format!("{CODEX}.sign_in"));
    shell_bound_as(&mut world, None, "codex");
    assert!(sent(&world, "chat_sign_in_answer").is_empty());
    super::press_close(&mut world);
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
        agent: "claude".into(),
        provider: Some(account("claude", "ready", Some("me@example.com"))),
        sign_out: Some(ChatSignIn {
            provider: "claude".into(),
            flow: "sign-out-1".into(),
            phase: attn_protocol::ChatSignInPhase::Waiting,
            command: Some(vec!["claude-logout".into()]),
            ..ChatSignIn::default()
        }),
        success: true,
        ..ChatProvidersResultMessage::new()
    })
}

fn sign_out_ended(phase: &str, why: Option<&str>) -> Value {
    message(ChatSignInResultMessage {
        sign_in: Some(ChatSignIn {
            provider: "claude".into(),
            flow: "sign-out-1".into(),
            phase: attn_protocol::ChatSignInPhase::from_wire(phase),
            message: why.map(str::to_owned),
            ..ChatSignIn::default()
        }),
        success: true,
        ..ChatSignInResultMessage::new()
    })
}

#[test]
fn sign_out_runs_the_agents_logout_in_a_shell_under_the_row_and_its_exit_signs_the_row_out() {
    let accounts = kept(home_accounts());
    let (daemon, stored) = home(&[ON]);
    daemon.on("chat_sign_out", |_| sign_out_in_terminal());
    answer_accounts(&daemon, &accounts);
    let mut world = chat_page_with(daemon, &stored);
    click(&mut world, &format!("{CLAUDE}.sign_out"));
    let spawned = sent(&world, "spawn_session");
    assert_eq!(spawned.len(), 1, "one shell runs the logout");
    assert_eq!(spawned[0]["typed"], "claude-logout");
    shell_bound_as(&mut world, None, "claude");
    assert_eq!(
        named(&world, &format!("{CLAUDE}.status")).as_deref(),
        Some("Signing out")
    );
    assert_eq!(
        world.screen().all(Target::key("terminal.rt-sign")).len(),
        1,
        "the setup under the row draws the logout's shell, which a ready listing leaves open:\n{}",
        world.screen()
    );
    assert!(sent(&world, "unregister").is_empty());

    world.daemon.on("chat_sign_in_answer", |_| {
        sign_out_ended("signed_out", None)
    });
    accounts.lock().unwrap().insert(
        (String::new(), "claude".into()),
        account("claude", "signed_out", None),
    );
    world
        .daemon
        .emit_frame(output_frame_to("rt-sign", 1, &ran("claude-logout", "")));
    world.settle();
    let answered = sent(&world, "chat_sign_in_answer");
    assert_eq!(answered.len(), 1);
    assert_eq!(
        (&answered[0]["flow"], &answered[0]["exited"]),
        (&serde_json::json!("sign-out-1"), &serde_json::json!(true))
    );
    assert_eq!(
        named(&world, &format!("{CLAUDE}.status")).as_deref(),
        Some("Not connected")
    );
    assert!(shows(&world, &format!("{CLAUDE}.sign_in")));
    assert!(!shows(&world, &format!("{CLAUDE}.sign_out")));
    assert!(
        sent(&world, "unregister")
            .iter()
            .any(|r| r["id"] == "sess-sign-in"),
        "the logout's shell ends with it"
    );
}

#[test]
fn a_sign_out_that_leaves_the_agent_signed_in_says_why_on_its_row() {
    let (daemon, stored) = home(&[ON]);
    daemon.on("chat_sign_out", |_| sign_out_in_terminal());
    daemon.on("chat_sign_in_answer", |_| {
        sign_out_ended("failed", Some("Claude still says you are signed in"))
    });
    answer_accounts(&daemon, &kept(home_accounts()));
    let mut world = chat_page_with(daemon, &stored);
    click(&mut world, &format!("{CLAUDE}.sign_out"));
    shell_bound_as(&mut world, None, "claude");
    world
        .daemon
        .emit_frame(output_frame_to("rt-sign", 1, &ran("claude-logout", "")));
    world.settle();
    assert_eq!(
        named(&world, &format!("{CLAUDE}.status")).as_deref(),
        Some("Sign out failed: Claude still says you are signed in")
    );
    assert!(shows(&world, &format!("{CLAUDE}.sign_out")));
    assert!(
        !shows(&world, &format!("{CLAUDE}.setup")),
        "{}",
        world.screen()
    );
}

#[test]
fn an_agent_that_never_says_whether_it_is_signed_in_offers_sign_in_and_sign_out() {
    let (daemon, stored) = home(&[ON]);
    let world = with_claude(
        daemon,
        &stored,
        ChatProvider {
            can_sign_out: Some(true),
            ..account("claude", "unconfirmed", None)
        },
    );
    assert_eq!(
        named(&world, &format!("{CLAUDE}.status")).as_deref(),
        Some("Does not say whether you are signed in"),
        "the row's name says whose account it is"
    );
    assert!(shows(&world, &format!("{CLAUDE}.sign_in")));
    assert!(shows(&world, &format!("{CLAUDE}.sign_out")));
}

#[test]
fn a_harness_that_answers_on_an_api_key_offers_the_sign_in_it_could_use_instead() {
    let (daemon, stored) = home(&[ON]);
    let world = with_claude(
        daemon,
        &stored,
        ChatProvider {
            can_sign_out: None,
            ..account("claude", "ready", Some("OpenAI API key"))
        },
    );
    assert_eq!(
        named(&world, &format!("{CLAUDE}.status")).as_deref(),
        Some("OpenAI API key")
    );
    assert!(shows(&world, &format!("{CLAUDE}.sign_in")));
    assert!(!shows(&world, &format!("{CLAUDE}.sign_out")));
}

#[test]
fn a_harness_on_an_api_key_whose_own_sign_in_ended_says_so_and_offers_to_sign_in_and_out() {
    let (daemon, stored) = home(&[ON]);
    let world = with_claude(daemon, &stored, on_a_key_with_an_ended_sign_in("claude"));
    assert_eq!(
        named(&world, &format!("{CLAUDE}.status")).as_deref(),
        Some("Anthropic API key. The sign-in with ChatGPT has ended")
    );
    assert!(shows(&world, &format!("{CLAUDE}.sign_in")));
    assert!(shows(&world, &format!("{CLAUDE}.sign_out")));
}

fn on_a_key_with_an_ended_sign_in(agent: &str) -> ChatProvider {
    ChatProvider {
        can_sign_out: Some(true),
        message: Some("The sign-in with ChatGPT has ended".into()),
        ..account(agent, "ready", Some("Anthropic API key"))
    }
}

#[test]
fn signing_in_from_a_row_that_answers_on_an_api_key_keeps_its_shell_until_the_sign_in_ends() {
    let never_signed_in = ChatProvider {
        can_sign_out: None,
        ..account("codex", "ready", Some("OpenAI API key"))
    };
    for on_a_key in [never_signed_in, on_a_key_with_an_ended_sign_in("codex")] {
        let (daemon, stored) = home(&[ON]);
        daemon.on("chat_sign_in", |_| waiting("codex", "codex-login"));
        let mut accounts = home_accounts();
        accounts[1].1 = on_a_key;
        answer_accounts(&daemon, &kept(accounts));
        let mut world = chat_page_with(daemon, &stored);
        click(&mut world, &format!("{CODEX}.sign_in"));
        shell_bound_as(&mut world, None, "codex");
        assert_eq!(
            world.screen().all(Target::key("terminal.rt-sign")).len(),
            1,
            "the setup under the row draws the sign-in shell:\n{}",
            world.screen()
        );
        assert!(sent(&world, "unregister").is_empty());
    }
}

#[test]
fn a_row_follows_an_account_that_changes_with_the_harness_s_models() {
    let accounts = kept(home_accounts());
    let mut world = chat_page(&[ON], &accounts);
    let rows = [
        ("", CODEX, "OpenAI API key"),
        (
            "outpost-1",
            "settings.chat.outpost-1.codex",
            "studio@example.com",
        ),
    ];
    for (host, row, who) in rows {
        assert_eq!(
            named(&world, &format!("{row}.status")).as_deref(),
            Some("Not connected")
        );
        accounts.lock().unwrap().insert(
            (host.into(), "codex".into()),
            account("codex", "ready", Some(who)),
        );
    }
    world.daemon.emit(HarnessModelsChangedMessage {
        harness: "codex".into(),
        kind: attn_protocol::SessionKind::Chat,
        ..HarnessModelsChangedMessage::new()
    });
    world.settle();
    for (_, row, who) in rows {
        assert_eq!(
            named(&world, &format!("{row}.status")).as_deref(),
            Some(who)
        );
    }
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_sign_in_that_ended_says_so_on_its_row_and_offers_the_next_one_and_the_sign_out() {
    let (daemon, stored) = home(&[ON]);
    let ended = "The sign-in with ChatGPT has ended";
    let world = with_claude(
        daemon,
        &stored,
        ChatProvider {
            can_sign_out: Some(true),
            message: Some(ended.into()),
            ..account("claude", "signed_out", None)
        },
    );
    assert_eq!(
        named(&world, &format!("{CLAUDE}.status")).as_deref(),
        Some(ended)
    );
    assert!(shows(&world, &format!("{CLAUDE}.sign_in")));
    assert!(shows(&world, &format!("{CLAUDE}.sign_out")));
}

#[test]
fn a_harness_attn_does_not_download_says_how_to_install_it_on_its_row() {
    let (daemon, stored) = home(&[ON]);
    let how = "Claude Code is not installed on studio. Install it as https://code.claude.com/docs/en/setup says: curl -fsSL https://claude.ai/install.sh | bash";
    let world = with_claude(
        daemon,
        &stored,
        ChatProvider {
            message: Some(how.into()),
            ..account("claude", "not_installed", None)
        },
    );
    assert_eq!(
        named(&world, &format!("{CLAUDE}.status")).as_deref(),
        Some(how)
    );
    assert!(!shows(&world, &format!("{CLAUDE}.install")));
}

fn downloaded(agent: &str, status: &str) -> ChatProvider {
    ChatProvider {
        version: Some("1.0.0".into()),
        update: Some("2.0.0".into()),
        can_remove: Some(true),
        ..account(agent, status, Some("me@example.com"))
    }
}

#[test]
fn a_program_attn_downloaded_offers_update_and_remove_and_a_refused_remove_says_why() {
    let (daemon, stored) = home(&[ON]);
    daemon.answer_in_turn(
        "chat_remove",
        [
            refusal("claude", "a download of Claude is running"),
            attn_testkit::Answer::Reply(listed("", not_installed("claude"))),
        ],
    );
    let mut world = with_claude(daemon, &stored, downloaded("claude", "ready"));
    assert_eq!(
        named(&world, &format!("{CLAUDE}.status")).as_deref(),
        Some("me@example.com · 1.0.0")
    );
    assert_eq!(
        named(&world, &format!("{CLAUDE}.update")).as_deref(),
        Some("Update to 2.0.0")
    );
    assert!(shows(&world, &format!("{CLAUDE}.remove")));
    assert!(!shows(&world, &format!("{CODEX}.update")));

    click(&mut world, &format!("{CLAUDE}.update"));
    let installs = sent(&world, "chat_install");
    assert_eq!(installs.len(), 1);
    assert_eq!(installs[0]["agent"], "claude");
    assert_eq!(
        named(&world, &format!("{CLAUDE}.status")).as_deref(),
        Some("Updating")
    );
    assert!(shows(&world, &format!("{CLAUDE}.cancel")));
    click(&mut world, &format!("{CLAUDE}.cancel"));
    assert_eq!(sent(&world, "chat_install").len(), 2);
    assert_eq!(sent(&world, "chat_install")[1]["cancel"], true);

    let (daemon, stored) = home(&[ON]);
    daemon.answer_in_turn(
        "chat_remove",
        [
            refusal("claude", "a download of Claude is running"),
            attn_testkit::Answer::Reply(listed("", not_installed("claude"))),
        ],
    );
    let mut world = with_claude(daemon, &stored, downloaded("claude", "ready"));
    click(&mut world, &format!("{CLAUDE}.remove"));
    assert_eq!(
        named(&world, &format!("{CLAUDE}.status")).as_deref(),
        Some("Remove failed: a download of Claude is running")
    );
    click(&mut world, &format!("{CLAUDE}.remove"));
    let removed = sent(&world, "chat_remove");
    assert_eq!(removed.len(), 2);
    assert_eq!(removed[1]["agent"], "claude");
    assert_eq!(
        named(&world, &format!("{CLAUDE}.status")).as_deref(),
        Some("Not installed")
    );
    assert!(shows(&world, &format!("{CLAUDE}.install")));
}

#[test]
fn a_failed_update_says_why_on_its_row_and_leaves_the_agent_as_it_was() {
    let (daemon, stored) = home(&[ON]);
    daemon.on("chat_install", |_| {
        message(ChatInstallResultMessage {
            agent: "claude".into(),
            error: Some("offline".into()),
            ..ChatInstallResultMessage::new()
        })
    });
    let mut world = with_claude(daemon, &stored, downloaded("claude", "ready"));
    click(&mut world, &format!("{CLAUDE}.update"));
    assert_eq!(sent(&world, "chat_install").len(), 1);
    assert_eq!(
        named(&world, &format!("{CLAUDE}.status")).as_deref(),
        Some("Update failed: offline")
    );
    assert!(
        !shows(&world, &format!("{CLAUDE}.setup")),
        "a ready harness whose update failed needs no setup, so its chats go on:\n{}",
        world.screen()
    );
    for action in ["update", "remove", "sign_out"] {
        assert!(
            shows(&world, &format!("{CLAUDE}.{action}")),
            "{action}: {}",
            world.screen()
        );
    }
}

#[test]
fn an_agent_attn_downloaded_that_does_not_start_still_offers_update_and_remove() {
    let (daemon, stored) = home(&[ON]);
    let world = with_claude(
        daemon,
        &stored,
        ChatProvider {
            message: Some("Claude did not start".into()),
            can_sign_out: None,
            version: None,
            ..downloaded("claude", "unavailable")
        },
    );
    assert_eq!(
        named(&world, &format!("{CLAUDE}.status")).as_deref(),
        Some("Claude did not start")
    );
    assert!(shows(&world, &format!("{CLAUDE}.update")));
    assert!(shows(&world, &format!("{CLAUDE}.remove")));
}

fn with_providers(model: &str, away: Option<&'static [&'static str]>) -> World {
    use crate::wire::chat_sign_in::connections::{lab, listed_at, offers, provider};
    let (daemon, stored) = home(&[
        ON,
        ("new_chat_harness", "attnx"),
        ("new_chat_model", model),
        (
            "new_chat_effort",
            if model.is_empty() { "" } else { "high" },
        ),
    ]);
    serve(&daemon, &stored, vec![chat_harness("attnx", "Attnx")]);
    offers(&daemon, &["a", "anthropic/claude", "opencode-go/glm"]);
    match away {
        Some(names) => lab(&daemon, names),
        None => {
            daemon.on("agent_catalog", |_| ());
        }
    }
    daemon.on("chat_providers", |r| {
        let first = if r["host"] == "outpost-1" {
            "ChatGPT (API)"
        } else {
            "ChatGPT"
        };
        let mut p = provider([first, "Anthropic key", "OpenCode Go"]);
        p.version = Some("0.1.7".into());
        listed_at(r["host"].as_str().unwrap_or_default(), p)
    });
    let mut world = World::start(daemon);
    outpost(&mut world, "reachable");
    open(&mut world);
    click(&mut world, "settings.nav.chat");
    world.settle();
    world
}

#[test]
fn start_on_never_assigns_the_first_effort_to_a_model_with_no_default() {
    use crate::wire::chat_tile::press;
    let mut world = with_providers("", Some(&["a"]));
    open_route(&mut world, "New chats start on");
    press(&mut world, rune::Key::Right);
    assert_eq!(
        world
            .screen()
            .active_option()
            .and_then(|n| n.name)
            .as_deref(),
        Some("Model a")
    );
    press(&mut world, rune::Key::Enter);
    assert_eq!(
        writes(&world),
        [("new_chat_model".to_owned(), "openai/a".to_owned())]
    );
    assert_eq!(
        route_value(&world, START_ON),
        "Attnx › Model a · ChatGPT · ChatGPT (API) on studio"
    );
}

#[test]
fn start_on_keeps_the_stored_model_when_it_cannot_answer_and_names_a_different_payer_away() {
    use crate::wire::chat_sign_in::connections::{listed_at, provider};
    let mut world = with_providers("openai/a", Some(&["a"]));
    assert_eq!(
        route_value(&world, START_ON),
        "Attnx › Model a · high · ChatGPT · ChatGPT (API) on studio"
    );
    world.daemon.on("chat_providers", |r| {
        let host = r["host"].as_str().unwrap_or_default();
        let first = if host.is_empty() {
            "ended"
        } else {
            "ChatGPT (API)"
        };
        listed_at(host, provider([first, "Anthropic key", "OpenCode Go"]))
    });
    world.daemon.emit(HarnessModelsChangedMessage {
        harness: "attnx".into(),
        kind: attn_protocol::SessionKind::Chat,
        ..HarnessModelsChangedMessage::new()
    });
    world.settle();
    assert_eq!(
        route_value(&world, START_ON),
        "Attnx › Model a · high · ChatGPT"
    );
    open_route(&mut world, "New chats start on");
    assert_eq!(
        named(&world, "settings.route-picker.connection.sign-out").as_deref(),
        Some("Sign out and use the key…")
    );
    assert!(writes(&world).is_empty());
}

#[test]
fn start_on_names_an_outposts_payer_only_while_it_offers_the_exact_model() {
    use crate::wire::chat_sign_in::connections::{at_lab, lab};
    let mut world = with_providers("openai/a", None);
    let here = "Attnx › Model a · high · ChatGPT";
    let both = format!("{here} · ChatGPT (API) on studio");
    assert_eq!(route_value(&world, START_ON), here);
    let read = sent(&world, "agent_catalog").pop().unwrap();
    assert_eq!(read["models_for"], "attnx");
    world.daemon.reply_to(&read, at_lab(&["a"]));
    world.settle();
    assert_eq!(route_value(&world, START_ON), both);
    outpost(&mut world, "unreachable");
    assert_eq!(route_value(&world, START_ON), here);
    lab(&world.daemon, &["b"]);
    outpost(&mut world, "reachable");
    assert_eq!(route_value(&world, START_ON), here);
    lab(&world.daemon, &["b", "a"]);
    world.daemon.emit(HarnessModelsChangedMessage {
        harness: "attnx".into(),
        kind: attn_protocol::SessionKind::Chat,
        ..HarnessModelsChangedMessage::new()
    });
    world.settle();
    assert_eq!(route_value(&world, START_ON), both);
    let reads = sent(&world, "agent_catalog");
    assert!(reads.iter().all(|r| r.get("renew_models").is_none()));
    assert!(writes(&world).is_empty());
}

#[test]
fn a_failed_account_read_in_chat_settings_keeps_providers_beside_the_problem() {
    use crate::wire::chat_sign_in::connections::unavailable;
    let mut world = with_providers("openai/a", Some(&["a"]));
    world.daemon.on("chat_providers", unavailable);
    world.daemon.emit(HarnessModelsChangedMessage {
        harness: "attnx".into(),
        kind: attn_protocol::SessionKind::Chat,
        ..HarnessModelsChangedMessage::new()
    });
    world.settle();
    assert_eq!(
        named(&world, "settings.chat.home.attnx.status").as_deref(),
        Some("Could not read the account")
    );
    click(&mut world, "settings.chat.home.attnx.providers");
    world.settle();
    assert!(shows(&world, "settings.route-picker.account-error"));
    assert!(
        named(&world, "settings.route-picker.connection.said")
            .is_some_and(|s| s.contains("ChatGPT: ada@example.com"))
    );
}

#[test]
fn replacing_a_key_in_settings_explains_why_the_outpost_still_needs_a_sign_out() {
    use crate::wire::chat_sign_in::connections::{
        assert_key_waits_for_sign_out, listed_at, openai_key_saved, provider,
    };
    use crate::wire::chat_tile::press;
    let mut world = with_providers("", Some(&["a"]));
    click(&mut world, "settings.chat.outpost-1.attnx.providers");
    world.settle();
    click(&mut world, "settings.route-picker.connection.edit");
    world.gesture(|app| app.runtime.paste("sk-new"));
    world.daemon.on("set_setting", |_| openai_key_saved());
    world.daemon.on("chat_providers", |r| {
        let host = r["host"].as_str().unwrap_or_default();
        let sign_in = if host.is_empty() { "ChatGPT" } else { "ended" };
        let mut account = provider([sign_in, "Anthropic key", "OpenCode Go"]);
        account.connections.as_mut().unwrap()[0].key_set = Some(true);
        listed_at(host, account)
    });
    press(&mut world, rune::Key::Enter);
    assert_eq!(
        writes(&world),
        [("attnx.openai_key".into(), "sk-new".into())]
    );
    assert_key_waits_for_sign_out(&world);
    assert_eq!(
        named(&world, "settings.route-picker.connection.said").as_deref(),
        Some("The ChatGPT sign-in has ended on studio")
    );
}

#[test]
fn providers_opens_the_machines_panes_without_a_model_or_a_route_to_write() {
    use crate::wire::chat_tile::press;
    let mut world = with_providers("", Some(&["a"]));
    assert_eq!(route_value(&world, START_ON), "Attnx › Ask in each chat");
    for (host, payment) in [("home", "ChatGPT"), ("outpost-1", "ChatGPT (API)")] {
        let key = format!("settings.chat.{host}.attnx");
        assert_eq!(
            named(&world, &format!("{key}.status")),
            Some(format!(
                "OpenAI: {payment} · Anthropic: key · OpenCode Go: included · OpenCode: balance · 0.1.7"
            ))
        );
        let opener = format!("{key}.providers");
        click(&mut world, &opener);
        world.settle();
        assert!(!shows(&world, "settings.route-picker.models"));
        assert_eq!(
            named(&world, "settings.route-picker.connection.name").as_deref(),
            Some("OpenAI")
        );
        press(&mut world, rune::Key::Down);
        press(&mut world, rune::Key::Enter);
        assert_eq!(
            named(&world, "settings.route-picker.connection.said").as_deref(),
            Some("API key: Set. Pays for Claude models.")
        );
        assert!(!shows(&world, "settings.route-picker.models"));
        assert!(!shows(&world, "settings.route-picker.connection.back"));
        press(&mut world, rune::Key::Escape);
        press(&mut world, rune::Key::Escape);
        assert!(!shows(&world, "settings.route-picker.filter"));
    }
    assert!(sent(&world, "chat_model").is_empty());
    assert!(writes(&world).is_empty());
}

fn attach_ok(r: &Value) -> Value {
    message(attn_protocol::AttachResultMessage {
        id: attn_protocol::TerminalID::new(r["id"].as_str().unwrap()),
        success: true,
        running: Some(true),
        ..attn_protocol::AttachResultMessage::new()
    })
}

fn link_hint_text() -> &'static str {
    if attn_testkit::mac() {
        "\u{2318}-click links"
    } else {
        "Ctrl-click links"
    }
}

fn open_chat_settings(
    extra: &[(&str, &str)],
    window: (f32, f32),
    configure: impl FnOnce(&Daemon),
) -> World {
    let mut settings = vec![ON];
    settings.extend_from_slice(extra);
    let (daemon, stored) = home(&settings);
    daemon.on("attach_session", attach_ok);
    configure(&daemon);
    answer_accounts(&daemon, &kept(home_accounts()));
    let mut world = chat_page_with(daemon, &stored);
    world.resize(window);
    world
}

fn bind_spawned(world: &mut World, agent: &str) {
    let session_id = sent(world, "spawn_session")
        .last()
        .expect("spawn_session sent")["id"]
        .as_str()
        .unwrap()
        .to_owned();
    bind_shell(world, None, agent, &session_id, "rt-sign");
}

#[test]
fn settings_sign_in_places_terminal_full_width_below_header_shortens_command_and_sizes_from_layout()
{
    let mut world = open_chat_settings(&[], (1440.0, 900.0), |daemon| {
        daemon.on("chat_sign_in", |_| {
            message(ChatSignInResultMessage {
                sign_in: Some(ChatSignIn {
                    provider: "codex".into(),
                    flow: "flow-1".into(),
                    phase: attn_protocol::ChatSignInPhase::Waiting,
                    command: Some(vec![
                        "/home/victor/.local/share/mise/shims/agy".into(),
                        "acp".into(),
                        "--login".into(),
                    ]),
                    env: Some(
                        [("AGY_CONFIG".to_owned(), "/home/victor/my config".to_owned())].into(),
                    ),
                    ..ChatSignIn::default()
                }),
                success: true,
                ..ChatSignInResultMessage::new()
            })
        });
    });
    click(&mut world, &format!("{CODEX}.sign_in"));
    assert!(world.runtime_is_at_rest());

    let spawned = sent(&world, "spawn_session");
    assert_eq!(spawned.len(), 1);
    assert_eq!(
        spawned[0]["typed"],
        "AGY_CONFIG='/home/victor/my config' /home/victor/.local/share/mise/shims/agy acp --login"
    );
    bind_spawned(&mut world, "codex");
    world.gesture(|app| app.update(|_, tx| tx.scroll_into_view_in("settings.body", CODEX)));
    world.settle();

    assert_eq!(
        named(&world, &format!("{CODEX}.setup.command")).as_deref(),
        Some("agy acp --login")
    );
    assert_eq!(
        named(&world, &format!("{CODEX}.setup.hint")).as_deref(),
        Some(link_hint_text())
    );
    let (cols, rows) = world.terminal_size("rt-sign");
    assert_eq!(
        (&spawned[0]["cols"], &spawned[0]["rows"]),
        (&serde_json::json!(cols), &serde_json::json!(rows)),
        "spawn_session matches the laid-out viewport"
    );
    assert!(
        rows >= 16,
        "Settings sign-in terminal holds ~17 rows, got {cols}x{rows}"
    );

    let bounds = |k: &str| world.runtime().presented(k).expect(k).0;
    let status = bounds(&format!("{CODEX}.status"));
    let cancel = bounds(&format!("{CODEX}.cancel"));
    let setup = bounds(&format!("{CODEX}.setup"));
    assert!(
        cancel[1] + cancel[3] <= setup[1] + 0.5,
        "Cancel sits on the header row above the terminal: cancel={cancel:?} setup={setup:?}"
    );
    assert!(
        (cancel[1] + cancel[3] / 2.0 - (status[1] + status[3] / 2.0)).abs() < 20.0,
        "Cancel stays in the header y-band beside title/status: cancel={cancel:?} status={status:?}"
    );
    assert!(
        cancel[0] > status[0],
        "Cancel sits to the right of the header copy: cancel={cancel:?} status={status:?}"
    );
    assert!(
        (setup[0] - status[0]).abs() < 1.0
            && ((setup[0] + setup[2]) - (cancel[0] + cancel[2])).abs() < 1.0,
        "setup terminal spans the full card width from header start to Cancel's right edge: setup={setup:?} status={status:?} cancel={cancel:?}"
    );
    assert!(world.runtime_is_at_rest());
}

#[test]
fn settings_sign_in_terminal_opens_scrolled_wrapped_oauth_url_and_copies_unwrapped_in_either_direction()
 {
    use attn_term::{FONT_SIZE, Metrics};
    let mut world = open_chat_settings(&[], (1440.0, 900.0), |daemon| {
        daemon.on("chat_sign_in", |_| waiting("codex", "codex-login"));
    });
    click(&mut world, &format!("{CODEX}.sign_in"));
    bind_spawned(&mut world, "codex");
    world.gesture(|app| app.update(|_, tx| tx.scroll_into_view_in("settings.body", CODEX)));
    world.settle();

    let size @ (cols, rows) = world.terminal_size("rt-sign");
    let metrics = Metrics::of(FONT_SIZE);
    let scale = world.runtime().window_scale();
    let ([x, y, w, h], _) = world.runtime().presented("terminal.rt-sign").unwrap();
    let cell = |col: u16, row: u16| {
        let [dx, dy, cw, ch] = metrics.cell_rect(size, (w, h), scale, (col, row));
        (x + dx + cw / 2.0, y + dy + ch / 2.0)
    };

    let prefix = "https://accounts.google.com/o/oauth2/v2/auth?client_id=desktop&state=";
    let tail = "&end=ok";
    let url = format!(
        "{prefix}{}{tail}",
        "x".repeat(usize::from(cols) * usize::from(rows + 3) - prefix.len())
    );
    let out = format!("Open this URL:\r\n{url}\r\nCode: ");
    world
        .daemon
        .emit_frame(output_frame_to("rt-sign", 1, out.as_bytes()));
    world.settle();

    let tail_row = rows - 2;
    let screen = world.terminal_text("rt-sign");
    assert!(screen[usize::from(tail_row)].ends_with(tail));
    assert!(
        !screen.concat().contains(prefix),
        "URL prefix scrolled above the viewport top"
    );

    let on_tail = cell(3, tail_row);
    world.gesture(|app| {
        app.runtime.pointer_down(on_tail.0, on_tail.1);
        app.runtime.pointer_up(on_tail.0, on_tail.1);
    });
    assert!(
        world.opened_links().is_empty(),
        "plain click focuses without opening links"
    );

    world.advance(std::time::Duration::from_secs(1));
    world.gesture(|app| app.runtime.pointer_move(on_tail.0, on_tail.1));
    world.gesture(|app| {
        app.runtime
            .physical_input(rune::PhysicalInput::Modifiers(held_accelerator()))
    });
    world.gesture(|app| app.click_at(on_tail));
    world.gesture(|app| {
        app.runtime
            .physical_input(rune::PhysicalInput::Modifiers(rune::Mods::default()))
    });
    assert_eq!(
        world.opened_links(),
        [url.as_str()],
        "accelerated click opens the full 10+ row URL even when its prefix scrolled above viewport"
    );

    let last_col = (tail.len() - 1) as u16;
    let start = cell(last_col, tail_row);
    world.clipboard.set_text("sentinel");
    world.gesture(|app| {
        app.runtime.pointer_move(start.0, start.1);
        app.runtime.pointer_down(start.0, start.1);
        app.runtime.pointer_move(start.0, start.1 - metrics.cell_h);
    });
    world.gesture(|app| {
        app.runtime.wheel_event(
            rune::WheelEvent::new(0.0, 6.0 * metrics.cell_h).at(start.0, start.1 - metrics.cell_h),
        )
    });
    let top_row = world
        .terminal_text("rt-sign")
        .iter()
        .position(|line| line.starts_with(prefix))
        .expect("scrolled back to URL prefix") as u16;
    let end = cell(0, top_row);
    world.gesture(|app| {
        app.runtime.pointer_move(end.0, end.1);
        app.runtime.pointer_up(end.0, end.1);
    });
    assert_eq!(
        world.clipboard.text().as_ref().map(|t| t.as_str()),
        Some(url.as_str()),
        "backward drag across scrollback copies the full unwrapped URL with both endpoints"
    );

    let fwd_start = cell(0, top_row);
    world.clipboard.set_text("sentinel");
    world.gesture(|app| {
        app.runtime.pointer_move(fwd_start.0, fwd_start.1);
        app.runtime.pointer_down(fwd_start.0, fwd_start.1);
        app.runtime
            .pointer_move(fwd_start.0, fwd_start.1 + metrics.cell_h);
    });
    world.gesture(|app| {
        app.runtime.wheel_event(
            rune::WheelEvent::new(0.0, -6.0 * metrics.cell_h)
                .at(fwd_start.0, fwd_start.1 + metrics.cell_h),
        )
    });
    let fwd_end = cell(last_col, tail_row);
    world.gesture(|app| {
        app.runtime.pointer_move(fwd_end.0, fwd_end.1);
        app.runtime.pointer_up(fwd_end.0, fwd_end.1);
    });
    assert_eq!(
        world.clipboard.text().as_ref().map(|t| t.as_str()),
        Some(url.as_str()),
        "forward drag across scrollback copies the full unwrapped URL"
    );
    assert!(world.runtime_is_at_rest());
}

#[test]
fn settings_sign_out_sizes_from_layout_without_respawn_and_narrow_header_keeps_cancel_beside_title()
{
    use attn_term::{FONT_SIZE, Metrics};
    let mut world = open_chat_settings(&[], (1440.0, 900.0), |daemon| {
        daemon.on("chat_sign_out", |_| sign_out_in_terminal());
    });
    click(&mut world, &format!("{CLAUDE}.sign_out"));
    bind_spawned(&mut world, "claude");
    world.gesture(|app| app.update(|_, tx| tx.scroll_into_view_in("settings.body", CLAUDE)));
    world.settle();

    let initial = world.terminal_size("rt-sign");
    let spawns = sent(&world, "spawn_session");
    assert_eq!(spawns.len(), 1);
    assert_eq!(
        (
            spawns[0]["cols"].as_u64().unwrap() as u16,
            spawns[0]["rows"].as_u64().unwrap() as u16
        ),
        initial
    );
    assert_eq!(spawns[0]["typed"], "claude-logout");

    world.resize((800.0, 600.0));
    let narrow = world.terminal_size("rt-sign");
    assert_ne!(narrow, initial);
    world.advance(std::time::Duration::from_millis(250));
    let resizes = sent(&world, "pty_resize");
    let narrow_resize = resizes
        .iter()
        .rfind(|r| r["id"] == "rt-sign")
        .expect("pty_resize sent on narrow resize");
    assert_eq!(
        (
            narrow_resize["cols"].as_u64().unwrap() as u16,
            narrow_resize["rows"].as_u64().unwrap() as u16
        ),
        narrow
    );
    world.resize((1440.0, 900.0));
    world.advance(std::time::Duration::from_millis(250));
    assert_eq!(world.terminal_size("rt-sign"), initial);
    let resizes = sent(&world, "pty_resize");
    let wide_resize = resizes
        .iter()
        .rfind(|r| r["id"] == "rt-sign")
        .expect("pty_resize sent when restoring wide window");
    assert_eq!(
        (
            wide_resize["cols"].as_u64().unwrap() as u16,
            wide_resize["rows"].as_u64().unwrap() as u16
        ),
        initial
    );
    assert_eq!(sent(&world, "spawn_session").len(), 1);
    assert!(sent(&world, "unregister").is_empty());
    assert!(world.runtime_is_at_rest());

    let mut world = open_chat_settings(&[("uiScale", "1.5")], (800.0, 600.0), |daemon| {
        daemon.on("chat_sign_in", |_| {
            waiting("codex", "/opt/agents/codex-login")
        });
    });
    world.gesture(|app| app.update(|_, tx| tx.scroll_into_view_in("settings.body", CODEX)));
    click(&mut world, &format!("{CODEX}.sign_in"));
    bind_spawned(&mut world, "codex");

    let size @ (cols, rows) = world.terminal_size("rt-sign");
    let prefix = "https://accounts.example.test/oauth?scope=openid%20profile&state=";
    let tail = "&target=%2Fok";
    let url = format!(
        "{prefix}{}{tail}",
        "a".repeat(usize::from(cols) * usize::from(rows + 4) - prefix.len())
    );
    let out = format!("Open this page:\r\n{url}\r\n\r\nEnter code > ");
    world
        .daemon
        .emit_frame(output_frame_to("rt-sign", 1, out.as_bytes()));
    world.settle();

    let bounds = |w: &World, k: &str| w.runtime().presented(k).expect(k).0;
    let [bx, by, _, bh] = bounds(&world, "settings.body");
    let setup = bounds(&world, &format!("{CODEX}.setup"));
    assert!(
        setup[3] > bh,
        "narrow 800x600@1.5x card is taller than settings.body: setup={setup:?} body_h={bh}"
    );
    let gutter = (bx + 4.0, by + bh / 2.0);
    let wheel = |w: &mut World, dy: f32| {
        w.gesture(|app| {
            app.runtime
                .wheel_event(rune::WheelEvent::new(0.0, dy).at(gutter.0, gutter.1))
        });
        assert!(w.comes_to_rest());
    };

    wheel(&mut world, by + bh - setup[1] - setup[3] - 6.0);
    let bottom_setup = bounds(&world, &format!("{CODEX}.setup"));
    let hint = bounds(&world, &format!("{CODEX}.setup.hint"));
    assert!(
        bottom_setup[1] + bottom_setup[3] <= by + bh + 0.5
            && hint[1] >= by - 0.5
            && hint[1] + hint[3] <= by + bh + 0.5,
        "wheeling over the gutter reaches the terminal bottom and link-hint footer: setup={bottom_setup:?} hint={hint:?} body_y={by}..{}",
        by + bh
    );

    let [tx, ty, tw, th] = bounds(&world, "terminal.rt-sign");
    let scale = world.runtime().window_scale();
    let [dx, dy, cw, ch] = Metrics::of(FONT_SIZE).cell_rect(size, (tw, th), scale, (1, rows - 3));
    let target = (tx + dx + cw / 2.0, ty + dy + ch / 2.0);
    assert!(target.1 > by && target.1 < by + bh);
    let shown = world.terminal_text("rt-sign");
    assert!(!shown.concat().contains(prefix));
    assert!(shown[usize::from(rows - 3)].ends_with(tail));
    world.gesture(|app| app.runtime.pointer_move(target.0, target.1));
    world.gesture(|app| {
        app.runtime
            .physical_input(rune::PhysicalInput::Modifiers(held_accelerator()))
    });
    world.gesture(|app| app.click_at(target));
    world.gesture(|app| {
        app.runtime
            .physical_input(rune::PhysicalInput::Modifiers(rune::Mods::default()))
    });
    assert_eq!(
        world.opened_links(),
        [url.as_str()],
        "accelerated click on the scrolled narrow terminal opens the full wrapped URL"
    );

    let cancel_now = bounds(&world, &format!("{CODEX}.cancel"));
    wheel(&mut world, by + 6.0 - cancel_now[1]);
    let status = bounds(&world, &format!("{CODEX}.status"));
    let cancel = bounds(&world, &format!("{CODEX}.cancel"));
    let setup = bounds(&world, &format!("{CODEX}.setup"));
    assert!(
        cancel[1] >= by - 0.5 && cancel[1] + cancel[3] <= by + bh + 0.5,
        "wheeling back up over the gutter reaches Cancel inside settings.body: cancel={cancel:?} body_y={by}..{}",
        by + bh
    );
    assert!(
        cancel[1] + cancel[3] <= setup[1] + 0.5
            && cancel[0] > status[0]
            && (cancel[1] + cancel[3] / 2.0 - (status[1] + status[3] / 2.0)).abs() < 20.0
            && ((setup[0] + setup[2]) - (cancel[0] + cancel[2])).abs() < 1.0,
        "narrow 800x600@1.5x keeps Cancel right-aligned on the header row: cancel={cancel:?} status={status:?} setup={setup:?}"
    );
    world.gesture(|app| app.click_at((cancel[0] + cancel[2] / 2.0, cancel[1] + cancel[3] / 2.0)));
    let answers = sent(&world, "chat_sign_in_answer");
    assert_eq!(answers.len(), 1);
    assert_eq!(answers[0]["cancel"], true);
    assert_eq!(sent(&world, "spawn_session").len(), 1);
    assert!(world.runtime_is_at_rest());
}

#[test]
fn cancelling_starting_sign_in_and_retrying_ignores_stale_reply_in_either_order() {
    let reply_for = |flow: &str, command: &str| {
        message(ChatSignInResultMessage {
            sign_in: Some(ChatSignIn {
                provider: "codex".into(),
                flow: flow.into(),
                phase: attn_protocol::ChatSignInPhase::Waiting,
                command: Some(vec![command.into()]),
                ..ChatSignIn::default()
            }),
            success: true,
            ..ChatSignInResultMessage::new()
        })
    };
    let retry_while_starting = || {
        let mut world = open_chat_settings(&[], (1440.0, 900.0), |daemon| {
            daemon.on("chat_sign_in", |_| Vec::new());
        });
        click(&mut world, &format!("{CODEX}.sign_in"));
        click(&mut world, &format!("{CODEX}.cancel"));
        click(&mut world, &format!("{CODEX}.sign_in"));
        let reqs = sent(&world, "chat_sign_in");
        assert_eq!(reqs.len(), 2);
        assert!(sent(&world, "spawn_session").is_empty());
        (world, reqs)
    };

    let (mut world, reqs) = retry_while_starting();
    world
        .daemon
        .reply_to(&reqs[0], reply_for("flow-1", "old-login"));
    world.settle();
    assert!(
        sent(&world, "spawn_session").is_empty(),
        "stale reply for cancelled Starting attempt must not spawn"
    );
    world
        .daemon
        .reply_to(&reqs[1], reply_for("flow-2", "new-login"));
    world.settle();
    let spawns = sent(&world, "spawn_session");
    assert_eq!(spawns.len(), 1);
    assert_eq!(spawns[0]["typed"], "new-login");
    bind_spawned(&mut world, "codex");
    assert_eq!(
        named(&world, &format!("{CODEX}.setup.command")).as_deref(),
        Some("new-login")
    );
    click(&mut world, &format!("{CODEX}.cancel"));
    let answers = sent(&world, "chat_sign_in_answer");
    assert_eq!(answers.len(), 1);
    assert_eq!(answers[0]["flow"], "flow-2");
    assert_eq!(answers[0]["cancel"], true);
    assert!(world.runtime_is_at_rest());

    let (mut world, reqs) = retry_while_starting();
    world
        .daemon
        .reply_to(&reqs[1], reply_for("flow-2", "new-login"));
    world.settle();
    let spawns = sent(&world, "spawn_session");
    assert_eq!(spawns.len(), 1);
    assert_eq!(spawns[0]["typed"], "new-login");
    bind_spawned(&mut world, "codex");
    world
        .daemon
        .reply_to(&reqs[0], reply_for("flow-1", "old-login"));
    world.settle();
    assert_eq!(
        sent(&world, "spawn_session").len(),
        1,
        "late stale reply after replacement Waiting must not overwrite or respawn"
    );
    assert_eq!(
        named(&world, &format!("{CODEX}.setup.command")).as_deref(),
        Some("new-login")
    );
    click(&mut world, &format!("{CODEX}.cancel"));
    let answers = sent(&world, "chat_sign_in_answer");
    assert_eq!(answers.len(), 1);
    assert_eq!(answers[0]["flow"], "flow-2");
    assert_eq!(answers[0]["cancel"], true);
    assert!(world.runtime_is_at_rest());
}
