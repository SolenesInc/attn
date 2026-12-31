//! The launcher with outposts attached: a repository's places on each machine, `<machine>:` addresses,
//! each machine's harnesses, and starts on a machine that stops answering.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use attn_app::{Action, Binding, Keymap};
use attn_protocol::{
    AgentCatalogResult, AgentCatalogResultMessage, BrowseDirectoryResultMessage,
    DelegationPreferences, DelegationPreferencesResultMessage, DeleteWorktreeResultMessage,
    Desktop, DesktopPane, DirectoryEntry, GetRepoInfoResultMessage, Harness, InitialStateMessage,
    InspectPathResultMessage, OutpostInfo, OutpostsUpdatedMessage, PathInspection, Profile,
    ProfileID, RecentLocation, RecentLocationsResultMessage, RepoInfo,
    RepositoriesReadResultMessage, Repository, RepositoryCheckout, RepositoryPlace,
    SettingsUpdatedMessage, SpawnResultMessage, Worktree,
};
use attn_testkit::{Daemon, Node, Request, Target, World, key_event, message};
use rune::{Chord, Key, KeyEvent, Mods};
use serde_json::Value;

const HOME: &str = "/home/me";
const REPO: &str = "/home/me/projects/shop";
const NOTES: &str = "/home/me/notes";
const SENSOR: &str = "/home/me/projects/sensor-hub";
const SANDBOX: &str = "outpost-ai";
const FIELD: &str = "outpost-field";
/// A folder deep in a worktree with a long CJK name, as a probe of the smallest window found it.
const DEEP: &str = "/home/me/projects/account-permissions-migration-本番の権限を移行する作業ツリー-東京リージョン/deploy/production/identity/permissions/migration/terraform/environments/tokyo/identity-provider/deployment-configurations";
fn sandbox() -> OutpostInfo {
    OutpostInfo {
        id: SANDBOX.into(),
        name: "ai-sandbox".into(),
        destination: "ai-sandbox:2200".into(),
        state: attn_protocol::OutpostState::Connected,
        reach: attn_protocol::OutpostReach::Reachable,
        state_since: "2026-05-16T16:00:00Z".into(),
        ..OutpostInfo::default()
    }
}

fn field_lab() -> OutpostInfo {
    OutpostInfo {
        id: FIELD.into(),
        name: "field-lab".into(),
        destination: "field-lab:2200".into(),
        state: attn_protocol::OutpostState::Lost,
        reach: attn_protocol::OutpostReach::Unreachable,
        state_since: "2026-05-16T16:00:00Z".into(),
        ..OutpostInfo::default()
    }
}

fn recent(host: Option<&str>, path: &str, repo: bool, minute: u32) -> RecentLocation {
    RecentLocation {
        host: host.map(str::to_owned),
        path: path.into(),
        repo_root: repo.then(|| REPO.to_owned()),
        last_seen: format!("2026-05-16T16:0{minute}:00Z"),
        use_count: 1,
    }
}

fn recents() -> Vec<RecentLocation> {
    vec![
        recent(Some(SANDBOX), REPO, true, 3),
        recent(None, REPO, true, 2),
        recent(Some(FIELD), SENSOR, false, 1),
        recent(None, NOTES, false, 0),
    ]
}

/// The shop repository, cloned on this machine and on ai-sandbox, while field-lab does not answer.
fn repositories() -> Value {
    let place = |machine: &str, name: &str, unanswered: Option<&str>| RepositoryPlace {
        machine: machine.into(),
        name: name.into(),
        reach: if unanswered.is_some() {
            attn_protocol::MachineReach::Unreachable
        } else {
            attn_protocol::MachineReach::Reachable
        },
        checkouts: unanswered
            .is_none()
            .then(|| RepositoryCheckout {
                path: REPO.into(),
                branch: "main".into(),
                main_repo: None,
                origin: "git@github.com:acme/shop.git".into(),
                other_remotes: None,
            })
            .into_iter()
            .collect(),
        default_clone: None,
        opens: unanswered.is_none().then(|| REPO.into()),
        unanswered: unanswered.map(str::to_owned),
    };
    message(RepositoriesReadResultMessage {
        success: true,
        repositories: vec![Repository {
            identity: "github.com/acme/shop".into(),
            name: "shop".into(),
            last_used: Some("2026-05-16T16:03:00Z".into()),
            pinned_to: None,
            places: vec![
                place("machine-here", "Mac", None),
                place(SANDBOX, "ai-sandbox", None),
                place(FIELD, "field-lab", Some("lost")),
            ],
        }],
        ..RepositoriesReadResultMessage::new()
    })
}

fn absolute(path: &str) -> String {
    let expanded = match path.strip_prefix('~') {
        Some(rest) if rest.is_empty() || rest.starts_with('/') => format!("{HOME}{rest}"),
        _ => path.to_owned(),
    };
    if expanded.len() > 1 {
        expanded.trim_end_matches('/').to_owned()
    } else {
        expanded
    }
}

type Disk = BTreeMap<String, Vec<&'static str>>;

fn disk(folders: &[(&str, &[&'static str])]) -> Disk {
    folders
        .iter()
        .map(|(dir, names)| ((*dir).to_owned(), names.to_vec()))
        .collect()
}

fn sandbox_disk() -> Disk {
    disk(&[
        (DEEP, &["deploy"]),
        (HOME, &["projects", "scratch"]),
        ("/home/me/projects", &["evals", "shop"]),
        ("/home/me/scratch", &[]),
    ])
}

fn mac_disk() -> Disk {
    disk(&[
        (HOME, &["notes", "projects"]),
        ("/home/me/projects", &["shop"]),
        (NOTES, &[]),
    ])
}

fn disks() -> BTreeMap<String, Disk> {
    BTreeMap::from([
        (String::new(), mac_disk()),
        (SANDBOX.into(), sandbox_disk()),
    ])
}

fn host(r: &Request) -> String {
    r["host"].as_str().unwrap_or_default().to_owned()
}

fn listed(input_path: &str, directory: &str, names: &[&str]) -> Value {
    message(BrowseDirectoryResultMessage {
        success: true,
        input_path: input_path.into(),
        home_path: Some(HOME.into()),
        directory: directory.into(),
        entries: names
            .iter()
            .map(|name| DirectoryEntry {
                name: (*name).into(),
                path: format!("{directory}/{name}"),
                is_dir: true,
                is_repo: Some(format!("{directory}/{name}") == REPO),
            })
            .collect(),
        ..BrowseDirectoryResultMessage::new()
    })
}

fn browsed(disks: &BTreeMap<String, Disk>, r: &Request) -> Value {
    let input = r["input_path"].as_str().unwrap();
    let directory = absolute(input);
    match disks.get(&host(r)).and_then(|d| d.get(&directory)) {
        Some(names) => listed(input, &directory, names),
        None => message(BrowseDirectoryResultMessage {
            success: false,
            input_path: input.into(),
            home_path: Some(HOME.into()),
            error: Some(format!("open {directory}: no such file or directory")),
            ..BrowseDirectoryResultMessage::new()
        }),
    }
}

fn inspection(path: &str, exists: bool, repo_root: Option<&str>) -> Value {
    message(InspectPathResultMessage {
        success: true,
        inspection: Some(PathInspection {
            input_path: path.into(),
            resolved_path: absolute(path),
            home_path: Some(HOME.into()),
            exists,
            is_directory: exists,
            repo_root: repo_root.map(str::to_owned),
        }),
        ..InspectPathResultMessage::new()
    })
}

fn inspected(disks: &BTreeMap<String, Disk>, r: &Request) -> Value {
    let path = r["path"].as_str().unwrap();
    let target = absolute(path);
    let disk = disks.get(&host(r)).cloned().unwrap_or_default();
    let exists = disk.contains_key(&target)
        || disk
            .iter()
            .any(|(dir, names)| names.iter().any(|n| format!("{dir}/{n}") == target));
    inspection(path, exists, (exists && target == REPO).then_some(REPO))
}

fn info() -> RepoInfo {
    RepoInfo {
        repo: REPO.into(),
        current_branch: "main".into(),
        current_commit_hash: "abcdef1234567890".into(),
        current_commit_time: "2026-05-16T16:00:00Z".into(),
        default_branch: "main".into(),
        worktrees: vec![Worktree {
            path: format!("{REPO}--feature"),
            branch: "feature".into(),
            main_repo: REPO.into(),
            ..Worktree::default()
        }],
    }
}

fn pane() -> DesktopPane {
    DesktopPane {
        desktop_id: "d1".into(),
        pane_id: "p1".into(),
        runtime_id: attn_protocol::TerminalID::new("rt-p1"),
        session_id: attn_protocol::SessionID::new("s-p1"),
        title: "Agent p1".into(),
        kind: attn_protocol::LayoutPaneKind::Agent,
    }
}

fn desktops() -> Vec<Desktop> {
    vec![
        Desktop {
            id: "d1".into(),
            name: "Desktop 1".into(),
            active_pane_id: "p1".into(),
            panes: vec![pane()],
            profile_id: ProfileID::new("work"),
            ..Desktop::default()
        },
        Desktop {
            id: "d2".into(),
            name: "Desktop 2".into(),
            profile_id: ProfileID::new("work"),
            ..Desktop::default()
        },
    ]
}

fn profile(current: &str) -> Profile {
    Profile {
        id: ProfileID::new("work"),
        name: "Work".into(),
        current_desktop_id: current.into(),
        ..Profile::default()
    }
}

/// What a world starts with: settings beyond Claude saved,
/// the outposts attached, and what the sandbox has installed.
struct Setup {
    settings: Vec<(String, String)>,
    local_harnesses: Option<Vec<Harness>>,
    outposts: Vec<OutpostInfo>,
    sandbox_harnesses: Vec<&'static str>,
    current: &'static str,
    window: Option<(f32, f32)>,
    /// The app's machine and the home it relays to, when the home runs elsewhere.
    relaying: Option<(&'static str, &'static str)>,
}

impl Default for Setup {
    fn default() -> Setup {
        Setup {
            settings: Vec::new(),
            local_harnesses: None,
            outposts: vec![sandbox(), field_lab()],
            sandbox_harnesses: vec!["claude", "codex"],
            current: "d1",
            window: None,
            relaying: None,
        }
    }
}

fn local_with(overrides: &[(&str, &str)]) -> Vec<Harness> {
    let mut list = attn_testkit::built_in_harnesses();
    for (id, installation) in overrides {
        if let Some(h) = list.iter_mut().find(|h| h.id == *id) {
            h.terminal.as_mut().unwrap().installation =
                attn_protocol::HarnessInstallation::from_wire(*installation);
        }
    }
    list
}

/// A desktop with an agent and `setup`'s outposts attached; ⌘N not pressed.
fn world(setup: Setup) -> World {
    let mut settings: BTreeMap<String, String> =
        BTreeMap::from([("new_session_agent".into(), "claude".into())]);
    settings.extend(setup.settings);
    let state = InitialStateMessage {
        selected_profile_id: Some(ProfileID::new("work")),
        profiles: Some(vec![profile(setup.current)]),
        desktops: Some(desktops()),
        settings: Some(settings.clone()),
        outposts: Some(setup.outposts),
        ..InitialStateMessage::new()
    };
    let kept = Arc::new(Mutex::new(settings));
    let installed = setup.sandbox_harnesses;
    let disks = Arc::new(disks());
    let (browse_disks, inspect_disks) = (disks.clone(), disks);
    let daemon = match setup.relaying {
        Some((machine, home)) => Daemon::scripted().relaying_to(machine, home),
        None => Daemon::scripted(),
    }
    .state(state);
    if let Some(local) = setup.local_harnesses {
        daemon.set_harnesses(local);
    }
    daemon
        .on("set_setting", move |r| {
            let mut settings = kept.lock().unwrap();
            let key = r["key"].as_str().unwrap().to_owned();
            settings.insert(key.clone(), r["value"].as_str().unwrap().to_owned());
            message(SettingsUpdatedMessage {
                changed_key: Some(key),
                settings: Some(settings.clone()),
                ..SettingsUpdatedMessage::new()
            })
        })
        .on("delegation_preferences_get", |_| {
            message(DelegationPreferencesResultMessage {
                success: true,
                preferences: Some(DelegationPreferences::default()),
                ..DelegationPreferencesResultMessage::new()
            })
        })
        .on("agent_catalog", move |r| {
            let machine = host(r);
            message(AgentCatalogResultMessage {
                success: true,
                host: machine.clone(),
                catalog: Some(AgentCatalogResult {
                    machine,
                    harnesses: harnesses(&["claude", "codex"])
                        .into_iter()
                        .map(|mut h| {
                            h.terminal.as_mut().unwrap().installation =
                                if installed.contains(&h.id.as_str()) {
                                    attn_protocol::HarnessInstallation::Installed
                                } else {
                                    attn_protocol::HarnessInstallation::Missing
                                };
                            h
                        })
                        .collect(),
                    ..AgentCatalogResult::default()
                }),
                ..AgentCatalogResultMessage::new()
            })
        })
        .on("get_recent_locations", |_| {
            message(RecentLocationsResultMessage {
                success: true,
                home_path: Some(HOME.into()),
                recent_locations: recents(),
                ..RecentLocationsResultMessage::new()
            })
        })
        .on("repositories_read", |_| repositories())
        .on("browse_directory", move |r| browsed(&browse_disks, r))
        .on("inspect_path", move |r| inspected(&inspect_disks, r))
        .on("get_repo_info", |_| {
            message(GetRepoInfoResultMessage {
                success: true,
                info: Some(info()),
                ..GetRepoInfoResultMessage::new()
            })
        })
        .on("delete_worktree", |r| {
            message(DeleteWorktreeResultMessage {
                success: true,
                path: r["path"].as_str().unwrap_or_default().to_owned(),
                ..DeleteWorktreeResultMessage::new()
            })
        })
        .on("spawn_session", placed);
    let mut world = match setup.window {
        Some(size) => World::start_sized(daemon, size),
        None => World::start(daemon),
    };
    world.open_desktop();
    world
}

fn harnesses(ids: &[&str]) -> Vec<Harness> {
    ids.iter()
        .map(|id| Harness {
            id: (*id).into(),
            name: (*id).into(),
            terminal: Some(attn_protocol::HarnessAdapter {
                installation: attn_protocol::HarnessInstallation::Installed,
                offered: true,
                ..attn_protocol::HarnessAdapter::default()
            }),
            ..Harness::default()
        })
        .collect()
}

fn placed(r: &Request) -> Value {
    message(SpawnResultMessage {
        id: attn_protocol::SessionID::new(r["id"].as_str().unwrap()),
        success: true,
        desktop_id: r["placement"]["desktop_id"].as_str().map(str::to_owned),
        pane_id: Some(format!("pane-{}", r["id"].as_str().unwrap())),
        ..SpawnResultMessage::new()
    })
}

/// `setup`'s world with the launcher open.
fn open(setup: Setup) -> World {
    let mut world = world(setup);
    press_action(&mut world, &Action::SessionNew);
    world
}

fn press_action(world: &mut World, action: &Action) {
    let ev = match Keymap::from_setting(None, attn_testkit::platform()).binding(action) {
        Some(Binding::Chord(chord)) => key_event(&chord),
        other => panic!("{} has no single chord: {other:?}", action.id()),
    };
    world.gesture(|app| app.key(ev));
}

fn press(world: &mut World, key: Key) {
    world.gesture(|app| {
        app.key(KeyEvent {
            key,
            mods: Mods::default(),
        })
    });
}

fn chord(world: &mut World, spec: &str) {
    let ev = key_event(&Chord::parse(spec).unwrap());
    world.gesture(|app| app.key(ev));
}

fn down(world: &mut World, times: usize) {
    for _ in 0..times {
        press(world, Key::Down);
    }
}

fn field(world: &World) -> String {
    world
        .screen()
        .get(Target::key("new-session.path.field"))
        .value
        .unwrap_or_default()
}

fn type_path(world: &mut World, text: &str) {
    for _ in 0..field(world).chars().count() {
        press(world, Key::Backspace);
    }
    if !text.is_empty() {
        world.gesture(|app| app.type_text(text));
    }
}

fn row_nodes(world: &World) -> Vec<Node> {
    let screen = world.screen();
    screen
        .all(Target::role("list-box-option"))
        .into_iter()
        .filter(|n| {
            n.key
                .as_deref()
                .is_some_and(|k| k.starts_with("new-session.row."))
        })
        .collect()
}

/// ai-sandbox's clone of the shop repository, highlighted among the repository's places.
fn open_sandbox_clone(world: &mut World) {
    press(world, Key::Tab);
    world.gesture(|app| app.type_text("sandbox"));
}

fn names(world: &World) -> Vec<String> {
    row_nodes(world)
        .into_iter()
        .filter_map(|n| n.name)
        .collect()
}

fn text_of(world: &World, key: &str) -> Option<String> {
    world.screen().find(Target::key(key)).and_then(|n| n.name)
}

fn status(world: &World) -> Option<String> {
    text_of(world, "new-session.status")
}

fn alert(world: &World) -> Option<String> {
    text_of(world, "new-session.error")
}

fn alert_reason(world: &World) -> Option<String> {
    text_of(world, "new-session.error.reason")
}

fn dialog_open(world: &World) -> bool {
    world.screen().find(Target::key("new-session")).is_some()
}

fn harness(world: &World, id: &str) -> Node {
    world
        .screen()
        .get(Target::key(format!("new-session.agent.{id}")))
}

fn spawns(world: &World) -> Vec<(String, String, String)> {
    world
        .daemon
        .sent_of("spawn_session")
        .iter()
        .map(|r| {
            (
                r["cwd"].as_str().unwrap().to_owned(),
                r["agent"].as_str().unwrap().to_owned(),
                host(r),
            )
        })
        .collect()
}

fn browses(world: &World) -> Vec<(String, String)> {
    world
        .daemon
        .sent_of("browse_directory")
        .iter()
        .map(|r| (r["input_path"].as_str().unwrap().to_owned(), host(r)))
        .collect()
}

fn hints(world: &World) -> String {
    world
        .screen()
        .descendants(Target::key("new-session.hints"))
        .into_iter()
        .filter_map(|n| n.name)
        .collect::<Vec<_>>()
        .join(" | ")
}

fn hold(world: &World, cmd: &str) -> Arc<Mutex<Vec<Request>>> {
    let held: Arc<Mutex<Vec<Request>>> = Arc::default();
    let keep = held.clone();
    world
        .daemon
        .on(cmd, move |r| keep.lock().unwrap().push(r.clone()));
    held
}

fn emit_outposts(world: &mut World, outposts: Vec<OutpostInfo>) {
    world.daemon.emit(OutpostsUpdatedMessage {
        outposts,
        ..OutpostsUpdatedMessage::new()
    });
    world.settle();
}

fn stalled() -> OutpostInfo {
    OutpostInfo {
        state: attn_protocol::OutpostState::Stalled,
        ..sandbox()
    }
}

fn rest(world: &mut World) {
    world.advance(Duration::from_secs(6));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn opening_asks_every_machine_for_recents_and_only_reachable_outposts_for_harnesses() {
    let mut world = open(Setup::default());

    assert_eq!(names(&world), ["shop", "sensor-hub", "notes"]);
    let asked = world.daemon.sent_of("get_recent_locations");
    assert_eq!(asked.len(), 1);
    assert!(asked[0].get("home_only").is_none());
    assert_eq!(
        world
            .daemon
            .sent_of("agent_catalog")
            .iter()
            .map(host)
            .collect::<Vec<_>>(),
        [SANDBOX]
    );
    rest(&mut world);
}

#[test]
fn enter_starts_a_browsed_recent_on_its_machine_where_that_machine_last_started_it() {
    for memory in ["main_repo", "new_worktree"] {
        let mut world = open(Setup {
            settings: vec![(
                format!("new_session_destination_{SANDBOX}_{REPO}"),
                memory.into(),
            )],
            ..Setup::default()
        });
        type_path(&mut world, "ai-sandbox:~/projects/");
        press(&mut world, Key::Down);

        press(&mut world, Key::Enter);

        let started = world.daemon.sent_of("spawn_session");
        assert_eq!(
            spawns(&world),
            [(REPO.into(), "claude".into(), SANDBOX.into())]
        );
        assert_eq!(
            started[0].get("worktree").is_some(),
            memory == "new_worktree",
            "{memory}"
        );
        assert!(world.daemon.sent_of("get_repo_info").is_empty());
        assert!(!dialog_open(&world), "{memory}");
        rest(&mut world);
    }
}

#[test]
fn the_where_list_terminal_and_delete_run_on_the_clones_machine_and_memory_is_per_machine() {
    let mut world = open(Setup::default());
    open_sandbox_clone(&mut world);
    press(&mut world, Key::Right);
    let infos = world.daemon.sent_of("get_repo_info");
    assert_eq!((infos.len(), host(&infos[0])), (1, SANDBOX.to_owned()));
    type_path(&mut world, "feature");
    chord(&mut world, "mod+backspace");
    press(&mut world, Key::Text("y".into()));
    let deletes = world.daemon.sent_of("delete_worktree");
    assert_eq!(deletes[0]["path"], format!("{REPO}--feature"));
    assert_eq!(host(&deletes[0]), SANDBOX);

    type_path(&mut world, "fix-login");
    press(&mut world, Key::Enter);

    let started = world.daemon.sent_of("spawn_session");
    assert_eq!(started[0]["worktree"]["branch"], "fix-login");
    assert_eq!(
        spawns(&world),
        [(REPO.into(), "claude".into(), SANDBOX.into())]
    );
    let memory: Vec<(String, String)> = world
        .daemon
        .sent_of("set_setting")
        .iter()
        .filter(|r| {
            r["key"]
                .as_str()
                .is_some_and(|k| k.starts_with("new_session_destination"))
        })
        .map(|r| {
            (
                r["key"].as_str().unwrap().into(),
                r["value"].as_str().unwrap().into(),
            )
        })
        .collect();
    assert_eq!(
        memory,
        [(
            format!("new_session_destination_{SANDBOX}_{REPO}"),
            "new_worktree".to_owned()
        )]
    );

    press_action(&mut world, &Action::SessionNew);
    open_sandbox_clone(&mut world);
    chord(&mut world, "mod+enter");
    assert_eq!(
        spawns(&world)[1],
        (REPO.into(), "shell".into(), SANDBOX.into())
    );
    rest(&mut world);
}

#[test]
fn a_start_on_an_unreachable_machine_is_refused_without_a_request_and_says_why() {
    let lost = OutpostInfo {
        state_since: "2026-11-12T08:55:00Z".into(),
        ..field_lab()
    };
    let refused = OutpostInfo {
        state: attn_protocol::OutpostState::Refused,
        last_error: Some("field-lab runs attn 0.41.2 and this Mac runs 0.43.0.".into()),
        ..field_lab()
    };
    for (outpost, reason) in [
        (lost, "Lost for 5m."),
        (
            refused,
            "field-lab runs attn 0.41.2 and this Mac runs 0.43.0.",
        ),
    ] {
        let mut world = open(Setup {
            outposts: vec![sandbox(), outpost],
            ..Setup::default()
        });
        type_path(&mut world, "sensor");
        for spec in ["enter", "mod+enter"] {
            let before = world.daemon.sent().len();
            chord(&mut world, spec);
            assert_eq!(
                alert(&world).as_deref(),
                Some("field-lab is unreachable; this needs it now")
            );
            assert_eq!(alert_reason(&world).as_deref(), Some(reason));
            assert_eq!(world.daemon.sent().len(), before, "{spec}");
        }
        assert_eq!(field(&world), "sensor");
        assert!(dialog_open(&world));
        rest(&mut world);
    }
}

#[test]
fn a_launcher_set_to_chat_only_starts_on_an_outpost_what_that_machine_runs_in_a_chat() {
    let chat_on = |installation: &str| {
        Some(attn_protocol::HarnessAdapter {
            installation: attn_protocol::HarnessInstallation::from_wire(installation),
            offered: true,
            ..attn_protocol::HarnessAdapter::default()
        })
    };
    let mut local = local_with(&[]);
    for harness in &mut local {
        harness.chat = chat_on("installed");
    }
    let mut world = world(Setup {
        settings: vec![("launcher_lists".into(), "chats".into())],
        local_harnesses: Some(local),
        ..Setup::default()
    });
    world.daemon.on("agent_catalog", move |r| {
        let mut there = harnesses(&["claude", "codex"]);
        there[0].chat = chat_on("missing");
        there[1].terminal.as_mut().unwrap().installation =
            attn_protocol::HarnessInstallation::Missing;
        there[1].chat = chat_on("installed");
        message(AgentCatalogResultMessage {
            success: true,
            host: host(r),
            catalog: Some(AgentCatalogResult {
                machine: host(r),
                harnesses: there,
                ..AgentCatalogResult::default()
            }),
            ..AgentCatalogResultMessage::new()
        })
    });
    press_action(&mut world, &Action::SessionNew);
    type_path(&mut world, "ai-sandbox:~/projects/");
    press(&mut world, Key::Down);
    assert_eq!(
        harness(&world, "claude").description.as_deref(),
        Some("Claude Code is not installed on ai-sandbox")
    );

    world.gesture(|app| app.press("alt+2"));
    press(&mut world, Key::Enter);

    assert_eq!(
        spawns(&world),
        [(REPO.into(), "codex".into(), SANDBOX.into())]
    );
    assert_eq!(world.daemon.sent_of("spawn_session")[0]["kind"], "chat");
}

#[test]
fn a_harness_an_outpost_has_installed_but_does_not_offer_as_a_cli_is_not_listed_among_the_clis() {
    let mut world = world(Setup::default());
    world.daemon.on("agent_catalog", move |r| {
        let mut there = harnesses(&["claude", "codex", "opencode"]);
        there[2].terminal.as_mut().unwrap().offered = false;
        message(AgentCatalogResultMessage {
            success: true,
            host: host(r),
            catalog: Some(AgentCatalogResult {
                machine: host(r),
                harnesses: there,
                ..AgentCatalogResult::default()
            }),
            ..AgentCatalogResultMessage::new()
        })
    });
    press_action(&mut world, &Action::SessionNew);
    type_path(&mut world, "ai-sandbox:~/projects/");

    assert!(
        world
            .screen()
            .find(Target::key("new-session.agent.codex"))
            .is_some()
    );
    assert!(
        world
            .screen()
            .find(Target::key("new-session.agent.opencode"))
            .is_none()
    );
}

#[test]
fn a_harness_the_target_machine_lacks_reads_as_missing_and_is_refused() {
    let mut world = open(Setup {
        local_harnesses: Some(local_with(&[("codex", "missing")])),
        sandbox_harnesses: vec!["codex"],
        ..Setup::default()
    });
    press(&mut world, Key::Tab);
    type_path(&mut world, "shop");
    down(&mut world, 1);
    assert_eq!(
        harness(&world, "claude").description.as_deref(),
        Some("Claude Code is not installed on ai-sandbox")
    );

    press(&mut world, Key::Enter);
    assert!(
        alert(&world).is_some_and(|a| a.starts_with("Claude Code is not installed on ai-sandbox.")),
        "{:?}",
        alert(&world)
    );
    assert!(spawns(&world).is_empty());
    press(&mut world, Key::Up);
    assert_eq!(harness(&world, "claude").description, None);
    down(&mut world, 1);
    chord(&mut world, "alt+2");
    let codex = harness(&world, "codex");
    assert!(codex.is("checked"));
    assert!(!codex.is("disabled"));
    assert_eq!(codex.description, None);

    press(&mut world, Key::Up);
    let here = super::this_machine_title();
    let codex = harness(&world, "codex");
    assert_eq!(
        codex.description.as_deref(),
        Some(format!("Codex is not installed on {here}").as_str())
    );
    assert!(codex.is("checked"));
    press(&mut world, Key::Enter);
    assert!(
        alert(&world).is_some_and(|a| a.starts_with(&format!("Codex is not installed on {here}.")))
    );
    assert!(spawns(&world).is_empty());

    down(&mut world, 1);
    press(&mut world, Key::Enter);
    assert_eq!(
        spawns(&world),
        [(REPO.into(), "codex".into(), SANDBOX.into())]
    );
    rest(&mut world);
}

#[test]
fn a_machines_name_suggests_it_and_tab_browses_it_from_what_the_opening_fetched() {
    let mut world = open(Setup::default());
    assert_eq!(
        browses(&world),
        [
            ("~/".to_owned(), SANDBOX.to_owned()),
            ("/home/me/projects/".to_owned(), SANDBOX.to_owned())
        ]
    );
    assert!(hints(&world).contains("name: machine"));

    type_path(&mut world, "ai");
    assert_eq!(names(&world), ["ai-sandbox:"]);
    assert!(row_nodes(&world)[0].is("selected"));
    assert!(
        world
            .screen()
            .find(Target::key("new-session.section.0"))
            .is_some()
    );
    assert_eq!(
        row_nodes(&world)[0].description.as_deref(),
        Some("connected · Tab browses ai-sandbox:~/")
    );
    assert_eq!(
        text_of(&world, "new-session.ghost").as_deref(),
        Some("-sandbox:~/")
    );

    press(&mut world, Key::Tab);
    assert_eq!(field(&world), "ai-sandbox:~/");
    assert_eq!(status(&world), None);
    assert_eq!(names(&world), ["shop", "projects/", "scratch/"]);
    assert_eq!(browses(&world).len(), 2);

    type_path(&mut world, "ai-sandbox:~/projects/e");
    assert_eq!(names(&world), ["evals/"]);
    press(&mut world, Key::Tab);
    assert_eq!(field(&world), "ai-sandbox:~/projects/evals/");
    assert_eq!(
        browses(&world)[2],
        ("~/projects/evals/".to_owned(), SANDBOX.to_owned())
    );
    rest(&mut world);
}

#[test]
fn a_folder_the_target_lacks_is_found_on_another_machine_and_enter_aims_the_text_there() {
    let mut world = open(Setup::default());
    type_path(&mut world, "~/scratch/");
    assert_eq!(names(&world), ["~/scratch/ is on ai-sandbox"]);
    assert!(!row_nodes(&world)[0].is("selected"));
    assert_eq!(
        row_nodes(&world)[0].description.as_deref(),
        Some("Enter browses ai-sandbox:~/scratch/")
    );
    assert!(browses(&world).iter().all(|(_, h)| h != FIELD));
    press(&mut world, Key::Down);
    press(&mut world, Key::Enter);
    assert_eq!(field(&world), "ai-sandbox:~/scratch/");
    assert!(spawns(&world).is_empty());

    type_path(&mut world, "ai-sandbox:~/notes/");
    assert_eq!(
        status(&world).as_deref(),
        Some("~/notes is not on ai-sandbox")
    );
    let here = super::this_machine_title();
    assert_eq!(names(&world), [format!("~/notes/ is on {here}")]);
    press(&mut world, Key::Down);
    press(&mut world, Key::Tab);
    assert_eq!(field(&world), "~/notes/");

    type_path(&mut world, "ai-sandbox:~/projects/");
    assert!(names(&world).iter().all(|n| !n.contains(" is on ")));
    rest(&mut world);
}

#[test]
fn a_typed_start_on_a_stalled_machine_counts_the_wait_and_escape_lets_it_finish_in_the_background()
{
    let mut world = world(Setup::default());
    let held = hold(&world, "inspect_path");
    press_action(&mut world, &Action::SessionNew);
    type_path(&mut world, "ai-sandbox:~/projects/");
    press(&mut world, Key::Enter);
    emit_outposts(&mut world, vec![stalled(), field_lab()]);
    world.advance(Duration::from_secs(4));

    assert_eq!(
        text_of(&world, "new-session.progress").as_deref(),
        Some("Starting on ai-sandbox… no answer for 4s")
    );
    assert!(hints(&world).contains("Esc keep waiting in the background"));
    press(&mut world, Key::Escape);
    assert!(!dialog_open(&world));

    let asked = held.lock().unwrap().pop().unwrap();
    assert_eq!(asked["path"], "/home/me/projects");
    world
        .daemon
        .reply_to(&asked, inspection("/home/me/projects", true, None));
    world.settle();

    assert_eq!(
        spawns(&world),
        [("/home/me/projects".into(), "claude".into(), SANDBOX.into())]
    );
}

#[test]
fn a_name_the_home_shares_with_an_outpost_lists_both_and_browses_the_one_picked() {
    for relaying in [None, Some(("mac", "ai-sandbox"))] {
        let mut world = open(Setup {
            relaying,
            ..Setup::default()
        });
        world.daemon.emit(OutpostsUpdatedMessage {
            outposts: vec![sandbox(), field_lab()],
            home_name: Some("ai-sandbox".into()),
            ..OutpostsUpdatedMessage::new()
        });
        world.settle();

        type_path(&mut world, "ai-sandbox:~/");
        assert_eq!(
            status(&world).as_deref(),
            Some("ai-sandbox names 2 machines · pick one below"),
            "{relaying:?}"
        );
        assert_eq!(
            names(&world),
            ["ai-sandbox:", "ai-sandbox:"],
            "{relaying:?}"
        );
        let described: Vec<Option<String>> = row_nodes(&world)
            .into_iter()
            .map(|n| n.description)
            .collect();
        assert_eq!(
            described,
            [
                Some("connected · Tab browses outpost-ai:~/".to_owned()),
                Some("Tab browses home:~/".to_owned())
            ],
            "{relaying:?}"
        );

        press(&mut world, Key::Tab);
        assert_eq!(field(&world), "outpost-ai:~/", "{relaying:?}");
        assert_eq!(status(&world), None, "{relaying:?}");
        assert_eq!(
            names(&world),
            ["shop", "projects/", "scratch/"],
            "{relaying:?}"
        );

        type_path(&mut world, "ai-sandbox:~/");
        press(&mut world, Key::Down);
        press(&mut world, Key::Tab);
        assert_eq!(field(&world), "home:~/", "{relaying:?}");
        assert_eq!(status(&world), None, "{relaying:?}");
        let picked = names(&world);
        assert!(
            picked.ends_with(&["notes/".to_owned(), "projects/".to_owned()]),
            "{relaying:?}: {picked:?}"
        );
        type_path(&mut world, "~/");
        assert_eq!(names(&world), picked, "{relaying:?}");
        rest(&mut world);
    }
}

#[test]
fn an_outpost_that_becomes_reachable_is_asked_for_the_folder_the_text_browses() {
    let mut world = open(Setup {
        outposts: vec![
            sandbox(),
            OutpostInfo {
                state: attn_protocol::OutpostState::Connecting,
                ..field_lab()
            },
        ],
        ..Setup::default()
    });
    type_path(&mut world, "field-lab:~/");
    assert_eq!(
        status(&world).as_deref(),
        Some("field-lab unreachable · no folders cached for ~")
    );

    emit_outposts(
        &mut world,
        vec![
            sandbox(),
            OutpostInfo {
                state: attn_protocol::OutpostState::Connected,
                reach: attn_protocol::OutpostReach::Reachable,
                ..field_lab()
            },
        ],
    );

    assert!(browses(&world).contains(&("~/".to_owned(), FIELD.to_owned())));
    rest(&mut world);
}

#[test]
fn an_outpost_is_asked_once_for_its_harnesses_while_reachable_and_again_after_a_failed_answer_and_an_outage()
 {
    let reachable = OutpostInfo {
        state: attn_protocol::OutpostState::Connected,
        reach: attn_protocol::OutpostReach::Reachable,
        ..field_lab()
    };
    let mut world = open(Setup {
        local_harnesses: Some(local_with(&[("codex", "missing")])),
        outposts: vec![field_lab()],
        ..Setup::default()
    });
    assert!(world.daemon.sent_of("agent_catalog").is_empty());
    assert!(harness(&world, "codex").is("disabled"));

    let held = hold(&world, "agent_catalog");
    emit_outposts(&mut world, vec![reachable.clone()]);
    emit_outposts(&mut world, vec![reachable.clone()]);
    let first = held.lock().unwrap().clone();
    assert_eq!(first.iter().map(host).collect::<Vec<_>>(), [FIELD]);
    world.daemon.reply_to(
        &first[0],
        message(AgentCatalogResultMessage {
            success: false,
            host: FIELD.into(),
            ..AgentCatalogResultMessage::new()
        }),
    );
    world.settle();
    assert!(harness(&world, "codex").is("disabled"));

    emit_outposts(&mut world, vec![field_lab()]);
    emit_outposts(&mut world, vec![reachable]);
    let asked = held.lock().unwrap().clone();
    assert_eq!(asked.len(), 2);
    world.daemon.reply_to(
        &asked[1],
        message(AgentCatalogResultMessage {
            success: true,
            host: FIELD.into(),
            catalog: Some(AgentCatalogResult {
                machine: FIELD.into(),
                harnesses: harnesses(&["claude", "codex"]),
                ..AgentCatalogResult::default()
            }),
            ..AgentCatalogResultMessage::new()
        }),
    );
    world.settle();
    assert!(!harness(&world, "codex").is("disabled"));
    rest(&mut world);
}

#[test]
fn launcher_tick_gates_on_interval_stalled_outpost_and_visible_inline() {
    let mut asking = world(Setup::default());
    let _held_browse = hold(&asking, "browse_directory");
    press_action(&mut asking, &Action::SessionNew);
    type_path(&mut asking, "ai-sandbox:~/notes/");
    let commits_before = asking.runtime().stats.commits;
    asking.advance(Duration::from_millis(20));
    assert_eq!(
        status(&asking).as_deref(),
        Some("asking ai-sandbox for ~/notes/ · 0 ms"),
        "asking tick must not update before ASKING_TICK elapses"
    );
    assert_eq!(
        asking.runtime().stats.commits,
        commits_before,
        "unrelated frame before ASKING_TICK must not repaint"
    );
    asking.advance(Duration::from_millis(100));
    assert_eq!(
        status(&asking).as_deref(),
        Some("asking ai-sandbox for ~/notes/ · 120 ms")
    );
    press(&mut asking, Key::Escape);

    let mut healthy = world(Setup::default());
    let _held_inspect = hold(&healthy, "inspect_path");
    press_action(&mut healthy, &Action::SessionNew);
    type_path(&mut healthy, "ai-sandbox:~/projects/");
    press(&mut healthy, Key::Enter);
    let commits_before = healthy.runtime().stats.commits;
    healthy.advance(Duration::from_secs(5));
    assert_eq!(
        healthy.runtime().stats.commits,
        commits_before,
        "healthy non-stalled remote start must not repaint on STARTING_TICK"
    );
}
