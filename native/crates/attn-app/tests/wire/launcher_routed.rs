//! The routed launcher: one row for each repository across
//! every machine, Enter starting it where the home routes it, and → opening its places, their
//! filter and a clone's worktrees, with the pin, the default clone and a machine prefix.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use attn_app::{Action, Binding, Keymap};
use attn_protocol::{
    AgentCatalogResult, AgentCatalogResultMessage, Desktop, DesktopPane, GetRepoInfoResultMessage,
    Harness, InitialStateMessage, InspectPathResultMessage, OutpostInfo, PathInspection, Profile,
    ProfileID, RecentLocation, RecentLocationsResultMessage, RepoInfo,
    RepositoriesReadResultMessage, Repository, RepositoryCheckout, RepositoryChoiceResultMessage,
    RepositoryPlace, SpawnResultMessage,
};
use attn_testkit::{Answer, Daemon, Node, Request, Target, World, key_event, message};
use rune::{Chord, Key, KeyEvent, Mods};
use serde_json::Value;

const HOME: &str = "/home/me";
const ATTN: &str = "/home/me/projects/attn";
const AUTOMATIONS: &str = "/home/me/projects/attn-automations";
const NOTES: &str = "/home/me/notes";
const IDENTITY: &str = "github.com/acme/attn";
const MAC: &str = "machine-mac";
const SANDBOX: &str = "outpost-ai";
const LAB: &str = "outpost-lab";
const FIELD: &str = "outpost-field";

fn outpost(id: &str, name: &str, reachable: bool) -> OutpostInfo {
    OutpostInfo {
        id: id.into(),
        name: name.into(),
        destination: format!("{name}:2200"),
        state: if reachable {
            attn_protocol::OutpostState::Connected
        } else {
            attn_protocol::OutpostState::Lost
        },
        reach: if reachable {
            attn_protocol::OutpostReach::Reachable
        } else {
            attn_protocol::OutpostReach::Unreachable
        },
        state_since: "2026-05-16T16:00:00Z".into(),
        ..OutpostInfo::default()
    }
}

fn recent(host: Option<&str>, path: &str, repo: bool, minute: u32) -> RecentLocation {
    RecentLocation {
        host: host.map(str::to_owned),
        path: path.into(),
        repo_root: repo.then(|| path.to_owned()),
        last_seen: format!("2026-05-16T16:0{minute}:00Z"),
        use_count: 1,
    }
}

fn checkout(path: &str, branch: &str, main_repo: Option<&str>) -> RepositoryCheckout {
    RepositoryCheckout {
        path: path.into(),
        branch: branch.into(),
        main_repo: main_repo.map(str::to_owned),
        origin: format!("git@github.com:acme/{}.git", "attn"),
        other_remotes: None,
    }
}

fn place(
    machine: &str,
    name: &str,
    reach: &str,
    checkouts: Vec<RepositoryCheckout>,
) -> RepositoryPlace {
    RepositoryPlace {
        machine: machine.into(),
        name: name.into(),
        reach: attn_protocol::MachineReach::from_wire(reach),
        checkouts,
        default_clone: None,
        opens: None,
        unanswered: None,
    }
}

/// What the home keeps of the person's choices, as repository_pin and repository_default_clone
/// change it.
#[derive(Default)]
struct Choices {
    pinned_to: Option<String>,
    defaults: BTreeMap<String, String>,
    pinned_elsewhere: BTreeMap<String, String>,
}

/// attn on this Mac (two clones and a worktree) and on ai-sandbox; lab lacks it, and field-lab
/// did not answer.
fn repositories(choices: &Choices) -> Vec<Repository> {
    let mut places = vec![
        place(
            MAC,
            "Mac",
            "here",
            vec![
                checkout(ATTN, "main", None),
                checkout(AUTOMATIONS, "automations", None),
                checkout("/home/me/projects/attn--feature", "feature", Some(ATTN)),
            ],
        ),
        place(
            SANDBOX,
            "ai-sandbox",
            "reachable",
            vec![checkout(ATTN, "main", None)],
        ),
        place(LAB, "lab", "reachable", Vec::new()),
        RepositoryPlace {
            unanswered: Some("lost".into()),
            ..place(FIELD, "field-lab", "unreachable", Vec::new())
        },
    ];
    for p in &mut places {
        p.default_clone = choices.defaults.get(&p.machine).cloned();
        p.opens = p
            .default_clone
            .clone()
            .or_else(|| p.checkouts.first().map(|c| c.path.clone()));
    }
    let uncloned = choices
        .pinned_elsewhere
        .iter()
        .map(|(identity, machine)| Repository {
            identity: identity.clone(),
            name: identity.rsplit('/').next().unwrap_or_default().into(),
            last_used: None,
            pinned_to: Some(machine.clone()),
            places: [(MAC, "Mac", "here"), (SANDBOX, "ai-sandbox", "reachable")]
                .into_iter()
                .map(|(id, name, reach)| place(id, name, reach, Vec::new()))
                .collect(),
        });
    let attn = Repository {
        identity: IDENTITY.into(),
        name: "attn".into(),
        last_used: Some("2026-05-16T16:03:00Z".into()),
        pinned_to: choices.pinned_to.clone(),
        places,
    };
    std::iter::once(attn).chain(uncloned).collect()
}

fn world() -> World {
    world_reading(true)
}

/// The world, opening the launcher; with `answers_read` false, its repositories_read waits for
/// `reply_to`.
fn world_reading(answers_read: bool) -> World {
    world_having(answers_read, None)
}

/// The world with `here` as this machine's harnesses, when given: then each outpost answers its
/// catalog with only Claude installed.
fn world_having(answers_read: bool, here: Option<Vec<Harness>>) -> World {
    world_recently(
        answers_read,
        here,
        vec![
            recent(Some(SANDBOX), ATTN, true, 3),
            recent(None, ATTN, true, 2),
            recent(None, NOTES, false, 1),
            recent(Some(SANDBOX), NOTES, false, 0),
        ],
    )
}

/// The world with `recents` as the home's recent locations.
fn world_recently(
    answers_read: bool,
    here: Option<Vec<Harness>>,
    recents: Vec<RecentLocation>,
) -> World {
    let state = InitialStateMessage {
        selected_profile_id: Some(ProfileID::new("work")),
        profiles: Some(vec![Profile {
            id: ProfileID::new("work"),
            name: "Work".into(),
            current_desktop_id: "d1".into(),
            ..Profile::default()
        }]),
        desktops: Some(vec![Desktop {
            id: "d1".into(),
            name: "Desktop 1".into(),
            active_pane_id: "p1".into(),
            panes: vec![DesktopPane {
                desktop_id: "d1".into(),
                pane_id: "p1".into(),
                runtime_id: attn_protocol::TerminalID::new("rt-p1"),
                session_id: attn_protocol::SessionID::new("s-p1"),
                title: "Agent p1".into(),
                kind: attn_protocol::LayoutPaneKind::Agent,
            }],
            profile_id: ProfileID::new("work"),
            ..Desktop::default()
        }]),
        settings: Some(BTreeMap::from([(
            "new_session_agent".into(),
            "claude".into(),
        )])),
        outposts: Some(vec![
            outpost(SANDBOX, "ai-sandbox", true),
            outpost(LAB, "lab", true),
            outpost(FIELD, "field-lab", false),
        ]),
        ..InitialStateMessage::new()
    };
    let choices = Arc::new(Mutex::new(Choices::default()));
    let (read, pin, default) = (choices.clone(), choices.clone(), choices);
    let daemon = Daemon::scripted().state(state);
    if let Some(here) = here {
        daemon.set_harnesses(here);
        daemon.on("agent_catalog", |r| {
            let machine = r["host"].as_str().unwrap_or_default().to_owned();
            message(AgentCatalogResultMessage {
                success: true,
                host: machine.clone(),
                catalog: Some(AgentCatalogResult {
                    machine,
                    harnesses: vec![Harness {
                        id: "claude".into(),
                        name: "Claude Code".into(),
                        terminal: Some(attn_protocol::HarnessAdapter {
                            installation: attn_protocol::HarnessInstallation::Installed,
                            offered: true,
                            ..attn_protocol::HarnessAdapter::default()
                        }),
                        ..Harness::default()
                    }],
                    ..AgentCatalogResult::default()
                }),
                ..AgentCatalogResultMessage::new()
            })
        });
    }
    daemon
        .on("get_recent_locations", move |_| {
            message(RecentLocationsResultMessage {
                success: true,
                home_path: Some(HOME.into()),
                recent_locations: recents.clone(),
                ..RecentLocationsResultMessage::new()
            })
        })
        .on("repositories_read", move |r| {
            message(RepositoriesReadResultMessage {
                request_id: r["request_id"].as_str().unwrap_or_default().into(),
                success: true,
                repositories: repositories(&read.lock().unwrap()),
                ..RepositoriesReadResultMessage::new()
            })
        })
        .on("repository_pin", move |r| {
            let mut choices = pin.lock().unwrap();
            let identity = r["identity"].as_str().unwrap().to_lowercase();
            let machine = r["machine"].as_str().map(str::to_owned);
            if identity == IDENTITY {
                choices.pinned_to = machine;
            } else {
                match machine {
                    Some(machine) => choices.pinned_elsewhere.insert(identity, machine),
                    None => choices.pinned_elsewhere.remove(&identity),
                };
            }
            chosen(r)
        })
        .on("repository_default_clone", move |r| {
            let mut choices = default.lock().unwrap();
            let machine = r["machine"].as_str().unwrap().to_owned();
            match r["path"].as_str() {
                Some(path) => choices.defaults.insert(machine, path.to_owned()),
                None => choices.defaults.remove(&machine),
            };
            chosen(r)
        })
        .on("get_repo_info", |r| {
            message(GetRepoInfoResultMessage {
                success: true,
                info: Some(RepoInfo {
                    repo: r["repo"].as_str().unwrap().into(),
                    current_branch: "main".into(),
                    default_branch: "main".into(),
                    ..RepoInfo::default()
                }),
                ..GetRepoInfoResultMessage::new()
            })
        })
        .on("spawn_session", |r| {
            message(SpawnResultMessage {
                id: attn_protocol::SessionID::new(r["id"].as_str().unwrap()),
                success: true,
                desktop_id: r["placement"]["desktop_id"].as_str().map(str::to_owned),
                pane_id: Some(format!("pane-{}", r["id"].as_str().unwrap())),
                ..SpawnResultMessage::new()
            })
        });
    if !answers_read {
        daemon.answer_in_turn("repositories_read", [Answer::Hold]);
    }
    let mut world = World::start(daemon);
    world.open_desktop();
    let ev = match Keymap::from_setting(None, attn_testkit::platform()).binding(&Action::SessionNew)
    {
        Some(Binding::Chord(chord)) => key_event(&chord),
        other => panic!("new session has no single chord: {other:?}"),
    };
    world.gesture(|app| app.key(ev));
    world
}

fn chosen(r: &Request) -> Value {
    message(RepositoryChoiceResultMessage {
        request_id: r["request_id"].as_str().unwrap_or_default().into(),
        success: true,
        ..RepositoryChoiceResultMessage::new()
    })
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

fn hints(world: &World) -> String {
    world
        .screen()
        .descendants(Target::key("new-session.hints"))
        .into_iter()
        .filter_map(|n| n.name)
        .collect::<Vec<_>>()
        .join(" | ")
}

fn pin_chord() -> &'static str {
    if super::mac() { "mod+p" } else { "mod+shift+p" }
}

fn default_chord() -> &'static str {
    if super::mac() { "mod+d" } else { "mod+shift+d" }
}

fn type_text(world: &mut World, text: &str) {
    world.gesture(|app| app.type_text(text));
}

fn options(world: &World, prefix: &str) -> Vec<Node> {
    world
        .screen()
        .all(Target::role("list-box-option"))
        .into_iter()
        .filter(|n| n.key.as_deref().is_some_and(|k| k.starts_with(prefix)))
        .collect()
}

/// Each location row's name and what it draws.
fn rows(world: &World) -> Vec<(String, String)> {
    options(world, "new-session.row.")
        .into_iter()
        .map(|n| {
            let drawn = super::drawn_words(world, n.key.as_deref().unwrap()).unwrap_or_default();
            (n.name.unwrap_or_default(), drawn)
        })
        .collect()
}

/// How many lines of text the element keyed `key` draws, by where its words stand.
fn text_lines(world: &World, key: &str) -> usize {
    let all = world.runtime().elements();
    let Some(outer) = all.iter().find(|e| e.key.as_deref() == Some(key)) else {
        return 0;
    };
    let mut middles: Vec<f32> = all
        .iter()
        .filter(|e| e.text.as_deref().is_some_and(|t| !t.trim().is_empty()))
        .filter(|e| {
            std::iter::successors(Some(*e), |e| e.parent.map(|p| &all[p]))
                .any(|a| a.path == outer.path)
        })
        .map(|e| e.rect[1] + e.rect[3] / 2.0)
        .collect();
    middles.sort_by(f32::total_cmp);
    middles.dedup_by(|a, b| (*a - *b).abs() < 4.0);
    middles.len()
}

/// Each place's name and what it draws, under the headings the list draws, a pinned machine's
/// heading ending in "pinned".
fn places(world: &World) -> Vec<String> {
    const ROW: &str = "new-session.places.row.";
    const HEADING: &str = "new-session.places.machine.";
    let mut listed: Vec<String> = Vec::new();
    for e in world.runtime().elements() {
        let Some(key) = e.key.as_deref() else {
            continue;
        };
        let row = key.strip_prefix(ROW).is_some_and(|i| !i.contains('.'));
        let heading = key.strip_prefix(HEADING);
        if heading.is_some_and(|i| i.ends_with(".pin")) {
            if let Some(last) = listed.last_mut() {
                last.push_str(" pinned");
            }
            continue;
        }
        let heading = heading.is_some_and(|i| !i.contains('.'));
        if !(row || heading) {
            continue;
        }
        let drawn = super::drawn_words(world, key).unwrap_or_default();
        let words = drawn
            .split(' ')
            .filter(|w| !w.is_empty() && !is_age(w))
            .collect::<Vec<_>>()
            .join(" ");
        listed.push(if heading { format!("# {words}") } else { words });
    }
    listed
}

/// The age a clone's last start shows, which depends on the wall clock.
fn is_age(word: &str) -> bool {
    word == "now"
        || word
            .strip_suffix(['m', 'h', 'd'])
            .is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))
}

fn highlighted_place(world: &World) -> Option<String> {
    options(world, "new-session.places.row.")
        .into_iter()
        .find(|n| n.is("selected"))
        .and_then(|n| n.name)
}

fn spawns(world: &World) -> Vec<Request> {
    world.daemon.sent_of("spawn_session")
}

#[test]
fn a_repository_on_two_machines_is_one_row_with_no_machine_and_enter_routes_it() {
    let mut world = world();

    let listed = rows(&world);
    assert_eq!(
        listed
            .iter()
            .map(|(name, _)| name.as_str())
            .collect::<Vec<_>>(),
        ["attn", "notes"],
        "attn on two machines and notes on two machines are one row each: {listed:?}"
    );
    assert!(
        listed[0].1.starts_with("attn acme/attn") && listed[1].1.starts_with("notes ~/notes"),
        "a repository says its owner/name and a folder its path, after its name: {listed:?}"
    );
    for (i, (name, _)) in listed.iter().enumerate() {
        assert_eq!(
            text_lines(&world, &format!("new-session.row.{i}")),
            1,
            "{name} draws on one line"
        );
    }
    for (name, drawn) in &listed {
        for machine in ["ai-sandbox", "Mac", super::this_machine_title()] {
            assert!(!drawn.contains(machine), "{name} names a machine: {drawn}");
        }
    }

    world.advance(std::time::Duration::from_secs(6));
    assert!(
        world.runtime_is_at_rest(),
        "the open launcher draws nothing while idle"
    );

    press(&mut world, Key::Enter);

    let sent = spawns(&world);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["repository"], IDENTITY);
    assert!(
        sent[0]["host"].is_null(),
        "a routed start names no machine: {:?}",
        sent[0]["host"]
    );
    assert_eq!(sent[0]["cwd"], "");
}

#[test]
fn a_repository_row_is_named_after_the_clone_a_start_opens_not_the_clone_used_last() {
    let world = world_recently(
        true,
        None,
        vec![
            recent(None, AUTOMATIONS, true, 4),
            recent(None, ATTN, true, 2),
        ],
    );

    let listed = rows(&world);
    assert_eq!(
        listed.first().map(|(name, _)| name.as_str()),
        Some("attn"),
        "attn-automations was used last, but a start opens ~/projects/attn: {listed:?}"
    );
}

#[test]
fn a_routed_start_of_a_harness_this_machine_lacks_is_sent_for_the_home_to_place() {
    let mut here = attn_testkit::built_in_harnesses();
    for harness in here.iter_mut().filter(|h| h.id == "claude") {
        harness.terminal.as_mut().unwrap().installation =
            attn_protocol::HarnessInstallation::Missing;
    }
    let mut world = world_having(true, Some(here));

    let claude = world.screen().get(Target::key("new-session.agent.claude"));
    assert_eq!(
        claude.description, None,
        "a start the home places marks no harness as missing here"
    );
    press(&mut world, Key::Enter);
    let sent = spawns(&world);
    assert_eq!(sent.len(), 1, "the routed start is sent: {sent:?}");
    assert_eq!(sent[0]["repository"], IDENTITY);
    assert!(sent[0]["host"].is_null());
}

#[test]
fn right_lists_auto_each_clone_under_its_machine_and_clone_here_and_typing_filters_them() {
    let mut world = world();
    press(&mut world, Key::Right);

    assert_eq!(
        places(&world),
        [
            "Auto",
            "# Mac",
            "attn ~/projects/attn · main ›",
            "attn-automations ~/projects/attn-automations · automations ›",
            "# ai-sandbox",
            "attn /home/me/projects/attn · main ›",
            "# lab",
            "clone here",
            "# field-lab",
            "lost",
        ]
    );
    assert_eq!(highlighted_place(&world).as_deref(), Some("Auto"));
    world.advance(std::time::Duration::from_secs(6));
    assert!(
        world.runtime_is_at_rest(),
        "the open places draw nothing while idle"
    );

    type_text(&mut world, "sandbox");
    assert_eq!(
        places(&world),
        ["# ai-sandbox", "attn /home/me/projects/attn · main ›"]
    );

    for _ in 0.."sandbox".len() {
        press(&mut world, Key::Backspace);
    }
    type_text(&mut world, "automations");
    assert_eq!(
        places(&world),
        [
            "# Mac",
            "attn-automations ~/projects/attn-automations · automations ›"
        ]
    );
    press(&mut world, Key::Enter);

    let sent = spawns(&world);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["cwd"], AUTOMATIONS);
    assert!(sent[0]["repository"].is_null());
    assert!(sent[0]["host"].is_null());
}

#[test]
fn right_in_the_list_of_notes_leaves_typing_there_and_not_in_the_places_behind_it() {
    let mut world = world();
    world.gesture(|app| app.press("alt+n"));

    press(&mut world, Key::Right);
    type_text(&mut world, "Launch post");

    let listed = options(&world, "new-session.note.");
    assert_eq!(listed[0].name.as_deref(), Some("New note “Launch post”"));
}

#[test]
fn clone_here_starts_the_repository_on_that_machine() {
    let mut world = world();
    press(&mut world, Key::Right);
    type_text(&mut world, "lab");
    assert_eq!(
        places(&world),
        ["# lab", "clone here", "# field-lab", "lost"]
    );

    press(&mut world, Key::Enter);

    let sent = spawns(&world);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["repository"], IDENTITY);
    assert_eq!(sent[0]["host"], LAB);
}

#[test]
fn right_on_a_clone_opens_its_worktrees_on_its_machine_and_escape_comes_back() {
    let mut world = world();
    press(&mut world, Key::Right);
    type_text(&mut world, "sandbox");

    press(&mut world, Key::Right);

    let asked = world.daemon.sent_of("get_repo_info");
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0]["repo"], ATTN);
    assert_eq!(asked[0]["host"], SANDBOX);
    assert!(!options(&world, "new-session.where.row.").is_empty());

    press(&mut world, Key::Escape);
    assert_eq!(
        places(&world),
        ["# ai-sandbox", "attn /home/me/projects/attn · main ›"]
    );
}

#[test]
fn the_pin_and_the_default_clone_are_sent_and_marked_and_undone_by_the_same_chord() {
    let mut world = world();
    press(&mut world, Key::Right);
    assert!(
        !hints(&world).contains("pin machine"),
        "Auto is no machine to pin: {}",
        hints(&world)
    );
    type_text(&mut world, "sandbox");
    assert!(hints(&world).contains("pin machine"), "{}", hints(&world));

    chord(&mut world, pin_chord());
    let pins = world.daemon.sent_of("repository_pin");
    assert_eq!(
        (pins[0]["identity"].as_str(), pins[0]["machine"].as_str()),
        (Some(IDENTITY), Some(SANDBOX))
    );
    assert_eq!(
        places(&world),
        [
            "# ai-sandbox pinned",
            "attn /home/me/projects/attn · main ›"
        ]
    );

    chord(&mut world, default_chord());
    let defaults = world.daemon.sent_of("repository_default_clone");
    assert_eq!(defaults[0]["machine"], SANDBOX);
    assert_eq!(defaults[0]["path"], ATTN);
    assert_eq!(
        places(&world),
        [
            "# ai-sandbox pinned",
            "attn /home/me/projects/attn · main ★ ›"
        ]
    );

    chord(&mut world, pin_chord());
    chord(&mut world, default_chord());
    let (pins, defaults) = (
        world.daemon.sent_of("repository_pin"),
        world.daemon.sent_of("repository_default_clone"),
    );
    assert!(
        pins[1]["machine"].is_null(),
        "the second press unpins: {:?}",
        pins[1]
    );
    assert!(
        defaults[1]["path"].is_null(),
        "the second press clears: {:?}",
        defaults[1]
    );
    assert_eq!(
        places(&world),
        ["# ai-sandbox", "attn /home/me/projects/attn · main ›"]
    );

    press(&mut world, Key::Escape);
    chord(&mut world, pin_chord());
    assert_eq!(
        world.daemon.sent_of("repository_pin").len(),
        2,
        "the pin chord acts on a machine's place, not on Auto's"
    );
}

#[test]
fn enter_typed_while_the_launcher_asks_for_repositories_starts_the_first_row_once_they_arrive() {
    let mut world = world_reading(false);
    type_text(&mut world, "attn");
    press(&mut world, Key::Enter);
    assert!(spawns(&world).is_empty());

    let read = world.daemon.sent_of("repositories_read").remove(0);
    world.daemon.reply_to(
        &read,
        RepositoriesReadResultMessage {
            success: true,
            repositories: repositories(&Choices::default()),
            ..RepositoriesReadResultMessage::new()
        },
    );
    world.settle();

    let sent = spawns(&world);
    assert_eq!(sent.len(), 1, "the Enter typed early starts once");
    assert_eq!(sent[0]["repository"], IDENTITY);
    assert!(sent[0]["host"].is_null());
}

#[test]
fn a_machine_prefix_sends_that_machine_and_lists_only_its_places() {
    let mut world = world();
    type_text(&mut world, "ai-sandbox:attn");
    assert_eq!(
        rows(&world).first().map(|(name, _)| name.as_str()),
        Some("attn")
    );
    assert!(world.daemon.sent_of("inspect_path").is_empty());

    press(&mut world, Key::Right);
    assert_eq!(
        places(&world),
        ["# ai-sandbox", "attn /home/me/projects/attn · main ›"]
    );
    press(&mut world, Key::Escape);

    press(&mut world, Key::Enter);
    let sent = spawns(&world);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["repository"], IDENTITY);
    assert_eq!(sent[0]["host"], SANDBOX);
}

/// attn as the home lists it while ai-sandbox is still listing its clones.
fn repositories_without_sandbox() -> Vec<Repository> {
    let mut listed = repositories(&Choices::default());
    for p in &mut listed[0].places {
        if p.machine == SANDBOX {
            p.checkouts.clear();
            p.unanswered = Some("still listing its clones".into());
        }
    }
    listed
}

fn highlighted_row(world: &World) -> Option<(String, String)> {
    options(world, "new-session.row.")
        .into_iter()
        .find(|n| n.is("selected"))
        .map(|n| {
            let drawn = super::drawn_words(world, n.key.as_deref().unwrap()).unwrap_or_default();
            (n.name.unwrap_or_default(), drawn)
        })
}

#[test]
fn a_machine_still_listing_its_clones_is_named_and_its_repositories_take_over_its_folders_in_place()
{
    let mut world = world_reading(false);
    world
        .daemon
        .answer_in_turn("repositories_read", [Answer::Hold]);
    type_text(&mut world, "me");
    let first = world.daemon.sent_of("repositories_read").remove(0);
    assert!(
        first["wait"].is_null(),
        "the first read answers after the window"
    );
    world.daemon.reply_to(
        &first,
        RepositoriesReadResultMessage {
            success: true,
            repositories: repositories_without_sandbox(),
            listing: Some(vec!["ai-sandbox".into()]),
            ..RepositoriesReadResultMessage::new()
        },
    );
    world.settle();

    assert_eq!(
        super::drawn_words(&world, "new-session.listing").as_deref(),
        Some("ai-sandbox is still listing its clones · its repositories appear when it answers")
    );
    assert!(
        world
            .screen()
            .find(Target::key("new-session.listing.spinner"))
            .is_some(),
        "a spinner shows while ai-sandbox lists its clones"
    );
    world.advance(std::time::Duration::from_secs(6));
    assert!(
        !world.runtime_is_at_rest(),
        "the spinner turns while ai-sandbox lists"
    );
    let reads = world.daemon.sent_of("repositories_read");
    assert_eq!(reads.len(), 2, "one more read, which waits for ai-sandbox");
    assert_eq!(reads[1]["wait"], true);
    let names: Vec<String> = rows(&world).into_iter().map(|(name, _)| name).collect();
    assert_eq!(
        names,
        ["attn", "attn", "notes"],
        "attn, ai-sandbox's clone of it as a folder, and notes"
    );
    press(&mut world, Key::Down);
    let folder = highlighted_row(&world).expect("a row is highlighted");
    assert!(
        folder.1.contains(ATTN),
        "the highlight is on ai-sandbox's folder: {folder:?}"
    );

    let mut late = repositories(&Choices::default());
    late.push(Repository {
        identity: "github.com/acme/meta".into(),
        name: "meta".into(),
        last_used: None,
        pinned_to: None,
        places: vec![place(MAC, "Mac", "here", Vec::new())],
    });
    world.daemon.reply_to(
        &reads[1],
        RepositoriesReadResultMessage {
            success: true,
            repositories: late,
            ..RepositoriesReadResultMessage::new()
        },
    );
    world.settle();

    assert!(
        world
            .screen()
            .find(Target::key("new-session.listing"))
            .is_none(),
        "the line leaves once ai-sandbox answered"
    );
    assert!(
        world
            .screen()
            .find(Target::key("new-session.listing.spinner"))
            .is_none()
    );
    assert_eq!(
        rows(&world)
            .into_iter()
            .map(|(name, _)| name)
            .collect::<Vec<_>>(),
        ["meta", "attn", "notes"],
        "ai-sandbox's folder became the repository it holds, under the same typed text"
    );
    assert_eq!(
        highlighted_row(&world).map(|(name, _)| name).as_deref(),
        Some("attn"),
        "the highlight moved with the folder into its repository"
    );
    assert_eq!(
        world.daemon.sent_of("repositories_read").len(),
        2,
        "no read repeats once every machine answered"
    );
    world.advance(std::time::Duration::from_secs(6));
    assert!(
        world.runtime_is_at_rest(),
        "nothing repaints once every machine answered"
    );
}

#[test]
fn a_late_answer_to_a_closed_launcher_repaints_nothing_and_asks_nothing() {
    let mut world = world_reading(false);
    world
        .daemon
        .answer_in_turn("repositories_read", [Answer::Hold]);
    let first = world.daemon.sent_of("repositories_read").remove(0);
    world.daemon.reply_to(
        &first,
        RepositoriesReadResultMessage {
            success: true,
            repositories: repositories_without_sandbox(),
            listing: Some(vec!["ai-sandbox".into()]),
            ..RepositoriesReadResultMessage::new()
        },
    );
    world.settle();
    press(&mut world, Key::Escape);
    assert!(
        world
            .screen()
            .find(Target::key("new-session.listing.spinner"))
            .is_none(),
        "the spinner leaves with the launcher"
    );
    world.advance(std::time::Duration::from_secs(6));
    assert!(
        world.runtime_is_at_rest(),
        "a closed launcher repaints nothing"
    );

    let reads = world.daemon.sent_of("repositories_read");
    world.daemon.reply_to(
        &reads[1],
        RepositoriesReadResultMessage {
            success: true,
            repositories: repositories(&Choices::default()),
            ..RepositoriesReadResultMessage::new()
        },
    );
    world.settle();
    assert_eq!(world.daemon.sent_of("repositories_read").len(), 2);
    world.advance(std::time::Duration::from_secs(6));
    assert!(
        world.runtime_is_at_rest(),
        "the late answer to a closed launcher repaints nothing"
    );
}

#[test]
fn a_pin_made_while_a_machine_lists_its_clones_stays_when_the_earlier_wait_answers_last() {
    let mut world = world_reading(false);
    world.daemon.answer_in_turn(
        "repositories_read",
        [Answer::Hold, Answer::Hold, Answer::Hold],
    );
    let listing = |choices: &Choices| {
        let mut listed = repositories(choices);
        for p in &mut listed[0].places {
            if p.machine == SANDBOX {
                p.checkouts.clear();
                p.unanswered = Some("still listing its clones".into());
            }
        }
        RepositoriesReadResultMessage {
            success: true,
            repositories: listed,
            listing: Some(vec!["ai-sandbox".into()]),
            ..RepositoriesReadResultMessage::new()
        }
    };
    let first = world.daemon.sent_of("repositories_read").remove(0);
    world.daemon.reply_to(&first, listing(&Choices::default()));
    world.settle();
    press(&mut world, Key::Down);
    press(&mut world, Key::Right);
    type_text(&mut world, "lab");
    chord(&mut world, pin_chord());
    let pins = world.daemon.sent_of("repository_pin");
    assert_eq!(pins[0]["machine"], LAB);

    let pinned = Choices {
        pinned_to: Some(LAB.into()),
        ..Choices::default()
    };
    let reads = world.daemon.sent_of("repositories_read");
    assert_eq!(
        reads.len(),
        3,
        "the first read, its wait, and the read after the pin"
    );
    world.daemon.reply_to(&reads[2], listing(&pinned));
    world.settle();
    let reads = world.daemon.sent_of("repositories_read");
    assert_eq!(reads.len(), 4);
    assert_eq!(reads[3]["wait"], true);
    world.daemon.reply_to(
        &reads[3],
        RepositoriesReadResultMessage {
            success: true,
            repositories: repositories(&pinned),
            ..RepositoriesReadResultMessage::new()
        },
    );
    world.daemon.reply_to(
        &reads[1],
        RepositoriesReadResultMessage {
            success: true,
            repositories: repositories(&Choices::default()),
            ..RepositoriesReadResultMessage::new()
        },
    );
    world.settle();

    let shown = places(&world);
    assert!(
        shown.iter().any(|p| p == "# lab pinned"),
        "the wait sent before the pin answers last and changes nothing: {shown:?}"
    );
}

const UNREAD: &str = "new-session.unread";

/// The launcher whose first repositories_read failed with `why`; the next one answers.
fn world_failing(why: &str) -> World {
    let mut world = world_reading(false);
    let again = message(all_listed(&Choices::default()));
    world
        .daemon
        .answer_in_turn("repositories_read", [Answer::Reply(again)]);
    let read = world.daemon.sent_of("repositories_read").remove(0);
    world.daemon.reply_to(&read, refused(why));
    world.settle();
    world
}

fn refused(why: &str) -> RepositoriesReadResultMessage {
    RepositoriesReadResultMessage {
        success: false,
        error: Some(why.into()),
        ..RepositoriesReadResultMessage::new()
    }
}

#[test]
fn a_failed_read_says_why_and_enter_or_its_button_reads_again() {
    for by_button in [false, true] {
        let mut world = world_failing("database is locked");
        let said = super::drawn_words(&world, UNREAD).unwrap_or_default();
        assert!(
            said.contains("attn could not read your repositories: database is locked"),
            "{said}"
        );
        assert!(
            said.contains("You can still start in any folder."),
            "{said}"
        );
        assert_eq!(rows(&world), [], "no row stands in for the repositories");
        type_text(&mut world, "ai");
        let named = options(&world, "new-session.row.");
        assert_eq!(named.len(), 1, "a typed machine name still shows its row");
        assert!(named[0].is("selected"));
        for _ in 0..2 {
            press(&mut world, Key::Backspace);
        }
        let hints = super::drawn_words(&world, "new-session.hints").unwrap_or_default();
        assert!(hints.contains("try again"), "{hints}");
        assert!(!hints.contains("terminal here"), "{hints}");
        world.advance(std::time::Duration::from_secs(6));
        assert!(
            world.runtime_is_at_rest(),
            "a failed read draws nothing while idle"
        );

        if by_button {
            world.gesture(|app| app.click(Target::key(format!("{UNREAD}.again"))));
        } else {
            press(&mut world, Key::Enter);
        }

        assert_eq!(world.daemon.sent_of("repositories_read").len(), 2);
        assert!(world.screen().find(Target::key(UNREAD)).is_none());
        let names: Vec<String> = rows(&world).into_iter().map(|(name, _)| name).collect();
        assert_eq!(names, ["attn", "notes"]);
        assert!(spawns(&world).is_empty(), "reading again starts nothing");
    }
}

#[test]
fn a_typed_path_starts_after_a_failed_read() {
    let mut world = world_failing("database is locked");
    world.daemon.on("inspect_path", |r| {
        let path = r["path"].as_str().unwrap();
        message(InspectPathResultMessage {
            success: true,
            inspection: Some(PathInspection {
                input_path: path.into(),
                resolved_path: path.into(),
                home_path: Some(HOME.into()),
                exists: true,
                is_directory: true,
                repo_root: None,
            }),
            ..InspectPathResultMessage::new()
        })
    });
    type_text(&mut world, NOTES);
    assert!(
        world.screen().find(Target::key(UNREAD)).is_none(),
        "a path needs no repositories"
    );

    press(&mut world, Key::Enter);

    let sent = spawns(&world);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["cwd"], NOTES);
    assert_eq!(world.daemon.sent_of("repositories_read").len(), 1);
}

/// What the home answers while ai-sandbox lists its clones again.
fn sandbox_listing(choices: &Choices) -> RepositoriesReadResultMessage {
    let mut listed = repositories(choices);
    for p in listed[0].places.iter_mut().filter(|p| p.machine == SANDBOX) {
        p.checkouts.clear();
        p.opens = None;
        p.unanswered = Some("still listing its clones".into());
    }
    RepositoriesReadResultMessage {
        success: true,
        repositories: listed,
        listing: Some(vec!["ai-sandbox".into()]),
        ..RepositoriesReadResultMessage::new()
    }
}

fn all_listed(choices: &Choices) -> RepositoriesReadResultMessage {
    RepositoriesReadResultMessage {
        success: true,
        repositories: repositories(choices),
        ..RepositoriesReadResultMessage::new()
    }
}

/// The places of attn, pinned to ai-sandbox, with ai-sandbox's clone highlighted among every
/// machine's, after `spec` was pressed on it. The read that follows waits for `reply_to`.
fn world_choosing_on_the_sandbox(spec: &str) -> World {
    let mut world = world_reading(false);
    world
        .daemon
        .answer_in_turn("repositories_read", [Answer::Hold, Answer::Hold]);
    let first = world.daemon.sent_of("repositories_read").remove(0);
    let pinned = Choices {
        pinned_to: Some(SANDBOX.into()),
        ..Choices::default()
    };
    world.daemon.reply_to(&first, all_listed(&pinned));
    world.settle();
    press(&mut world, Key::Right);
    for _ in 0..3 {
        press(&mut world, Key::Down);
    }
    assert_eq!(highlighted_machine(&world).as_deref(), Some("ai-sandbox"));
    chord(&mut world, spec);
    assert_eq!(world.daemon.sent_of("repositories_read").len(), 2);
    world
}

/// The machine whose place is highlighted, by the heading above it.
fn highlighted_machine(world: &World) -> Option<String> {
    let selected = options(world, "new-session.places.row.")
        .into_iter()
        .find(|n| n.is("selected"))?
        .key?;
    let at: usize = selected.rsplit('.').next()?.parse().ok()?;
    (0..=at).rev().find_map(|i| {
        super::drawn_words(world, &format!("new-session.places.machine.{i}"))
            .map(|words| words.trim().to_owned())
    })
}

#[test]
fn a_choice_on_a_machine_that_lists_its_clones_late_keeps_the_highlight_and_enter_starts_there() {
    for spec in [default_chord(), pin_chord()] {
        for answered in [false, true] {
            let mut world = world_choosing_on_the_sandbox(spec);
            let chosen = Choices::default();
            let read = world.daemon.sent_of("repositories_read").remove(1);
            world.daemon.reply_to(&read, sandbox_listing(&chosen));
            world.settle();
            if answered {
                let wait = world.daemon.sent_of("repositories_read").remove(2);
                world.daemon.reply_to(&wait, all_listed(&chosen));
                world.settle();
            }
            assert_eq!(
                highlighted_machine(&world).as_deref(),
                Some("ai-sandbox"),
                "after {spec}, answered: {answered}"
            );

            press(&mut world, Key::Enter);

            let sent = spawns(&world);
            assert_eq!(sent.len(), 1, "after {spec}, answered: {answered}");
            assert_eq!(sent[0]["host"], SANDBOX);
            assert_eq!(sent[0]["cwd"], ATTN);
        }
    }
}

#[test]
fn a_repository_the_home_leaves_out_until_its_machine_lists_keeps_the_highlight_and_enter_starts_there()
 {
    let mut world = world_choosing_on_the_sandbox(pin_chord());
    let read = world.daemon.sent_of("repositories_read").remove(1);
    let mut without_attn = sandbox_listing(&Choices::default());
    without_attn.repositories.remove(0);
    world.daemon.reply_to(&read, without_attn);
    world.settle();

    assert_eq!(highlighted_machine(&world).as_deref(), Some("ai-sandbox"));
    press(&mut world, Key::Enter);
    let sent = spawns(&world);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["host"], SANDBOX);
    assert_eq!(sent[0]["cwd"], ATTN);
}

#[test]
fn a_machine_that_never_lists_its_clones_again_keeps_the_highlight_and_enter_starts_nowhere_else() {
    let mut world = world_choosing_on_the_sandbox(default_chord());
    let read = world.daemon.sent_of("repositories_read").remove(1);
    world
        .daemon
        .reply_to(&read, sandbox_listing(&Choices::default()));
    world.settle();
    let wait = world.daemon.sent_of("repositories_read").remove(2);
    world.daemon.reply_to(
        &wait,
        RepositoriesReadResultMessage {
            listing: None,
            ..sandbox_listing(&Choices::default())
        },
    );
    world.settle();

    assert_eq!(highlighted_machine(&world).as_deref(), Some("ai-sandbox"));
    press(&mut world, Key::Enter);
    assert!(spawns(&world).is_empty());
}

#[test]
fn a_read_that_fails_after_a_choice_keeps_the_places_and_says_why() {
    let mut world = world_choosing_on_the_sandbox(default_chord());
    let before = places(&world);
    let read = world.daemon.sent_of("repositories_read").remove(1);
    world.daemon.reply_to(&read, refused("database is locked"));
    world.settle();

    assert_eq!(places(&world), before);
    assert_eq!(highlighted_machine(&world).as_deref(), Some("ai-sandbox"));
    assert_eq!(
        super::drawn_words(&world, "new-session.error").as_deref(),
        Some("attn could not read your repositories: database is locked")
    );
}
