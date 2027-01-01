use std::time::Duration;

use attn_protocol::{
    Ask, AskReference, DesktopPane, DesktopTileContentMessage, ProfileID, ReviewBundle, ReviewRow,
    ReviewStop, Seed, Session, SessionLedgerEntry, SessionReopen, SessionShowResultMessage,
};
use attn_testkit::{Target, World, tree};
use rune::{Key, Mods};
use serde_json::{Value, json};

use super::asks::{ask, has, open_sheet, prose, question, type_into};
use super::automations::switch_profile;
use super::garden::document_reply;
use super::ledger::ledger_daemon;
use super::terminal::{inputs, pane, showing};
use super::terminal_ids::{
    BUILDER, BUILDER_SHORT, MAPPER, MAPPER_SHORT, SEED, agent, builder, held_accelerator, key,
    mapped, mapper, resolves, rests, sessions_shown, shown, takes_keyboard,
};
use super::terminal_labels::{hold, labels_in, lets_go, press};

const TO_BUILDER: &str = "attn-session:3f9a2c4e-8b1d-4c6e-9a7f-2d5e8c1b4a6f";
const TO_MAPPER: &str = "attn-session:c5e81f07-4a36-4f8f-b2d9-7701aa5c9e3d";
const TO_SEED: &str = "attn-seed:s-7k3f9m";
const AGENT_CARD: &str = "words.agent-card";
const SEED_CARD: &str = "words.seed-card";

pub(super) fn reads(world: &mut World, text: &str) {
    world.daemon.emit(DesktopTileContentMessage {
        desktop_id: "d1".into(),
        tile_id: "m".into(),
        tile_kind: "markdown".into(),
        path: "/work/plan.md".into(),
        content: text.into(),
        ..DesktopTileContentMessage::new()
    });
    world.settle();
}

pub(super) fn document() -> Value {
    json!({
        "type": "tile",
        "tile_id": "m",
        "tile_kind": "markdown",
        "tile_params": json!({ "path": "/work/plan.md" }).to_string(),
    })
}

/// A window whose desktop shows agent `s1`'s terminal above `tile`, with the `asks` of agent
/// `s1`.
fn start_tile(
    (others, seeds, ledger): (Vec<Session>, Vec<Seed>, Vec<SessionLedgerEntry>),
    asks: Vec<Ask>,
    tile: Value,
) -> World {
    let mut sessions = vec![agent("s1", "Reader")];
    sessions.extend(others);
    let reader = DesktopPane {
        session_id: attn_protocol::SessionID::new("s1"),
        ..pane("t1", "r1")
    };
    let mut state = showing(vec![reader], "daemon-1");
    let read = seeds.clone();
    state.desktops.as_mut().unwrap()[0].tree_json = tree::below(tree::pane("t1"), tile).to_string();
    state.sessions = Some(sessions);
    state.seeds_total = Some(seeds.len() as i64);
    state.seeds = Some(seeds);
    state.asks = Some(asks);
    let daemon = ledger_daemon(state, ledger.clone());
    daemon.on("seed_document_get", move |r| {
        document_reply(r, read.iter().find(|s| r["seed_id"] == *s.id).cloned())
    });
    let mut world = World::start_sized(daemon, (1400.0, 900.0));
    resolves(&world.daemon, ledger);
    world.open_desktop();
    world
}

fn start_with(
    parts: (Vec<Session>, Vec<Seed>, Vec<SessionLedgerEntry>),
    asks: Vec<Ask>,
    text: &str,
) -> World {
    let mut world = start_tile(parts, asks, document());
    reads(&mut world, text);
    world
}

fn start(text: &str) -> World {
    start_with(
        (vec![builder()], vec![mapped()], vec![mapper()]),
        vec![],
        text,
    )
}

pub(super) fn links(world: &World, within: &str) -> Vec<(String, String)> {
    let parts = world.screen().descendants(Target::key(within));
    parts
        .into_iter()
        .filter(|n| n.role == "link")
        .map(|n| (n.name.unwrap_or_default(), n.key.unwrap_or_default()))
        .collect()
}

fn linked(world: &World) -> Vec<(String, String)> {
    links(world, "tile.m")
}

pub(super) fn to(words: &str, href: &str) -> (String, String) {
    (words.to_owned(), href.to_owned())
}

pub(super) fn click(world: &mut World, link: &str) {
    world.gesture(|app| app.click(Target::key(link)));
}

/// Opens what `link` names, which a plain click does only on a name.
pub(super) fn open(world: &mut World, link: &str) {
    world.gesture(|app| {
        app.hold(held_accelerator());
        app.click(Target::key(link));
        app.hold(Mods::default());
    });
}

fn point_at(world: &mut World, link: &str) {
    let [x, y, w, h] = world.screen().bounds(Target::key(link)).unwrap();
    let at = ((x + w / 2.0), (y + h / 2.0));
    world.gesture(|app| app.runtime.pointer_move(at.0, at.1));
}

fn rest_on(world: &mut World, link: &str) {
    point_at(world, link);
    world.advance(Duration::from_millis(200));
}

pub(super) fn said(world: &World, part: &str) -> Option<String> {
    let key = format!("{AGENT_CARD}.picked.{part}");
    world.screen().find(Target::key(key))?.name
}

fn assert_hangs_under(world: &World, link: &str) {
    let id = world.screen().bounds(Target::key(link)).unwrap();
    let card = world.screen().bounds(Target::key(AGENT_CARD)).unwrap();
    assert!(
        card[1] >= id[1] + id[3] && card[1] < id[1] + id[3] + 20.0,
        "the card hangs under the id at {id:?}: {card:?}"
    );
}

fn has_keyboard(world: &World, key: &str) -> bool {
    world.screen().focused().and_then(|n| n.key).as_deref() == Some(key)
}

pub(super) fn opened_seeds(world: &World) -> Vec<String> {
    let sent = world.daemon.sent_of("open_seed");
    sent.iter()
        .map(|r| r["seed_id"].as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn a_documents_id_copies_and_opens_a_live_agent_a_closed_ones_card_and_a_seed_as_a_tile() {
    let mut world = start(&format!("{BUILDER_SHORT} {MAPPER_SHORT} {SEED}"));
    for (link, id) in [
        (TO_BUILDER, BUILDER_SHORT),
        (TO_MAPPER, MAPPER_SHORT),
        (TO_SEED, SEED),
    ] {
        click(&mut world, link);
        assert_eq!(
            super::copy_ids::takes_copied(&mut world).as_deref(),
            Some(id)
        );
    }
    assert_eq!(opened_seeds(&world), Vec::<String>::new());
    assert!(world.daemon.sent_of("session_show").is_empty());
    open(&mut world, TO_BUILDER);
    assert_eq!(sessions_shown(&world), [BUILDER]);
    assert!(!shown(&world, AGENT_CARD));

    open(&mut world, TO_SEED);
    assert_eq!(opened_seeds(&world), [SEED]);

    open(&mut world, TO_MAPPER);
    assert_eq!(
        said(&world, "name").as_deref(),
        Some("Map where uploads retry")
    );
    key(&mut world, Key::Enter);
    let reopened = world.daemon.sent_of("session_reopen");
    assert_eq!(reopened.len(), 1);
    assert_eq!(reopened[0]["session_id"], MAPPER);
    assert_eq!(inputs(&world), []);
}

#[test]
fn a_press_on_a_bots_closed_worker_opens_its_seed_once_its_conversation_is_deleted_and_else_its_card()
 {
    let after = |gone: Option<bool>, switches: bool| {
        let worker = SessionLedgerEntry {
            worker_seed: Some(SEED.into()),
            ..mapper()
        };
        let parts = (vec![builder()], vec![mapped()], vec![worker]);
        let mut world = start_with(parts, vec![], MAPPER_SHORT);
        world.daemon.on("session_show", |_| Vec::<Value>::new());
        open(&mut world, TO_MAPPER);
        let opened = |world: &World| (said(world, "name"), opened_seeds(world));
        assert_eq!(opened(&world), (None, vec![]), "before the home answers");
        let asked = world.daemon.sent_of("session_show");
        assert_eq!(asked.len(), 1);
        assert_eq!(asked[0]["session_id"], MAPPER);
        if switches {
            switch_profile(&mut world, "home");
        }
        world.daemon.emit(SessionShowResultMessage {
            request_id: asked[0]["request_id"].as_str().unwrap().into(),
            success: gone.is_some(),
            reopen: gone.map(|gone| SessionReopen {
                conversation_gone: gone.then_some(true),
                ..SessionReopen::default()
            }),
            ..SessionShowResultMessage::new()
        });
        world.settle();
        (opened(&world), sessions_shown(&world))
    };
    let card = ((Some("Map where uploads retry".to_owned()), vec![]), vec![]);
    let seed = ((None, vec![SEED.to_owned()]), vec![]);
    let nothing = ((None, vec![]), vec![]);
    assert_eq!(after(Some(true), false), seed);
    assert_eq!(after(Some(false), false), card);
    assert_eq!(after(None, false), card, "the home cannot tell");
    assert_eq!(after(Some(true), true), nothing, "in another profile");
    assert_eq!(after(Some(false), true), nothing, "in another profile");
}

/// Longer than any wait for a resting pointer, so a wait counted from the window's opening is over.
pub(super) const OPEN_A_WHILE: Duration = Duration::from_secs(60);

#[test]
fn a_documents_id_shows_its_card_under_a_resting_pointer_and_takes_the_keyboard() {
    let mut world = start(&format!("# Plan\n\n{BUILDER_SHORT} on {SEED}\n\nand more"));
    world.advance(OPEN_A_WHILE);
    point_at(&mut world, TO_BUILDER);
    world.advance(Duration::from_millis(100));
    assert!(
        !shown(&world, AGENT_CARD),
        "the card waits for the pointer to rest"
    );
    world.advance(Duration::from_millis(100));
    assert_eq!(
        said(&world, "name").as_deref(),
        Some("Fix the retry uploader")
    );
    assert_hangs_under(&world, TO_BUILDER);

    rest_on(&mut world, TO_SEED);
    world.advance(Duration::from_millis(300));
    rest_on(&mut world, TO_SEED);
    assert!(shown(&world, SEED_CARD));
    takes_keyboard(&mut world);
    key(&mut world, Key::Enter);
    assert_eq!(opened_seeds(&world), [SEED]);
    assert!(!shown(&world, SEED_CARD));
    assert_eq!(inputs(&world), []);
    rests(&mut world);
}

fn labels(world: &World, pane: &str, part: &str) -> Vec<String> {
    let within = Target::key(format!("{pane}.{part}"));
    if world.screen().find(within.clone()).is_none() {
        return Vec::new();
    }
    let prefix = format!("{pane}.label.");
    let nodes = world.screen().descendants(within).into_iter();
    let on_ids =
        nodes.filter(|n| part != "hints" || n.key.as_ref().is_some_and(|k| k.starts_with(&prefix)));
    labels_in(on_ids.collect())
}

#[test]
fn a_review_links_the_ids_in_its_prose_and_in_a_stop_on_a_markdown_file() {
    let mut world = start("");
    let kept = format!("Kept by {BUILDER_SHORT}.");
    let row = |kind: &str, old: Option<i64>, now: Option<i64>, text: &str| ReviewRow {
        kind: kind.into(),
        old,
        now,
        head: now,
        text: text.into(),
    };
    let rows = vec![
        row(" ", Some(1), Some(1), &kept),
        row(" ", Some(2), Some(2), ""),
        row("-", Some(3), None, "The map is made by one agent today."),
        row(
            "+",
            None,
            Some(3),
            &format!("The map is made by {MAPPER_SHORT}, today."),
        ),
    ];
    let stop = ReviewStop {
        heading_line: 8,
        path: "docs/guide.md".into(),
        from: 1,
        to: 3,
        now_from: 1,
        now_to: 3,
        file_hash: "h1".into(),
        rows,
        ..ReviewStop::default()
    };
    world.daemon.emit(DesktopTileContentMessage {
        desktop_id: "d1".into(),
        tile_id: "m".into(),
        tile_kind: "markdown".into(),
        path: "/work/plan.md".into(),
        content: format!(
            "---\nattn: review\nrepository: /repo\n---\n\nAbout {SEED}.\n\n### docs/guide.md:1-3\n"
        ),
        review: Some(ReviewBundle {
            frame: "brief".into(),
            repository: "/repo".into(),
            base: Some("4be1c0d".into()),
            head: "9f3a7e2".into(),
            stops: vec![stop],
            ..ReviewBundle::default()
        }),
        ..DesktopTileContentMessage::new()
    });
    world.settle();
    assert_eq!(
        linked(&world),
        [
            to(SEED, TO_SEED),
            to(BUILDER_SHORT, TO_BUILDER),
            to(MAPPER_SHORT, TO_MAPPER),
        ]
    );
    rest_on(&mut world, TO_BUILDER);
    assert_eq!(
        said(&world, "name").as_deref(),
        Some("Fix the retry uploader")
    );
    rest_on(&mut world, TO_MAPPER);
    world.advance(Duration::from_millis(300));
    rest_on(&mut world, TO_MAPPER);
    assert_eq!(
        said(&world, "name").as_deref(),
        Some("Map where uploads retry")
    );
    rests(&mut world);

    for (link, id) in [(TO_SEED, SEED), (TO_MAPPER, MAPPER_SHORT)] {
        click(&mut world, link);
        let copied = super::copy_ids::takes_copied(&mut world);
        assert_eq!(copied.as_deref(), Some(id), "{link}");
    }
    assert_eq!(opened_seeds(&world), Vec::<String>::new());
    let words = super::copy_ids::lines_to(&world, TO_SEED)[0][0];
    let mark = super::copy_ids::mark_before(words, super::copy_ids::Mark::Seed);
    super::copy_ids::click_at(&mut world, mark, Mods::NONE);
    assert_eq!(opened_seeds(&world), [SEED]);
    assert_eq!(super::copy_ids::takes_copied(&mut world), None);
}

fn asking() -> World {
    let asks = vec![ask(
        "a-1",
        "s1",
        &format!("Is {BUILDER_SHORT} done?"),
        30,
        vec![
            prose(&format!(
                "{BUILDER} took over {MAPPER_SHORT} on {SEED}; `{BUILDER_SHORT}`"
            )),
            question(
                "q1",
                "one",
                &format!("Keep {MAPPER_SHORT}?"),
                &["Yes", "No"],
            ),
            question("q2", "text", "Anything else?", &[]),
        ],
    )];
    let known = (vec![builder()], vec![mapped()], vec![mapper()]);
    let mut world = start_with(known, asks, "");
    open_sheet(&mut world);
    world
}

const ANSWER: &str = "asks.q.q2.text.field";

#[test]
fn an_agent_pressed_in_an_ask_shows_its_card_and_going_there_keeps_what_was_typed_and_picked() {
    let mut world = asking();
    type_into(&mut world, ANSWER, "half a thou");
    let choice = "asks.q.q1.choice.0";
    world.gesture(|app| app.click(Target::key(choice)));
    let link = links(&world, "asks.ask")[1].1.clone();
    open(&mut world, &link);
    assert_eq!(
        said(&world, "name").as_deref(),
        Some("Fix the retry uploader")
    );
    key(&mut world, Key::Enter);
    assert!(!has(&world, "asks.ask"), "the sheet gives way to the agent");
    assert_eq!(sessions_shown(&world), [BUILDER]);
    assert_eq!(world.daemon.sent_of("ask_answer").len(), 0);

    open_sheet(&mut world);
    let field = world.screen().get(Target::key(ANSWER));
    assert_eq!(field.value.as_deref(), Some("half a thou"));
    assert!(super::asks::checked(&world, choice));
}

const PLAN: &str = "plan.md";
const NOTES: &str = "https://example.com/notes";

/// An ask that names a seed, a file and a web page, and offers two commands, the second in a list
/// item.
fn asking_references() -> World {
    let mut asked = ask(
        "a-1",
        "s1",
        "Ship it?",
        30,
        vec![
            prose(&format!(
                "Read [the plan]({PLAN}) and [the notes]({NOTES}) on {SEED}.\n\n\
                 ```sh\nmake check\n```\n\n1. Then list it:\n\n   ```bash\n   ls -la\n   ```\n"
            )),
            question("q1", "one", "Ship it?", &["Yes", "No"]),
        ],
    );
    asked.base_dir = "/work".into();
    asked.references = Some(vec![AskReference {
        kind: attn_protocol::AskReferenceKind::File,
        text: PLAN.into(),
        host: None,
        path: "/work/plan.md".into(),
        line: 1,
    }]);
    let mut world = start_with((vec![], vec![mapped()], vec![]), vec![asked], "");
    super::asks::reads_documents(&world);
    open_sheet(&mut world);
    world
}

/// The panel's tabs, the links the system opened since the last look and the text of each shell
/// spawned.
fn opened(world: &mut World) -> (Vec<String>, Vec<String>, Vec<String>) {
    let tab = |i: usize| {
        world
            .screen()
            .find(Target::key(format!("asks.panel.tab.{i}")))
    };
    let tabs = (0..4).filter_map(tab).filter_map(|n| n.name).collect();
    let spawned = world.daemon.sent_of("spawn_session");
    let typed = spawned
        .iter()
        .map(|r| r["typed"].as_str().unwrap().to_owned());
    (tabs, typed.collect(), world.opened_links())
}

#[test]
fn the_chord_labels_an_asks_seed_file_link_and_commands_and_each_label_opens_what_a_click_does() {
    let mut labelled = asking_references();
    hold(&mut labelled);
    assert_eq!(
        labels(&labelled, "words.0", "hints"),
        [
            "S Map the uploader, harvested",
            "D plan.md, file",
            "F https://example.com/notes, web page",
            "G make check, command",
            "J ls -la, command",
        ]
    );
    press(&mut labelled, 's', false);
    lets_go(&mut labelled);
    assert!(shown(&labelled, SEED_CARD), "an id's label opens its card");
    key(&mut labelled, Key::Escape);

    let mut clicked = asking_references();
    let targets = [
        ('d', PLAN),
        ('f', NOTES),
        ('g', "asks.command.0.open"),
        ('j', "asks.command.1.open"),
    ];
    let mut followed = Vec::new();
    for (letter, target) in targets {
        hold(&mut labelled);
        press(&mut labelled, letter, false);
        lets_go(&mut labelled);
        click(&mut clicked, target);
        let by_label = opened(&mut labelled);
        assert_eq!(by_label, opened(&mut clicked), "{target}");
        followed.extend(by_label.2);
    }
    let (tabs, typed, _) = opened(&mut labelled);
    assert_eq!(tabs.len(), 3, "the file and both commands: {tabs:?}");
    assert_eq!(typed, ["make check", "ls -la"]);
    assert_eq!(followed, [NOTES]);
}

#[test]
fn the_card_key_gives_a_hovered_card_in_an_ask_the_keyboard_and_gives_it_back() {
    let mut world = asking();
    let choice = "asks.q.q1.choice.0";
    assert!(has_keyboard(&world, choice));
    rest_on(&mut world, TO_BUILDER);
    assert_hangs_under(&world, TO_BUILDER);
    assert!(has_keyboard(&world, choice), "pointing leaves the keyboard");
    takes_keyboard(&mut world);
    assert!(has_keyboard(&world, AGENT_CARD));
    takes_keyboard(&mut world);
    assert!(
        !shown(&world, AGENT_CARD),
        "the key closes the card it gave"
    );

    rest_on(&mut world, TO_MAPPER);
    takes_keyboard(&mut world);
    key(&mut world, Key::Escape);
    assert!(!shown(&world, AGENT_CARD));
    assert!(
        has(&world, "asks.ask"),
        "Escape on the card leaves the sheet"
    );
    assert!(has_keyboard(&world, choice));

    rest_on(&mut world, TO_BUILDER);
    takes_keyboard(&mut world);
    key(&mut world, Key::Enter);
    assert_eq!(sessions_shown(&world), [BUILDER]);
    assert!(!has(&world, "asks.ask"), "the sheet gives way to the agent");
    assert_eq!(inputs(&world), [], "the terminal hears none of it");
}

#[test]
fn resolves_an_archived_seed_in_markdown_and_keeps_its_preview_current() {
    let archived = Seed {
        profile_id: ProfileID::new("work"),
        id: "s-arc777".into(),
        title: "Archived markdown seed".into(),
        body: "Body returned by garden_seeds_lookup.".into(),
        status: "harvested".into(),
        ..Seed::default()
    };
    let mut world = start_tile((vec![], vec![], vec![]), vec![], document());
    let changed = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let reply_seed = archived.clone();
    world.daemon.on("garden_seeds_lookup", move |r| {
        let ids: Vec<&str> = r["ids"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|v| v.as_str())
            .collect();
        let seeds = if ids.contains(&"s-arc777") {
            vec![reply_seed.clone()]
        } else {
            Vec::new()
        };
        attn_testkit::message(attn_protocol::GardenSeedsLookupResultMessage {
            request_id: r["request_id"].as_str().unwrap().into(),
            success: true,
            seeds,
            ..attn_protocol::GardenSeedsLookupResultMessage::new()
        })
    });
    let updated = changed.clone();
    world.daemon.on("seed_document_get", move |request| {
        let mut seed = archived.clone();
        if updated.load(std::sync::atomic::Ordering::SeqCst) {
            seed.body = "Revised instructions in the seed body.".into();
            seed.rev = 2;
        }
        document_reply(request, Some(seed))
    });
    reads(&mut world, "See s-arc777 for the shipped design.");

    assert_eq!(linked(&world), [to("s-arc777", "attn-seed:s-arc777")]);
    rest_on(&mut world, "attn-seed:s-arc777");
    assert!(
        world
            .screen()
            .find(Target::key(format!("{SEED_CARD}.heading")))
            .and_then(|n| n.name)
            .as_deref()
            == Some("Archived markdown seed")
    );
    assert!(
        world
            .screen()
            .find(Target::key(format!("{SEED_CARD}.excerpt")))
            .and_then(|n| n.name)
            .is_some_and(|text| text.contains("Body returned by garden_seeds_lookup."))
    );
    changed.store(true, std::sync::atomic::Ordering::SeqCst);
    world.daemon.emit(attn_protocol::GardenSeedsChangedMessage {
        profile_id: ProfileID::new("work"),
        order: vec![],
        seeds: vec![],
        total: 1,
        ..attn_protocol::GardenSeedsChangedMessage::new()
    });
    world.settle();
    let excerpt = world
        .screen()
        .find(Target::key(format!("{SEED_CARD}.excerpt")))
        .and_then(|node| node.name)
        .expect("the archived card still shows its excerpt");
    assert!(
        excerpt.contains("Revised instructions"),
        "card shows stale body: {excerpt}"
    );
    assert!(world.runtime_is_at_rest());
}

#[test]
fn disconnected_seed_lookup_does_not_stack_overflow_or_spin_idle_polls() {
    let archived = Seed {
        profile_id: ProfileID::new("work"),
        id: "s-arc777".into(),
        title: "Archived markdown seed".into(),
        body: "Body returned by garden_seeds_lookup.".into(),
        status: "harvested".into(),
        ..Seed::default()
    };
    let mut world = start_tile((vec![], vec![], vec![]), vec![], document());
    let reply_seed = archived.clone();
    world.daemon.on("garden_seeds_lookup", move |r| {
        let ids: Vec<&str> = r["ids"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|v| v.as_str())
            .collect();
        let seeds = if ids.contains(&"s-arc777") {
            vec![reply_seed.clone()]
        } else {
            Vec::new()
        };
        attn_testkit::message(attn_protocol::GardenSeedsLookupResultMessage {
            request_id: r["request_id"].as_str().unwrap().into(),
            success: true,
            seeds,
            ..attn_protocol::GardenSeedsLookupResultMessage::new()
        })
    });
    reads(
        &mut world,
        "See s-arc777 and [the archived seed](attn://seed/s-arc777) for the shipped design.",
    );
    assert_eq!(
        linked(&world),
        [
            to("s-arc777", "attn-seed:s-arc777"),
            to("the archived seed", "attn://seed/s-arc777"),
        ]
    );
    assert_eq!(world.daemon.sent_of("garden_seeds_lookup").len(), 1);

    world.daemon.refuse_connections(true);
    world.daemon.disconnect();
    world.settle();

    assert!(
        world.runtime_is_at_rest(),
        "disconnected seed lookup must settle without re-enqueueing NotSent"
    );
    world.advance(Duration::from_millis(250));
    assert!(
        world.runtime_is_at_rest(),
        "idle poll while disconnected must stay at rest"
    );
    world.advance(Duration::from_millis(250));
    assert!(
        world.runtime_is_at_rest(),
        "subsequent idle poll while disconnected must stay at rest"
    );
    assert_eq!(
        world.daemon.sent_of("garden_seeds_lookup").len(),
        1,
        "no lookup is sent while disconnected"
    );

    click(&mut world, "attn://seed/s-arc777");
    let notice = world
        .screen()
        .find(Target::key("notice.text"))
        .and_then(|n| n.name);
    assert!(
        notice
            .as_deref()
            .is_some_and(|text| text.contains("attn cannot find attn://seed/s-arc777")),
        "clicking an unresolved seed link while disconnected should notify via deferred NotSent, got notice={notice:?}"
    );
    assert_eq!(
        world.daemon.sent_of("garden_seeds_lookup").len(),
        1,
        "clicking while disconnected sends no lookup"
    );
    world.advance(Duration::from_millis(250));
    assert!(
        world.runtime_rests_for(Duration::from_secs(5)),
        "after deferred NotSent notice, no immediate wake or spin remains"
    );

    world.daemon.refuse_connections(false);
    world.advance(Duration::from_secs(6));
    assert_eq!(
        linked(&world),
        [
            to("s-arc777", "attn-seed:s-arc777"),
            to("the archived seed", "attn://seed/s-arc777"),
        ]
    );
    assert_eq!(
        world.daemon.sent_of("garden_seeds_lookup").len(),
        2,
        "reconnecting resolves the archived seed again"
    );
    assert!(world.runtime_is_at_rest());
}
