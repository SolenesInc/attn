use attn_app::Action;
use attn_protocol::{
    ActorView, GardenBed, GardenBedClosedTally, GardenClosedCounts, GardenClosedTally,
    GardenSearchHit, GardenSearchRange, GardenSearchResultMessage, GardenSeedsChangedMessage,
    GardenSeedsPageResultMessage, GardenSeedsUpdatedMessage, InitialStateMessage, PartyView,
    Profile, ProfileID, Seed, SeedDocument, SeedDocumentGetResultMessage, SeedEdge,
    SeedHarvestCondition, SeedNote, SeedPlotProgress, Session, SessionStateChangedMessage,
};
use attn_testkit::{Daemon, Node, Request, Target, World, message};
use rune::{Key, KeyEvent, Mods};
use serde_json::Value;

mod attndoc;
mod authorization;
mod beds;
mod board;
mod checks;
mod continuation;
mod copying;
mod drafts;
mod files;
mod frame;
mod handover;
mod kept_conversation;
mod search;
mod seed_chip;
mod state_menu;
mod terminal_seeds;
mod tile;
pub(super) use tile::linking;
mod wait;

const PROFILE: &str = "work";

pub(super) fn seed(id: &str, title: &str) -> Seed {
    Seed {
        profile_id: ProfileID::new(PROFILE),
        id: id.into(),
        title: title.into(),
        status: "planted".into(),
        planter: ActorView {
            name: "the user".into(),
            r#ref: attn_protocol::ActorRef::new("user"),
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
        id: attn_protocol::SessionID::new(id),
        label: label.into(),
        agent: "claude".into(),
        state: attn_protocol::SessionState::Idle,
        profile_id: ProfileID::new(PROFILE),
        ..Session::default()
    }
}

pub(super) fn initial(seeds: Vec<Seed>, sessions: Vec<Session>) -> InitialStateMessage {
    InitialStateMessage {
        selected_profile_id: Some(ProfileID::new(PROFILE)),
        profiles: Some(vec![Profile {
            id: ProfileID::new(PROFILE),
            name: "Work".into(),
            ..Profile::default()
        }]),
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
        if let Some(sid) = t.session_id.as_ref()
            && let Some(sess) = sessions.iter().find(|x| &x.id == sid)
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
pub(super) fn logged(request: &Request, seed: Seed, note: &str) -> Value {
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
                    r#ref: attn_protocol::ActorRef::new("user"),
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
    open_garden_sized(daemon, DOCKED)
}

/// A window whose garden stays in the dock.
const DOCKED: (f32, f32) = (960.0, 640.0);
/// The garden in a window wide enough to lay the walk out in two columns once expanded.
const TWO_COLUMNS: (f32, f32) = (1248.0, 800.0);
/// Wide enough for three.
const THREE_COLUMNS: (f32, f32) = (1520.0, 900.0);

/// The garden in the dock, listing every open seed.
pub(super) fn open_garden_sized(daemon: Daemon, size: (f32, f32)) -> World {
    let mut world = open_garden_on_now(daemon, size);
    list_all(&mut world);
    world
}

/// The garden in the dock as it first opens, listing only the seeds that are moving or waiting.
fn open_garden_on_now(daemon: Daemon, size: (f32, f32)) -> World {
    let mut world = World::start_sized(daemon, size);
    world.gesture(|app| app.key(board()));
    world
}

/// Presses the docked garden from Now to All, which lists quiet seeds too.
pub(super) fn list_all(world: &mut World) {
    world.gesture(|app| app.click(Target::key("garden.dock.lens")));
}

/// Sends only the seeds of `garden` that changed.
fn push_change(world: &mut World, garden: &[Seed], changed: Vec<Seed>) {
    world.daemon.emit(GardenSeedsChangedMessage {
        profile_id: ProfileID::new(PROFILE),
        order: garden.iter().map(|s| s.id.clone()).collect(),
        seeds: changed,
        total: garden.len() as i64,
        ..GardenSeedsChangedMessage::new()
    });
    world.settle();
}

fn push(world: &mut World, seeds: Vec<Seed>) {
    world.daemon.emit(GardenSeedsUpdatedMessage {
        profile_id: ProfileID::new(PROFILE),
        total: seeds.len() as i64,
        seeds,
        ..GardenSeedsUpdatedMessage::new()
    });
    world.settle();
}

pub(super) fn switch_profile(world: &mut World, id: &str, seeds: Vec<Seed>) {
    world
        .daemon
        .emit(attn_protocol::ProfileArrangementChangedMessage {
            profile: Profile {
                id: ProfileID::new(id),
                name: id.into(),
                current_desktop_id: format!("d-{id}"),
                revision: 1,
                ..Profile::default()
            },
            desktops: vec![attn_protocol::Desktop {
                id: format!("d-{id}"),
                name: id.into(),
                profile_id: ProfileID::new(id),
                order_key: "k1".into(),
                ..attn_protocol::Desktop::default()
            }],
            ..attn_protocol::ProfileArrangementChangedMessage::new()
        });
    let total = seeds.len() as i64;
    world.daemon.emit(GardenSeedsUpdatedMessage {
        profile_id: ProfileID::new(id),
        seeds,
        total,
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

/// The state a row reads out, which its dot shows.
fn row_state(world: &World, id: &str) -> Option<String> {
    world
        .screen()
        .get(Target::key(format!("garden.row.{id}")))
        .value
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
fn replaces_the_garden_on_a_profile_change_and_ignores_late_pushes_from_the_old_profile() {
    let mut world = open_garden(vec![seed("s-alpha1", "Default work")]);
    let side = |seeds: Vec<Seed>| InitialStateMessage {
        selected_profile_id: Some(ProfileID::new("side")),
        profiles: Some(vec![Profile {
            id: ProfileID::new("side"),
            name: "Side".into(),
            ..Profile::default()
        }]),
        seeds_total: Some(seeds.len() as i64),
        seeds: Some(seeds),
        ..initial(Vec::new(), Vec::new())
    };
    let beta = with(seed("s-beta11", "Side work"), |s| {
        s.profile_id = ProfileID::new("side")
    });
    world.daemon.answer_hello_with(side(vec![beta.clone()]));

    world.reconnect();
    assert_eq!(rows(&world), ["Side work"]);

    world.daemon.emit(GardenSeedsUpdatedMessage {
        profile_id: ProfileID::new(PROFILE),
        seeds: vec![seed("s-alpha1", "Default work")],
        total: 1,
        ..GardenSeedsUpdatedMessage::new()
    });
    world.daemon.emit(GardenSeedsChangedMessage {
        profile_id: ProfileID::new(PROFILE),
        order: vec!["s-alpha1".into()],
        seeds: vec![seed("s-alpha1", "Default work")],
        total: 1,
        ..GardenSeedsChangedMessage::new()
    });
    world.settle();
    assert_eq!(rows(&world), ["Side work"]);

    world.daemon.emit(GardenSeedsUpdatedMessage {
        profile_id: ProfileID::new("side"),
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
        profile_id: ProfileID::new(PROFILE),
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
        profile_id: ProfileID::new(PROFILE),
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
    assert!(world.comes_to_rest());
    let before = attn_app::garden::rows_built();

    world.daemon.emit(GardenSeedsChangedMessage {
        profile_id: ProfileID::new(PROFILE),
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
        profile_id: ProfileID::new(PROFILE),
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
    assert!(world.comes_to_rest());

    bring_into_view(&mut world, &Target::key("garden.more"));
    assert!(
        world
            .screen()
            .find(Target::key("garden.more.retry"))
            .is_some()
    );
    assert!(world.comes_to_rest());

    bring_into_view(&mut world, &Target::key("garden.more.retry"));
    world.gesture(|app| app.click(Target::key("garden.more.retry")));
    let pages = world.daemon.sent_of("garden_seeds_page");
    assert_eq!(pages.len(), 3);
    assert_eq!(pages[1]["before"], "2026-11-12T00:00:00Z|s-ar0029");
    assert_eq!(pages[2]["before"], "2026-11-12T00:00:00Z|s-ar0029");
    assert!(world.screen().find(Target::key("garden.more")).is_none());
    assert!(world.comes_to_rest());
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
    assert_eq!(rows(&world), ["unrelated work", "shipped plot"]);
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
fn follows_a_tender_session_to_its_new_label() {
    let tended = with(seed("s-tend01", "tended work"), |s| {
        s.tender = Some(PartyView {
            name: "old name".into(),
            r#ref: attn_protocol::PartyRef::new("session:sess-1"),
            session_id: Some(attn_protocol::SessionID::new("sess-1")),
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
fn says_what_an_armed_found_row_waits_on_even_an_unparsed_pull_request_where_a_parked_row_says_parked()
 {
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
        with(seed("s-arm002", "waiting elsewhere"), |s| {
            s.harvest_when = Some(SeedHarvestCondition {
                pull_request: "somewhere-else".into(),
                ..SeedHarvestCondition::default()
            });
        }),
    ]);
    type_query(world, "bed:unassigned");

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
    assert!(row_says(world, "s-arm002", "harvests on somewhere-else"));

    open_row(world, "waiting elsewhere");
    assert!(shows_in_head(world, "harvests when somewhere-else merges"));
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
    assert_eq!(row_state(&world, "s-life01").as_deref(), Some("planted"));

    push(
        &mut world,
        vec![with(work.clone(), |s| {
            s.status = "growing".into();
            s.claimed = true;
            s.tender = Some(PartyView {
                name: "Trellis".into(),
                r#ref: attn_protocol::PartyRef::new("crew:trellis"),
                session_id: None,
            });
        })],
    );
    assert_eq!(row_state(&world, "s-life01").as_deref(), Some("growing"));
    open_row(&mut world, "the work");
    assert!(shows_in_head(&world, "tended by Trellis"));
    key(&mut world, Key::Left);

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
    assert_eq!(row_state(&world, "s-life01").as_deref(), Some("harvested"));
    assert!(!shows(&world, "shipped it"));
    open_row(&mut world, "the work");
    assert!(shows(&world, "shipped it"));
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
    list_all(&mut world);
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
