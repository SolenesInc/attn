use std::collections::BTreeMap;

use attn_app::Action;
use attn_protocol::{
    ActorView, GardenBed, GardenBedClosedTally, GardenClosedCounts, GardenClosedTally,
    GardenSearchHit, GardenSearchRange, GardenSearchResultMessage, GardenSeedsChangedMessage,
    GardenSeedsPageResultMessage, GardenSeedsUpdatedMessage, InitialStateMessage, PartyView,
    Profile, Seed, SeedDocument, SeedDocumentGetResultMessage, SeedEdge, SeedHarvestCondition,
    SeedNote, SeedPlotProgress, Session, SessionStateChangedMessage,
};
use attn_testkit::{Daemon, Node, Request, Target, World, message};
use rune::{Key, KeyEvent, Mods};
use serde_json::Value;

mod artifacts;
mod authorization;
mod board;
mod checks;
mod continuation;
mod drafts;
mod frame;
mod handover;
mod kept_conversation;
mod look;
mod pictures;
mod scale;
mod search;
mod seed_chip;
mod state_menu;
mod terminal_seeds;
mod tile;
mod v2;
mod wait;

const PROFILE: &str = "work";

pub(super) fn seed(id: &str, title: &str) -> Seed {
    Seed {
        profile_id: PROFILE.into(),
        id: id.into(),
        title: title.into(),
        status: "planted".into(),
        planter: ActorView {
            name: "the user".into(),
            r#ref: "user".into(),
        },
        created_at: "2026-11-13T09:00:00Z".into(),
        updated_at: "2026-11-13T09:00:00Z".into(),
        rev: 1,
        ..Seed::default()
    }
}

fn with(mut seed: Seed, f: impl FnOnce(&mut Seed)) -> Seed {
    f(&mut seed);
    seed
}

fn edge(kind: &str, to: &str) -> SeedEdge {
    SeedEdge {
        kind: kind.into(),
        to: to.into(),
    }
}

fn part_of(parent: &str, id: &str, title: &str) -> Seed {
    with(seed(id, title), |s| s.edges.push(edge("part-of", parent)))
}

fn plot(id: &str, title: &str, parent: &str) -> Seed {
    let crown = if parent.is_empty() {
        seed(id, title)
    } else {
        part_of(parent, id, title)
    };
    with(crown, |s| {
        s.plot_progress = Some(SeedPlotProgress {
            total: 1,
            ready: 1,
            ..SeedPlotProgress::default()
        })
    })
}

/// A plot with `done` harvested and `withered` seeds at any level below it, and `planted` open
/// seeds that are neither ready nor blocked.
fn tallied(seed: Seed, done: i64, withered: i64, planted: i64) -> Seed {
    with(seed, |s| {
        s.plot_progress = Some(SeedPlotProgress {
            total: done + withered + planted,
            done,
            withered,
            ..SeedPlotProgress::default()
        })
    })
}

fn closed(mut seed: Seed, status: &str) -> Seed {
    seed.status = status.into();
    seed
}

fn session(id: &str, label: &str) -> Session {
    Session {
        id: id.into(),
        label: label.into(),
        agent: "claude".into(),
        state: "idle".into(),
        profile_id: PROFILE.into(),
        ..Session::default()
    }
}

pub(super) fn initial(seeds: Vec<Seed>, sessions: Vec<Session>) -> InitialStateMessage {
    InitialStateMessage {
        selected_profile_id: Some(PROFILE.into()),
        profiles: Some(vec![Profile {
            id: PROFILE.into(),
            name: "Work".into(),
            ..Profile::default()
        }]),
        settings: Some(BTreeMap::new()),
        sessions: Some(sessions),
        seeds_total: Some(seeds.len() as i64),
        seeds: Some(seeds),
        ..InitialStateMessage::new()
    }
}

/// A daemon that answers every seed read, search, and page from `seeds`.
fn daemon(seeds: Vec<Seed>, sessions: Vec<Session>) -> Daemon {
    let daemon = Daemon::scripted().state(initial(seeds.clone(), sessions.clone()));
    attach_garden_handlers(&daemon, seeds, sessions, Vec::new());
    daemon
}

pub(super) fn attach_garden_handlers(
    daemon: &Daemon,
    seeds: Vec<Seed>,
    sessions: Vec<Session>,
    beds: Vec<GardenBed>,
) {
    let doc_seeds = seeds.clone();
    daemon.on("seed_document_get", move |r: &Request| {
        document_reply(r, doc_seeds.iter().find(|s| s.id == r["seed_id"]).cloned())
    });
    let page_seeds = seeds.clone();
    daemon.on("garden_seeds_page", move |r: &Request| {
        page_reply(r, &page_seeds)
    });
    daemon.on("garden_search", move |r: &Request| {
        search_reply(r, &seeds, &sessions, &beds)
    });
}

fn test_parent_of(s: &Seed) -> &str {
    s.edges
        .iter()
        .find(|e| e.kind == "part-of")
        .map_or("", |e| e.to.as_str())
}

fn test_root_of<'a>(seed: &'a Seed, seeds: &'a [Seed]) -> &'a Seed {
    let mut cur = seed;
    for _ in 0..16 {
        let p = test_parent_of(cur);
        if let Some(parent) = seeds.iter().find(|s| s.id == p) {
            cur = parent;
        } else {
            break;
        }
    }
    cur
}

pub(super) fn page_reply(request: &Request, seeds: &[Seed]) -> Value {
    let status = request["status"].as_str().unwrap_or("closed");
    let plot_id = request["plot_id"].as_str().unwrap_or("");
    let bed = request["bed"].as_str().unwrap_or("");
    let is_closed = |s: &Seed| matches!(s.status.as_str(), "harvested" | "withered");
    let matching: Vec<Seed> = seeds
        .iter()
        .filter(|s| {
            let parent = test_parent_of(s);
            let in_scope = if plot_id.is_empty() {
                parent.is_empty() || !seeds.iter().any(|p| p.id == parent)
            } else {
                parent == plot_id
            };
            if !in_scope {
                return false;
            }
            if status == "closed" && !is_closed(s) {
                return false;
            }
            match bed {
                "" => true,
                "automations" => s.automation_id.is_some(),
                "all" => s.automation_id.is_none(),
                "unassigned" => {
                    s.automation_id.is_none() && s.bed_id.as_deref().unwrap_or("").is_empty()
                }
                id => s.automation_id.is_none() && s.bed_id.as_deref() == Some(id),
            }
        })
        .cloned()
        .collect();
    let harvested = matching.iter().filter(|s| s.status == "harvested").count() as i64;
    let withered = matching.iter().filter(|s| s.status == "withered").count() as i64;
    let total = matching.len() as i64;
    message(GardenSeedsPageResultMessage {
        request_id: request["request_id"].as_str().unwrap().into(),
        success: true,
        seeds: matching,
        total,
        harvested,
        withered,
        ..GardenSeedsPageResultMessage::new()
    })
}

pub(super) fn search_reply(
    request: &Request,
    seeds: &[Seed],
    sessions: &[Session],
    beds: &[GardenBed],
) -> Value {
    let str_vec = |key: &str| -> Vec<String> {
        request[key]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|v| v.as_str().map(str::to_lowercase))
            .collect()
    };
    let terms = str_vec("terms");
    let is_vals = str_vec("is");
    let tenders = str_vec("tenders");
    let bed_tokens = str_vec("beds");
    let bed_scope = request["bed_scope"].as_str().unwrap_or("");
    let plot_id = request["plot_id"].as_str().unwrap_or("");
    let wide = request["wide"].as_bool().unwrap_or(false);
    let in_subtree = |seed: &Seed| -> bool {
        if plot_id.is_empty() {
            return true;
        }
        let mut cur = seed;
        for _ in 0..16 {
            let p = test_parent_of(cur);
            if p == plot_id {
                return true;
            }
            if let Some(parent) = seeds.iter().find(|s| s.id == p) {
                cur = parent;
            } else {
                break;
            }
        }
        false
    };
    let is_closed = |s: &Seed| matches!(s.status.as_str(), "harvested" | "withered");
    let tender_name = |s: &Seed| -> String {
        let Some(t) = &s.tender else {
            return String::new();
        };
        if let Some(sid) = t.session_id.as_deref()
            && let Some(sess) = sessions.iter().find(|x| x.id == sid)
        {
            return sess.label.to_lowercase();
        }
        t.name.to_lowercase()
    };
    let matches_bed = |s: &Seed| -> bool {
        let root = test_root_of(s, seeds);
        let auto = root.automation_id.is_some();
        let bed_id = root.bed_id.as_deref().unwrap_or("");
        let bed_rec = beds.iter().find(|b| b.id == bed_id);
        if !bed_tokens.is_empty() {
            return bed_tokens.iter().any(|want| match want.as_str() {
                "unassigned" | "none" => !auto && bed_id.is_empty(),
                "automations" | "auto" => auto,
                tok => {
                    !auto
                        && (bed_id.to_lowercase() == tok
                            || bed_rec.is_some_and(|b| {
                                b.name.to_lowercase().contains(tok)
                                    || b.slug.to_lowercase().contains(tok)
                            }))
                }
            });
        }
        match bed_scope {
            "" => true,
            "automations" => auto,
            "all" => !auto || terms.contains(&s.id.to_lowercase()),
            "unassigned" => !auto && bed_id.is_empty(),
            id => !auto && bed_id == id,
        }
    };
    let mut hidden_closed = 0i64;
    let mut outside = 0i64;
    let mut in_plot = 0i64;
    let mut ranked: Vec<(usize, GardenSearchHit)> = Vec::new();
    for s in seeds {
        if !matches_bed(s) {
            continue;
        }
        let tn = tender_name(s);
        if !tenders.is_empty() && !tenders.iter().any(|w| tn.contains(w.as_str())) {
            continue;
        }
        let id_l = s.id.to_lowercase();
        let title_l = s.title.to_lowercase();
        let body_l = s.body.to_lowercase();
        let pulse_l = s.pulse.as_deref().unwrap_or("").to_lowercase();
        if !terms.iter().all(|t| {
            id_l.contains(t.as_str())
                || title_l.contains(t.as_str())
                || tn.contains(t.as_str())
                || pulse_l.contains(t.as_str())
                || body_l.contains(t.as_str())
        }) {
            continue;
        }
        let sub = in_subtree(s);
        let in_scope = plot_id.is_empty() || wide || sub;
        if is_vals.is_empty() && is_closed(s) {
            if in_scope {
                hidden_closed += 1;
            }
            continue;
        }
        let lens_ok = if is_vals.is_empty() {
            !is_closed(s)
        } else {
            is_vals.iter().any(|v| match v.as_str() {
                "any" => true,
                "open" => !is_closed(s),
                "closed" => is_closed(s),
                "ready" => s.ready && !is_closed(s),
                "parked" => s.status == "parked",
                "waiting" => s.wait.as_ref().is_some_and(|w| w.ended.is_none()) && !is_closed(s),
                _ => false,
            })
        };
        if !lens_ok {
            continue;
        }
        if !plot_id.is_empty() && !wide && !sub {
            outside += 1;
            continue;
        }
        if !plot_id.is_empty() && wide && sub {
            in_plot += 1;
        }
        let all_id = !terms.is_empty() && terms.iter().all(|t| id_l.contains(t.as_str()));
        let all_title = !terms.is_empty() && terms.iter().all(|t| title_l.contains(t.as_str()));
        let all_tender = !terms.is_empty() && terms.iter().all(|t| tn.contains(t.as_str()));
        let tier = if all_id {
            0
        } else if all_title {
            1
        } else if all_tender {
            2
        } else {
            3
        };
        let snippet = (tier == 3 && !terms.is_empty()).then(|| {
            if !s.body.is_empty() && terms.iter().any(|t| body_l.contains(t.as_str())) {
                s.body.clone()
            } else {
                s.pulse.clone().unwrap_or_default()
            }
        });
        let plot_title = seeds
            .iter()
            .find(|p| p.id == test_parent_of(s))
            .map(|p| p.title.clone());
        ranked.push((
            tier,
            GardenSearchHit {
                seed: s.clone(),
                r#where: if all_id {
                    "id"
                } else if all_title {
                    "title"
                } else if all_tender {
                    "tender"
                } else {
                    "body"
                }
                .into(),
                id_hit: all_id,
                title_ranges: None,
                snippet: snippet.filter(|t| !t.is_empty()),
                snippet_ranges: None,
                plot_title,
            },
        ));
    }
    ranked.sort_by_key(|(tier, _)| *tier);
    let hits: Vec<GardenSearchHit> = ranked.into_iter().map(|(_, h)| h).collect();
    let total = hits.len() as i64;
    message(GardenSearchResultMessage {
        request_id: request["request_id"].as_str().unwrap().into(),
        success: true,
        hits,
        total,
        hidden_closed,
        outside,
        in_plot,
        ..GardenSearchResultMessage::new()
    })
}

pub(super) fn document_reply(request: &Request, seed: Option<Seed>) -> Value {
    message(SeedDocumentGetResultMessage {
        request_id: request["request_id"].as_str().unwrap().into(),
        success: seed.is_some(),
        error: seed
            .is_none()
            .then(|| format!("seed {} not found", request["seed_id"])),
        document: seed.map(|seed| SeedDocument {
            seed,
            ..SeedDocument::default()
        }),
        ..SeedDocumentGetResultMessage::new()
    })
}

/// A read's answer: `seed` with one log entry, `note`.
fn logged(request: &Request, seed: Seed, note: &str) -> Value {
    message(SeedDocumentGetResultMessage {
        request_id: request["request_id"].as_str().unwrap().into(),
        success: true,
        document: Some(SeedDocument {
            notes: vec![SeedNote {
                id: note.into(),
                seed_id: seed.id.clone(),
                kind: "note".into(),
                body: format!("{note} body"),
                author: ActorView {
                    name: "the user".into(),
                    r#ref: "user".into(),
                },
                created_at: "2026-11-13T09:00:00Z".into(),
                ..SeedNote::default()
            }],
            notes_total: 1,
            seed,
            ..SeedDocument::default()
        }),
        ..SeedDocumentGetResultMessage::new()
    })
}

fn open_garden(seeds: Vec<Seed>) -> World {
    open_garden_with(daemon(seeds, Vec::new()))
}

fn open_garden_with(daemon: Daemon) -> World {
    open_garden_sized(daemon, (960.0, 640.0))
}

/// The garden in a window wide enough to lay the walk out in two columns once expanded.
const TWO_COLUMNS: (f32, f32) = (1248.0, 800.0);
/// Wide enough for three.
const THREE_COLUMNS: (f32, f32) = (1520.0, 900.0);

pub(super) fn open_garden_sized(daemon: Daemon, size: (f32, f32)) -> World {
    let mut world = World::start_sized(daemon, size);
    world.gesture(|app| app.key(board()));
    world
}

/// Sends only the seeds of `garden` that changed.
fn push_change(world: &mut World, garden: &[Seed], changed: Vec<Seed>) {
    world.daemon.emit(GardenSeedsChangedMessage {
        profile_id: PROFILE.into(),
        order: garden.iter().map(|s| s.id.clone()).collect(),
        seeds: changed,
        total: garden.len() as i64,
        ..GardenSeedsChangedMessage::new()
    });
    world.settle();
}

fn push(world: &mut World, seeds: Vec<Seed>) {
    world.daemon.emit(GardenSeedsUpdatedMessage {
        profile_id: PROFILE.into(),
        total: seeds.len() as i64,
        seeds,
        ..GardenSeedsUpdatedMessage::new()
    });
    world.settle();
}

/// The garden's rows on screen, by title, in order.
fn rows(world: &World) -> Vec<String> {
    world
        .screen()
        .all(Target::role("button"))
        .into_iter()
        .chain(world.screen().all(Target::role("list-box-option")))
        .filter(|n| {
            n.key
                .as_deref()
                .is_some_and(|k| k.starts_with("garden.row."))
        })
        .filter_map(|n| n.name)
        .collect()
}

/// The words a row shows, beside its title.
fn row_words(world: &World, id: &str) -> Vec<String> {
    world
        .screen()
        .descendants(Target::key(format!("garden.row.{id}")))
        .into_iter()
        .filter_map(|n| n.name)
        .collect()
}

fn row_says(world: &World, id: &str, words: &str) -> bool {
    row_words(world, id).iter().any(|w| w.contains(words))
}

fn has_row(world: &World, title: &str) -> bool {
    rows(world).iter().any(|r| r == title)
}

pub(super) fn open_row(world: &mut World, title: &str) {
    let screen = world.screen();
    let key = screen
        .all(Target::role("button").name(title))
        .into_iter()
        .chain(screen.all(Target::role("list-box-option").name(title)))
        .find_map(|n| n.key.filter(|k| k.starts_with("garden.row.")))
        .unwrap_or_else(|| panic!("no garden row {title}:\n{}", world.screen()));
    world.gesture(|app| app.click(Target::key(key)));
}

fn click(world: &mut World, name: &str) {
    let target = Target::role("button").name(name);
    bring_into_view(world, &target);
    world.gesture(|app| app.click(target));
}

/// Wheels the garden's page until `target` is wholly in its view, as a person scrolls to what
/// they are about to press; a target outside the page stays where it is.
pub(super) fn bring_into_view(world: &mut World, target: &Target) {
    let Some([x, y, w, h]) = world.screen().bounds(Target::key("garden.viewport")) else {
        return;
    };
    let mut last = None;
    for _ in 0..40 {
        let Some([tx, top, _, height]) = world.screen().bounds(target.clone()) else {
            return;
        };
        if tx < x || tx > x + w || last == Some(top) {
            return;
        }
        last = Some(top);
        let dy = if top < y {
            60.0
        } else if top + height > y + h {
            -60.0
        } else {
            return;
        };
        let at = (x + w / 2.0, y + h / 2.0);
        world.gesture(|app| {
            app.runtime
                .wheel_event(rune::WheelEvent::new(0.0, dy).at(at.0, at.1))
        });
    }
}

fn heading(world: &World) -> Option<String> {
    world
        .screen()
        .find(Target::key("garden.head.title"))
        .and_then(|n| n.name)
}

fn trail(world: &World) -> Vec<String> {
    world
        .screen()
        .descendants(Target::key("garden.trail"))
        .into_iter()
        .filter(|n| n.role == "button")
        .filter_map(|n| n.name)
        .map(|n| {
            if n.starts_with("Show ") && n.ends_with(" more steps") {
                "…".to_owned()
            } else {
                n
            }
        })
        .collect()
}

fn shows(world: &World, words: &str) -> bool {
    world
        .screen()
        .all(Target::role("note"))
        .iter()
        .chain(world.screen().all(Target::role("status")).iter())
        .any(|n| n.name.as_deref().is_some_and(|name| name.contains(words)))
}

fn type_query(world: &mut World, query: &str) {
    world.gesture(|app| {
        app.click(Target::key("garden.search.field"));
        app.type_text(query);
    });
}

fn key(world: &mut World, key: Key) {
    key_with(world, key, Mods::default());
}

fn key_with(world: &mut World, key: Key, mods: Mods) {
    world.gesture(|app| app.key(KeyEvent { key, mods }));
}

fn focused(world: &World) -> Option<Node> {
    world.screen().focused()
}

fn active_answer(world: &World) -> Option<String> {
    let shown = world
        .screen()
        .all(Target::role("list-box-option"))
        .into_iter()
        .find(|n| n.is("selected"))
        .and_then(|n| n.name);
    assert_eq!(
        world.screen().active_option().and_then(|n| n.name),
        shown,
        "the search field names its active answer to a screen reader"
    );
    shown
}

/// The window landed its motion with no time passing, and goes to sleep once the timers it set
/// have run: a tooltip's delay under the resting pointer, a notice that leaves. The longest these
/// tests set ends 2 s in (measured).
fn sleeps_once_its_timers_run(world: &mut World) -> bool {
    if world.runtime().animating {
        return false;
    }
    world.advance(std::time::Duration::from_secs(3));
    world.runtime_is_at_rest()
}

fn board() -> KeyEvent {
    super::sidebar::chord(Action::BoardOpen)
}

fn focused_row(world: &World) -> Option<String> {
    focused(world)
        .filter(|n| {
            n.key
                .as_deref()
                .is_some_and(|k| k.starts_with("garden.row."))
        })
        .and_then(|n| n.name)
}

fn shown(world: &World) -> &'static str {
    let screen = world.screen();
    if screen
        .find(Target::role("dialog").name("The garden"))
        .is_some()
    {
        "full"
    } else if screen
        .find(Target::role("region").name("The garden"))
        .is_some()
    {
        "dock"
    } else {
        "closed"
    }
}

fn deep() -> Vec<Seed> {
    vec![
        plot("s-crown1", "the migration", ""),
        plot("s-mid111", "one panel", "s-crown1"),
        plot("s-inn111", "its header", "s-mid111"),
        plot("s-fou111", "the overflow menu", "s-inn111"),
        plot("s-fif111", "the fold threshold", "s-fou111"),
        part_of("s-fif111", "s-leaf11", "the actual work"),
        closed(
            part_of("s-crown1", "s-done11", "already shipped"),
            "harvested",
        ),
        seed("s-alone1", "unrelated work"),
    ]
}

#[test]
fn seeds_the_garden_from_initial_state_and_replaces_it_on_every_push() {
    let mut world = open_garden(vec![seed("s-aaa111", "already planted")]);
    assert_eq!(rows(&world), ["already planted"]);

    push(
        &mut world,
        vec![
            seed("s-bbb222", "just planted"),
            seed("s-aaa111", "already planted"),
        ],
    );

    assert_eq!(rows(&world), ["just planted", "already planted"]);
    assert!(world.runtime_is_at_rest());
}

#[test]
fn replaces_the_garden_on_a_profile_change_and_ignores_late_pushes_from_the_old_profile() {
    let mut world = open_garden(vec![seed("s-alpha1", "Default work")]);
    let side = |seeds: Vec<Seed>| InitialStateMessage {
        selected_profile_id: Some("side".into()),
        profiles: Some(vec![Profile {
            id: "side".into(),
            name: "Side".into(),
            ..Profile::default()
        }]),
        seeds_total: Some(seeds.len() as i64),
        seeds: Some(seeds),
        ..initial(Vec::new(), Vec::new())
    };
    let beta = with(seed("s-beta11", "Side work"), |s| {
        s.profile_id = "side".into()
    });
    world.daemon.answer_hello_with(side(vec![beta.clone()]));

    world.reconnect();
    assert_eq!(rows(&world), ["Side work"]);

    world.daemon.emit(GardenSeedsUpdatedMessage {
        profile_id: PROFILE.into(),
        seeds: vec![seed("s-alpha1", "Default work")],
        total: 1,
        ..GardenSeedsUpdatedMessage::new()
    });
    world.daemon.emit(GardenSeedsChangedMessage {
        profile_id: PROFILE.into(),
        order: vec!["s-alpha1".into()],
        seeds: vec![seed("s-alpha1", "Default work")],
        total: 1,
        ..GardenSeedsChangedMessage::new()
    });
    world.settle();
    assert_eq!(rows(&world), ["Side work"]);

    world.daemon.emit(GardenSeedsUpdatedMessage {
        profile_id: "side".into(),
        seeds: Vec::new(),
        total: 0,
        ..GardenSeedsUpdatedMessage::new()
    });
    world.settle();
    assert!(rows(&world).is_empty());
    assert!(world.runtime_is_at_rest());
}

#[test]
fn applies_a_change_onto_the_garden_it_holds_in_the_order_the_daemon_sends() {
    let older = seed("s-aaa111", "older seed");
    let newer = seed("s-bbb222", "newer seed");
    let mut world = open_garden(vec![newer.clone(), older.clone()]);

    world.daemon.emit(GardenSeedsChangedMessage {
        profile_id: PROFILE.into(),
        order: vec!["s-ccc333".into(), newer.id.clone(), older.id.clone()],
        seeds: vec![
            seed("s-ccc333", "just planted"),
            with(newer, |s| s.title = "newer seed, renamed".into()),
        ],
        total: 3,
        ..GardenSeedsChangedMessage::new()
    });
    world.settle();
    assert_eq!(
        rows(&world),
        ["just planted", "newer seed, renamed", "older seed"]
    );

    world.daemon.emit(GardenSeedsChangedMessage {
        profile_id: PROFILE.into(),
        order: vec!["s-ccc333".into(), older.id.clone()],
        seeds: vec![],
        total: 2,
        ..GardenSeedsChangedMessage::new()
    });
    world.settle();
    assert_eq!(rows(&world), ["just planted", "older seed"]);
    assert!(world.runtime_is_at_rest());
}

#[test]
fn one_changed_seed_rebuilds_only_its_row() {
    let seeds: Vec<Seed> = (0..20)
        .map(|i| seed(&format!("s-row{i:03}"), &format!("seed {i}")))
        .collect();
    let mut world = open_garden(seeds.clone());
    let before = attn_app::garden::rows_built();

    world.daemon.emit(GardenSeedsChangedMessage {
        profile_id: PROFILE.into(),
        order: seeds.iter().map(|s| s.id.clone()).collect(),
        seeds: vec![with(seeds[3].clone(), |s| s.status = "growing".into())],
        total: 20,
        ..GardenSeedsChangedMessage::new()
    });
    world.settle();

    assert_eq!(attn_app::garden::rows_built() - before, 1);
    assert_eq!(
        world
            .screen()
            .get(Target::key("garden.row.s-row003"))
            .value
            .as_deref(),
        Some("growing")
    );
    assert!(world.runtime_is_at_rest());
}

#[test]
fn reads_a_garden_less_daemon_as_an_empty_garden() {
    let mut world = open_garden(vec![seed("s-aaa111", "already planted")]);
    world
        .daemon
        .answer_hello_with(initial(Vec::new(), Vec::new()));

    world.reconnect();

    assert!(rows(&world).is_empty());
    assert!(shows(&world, "The garden is empty"));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn shows_exact_closed_counts_without_a_cap_banner_and_pages_older_closed_seeds() {
    let mut world = open_garden(Vec::new());
    let page1: Vec<Seed> = (0..30)
        .map(|i| {
            closed(
                seed(&format!("s-ar{i:04}"), &format!("archived item {i:02}")),
                "harvested",
            )
        })
        .collect();
    let page2 = vec![closed(seed("s-ar0099", "archived older"), "withered")];
    let attempts = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let (p1, p2, seen_attempts) = (page1.clone(), page2.clone(), attempts.clone());
    world.daemon.on("garden_seeds_page", move |r: &Request| {
        let before = r["before"].as_str();
        match before {
            None => message(GardenSeedsPageResultMessage {
                request_id: r["request_id"].as_str().unwrap().into(),
                success: true,
                seeds: p1.clone(),
                next_before: Some("2026-11-12T00:00:00Z|s-ar0029".into()),
                total: 1420,
                harvested: 1400,
                withered: 20,
                ..GardenSeedsPageResultMessage::new()
            }),
            Some("2026-11-12T00:00:00Z|s-ar0029") => {
                if seen_attempts.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0 {
                    message(GardenSeedsPageResultMessage {
                        request_id: r["request_id"].as_str().unwrap().into(),
                        success: false,
                        error: Some("temporary page error".into()),
                        ..GardenSeedsPageResultMessage::new()
                    })
                } else {
                    message(GardenSeedsPageResultMessage {
                        request_id: r["request_id"].as_str().unwrap().into(),
                        success: true,
                        seeds: p2.clone(),
                        next_before: None,
                        total: 1420,
                        harvested: 1400,
                        withered: 20,
                        ..GardenSeedsPageResultMessage::new()
                    })
                }
            }
            _ => message(GardenSeedsPageResultMessage {
                request_id: r["request_id"].as_str().unwrap().into(),
                success: true,
                ..GardenSeedsPageResultMessage::new()
            }),
        }
    });

    world.daemon.emit(GardenSeedsUpdatedMessage {
        profile_id: PROFILE.into(),
        seeds: vec![seed("s-bbb222", "the newest one")],
        total: 1421,
        closed_counts: Some(GardenClosedCounts {
            all: GardenClosedTally {
                harvested: 1400,
                withered: 20,
            },
            unassigned: GardenClosedTally {
                harvested: 1400,
                withered: 20,
            },
            ..GardenClosedCounts::default()
        }),
        ..GardenSeedsUpdatedMessage::new()
    });
    world.settle();
    assert!(!shows(&world, "The garden holds"));
    assert!(
        world
            .screen()
            .find(Target::role("button").name("1420 closed"))
            .is_some()
    );
    assert!(world.daemon.sent_of("garden_seeds_page").is_empty());

    click(&mut world, "1420 closed");
    assert!(has_row(&world, "the newest one"));
    assert!(has_row(&world, "archived item 00"));
    assert!(world.screen().find(Target::key("garden.more")).is_some());
    let pages = world.daemon.sent_of("garden_seeds_page");
    assert_eq!(pages.len(), 1);
    assert!(pages[0].get("before").is_none());
    assert!(world.runtime_is_at_rest());

    bring_into_view(&mut world, &Target::key("garden.more"));
    assert!(
        world
            .screen()
            .find(Target::key("garden.more.retry"))
            .is_some()
    );
    assert!(world.runtime_is_at_rest());

    bring_into_view(&mut world, &Target::key("garden.more.retry"));
    world.gesture(|app| app.click(Target::key("garden.more.retry")));
    let pages = world.daemon.sent_of("garden_seeds_page");
    assert_eq!(pages.len(), 3);
    assert_eq!(pages[1]["before"], "2026-11-12T00:00:00Z|s-ar0029");
    assert_eq!(pages[2]["before"], "2026-11-12T00:00:00Z|s-ar0029");
    assert!(world.screen().find(Target::key("garden.more")).is_none());
    assert!(world.runtime_is_at_rest());
}

#[test]
fn plot_scoped_closed_paging_uses_plot_progress_count_and_recovers_from_error() {
    let parent = with(plot("s-plt001", "Release train", ""), |s| {
        s.plot_progress = Some(SeedPlotProgress {
            total: 5,
            done: 3,
            withered: 1,
            growing: 0,
            parked: 0,
            ready: 1,
            blocked: 0,
            checks: None,
        });
    });
    let open_child = part_of("s-plt001", "s-okid01", "Final verification");
    let archived_child = closed(part_of("s-plt001", "s-ckid01", "Shipped step"), "harvested");
    let mut world = open_garden(vec![parent.clone(), open_child]);
    let failed_once = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let (flag, child) = (failed_once.clone(), archived_child.clone());
    world.daemon.on("garden_seeds_page", move |r: &Request| {
        if !flag.swap(true, std::sync::atomic::Ordering::SeqCst) {
            return message(GardenSeedsPageResultMessage {
                request_id: r["request_id"].as_str().unwrap().into(),
                success: false,
                error: Some("plot page unavailable".into()),
                ..GardenSeedsPageResultMessage::new()
            });
        }
        message(GardenSeedsPageResultMessage {
            request_id: r["request_id"].as_str().unwrap().into(),
            success: true,
            seeds: vec![child.clone()],
            total: 4,
            harvested: 3,
            withered: 1,
            ..GardenSeedsPageResultMessage::new()
        })
    });

    open_row(&mut world, "Release train");
    assert!(
        world
            .screen()
            .find(Target::role("button").name("4 closed"))
            .is_some()
    );
    click(&mut world, "4 closed");
    assert!(
        world
            .screen()
            .find(Target::key("garden.more.retry"))
            .is_some()
    );
    assert!(world.runtime_is_at_rest());

    world.gesture(|app| app.click(Target::key("garden.more.retry")));
    assert!(has_row(&world, "Final verification"));
    assert!(has_row(&world, "Shipped step"));
    let pages = world.daemon.sent_of("garden_seeds_page");
    assert_eq!(pages.len(), 2);
    assert_eq!(pages[0]["plot_id"], "s-plt001");
    assert_eq!(pages[1]["plot_id"], "s-plt001");
    assert!(pages[1].get("before").is_none());
    assert!(world.runtime_is_at_rest());
}

#[test]
fn opens_on_crowns_and_loose_seeds_keeping_plot_children_inside_their_plot() {
    let mut seeds = deep();
    seeds.push(part_of("s-gone99", "s-orph11", "crown got capped away"));
    let world = open_garden(seeds);

    let shown = rows(&world);
    assert!(shown.contains(&"the migration".to_owned()));
    assert!(shown.contains(&"unrelated work".to_owned()));
    assert!(shown.contains(&"crown got capped away".to_owned()));
    assert!(!shown.contains(&"one panel".to_owned()));
    assert!(!shown.contains(&"already shipped".to_owned()));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn counts_a_plot_on_its_row_and_spells_it_out_on_its_page() {
    let progressing = with(plot("s-crown1", "ship the thing", ""), |s| {
        s.plot_progress = Some(SeedPlotProgress {
            total: 3,
            done: 1,
            growing: 1,
            ready: 1,
            ..SeedPlotProgress::default()
        })
    });
    let mut world = open_garden(vec![progressing, seed("s-alone1", "unrelated work")]);
    assert!(row_says(&world, "s-crown1", "1/3"));
    assert!(!row_says(&world, "s-alone1", "/"));
    assert!(!shows(&world, "1/3 done"));

    open_row(&mut world, "ship the thing");

    assert!(shows(&world, "1/3 done · 1 growing · 1 ready"));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn drills_into_a_plot_keeps_its_closed_seeds_behind_a_toggle_and_climbs_back_out() {
    let mut world = open_garden(deep());

    open_row(&mut world, "the migration");
    assert!(has_row(&world, "one panel"));
    assert!(!has_row(&world, "unrelated work"));
    assert!(!has_row(&world, "already shipped"));
    click(&mut world, "1 closed");
    assert!(has_row(&world, "already shipped"));

    click(&mut world, "Garden");

    assert!(has_row(&world, "unrelated work"));
    assert!(world.runtime_is_at_rest());
}

/// Two harvested plots, one with an open follow-up two levels down, and one open loose seed.
fn shipped() -> Vec<Seed> {
    vec![
        tallied(
            closed(plot("s-ship11", "shipped plot", ""), "harvested"),
            1,
            1,
            1,
        ),
        tallied(
            closed(plot("s-part11", "shipped part", "s-ship11"), "harvested"),
            0,
            0,
            1,
        ),
        part_of("s-part11", "s-next11", "open follow-up"),
        closed(part_of("s-ship11", "s-drop11", "dropped idea"), "withered"),
        tallied(
            closed(plot("s-over11", "finished plot", ""), "harvested"),
            1,
            0,
            0,
        ),
        closed(
            part_of("s-over11", "s-last11", "finished work"),
            "harvested",
        ),
        seed("s-alone1", "unrelated work"),
    ]
}

/// The seeds the daemon resends when the last open follow-up in `shipped` is harvested: it and
/// the plots above it.
fn last_follow_up_harvested() -> Vec<Seed> {
    shipped()
        .into_iter()
        .filter_map(|s| match s.id.as_str() {
            "s-ship11" => Some(tallied(s, 2, 1, 0)),
            "s-part11" => Some(tallied(s, 1, 0, 0)),
            "s-next11" => Some(closed(s, "harvested")),
            _ => None,
        })
        .collect()
}

#[test]
fn lists_a_closed_plot_while_work_below_it_is_open_and_hides_it_once_that_closes() {
    let mut world = open_garden(shipped());
    assert_eq!(rows(&world), ["shipped plot", "unrelated work"]);
    let row = world.screen().get(Target::key("garden.row.s-ship11"));
    assert_eq!(row.value.as_deref(), Some("harvested"));

    open_row(&mut world, "shipped plot");
    assert_eq!(rows(&world), ["shipped part"]);
    open_row(&mut world, "shipped part");
    assert_eq!(rows(&world), ["open follow-up"]);

    click(&mut world, "Garden");
    push_change(&mut world, &shipped(), last_follow_up_harvested());
    assert_eq!(rows(&world), ["unrelated work"]);
    assert!(world.runtime_is_at_rest());
}

#[test]
fn counts_behind_the_closed_toggle_only_the_closed_seeds_the_list_leaves_out() {
    let mut world = open_garden(shipped());

    click(&mut world, "1 closed");
    assert_eq!(
        rows(&world),
        ["shipped plot", "finished plot", "unrelated work"]
    );

    click(&mut world, "hide 1 closed");
    assert_eq!(rows(&world), ["shipped plot", "unrelated work"]);
    assert!(world.runtime_is_at_rest());
}

#[test]
fn keeps_a_status_filter_to_the_seeds_that_hold_the_status() {
    let mut world = open_garden(shipped());

    type_query(&mut world, "is:open");
    assert_eq!(rows(&world), ["unrelated work"]);

    let mut world = open_garden(shipped());
    type_query(&mut world, "is:closed");
    assert_eq!(rows(&world), ["shipped plot", "finished plot"]);
    assert!(world.runtime_is_at_rest());
}

#[test]
fn walks_through_a_closed_plot_to_its_open_follow_up_in_the_window() {
    let mut world = open_garden_sized(daemon(shipped(), Vec::new()), TWO_COLUMNS);
    click(&mut world, "Expand the garden");
    assert_eq!(rows(&world), ["shipped plot", "unrelated work"]);

    open_row(&mut world, "shipped plot");
    assert!(has_row(&world, "shipped part"));
    assert!(!has_row(&world, "dropped idea"));

    open_row(&mut world, "shipped part");
    open_row(&mut world, "open follow-up");
    assert_eq!(heading(&world).as_deref(), Some("open follow-up"));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn walks_a_plot_inside_a_plot_and_climbs_several_levels_at_once() {
    let mut world = open_garden(deep());

    open_row(&mut world, "the migration");
    open_row(&mut world, "one panel");
    assert_eq!(heading(&world).as_deref(), Some("one panel"));
    assert!(has_row(&world, "its header"));
    assert_eq!(trail(&world), ["Garden", "the migration"]);

    click(&mut world, "Garden");

    assert!(has_row(&world, "the migration"));
    assert_eq!(heading(&world), None);
    assert!(world.runtime_is_at_rest());
}

#[test]
fn climbs_out_on_its_own_when_the_plot_it_is_inside_disappears() {
    let mut world = open_garden(deep());
    open_row(&mut world, "the migration");

    let remaining = vec![seed("s-alone1", "unrelated work")];
    let doc_remaining = remaining.clone();
    world.daemon.on("seed_document_get", move |r: &Request| {
        document_reply(
            r,
            doc_remaining.iter().find(|s| s.id == r["seed_id"]).cloned(),
        )
    });
    push(&mut world, remaining);

    assert_eq!(heading(&world), None);
    assert!(has_row(&world, "unrelated work"));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn stays_on_a_seed_page_when_a_harvest_removes_it_from_the_live_push() {
    let open = seed("s-live01", "shipped work");
    let done = with(closed(open.clone(), "harvested"), |s| {
        s.reason = Some("merged on main".into());
        s.body = "Full archived plan.".into();
    });
    let mut world = open_garden(vec![open, seed("s-stay01", "still open")]);
    open_row(&mut world, "shipped work");

    let doc_done = done.clone();
    world.daemon.on("seed_document_get", move |r: &Request| {
        let found = (r["seed_id"] == "s-live01").then(|| doc_done.clone());
        document_reply(r, found)
    });
    push(&mut world, vec![seed("s-stay01", "still open")]);

    assert_eq!(heading(&world).as_deref(), Some("shipped work"));
    assert!(shows(&world, "merged on main"));
    assert!(
        world
            .screen()
            .descendants(Target::role("document").name("Plan"))
            .iter()
            .any(|n| n.name.as_deref() == Some("Full archived plan."))
    );
    assert!(world.runtime_is_at_rest());
}

#[test]
fn crosses_from_one_plot_into_a_related_one() {
    let linked = with(
        part_of("s-crown1", "s-child3", "holds the next plot up"),
        |s| s.edges.push(edge("blocks", "s-crown2")),
    );
    let mut world = open_garden(vec![
        plot("s-crown1", "the migration", ""),
        linked,
        plot("s-crown2", "the next plot", ""),
        seed("s-alone1", "unrelated work"),
    ]);

    open_row(&mut world, "the migration");
    open_row(&mut world, "holds the next plot up");
    click(&mut world, "the next plot");

    assert_eq!(heading(&world).as_deref(), Some("the next plot"));
    assert_eq!(
        trail(&world),
        ["Garden", "the migration", "holds the next plot up"]
    );
    assert!(world.runtime_is_at_rest());
}

#[test]
fn names_the_way_in_when_the_garden_is_empty_and_the_way_into_an_empty_plot() {
    let mut world = open_garden(Vec::new());
    assert!(shows(
        &world,
        "The garden is empty. attn seed plant \"what this is\" puts something in it."
    ));

    let empty = with(plot("s-crown9", "nothing in it yet", ""), |s| {
        s.plot_progress = Some(SeedPlotProgress::default())
    });
    push(&mut world, vec![empty]);
    open_row(&mut world, "nothing in it yet");

    assert!(shows(
        &world,
        "Nothing planted in this plot yet. attn seed plant \"what this is\" --part-of s-crown9 puts something in it."
    ));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn opens_a_seed_to_its_own_page_and_the_trail_is_the_way_back() {
    let body = with(seed("s-body11", "has a body"), |s| {
        s.body = "the plan itself".into()
    });
    let mut world = open_garden(vec![body, seed("s-alone1", "unrelated work")]);

    open_row(&mut world, "has a body");
    assert_eq!(heading(&world).as_deref(), Some("has a body"));
    assert!(
        world
            .screen()
            .descendants(Target::role("document").name("Plan"))
            .iter()
            .any(|n| n.name.as_deref() == Some("the plan itself"))
    );
    assert!(!has_row(&world, "unrelated work"));

    click(&mut world, "Garden");
    assert!(has_row(&world, "unrelated work"));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn opens_a_found_seed_under_the_whole_part_of_path_from_the_garden_root() {
    let mut world = open_garden(deep());
    type_query(&mut world, "actual work");

    open_row(&mut world, "the actual work");

    assert_eq!(heading(&world).as_deref(), Some("the actual work"));
    assert_eq!(
        trail(&world),
        ["Garden", "…", "the overflow menu", "the fold threshold"]
    );
    assert!(world.runtime_is_at_rest());
}

#[test]
fn opens_a_found_seed_whose_parent_the_push_left_out_as_a_root_of_its_own() {
    let mut world = open_garden(vec![
        part_of("s-missed", "s-leaf11", "the actual work"),
        seed("s-alone1", "unrelated work"),
    ]);
    type_query(&mut world, "actual work");

    open_row(&mut world, "the actual work");

    assert_eq!(heading(&world).as_deref(), Some("the actual work"));
    assert_eq!(trail(&world), ["Garden"]);
    assert!(world.runtime_is_at_rest());
}

#[test]
fn stacks_in_the_dock_and_lays_the_walk_out_in_columns_in_the_window() {
    let mut world = open_garden_sized(daemon(deep(), Vec::new()), TWO_COLUMNS);
    open_row(&mut world, "the migration");
    open_row(&mut world, "one panel");
    assert!(has_row(&world, "its header"));
    assert!(!has_row(&world, "one panel"));

    click(&mut world, "Expand the garden");
    assert_eq!(heading(&world).as_deref(), Some("one panel"));
    assert!(has_row(&world, "one panel"));
    assert!(has_row(&world, "its header"));

    click(&mut world, "Return the garden to the dock");
    assert_eq!(heading(&world).as_deref(), Some("one panel"));
    assert!(!has_row(&world, "one panel"));
    assert!(has_row(&world, "its header"));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn draws_the_trailing_levels_the_width_holds_and_names_only_the_ancestors_no_column_shows() {
    let mut world = open_garden_sized(daemon(deep(), Vec::new()), TWO_COLUMNS);
    click(&mut world, "Expand the garden");
    open_row(&mut world, "the migration");
    assert!(has_row(&world, "unrelated work"));
    assert!(has_row(&world, "one panel"));

    open_row(&mut world, "one panel");
    assert!(!has_row(&world, "unrelated work"));
    assert!(has_row(&world, "its header"));
    assert_eq!(trail(&world), ["Garden", "the migration"]);
    assert!(world.runtime_is_at_rest());
}

#[test]
fn keeps_the_closed_lens_across_a_walk_that_leaves_the_column_behind() {
    let mut world = open_garden_sized(daemon(deep(), Vec::new()), TWO_COLUMNS);
    click(&mut world, "Expand the garden");
    open_row(&mut world, "the migration");
    click(&mut world, "1 closed");
    assert!(has_row(&world, "already shipped"));

    open_row(&mut world, "one panel");
    open_row(&mut world, "its header");
    assert!(!has_row(&world, "already shipped"));

    click(&mut world, "the migration");

    assert!(has_row(&world, "already shipped"));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn shows_a_third_level_once_there_is_room_for_it() {
    let mut world = open_garden_sized(daemon(deep(), Vec::new()), THREE_COLUMNS);
    click(&mut world, "Expand the garden");
    open_row(&mut world, "the migration");
    open_row(&mut world, "one panel");
    assert!(has_row(&world, "unrelated work"));
    assert_eq!(trail(&world), ["Garden"]);

    open_row(&mut world, "its header");
    assert!(!has_row(&world, "unrelated work"));
    assert_eq!(trail(&world), ["Garden", "the migration"]);
    assert!(world.runtime_is_at_rest());
}

#[test]
fn folds_the_trail_once_it_outruns_three_steps_and_opens_it_again() {
    let mut world = open_garden_sized(daemon(deep(), Vec::new()), TWO_COLUMNS);
    click(&mut world, "Expand the garden");
    for title in [
        "the migration",
        "one panel",
        "its header",
        "the overflow menu",
        "the fold threshold",
    ] {
        open_row(&mut world, title);
    }
    assert_eq!(
        trail(&world),
        ["Garden", "…", "its header", "the overflow menu"]
    );

    click(&mut world, "Show 2 more steps");

    assert_eq!(
        trail(&world),
        [
            "Garden",
            "the migration",
            "one panel",
            "its header",
            "the overflow menu"
        ]
    );
    assert!(world.runtime_is_at_rest());
}

#[test]
fn switches_siblings_when_a_row_in_an_earlier_column_is_clicked() {
    let mut seeds = deep();
    seeds.push(plot("s-mid222", "another panel", "s-crown1"));
    let mut world = open_garden_sized(daemon(seeds, Vec::new()), THREE_COLUMNS);
    click(&mut world, "Expand the garden");
    open_row(&mut world, "the migration");
    open_row(&mut world, "one panel");

    open_row(&mut world, "another panel");

    assert_eq!(heading(&world).as_deref(), Some("another panel"));
    assert_eq!(trail(&world), ["Garden"]);
    assert!(world.runtime_is_at_rest());
}

#[test]
fn hands_escape_to_the_frame_without_climbing_the_walk_or_clearing_the_question() {
    let mut world = open_garden(deep());
    open_row(&mut world, "the migration");
    open_row(&mut world, "one panel");
    type_query(&mut world, "header");

    key(&mut world, Key::Escape);
    assert_eq!(shown(&world), "closed");

    world.gesture(|app| app.key(board()));
    assert_eq!(
        world
            .screen()
            .get(Target::key("garden.search.field"))
            .value
            .as_deref(),
        Some("header")
    );
    world.gesture(|app| {
        app.click(Target::key("garden.search.field"));
        app.press("mod+a");
        app.key(KeyEvent {
            key: Key::Backspace,
            mods: Mods::default(),
        });
    });
    assert_eq!(heading(&world).as_deref(), Some("one panel"));

    key(&mut world, Key::Escape);
    assert_eq!(shown(&world), "closed");
    assert!(world.runtime_is_at_rest());
}

#[test]
fn reopens_in_the_frame_the_user_last_chose_however_it_was_closed() {
    let mut world = open_garden(vec![seed("s-alone1", "unrelated work")]);
    assert_eq!(shown(&world), "dock");
    world.gesture(|app| app.key(board()));
    assert_eq!(shown(&world), "full");

    key(&mut world, Key::Escape);
    assert_eq!(shown(&world), "closed");
    world.gesture(|app| app.key(board()));
    assert_eq!(shown(&world), "full");

    click(&mut world, "Return the garden to the dock");
    click(&mut world, "Close");
    assert_eq!(shown(&world), "closed");
    world.gesture(|app| app.key(board()));
    assert_eq!(shown(&world), "dock");
    assert!(world.runtime_is_at_rest());
}

#[test]
fn holds_the_window_as_a_modal_only_once_expanded_and_offers_the_board_only_there() {
    let mut world = open_garden(vec![seed("s-alone1", "unrelated work")]);
    assert!(
        world
            .screen()
            .find(Target::role("group").name("Garden view"))
            .is_none()
    );

    assert!(
        !world
            .screen()
            .get(Target::role("region").name("The garden"))
            .is("modal")
    );

    click(&mut world, "Expand the garden");

    assert_eq!(shown(&world), "full");
    assert!(
        world
            .screen()
            .get(Target::role("dialog").name("The garden"))
            .is("modal")
    );
    assert!(
        world
            .screen()
            .find(Target::role("group").name("Garden view"))
            .is_some()
    );
    assert!(world.runtime_is_at_rest());
}

#[test]
fn opens_and_closes_from_the_title_bar_icon_without_turning_a_close_into_a_frame_change() {
    let mut world = open_garden(vec![seed("s-alone1", "unrelated work")]);
    world.gesture(|app| app.key(board()));
    key(&mut world, Key::Escape);

    click(&mut world, "Show the garden");
    assert_eq!(shown(&world), "full");

    click(&mut world, "Return the garden to the dock");
    click(&mut world, "Hide the garden");
    assert_eq!(shown(&world), "closed");

    click(&mut world, "Show the garden");
    assert_eq!(shown(&world), "dock");
    assert!(world.runtime_is_at_rest());
}

#[test]
fn opens_the_garden_from_the_palette() {
    let mut world = World::start(super::palette::daemon(
        initial(vec![seed("s-alone1", "unrelated work")], Vec::new()),
        Vec::new(),
    ));

    world.gesture(|app| {
        app.key(super::sidebar::chord(Action::UiCommandPalette));
        app.type_text("Open the garden");
    });
    key(&mut world, Key::Enter);

    assert_eq!(shown(&world), "dock");
    assert!(world.runtime_is_at_rest());
}

#[test]
fn walks_the_rows_of_the_place_it_is_in_and_climbs_back_out() {
    let mut world = open_garden(deep());
    open_row(&mut world, "the migration");

    key(&mut world, Key::Down);
    assert_eq!(focused_row(&world).as_deref(), Some("one panel"));
    key(&mut world, Key::Left);

    assert_eq!(heading(&world), None);
    assert_eq!(focused_row(&world).as_deref(), Some("the migration"));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn walks_a_column_drills_right_and_climbs_left() {
    let mut world = open_garden_sized(daemon(deep(), Vec::new()), TWO_COLUMNS);
    click(&mut world, "Expand the garden");
    open_row(&mut world, "the migration");
    world.gesture(|app| app.click(Target::key("garden.row.s-mid111")));
    key(&mut world, Key::Left);
    assert_eq!(heading(&world).as_deref(), Some("the migration"));
    assert_eq!(focused_row(&world).as_deref(), Some("one panel"));

    key(&mut world, Key::Right);
    assert_eq!(heading(&world).as_deref(), Some("one panel"));

    key(&mut world, Key::Left);
    key(&mut world, Key::Up);
    assert_eq!(focused_row(&world).as_deref(), Some("one panel"));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn leaves_the_arrows_to_the_search_field_while_it_has_answers_to_walk() {
    let mut world = open_garden(vec![
        seed("s-one001", "socket one"),
        seed("s-two002", "socket two"),
    ]);
    type_query(&mut world, "socket");

    key(&mut world, Key::Down);

    let field = focused(&world).and_then(|n| n.key);
    assert_eq!(field.as_deref(), Some("garden.search.field"));
    assert_eq!(active_answer(&world).as_deref(), Some("socket two"));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn hands_the_arrows_back_to_the_walk_when_the_field_has_no_answers_to_walk() {
    let mut world = open_garden(vec![seed("s-one001", "socket one")]);
    world.gesture(|app| app.click(Target::key("garden.search.field")));

    key(&mut world, Key::Down);

    assert_eq!(focused_row(&world).as_deref(), Some("socket one"));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn returns_to_the_search_field_from_anywhere_in_the_panel() {
    let mut world = open_garden(vec![seed("s-one001", "socket one")]);
    world.gesture(|app| app.click(Target::key("garden.search.field")));
    key(&mut world, Key::Down);
    assert_eq!(focused_row(&world).as_deref(), Some("socket one"));

    world.gesture(|app| app.type_text("/"));

    let field = focused(&world).and_then(|n| n.key);
    assert_eq!(field.as_deref(), Some("garden.search.field"));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn flattens_the_garden_into_the_answer_out_of_every_plot_at_once() {
    let mut world = open_garden(deep());

    type_query(&mut world, "the");

    let found = rows(&world);
    assert!(found.contains(&"the actual work".to_owned()));
    assert!(found.contains(&"the migration".to_owned()));
    assert!(!found.contains(&"already shipped".to_owned()));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn shows_the_line_of_body_that_answered_the_query() {
    let mut world = open_garden(vec![with(seed("s-body01", "nothing here"), |s| {
        s.body = "a passing mention of the beacon".into()
    })]);

    type_query(&mut world, "beacon");

    assert!(
        world
            .screen()
            .descendants(Target::key("garden.row.s-body01"))
            .iter()
            .any(|n| n.name.as_deref() == Some("a passing mention of the beacon"))
    );
    assert!(world.runtime_is_at_rest());
}

#[test]
fn follows_a_tender_session_to_its_new_label() {
    let tended = with(seed("s-tend01", "tended work"), |s| {
        s.tender = Some(PartyView {
            name: "old name".into(),
            r#ref: "session:sess-1".into(),
            session_id: Some("sess-1".into()),
        });
        s.claimed = true;
        s.status = "growing".into();
    });
    let mut world = open_garden_with(daemon(
        vec![tended.clone()],
        vec![session("sess-1", "builder")],
    ));
    type_query(&mut world, "tender:builder");
    assert_eq!(rows(&world), ["tended work"]);

    let renamed = session("sess-1", "reviewer");
    let search_seeds = vec![tended];
    let search_sessions = vec![renamed.clone()];
    world.daemon.on("garden_search", move |r: &Request| {
        search_reply(r, &search_seeds, &search_sessions, &[])
    });
    world.daemon.emit(SessionStateChangedMessage {
        session: renamed,
        ..SessionStateChangedMessage::new()
    });
    world.settle();

    assert!(rows(&world).is_empty());
    type_query(&mut world, "");
    world.gesture(|app| {
        app.press("mod+a");
        app.type_text("tender:reviewer");
    });
    assert_eq!(rows(&world), ["tended work"]);
    assert!(world.runtime_is_at_rest());
}

#[test]
fn names_a_filter_it_does_not_have_rather_than_answering_with_an_empty_list() {
    let mut world = open_garden(vec![seed("s-one001", "socket one")]);

    type_query(&mut world, "is:done ");

    assert!(shows(&world, "no filter called is:done"));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn offers_the_values_of_an_operator_being_typed_and_puts_one_into_the_query() {
    let mut world = open_garden(vec![seed("s-one001", "socket one")]);
    type_query(&mut world, "socket is:");

    click(&mut world, "ready");

    assert_eq!(
        world
            .screen()
            .get(Target::key("garden.search.field"))
            .value
            .as_deref(),
        Some("socket is:ready ")
    );
    assert!(world.runtime_is_at_rest());
}

#[test]
fn names_the_query_and_the_scope_when_nothing_matches_and_clears_it_on_request() {
    let mut world = open_garden(vec![seed("s-one001", "socket one")]);
    type_query(&mut world, "beacon");
    assert!(shows(&world, "Nothing in the garden matches beacon."));

    click(&mut world, "Clear the search");

    assert_eq!(rows(&world), ["socket one"]);
    assert!(world.runtime_is_at_rest());
}

#[test]
fn counts_what_a_search_is_hiding_and_takes_it_back_when_asked() {
    let mut world = open_garden(deep());
    type_query(&mut world, "shipped");
    assert!(rows(&world).is_empty());

    click(&mut world, "Include closed seeds 1");

    assert_eq!(rows(&world), ["already shipped"]);
    assert!(world.runtime_is_at_rest());
}

#[test]
fn searches_the_plot_it_stands_in_and_widens_with_one_key() {
    let mut world = open_garden(deep());
    open_row(&mut world, "the migration");
    type_query(&mut world, "work");
    assert_eq!(rows(&world), ["the actual work"]);
    assert!(
        world
            .screen()
            .find(Target::role("button").name("+1 in the whole garden"))
            .is_some()
    );

    key_with(
        &mut world,
        Key::Enter,
        Mods {
            alt: true,
            ..Mods::default()
        },
    );
    assert_eq!(rows(&world).len(), 2);
    assert!(has_row(&world, "unrelated work"));
    assert_eq!(trail(&world), ["Garden"]);

    key_with(
        &mut world,
        Key::Enter,
        Mods {
            alt: true,
            ..Mods::default()
        },
    );
    assert_eq!(rows(&world), ["the actual work"]);
    assert!(world.runtime_is_at_rest());
}

#[test]
fn walks_the_answers_with_the_arrows_without_wrapping_past_the_ends() {
    let mut world = open_garden(vec![
        seed("s-one001", "socket one"),
        seed("s-two002", "socket two"),
    ]);
    type_query(&mut world, "socket");
    key(&mut world, Key::Up);
    assert_eq!(active_answer(&world).as_deref(), Some("socket one"));
    key(&mut world, Key::Down);
    key(&mut world, Key::Down);
    assert_eq!(active_answer(&world).as_deref(), Some("socket two"));
    key(&mut world, Key::Enter);

    assert_eq!(heading(&world).as_deref(), Some("socket two"));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn says_how_many_open_seeds_block_a_seed_and_nothing_once_its_blocker_closes() {
    let blocker = with(seed("s-blok01", "the blocker"), |s| {
        s.edges.push(edge("blocks", "s-held01"))
    });
    let mut world = open_garden(vec![
        blocker.clone(),
        seed("s-held01", "the held one"),
        seed("s-free01", "the free one"),
    ]);
    assert!(row_says(&world, "s-held01", "blocked by 1"));
    assert!(!row_says(&world, "s-free01", "blocked by"));

    push(
        &mut world,
        vec![
            closed(blocker, "harvested"),
            seed("s-held01", "the held one"),
            seed("s-free01", "the free one"),
        ],
    );

    assert!(!row_says(&world, "s-held01", "blocked by"));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn lists_an_opened_seeds_edges_in_both_directions() {
    let blocker = with(seed("s-blok01", "the blocker"), |s| {
        s.edges.push(edge("blocks", "s-held01"))
    });
    let mut world = open_garden(vec![
        blocker,
        part_of("s-crown1", "s-held01", "the held one"),
        plot("s-crown1", "the crown", ""),
    ]);
    open_row(&mut world, "the crown");

    open_row(&mut world, "the held one");

    let related = |label: &str, id: &str| {
        world
            .screen()
            .find(Target::key(format!("garden.related.{label}.{id}")))
            .and_then(|n| n.name)
    };
    assert_eq!(related("part of", "s-crown1").as_deref(), Some("the crown"));
    assert_eq!(
        related("blocked by", "s-blok01").as_deref(),
        Some("the blocker")
    );
    assert!(world.runtime_is_at_rest());
}

#[test]
fn says_what_an_armed_row_waits_on_where_a_parked_row_says_parked() {
    let condition = |pull_request: &str| SeedHarvestCondition {
        pull_request: pull_request.into(),
        url: "https://github.com/northwind/atlas/pull/412".into(),
        ..SeedHarvestCondition::default()
    };
    let world = &mut open_garden(vec![
        with(seed("s-arm001", "waiting on the merge"), |s| {
            s.status = "parked".into();
            s.harvest_when = Some(condition("github.com:northwind/atlas#412"));
        }),
        with(seed("s-park01", "put down for now"), |s| {
            s.status = "parked".into()
        }),
        with(seed("s-blank1", "armed with nothing"), |s| {
            s.harvest_when = Some(condition("  "))
        }),
    ]);

    assert!(row_says(world, "s-arm001", "harvests on #412"));
    assert!(!row_says(world, "s-arm001", "parked"));
    let marker = world
        .screen()
        .descendants(Target::key("garden.row.s-arm001"))
        .into_iter()
        .find(|n| n.name.as_deref() == Some("harvests on #412"))
        .and_then(|n| n.description);
    assert_eq!(
        marker.as_deref(),
        Some("harvests when northwind/atlas#412 merges")
    );
    assert!(row_says(world, "s-park01", "parked"));
    assert!(!row_says(world, "s-park01", "harvests on"));
    assert!(!row_says(world, "s-blank1", "harvests on"));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn says_the_whole_condition_on_the_seed_it_opens_and_opens_the_pull_request() {
    let armed = with(seed("s-arm001", "armed work"), |s| {
        s.status = "parked".into();
        s.harvest_when = Some(SeedHarvestCondition {
            pull_request: "github.com:northwind/atlas#412".into(),
            url: "https://github.com/northwind/atlas/pull/412".into(),
            ..SeedHarvestCondition::default()
        });
    });
    let mut world = open_garden(vec![armed]);

    open_row(&mut world, "armed work");

    let link = Target::role("link").name("harvests when northwind/atlas#412 merges");
    assert!(world.screen().find(link.clone()).is_some());
    world.gesture(|app| app.click(link));
    assert_eq!(
        world.opened_links(),
        ["https://github.com/northwind/atlas/pull/412"]
    );
    assert!(sleeps_once_its_timers_run(&mut world));
}

#[test]
fn keeps_a_pull_request_it_cannot_take_apart_rather_than_showing_nothing() {
    let elsewhere = with(seed("s-arm002", "waiting elsewhere"), |s| {
        s.harvest_when = Some(SeedHarvestCondition {
            pull_request: "somewhere-else".into(),
            ..SeedHarvestCondition::default()
        });
    });
    let mut world = open_garden(vec![elsewhere]);
    assert!(row_says(&world, "s-arm002", "harvests on somewhere-else"));

    open_row(&mut world, "waiting elsewhere");

    assert!(shows_in_head(&world, "harvests when somewhere-else merges"));
    assert!(world.screen().find(Target::role("link")).is_none());
    assert!(world.runtime_is_at_rest());
}

fn shows_in_head(world: &World, words: &str) -> bool {
    world
        .screen()
        .descendants(Target::key("garden.head.meta"))
        .iter()
        .any(|n| n.name.as_deref() == Some(words))
}

#[test]
fn follows_a_seed_through_its_life_and_says_why_it_closed_once_opened() {
    let work = seed("s-life01", "the work");
    let mut world = open_garden(vec![work.clone()]);
    assert!(!row_says(&world, "s-life01", "planted"));

    push(
        &mut world,
        vec![with(work.clone(), |s| {
            s.status = "growing".into();
            s.claimed = true;
            s.tender = Some(PartyView {
                name: "Trellis".into(),
                r#ref: "crew:trellis".into(),
                session_id: None,
            });
        })],
    );
    assert!(row_says(&world, "s-life01", "growing"));
    assert!(row_says(&world, "s-life01", "tended by Trellis"));

    let done = with(work, |s| {
        s.status = "harvested".into();
        s.reason = Some("shipped it".into());
    });
    push(&mut world, vec![done]);
    assert!(rows(&world).is_empty());
    assert!(shows(
        &world,
        "Nothing open here. 1 closed seed is behind the closed toggle above."
    ));

    click(&mut world, "1 closed");
    assert!(row_says(&world, "s-life01", "done"));
    assert!(!row_says(&world, "s-life01", "tended by"));
    assert!(!shows(&world, "shipped it"));
    open_row(&mut world, "the work");
    assert!(shows(&world, "shipped it"));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn reads_the_open_seed_again_on_a_garden_push_and_shows_its_log() {
    let work = seed("s-plan11", "The plan");
    let mut world = World::start(Daemon::scripted().state(initial(vec![work.clone()], Vec::new())));
    let reads = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counted = reads.clone();
    let answer = work.clone();
    world.daemon.on("seed_document_get", move |r: &Request| {
        counted.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        message(SeedDocumentGetResultMessage {
            request_id: r["request_id"].as_str().unwrap().into(),
            success: true,
            document: Some(SeedDocument {
                seed: answer.clone(),
                notes: vec![SeedNote {
                    id: "n1".into(),
                    seed_id: answer.id.clone(),
                    kind: "note".into(),
                    body: "first note".into(),
                    author: ActorView {
                        name: "the user".into(),
                        r#ref: "user".into(),
                    },
                    created_at: "2026-11-13T09:00:00Z".into(),
                    ..SeedNote::default()
                }],
                notes_total: 3,
                ..SeedDocument::default()
            }),
            ..SeedDocumentGetResultMessage::new()
        })
    });
    world.gesture(|app| app.key(board()));
    open_row(&mut world, "The plan");
    assert_eq!(reads.load(std::sync::atomic::Ordering::SeqCst), 1);
    assert!(world.screen().find(Target::key("garden.log.n1")).is_some());
    assert!(shows(&world, "2 more entries on the log."));

    push(&mut world, vec![work]);

    assert_eq!(reads.load(std::sync::atomic::Ordering::SeqCst), 2);
    assert!(world.runtime_is_at_rest());
}

#[test]
fn shows_the_daemons_error_when_the_seed_cannot_be_read() {
    let mut world =
        World::start(Daemon::scripted().state(initial(vec![seed("s-gone01", "gone")], Vec::new())));
    world
        .daemon
        .on("seed_document_get", |r: &Request| document_reply(r, None));
    world.gesture(|app| app.key(board()));

    open_row(&mut world, "gone");

    assert!(shows(&world, "seed \"s-gone01\" not found"));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn keeps_the_seed_it_opened_when_an_earlier_read_answers_late() {
    let first = with(seed("s-first1", "first seed"), |s| {
        s.body = "the first plan".into()
    });
    let second = with(seed("s-secnd1", "second seed"), |s| {
        s.body = "the second plan".into()
    });
    let mut world = World::start(
        Daemon::scripted().state(initial(vec![first.clone(), second.clone()], Vec::new())),
    );
    world.daemon.answer_in_turn(
        "seed_document_get",
        [attn_testkit::Answer::Hold, attn_testkit::Answer::Hold],
    );
    world.gesture(|app| app.key(board()));
    open_row(&mut world, "first seed");
    key(&mut world, Key::Left);
    open_row(&mut world, "second seed");
    let reads = world.daemon.sent_of("seed_document_get");
    assert_eq!(reads.len(), 2);
    assert_ne!(reads[0]["request_id"], reads[1]["request_id"]);

    world
        .daemon
        .reply_to(&reads[0], logged(&reads[0], first, "n-first"));
    world
        .daemon
        .reply_to(&reads[1], logged(&reads[1], second, "n-second"));
    world.settle();

    assert_eq!(heading(&world).as_deref(), Some("second seed"));
    assert!(
        world
            .screen()
            .find(Target::key("garden.log.n-second"))
            .is_some()
    );
    assert!(
        world
            .screen()
            .find(Target::key("garden.log.n-first"))
            .is_none()
    );
    assert!(world.runtime_is_at_rest());
}

#[test]
fn tab_reaches_every_button_of_the_garden_and_a_plots_page() {
    let mut world = open_garden(deep());
    assert_eq!(
        super::reach::unreached_by_tab(&mut world),
        Vec::<String>::new()
    );

    open_row(&mut world, "the migration");
    click(&mut world, "Expand the garden");
    assert_eq!(
        super::reach::unreached_by_tab(&mut world),
        Vec::<String>::new()
    );
    assert!(world.runtime_is_at_rest());
}

fn related(world: &World, label: &str, id: &str) -> Option<String> {
    world
        .screen()
        .find(Target::key(format!("garden.related.{label}.{id}")))
        .and_then(|n| n.name)
}

#[test]
fn counts_a_blocker_from_outside_the_plot_it_is_standing_in() {
    let away = with(seed("s-ddd111", "blocker elsewhere"), |s| {
        s.edges.push(edge("blocks", "s-bbb111"))
    });
    let mut world = open_garden(vec![
        part_of("s-crown1", "s-bbb111", "the blocked one"),
        away,
        plot("s-crown1", "the crown", ""),
    ]);

    open_row(&mut world, "the crown");

    assert!(!has_row(&world, "blocker elsewhere"));
    assert!(row_says(&world, "s-bbb111", "blocked by 1"));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn shows_a_discovered_from_edge_from_the_work_and_from_its_origin() {
    let found = with(seed("s-found11", "the discovered work"), |s| {
        s.edges.push(edge("discovered-from", "s-origin1"))
    });
    let mut world = open_garden(vec![found, seed("s-origin1", "the origin")]);

    open_row(&mut world, "the discovered work");
    assert_eq!(
        related(&world, "discovered from", "s-origin1").as_deref(),
        Some("the origin")
    );

    world.gesture(|app| app.click(Target::key("garden.related.discovered from.s-origin1")));
    assert_eq!(heading(&world).as_deref(), Some("the origin"));
    assert_eq!(
        related(&world, "discovered", "s-found11").as_deref(),
        Some("the discovered work")
    );
    assert!(world.runtime_is_at_rest());
}

fn claimed_by(seed: Seed, name: &str, r#ref: &str, session_id: Option<&str>) -> Seed {
    with(seed, |s| {
        s.status = "growing".into();
        s.claimed = true;
        s.tender = Some(PartyView {
            name: name.into(),
            r#ref: r#ref.into(),
            session_id: session_id.map(str::to_owned),
        });
    })
}

#[test]
fn shows_a_seeds_state_and_who_tends_it_in_the_row() {
    let unknown = "4915e44d-fadd-4dc8-82cf-671cbbf872c0";
    let world = open_garden_with(daemon(
        vec![
            claimed_by(
                seed("s-grow11", "tended by crew"),
                "Trellis",
                "member:trellis",
                Some("sess-a"),
            ),
            claimed_by(
                seed("s-grow22", "claimed by a session"),
                "Garden polish",
                "session:sess-b",
                Some("sess-b"),
            ),
            claimed_by(
                seed("s-grow33", "claimed by an unknown session"),
                "4915e44d",
                &format!("session:{unknown}"),
                Some(unknown),
            ),
            seed("s-idle11", "unclaimed"),
        ],
        vec![session("sess-b", "Garden polish")],
    ));

    assert!(row_says(&world, "s-grow11", "growing"));
    assert!(row_says(&world, "s-grow11", "tended by Trellis"));
    assert!(row_says(&world, "s-grow22", "tended by Garden polish"));
    assert!(row_says(&world, "s-grow33", "tended by 4915e44d"));
    assert!(
        row_words(&world, "s-idle11")
            .iter()
            .all(|w| !w.contains("tended by"))
    );
}

#[test]
fn names_a_session_tender_by_its_current_label_as_soon_as_the_session_is_renamed() {
    let mut world = open_garden_with(daemon(
        vec![claimed_by(
            seed("s-grow22", "claimed by a session"),
            "Garden polish",
            "session:sess-b",
            Some("sess-b"),
        )],
        vec![session("sess-b", "Garden polish")],
    ));
    assert!(row_says(&world, "s-grow22", "tended by Garden polish"));

    world.daemon.emit(SessionStateChangedMessage {
        session: session("sess-b", "Search rework"),
        ..SessionStateChangedMessage::new()
    });
    world.settle();

    assert!(row_says(&world, "s-grow22", "tended by Search rework"));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn says_what_is_hidden_when_everything_in_view_is_closed() {
    let mut world = open_garden(vec![
        closed(seed("s-done22", "all wrapped"), "harvested"),
        closed(seed("s-dead11", "went nowhere"), "withered"),
    ]);
    assert!(shows(&world, "Nothing open here. 2 closed seeds are"));

    click(&mut world, "2 closed");

    assert!(has_row(&world, "all wrapped"));
    assert!(has_row(&world, "went nowhere"));
    assert!(!shows(&world, "Nothing open here"));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn reads_the_seeds_document_and_opens_a_linked_markdown_file_from_it() {
    let plan = with(seed("s-plan11", "Open this plan"), |s| {
        s.body = "# First body\n\nThe plan.".into()
    });
    let held = plan.clone();
    let world_daemon = daemon(vec![plan], Vec::new());
    world_daemon.on("seed_document_get", move |r: &Request| {
        let mut answer = logged(r, held.clone(), "n-live");
        answer["document"]["references"] =
            serde_json::json!([{"kind": "markdown_file", "path": "/repo/evidence.md"}]);
        answer
    });
    world_daemon.on("fs_exists", |r: &Request| {
        serde_json::json!({
            "event": "fs_exists_result",
            "request_id": r["request_id"],
            "success": true,
            "result": {"path": format!("{}/{}", r["root"].as_str().unwrap_or(""), r["path"].as_str().unwrap_or("")), "exists": true},
        })
    });
    let mut world = open_garden_with(world_daemon);

    open_row(&mut world, "Open this plan");

    let reads = world.daemon.sent_of("seed_document_get");
    assert_eq!(reads.len(), 1);
    assert_eq!(reads[0]["seed_id"], "s-plan11");
    assert!(
        world
            .screen()
            .find(Target::role("heading").name("First body"))
            .is_some()
    );
    assert!(
        world
            .screen()
            .find(Target::key("garden.log.n-live"))
            .is_some()
    );
    let file = world
        .screen()
        .find(Target::key("garden.reference.0.row"))
        .and_then(|n| n.name)
        .unwrap_or_default();
    assert!(file.starts_with("linked file evidence.md"), "{file}");
    world.gesture(|app| app.click(Target::key("garden.reference.0.open")));
    assert_eq!(
        world.daemon.sent_of("open_markdown")[0]["path"],
        "/repo/evidence.md"
    );
    assert!(sleeps_once_its_timers_run(&mut world));
}

#[test]
fn tab_shows_every_row_whole_in_the_smallest_window() {
    let seeds = (0..16)
        .map(|i| seed(&format!("s-row{i:03}"), &format!("Seed number {i}")))
        .collect();
    let mut world = open_garden_sized(daemon(seeds, Vec::new()), (533.0, 400.0));
    super::reach::tab_round_shows_whole(&mut world, "garden.")
        .unwrap_or_else(|why| panic!("{why}"));
}
