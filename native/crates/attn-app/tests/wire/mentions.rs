use attn_protocol::{
    DesktopPane, DesktopTileContentMessage, GardenSeedsChangedMessage, ProfileID, ReviewBundle,
    Seed, Session, SessionStateChangedMessage,
};
use attn_testkit::{Target, World, tree};
use serde_json::{Value, json};

use super::asks::{ask, open_sheet, prose, question};
use super::bots::{bot, bot_session, with_bots};
use super::garden::document_reply;
use super::ledger::ledger_daemon;
use super::markdown_ids::{click, document, links, opened_seeds, reads, said, to};
use super::terminal::{inputs, pane, showing};
use super::terminal_ids::{
    BUILDER, BUILDER_SHORT, MAPPER, SEED, STRANGER, agent, builder, looks_up, mapped, mapper,
    resolves, sessions_shown,
};

const READING: &str = "s-read77";
const READING_CODE: &str = "s-c0de77";
const OTHER_SEED: &str = "s-0ther7";
const SLUG: &str = "retry-the-uploads";
const LEDGER: &str = "s-ledger";
const ASSISTANT: &str = "sess-chat";
const LEDGER_CHAT: &str = "chat.s-ledger.a1";
const ASSISTANT_CHAT: &str = "chat.sess-chat.a1";

fn every_mention() -> String {
    format!(
        "[Heron](attn://session/{BUILDER}) has [the map](attn://seed/{SEED}), \
         [Ledger](attn://bot/ledger) counts, [the reviewer](attn://session/{MAPPER}) left. \
         {BUILDER_SHORT} reads `{SEED}`. Nobody has [the old bug](attn://seed/s-g0ne77), \
         [a stranger](attn://session/{STRANGER}) or [Penny](attn://bot/penny)."
    )
}

fn known_links() -> Vec<(String, String)> {
    vec![
        to("Heron", &format!("attn://session/{BUILDER}")),
        to("the map", &format!("attn://seed/{SEED}")),
        to("Ledger", "attn://bot/ledger"),
        to("the reviewer", &format!("attn://session/{MAPPER}")),
        to(BUILDER_SHORT, &format!("attn-session:{BUILDER}")),
        to(SEED, &format!("attn-seed:{SEED}")),
    ]
}

const KNOWN_MARKS: [&str; 6] = [
    "working",
    "harvested seed",
    "waiting input",
    "closed",
    "working",
    "harvested seed",
];

fn start(tile: Value, asks: Vec<attn_protocol::Ask>) -> World {
    let chat = |id: &str, session: &str| DesktopPane {
        session_id: attn_protocol::SessionID::new(session),
        kind: attn_protocol::LayoutPaneKind::Chat,
        ..pane(id, "")
    };
    let assistant = Session {
        kind: attn_protocol::SessionKind::Chat,
        ..agent(ASSISTANT, "Assistant")
    };
    let panes = vec![chat("bot", LEDGER), chat("chat", ASSISTANT)];
    let mut state = with_bots(showing(panes, "daemon-1"), true);
    state.desktops.as_mut().unwrap()[0].tree_json =
        tree::row([tree::pane("bot"), tree::below(tree::pane("chat"), tile)]).to_string();
    state.sessions = Some(vec![
        bot_session(LEDGER, "ledger", "Ledger", "waiting_input"),
        assistant,
        builder(),
        agent("s-other", "Someone else"),
    ]);
    state.bots = Some(vec![bot("ledger", "Ledger", LEDGER)]);
    state.seeds = Some(vec![mapped(), other_seed("planted")]);
    state.seeds_total = Some(2);
    state.asks = Some(asks);
    let daemon = ledger_daemon(state, vec![mapper()]);
    daemon.on("seed_document_get", |r| {
        let page = |id: &str, body: String| Seed {
            id: id.into(),
            title: "What the map says".into(),
            body,
            ..mapped()
        };
        let seed = match r["seed_id"].as_str() {
            Some(READING) => page(READING, every_mention()),
            Some(READING_CODE) => page(READING_CODE, names_in_code()),
            Some(OTHER_SEED) => other_seed("planted"),
            _ => mapped(),
        };
        document_reply(r, Some(seed))
    });
    resolves(&daemon, vec![mapper()]);
    looks_up(&daemon, vec![mapped(), other_seed("planted")]);
    let mut world = World::start_sized(daemon, (1800.0, 900.0));
    world.open_desktop();
    world
}

fn other_seed(status: &str) -> Seed {
    Seed {
        id: OTHER_SEED.into(),
        title: "Something else".into(),
        step_slug: SLUG.into(),
        status: status.into(),
        ..mapped()
    }
}

fn says(world: &mut World, session: &str, text: &str) {
    let rows = json!([{"_tag": "assistant", "id": "a1", "entry": 1, "text": text}]);
    let timeline = json!({"conversation": "c1", "rows": rows, "state": {}});
    let load = json!([{"_tag": "timeline", "timeline": timeline}]);
    (world.daemon).deliver(&format!("wire-client/{session}"), 1, true, &load);
    world.settle();
}

fn marks(world: &World, within: &str) -> Vec<String> {
    let parts = world.screen().descendants(Target::key(within)).into_iter();
    parts
        .filter(|n| n.role == "image")
        .filter_map(|n| n.name)
        .collect()
}

fn assert_mentions_are_marked(world: &World, within: &str) {
    assert_eq!(links(world, within), known_links(), "{within}");
    assert_eq!(marks(world, within), KNOWN_MARKS, "{within}");
}

fn chatting() -> World {
    let mut world = start(document(), vec![]);
    says(&mut world, LEDGER, &every_mention());
    says(&mut world, ASSISTANT, &every_mention());
    world
}

#[test]
fn a_chat_marks_each_thing_its_agent_names_with_its_state_and_leaves_what_is_gone_as_words() {
    let world = chatting();
    assert_mentions_are_marked(&world, LEDGER_CHAT);
    assert_mentions_are_marked(&world, ASSISTANT_CHAT);
    let asked = world.daemon.sent_of("resolve_sessions");
    let of_mapper = asked.iter().filter(|r| r.to_string().contains(MAPPER));
    assert_eq!(of_mapper.count(), 1, "a closed session is asked for once");
}

#[test]
fn a_press_on_a_mention_opens_the_agent_the_bots_chat_the_seed_or_the_closed_agents_card() {
    let mut world = chatting();
    click(&mut world, &format!("attn://session/{BUILDER}"));
    assert_eq!(sessions_shown(&world), [BUILDER]);
    click(&mut world, "attn://bot/ledger");
    assert_eq!(sessions_shown(&world), [BUILDER, LEDGER]);
    click(&mut world, &format!("attn://seed/{SEED}"));
    assert_eq!(opened_seeds(&world), [SEED]);
    click(&mut world, &format!("attn://session/{MAPPER}"));
    assert_eq!(
        said(&world, "name").as_deref(),
        Some("Map where uploads retry")
    );
    assert_eq!(inputs(&world), []);
}

#[test]
fn a_link_in_the_form_terminals_take_names_the_seed_or_agent_and_any_other_address_stays_a_site() {
    let here = |rest: &str| format!("http://attn.localhost/#{rest}");
    let (seed, session) = (
        here(&format!("seed/{SEED}")),
        here(&format!("session/{BUILDER}")),
    );
    let port = format!("http://attn.localhost:4300/#seed/{SEED}");
    let gone = here("seed/s-g0ne77");
    let mut world = start(document(), vec![]);
    says(
        &mut world,
        LEDGER,
        &format!(
            "[the map]({seed}), [Heron]({session}), [a server]({port}), [the old bug]({gone})."
        ),
    );
    assert_eq!(marks(&world, LEDGER_CHAT), ["harvested seed", "working"]);
    assert_eq!(
        links(&world, LEDGER_CHAT),
        [
            to("the map", &seed),
            to("Heron", &session),
            to("a server", &port)
        ]
    );
    click(&mut world, &seed);
    assert_eq!(opened_seeds(&world), [SEED]);
    click(&mut world, &session);
    assert_eq!(sessions_shown(&world), [BUILDER]);
}

fn page_of(seed: &str) -> Value {
    json!({"type": "tile", "tile_id": "m", "tile_kind": "seed", "tile_params": seed})
}

#[test]
fn a_seeds_page_and_a_review_mark_what_they_name() {
    let mut world = start(page_of(READING), vec![]);
    world.settle();
    assert_mentions_are_marked(&world, "tile.m");

    let mut world = start(document(), vec![]);
    world.daemon.emit(DesktopTileContentMessage {
        desktop_id: "d1".into(),
        tile_id: "m".into(),
        tile_kind: "markdown".into(),
        path: "/work/plan.md".into(),
        content: format!(
            "---\nattn: review\nrepository: /repo\n---\n\n{}\n",
            every_mention()
        ),
        review: Some(ReviewBundle {
            frame: "brief".into(),
            repository: "/repo".into(),
            head: "9f3a7e2".into(),
            ..ReviewBundle::default()
        }),
        ..DesktopTileContentMessage::new()
    });
    world.settle();
    assert_mentions_are_marked(&world, "tile.m");
}

#[test]
fn a_mention_in_an_editor_is_an_ordinary_link_that_opens_what_it_names() {
    let mut world = start(document(), vec![]);
    reads(&mut world, &every_mention());
    assert!(links(&world, "tile.m").contains(&to("Ledger", "attn://bot/ledger")));
    assert_eq!(marks(&world, "tile.m"), Vec::<String>::new());
    click(&mut world, "attn://bot/ledger");
    click(&mut world, &format!("attn://session/{BUILDER}"));
    assert_eq!(sessions_shown(&world), [LEDGER, BUILDER]);
}

#[test]
fn code_that_is_a_link_in_an_ask_stays_the_one_link_it_was_written_as() {
    let site = "https://example.test/map";
    let written = format!("[`{SEED}`](attn://seed/{SEED}) or [`{SEED}`]({site})?");
    let mut world = start(
        document(),
        vec![ask(
            "a-1",
            ASSISTANT,
            "Which one?",
            30,
            vec![question("q1", "one", &written, &["Yes", "No"])],
        )],
    );
    open_sheet(&mut world);
    assert_eq!(
        links(&world, "asks.ask"),
        [to(SEED, &format!("attn://seed/{SEED}")), to(SEED, site)]
    );
    assert_eq!(marks(&world, "asks.ask"), ["harvested seed"]);
}

#[test]
fn an_ask_marks_what_its_words_and_its_questions_name_and_a_bot_shows_its_card() {
    let asks = vec![ask(
        "a-1",
        ASSISTANT,
        "Which one?",
        30,
        vec![
            prose(&every_mention()),
            question("q1", "one", &every_mention(), &["Yes", "No"]),
        ],
    )];
    let mut world = start(document(), asks);
    open_sheet(&mut world);
    let twice = |once: Vec<(String, String)>| [once.clone(), once].concat();
    assert_eq!(links(&world, "asks.ask"), twice(known_links()));
    assert_eq!(marks(&world, "asks.ask"), KNOWN_MARKS.repeat(2));
    click(&mut world, "attn://bot/ledger");
    assert_eq!(said(&world, "name").as_deref(), Some("Ledger"));
    world.gesture(|app| app.press("escape"));
    assert!(world.screen().find(Target::key("asks.ask")).is_some());
    assert_eq!(sessions_shown(&world), Vec::<String>::new());
}

fn names_in_code() -> String {
    format!(
        "`{SEED}`, `{SLUG}` and `{BUILDER}` are named. \
         `attn seed show {SEED}`, `s-n0ne77` and `no-such-slug` are code.\n\n```\n{SEED}\n```"
    )
}

fn assert_only_whole_names_are_marked(world: &World, within: &str) {
    let linked = [
        to(SEED, &format!("attn-seed:{SEED}")),
        to(SLUG, &format!("attn-seed:{OTHER_SEED}")),
        to(BUILDER, &format!("attn-session:{BUILDER}")),
    ];
    assert_eq!(links(world, within), linked, "{within}");
    let states = ["harvested seed", "planted seed", "working"];
    assert_eq!(marks(world, within), states, "{within}");
}

#[test]
fn code_that_is_nothing_but_a_known_id_or_slug_is_a_mention_and_other_code_stays_code() {
    let slug = format!("attn-seed:{OTHER_SEED}");

    let mut world = start(document(), vec![]);
    says(&mut world, ASSISTANT, &names_in_code());
    assert_only_whole_names_are_marked(&world, ASSISTANT_CHAT);
    click(&mut world, &slug);
    assert_eq!(opened_seeds(&world), [OTHER_SEED]);
    click(&mut world, &format!("attn-session:{BUILDER}"));
    assert_eq!(sessions_shown(&world), [BUILDER]);

    let mut world = start(page_of(READING_CODE), vec![]);
    assert_only_whole_names_are_marked(&world, "tile.m");
    click(&mut world, &slug);
    assert_eq!(opened_seeds(&world), [OTHER_SEED]);

    let words = vec![prose(&names_in_code())];
    let asks = vec![ask("a-1", ASSISTANT, "Which one?", 30, words)];
    let mut world = start(document(), asks);
    open_sheet(&mut world);
    assert_only_whole_names_are_marked(&world, "asks.ask");
    click(&mut world, &slug);
    let title = world
        .screen()
        .get(Target::key("asks.panel.seed.head.title"));
    assert_eq!(title.name.as_deref(), Some("Something else"));
}

/// The widest line of one ink that `key` draws, in pixels: an underline, where nothing else in
/// it is a rule. The ink that fills most of the picture is the page.
fn widest_line(world: &mut World, key: &str) -> usize {
    let (width, _, drawn) = (world.pixels_when(key, |_| true).to_rgba()).expect("pixels");
    let inks = drawn.as_chunks::<4>().0;
    let mut page = std::collections::HashMap::<[u8; 4], usize>::new();
    for ink in inks {
        *page.entry(*ink).or_default() += 1;
    }
    let page = page.into_iter().max_by_key(|(_, n)| *n).map(|(ink, _)| ink);
    let rows = inks.chunks_exact(width as usize);
    let runs = rows.flat_map(|row| row.chunk_by(|a, b| a == b));
    runs.filter(|run| Some(run[0]) != page)
        .map(<[_]>::len)
        .max()
        .unwrap_or(0)
}

#[test]
fn a_mention_written_as_code_is_underlined_at_rest_and_other_code_is_not() {
    let mut world = start(document(), vec![]);
    says(&mut world, ASSISTANT, "`s-n0ne77` and more words");
    let code = widest_line(&mut world, ASSISTANT_CHAT);
    says(&mut world, ASSISTANT, &format!("`{SEED}` and more words"));
    let mention = widest_line(&mut world, ASSISTANT_CHAT);
    assert!(
        mention > 4 * code,
        "{mention} pixels under a mention, {code} in other code"
    );
}

fn turns(world: &mut World, id: &str, state: &str) {
    let mut session = match id {
        BUILDER => builder(),
        id => agent(id, "Someone else"),
    };
    session.state = attn_protocol::SessionState::from_wire(state);
    world.daemon.emit(SessionStateChangedMessage {
        session,
        ..SessionStateChangedMessage::new()
    });
    world.settle();
}

fn garden(world: &mut World, seeds: Vec<Seed>, order: &[&str]) {
    world.daemon.emit(GardenSeedsChangedMessage {
        profile_id: ProfileID::new("work"),
        order: order.iter().map(|id| (*id).to_owned()).collect(),
        seeds,
        total: 2,
        ..GardenSeedsChangedMessage::new()
    });
    world.settle();
}

#[test]
fn a_mark_follows_the_state_of_what_it_marks() {
    let mut world = chatting();
    turns(&mut world, BUILDER, "pending_approval");
    let growing = Seed {
        status: "growing".into(),
        ..mapped()
    };
    garden(&mut world, vec![growing], &[SEED, "s-0ther7"]);
    for chat in [LEDGER_CHAT, ASSISTANT_CHAT] {
        assert_eq!(
            marks(&world, chat),
            [
                "pending approval",
                "growing seed",
                "waiting input",
                "closed",
                "pending approval",
                "growing seed"
            ]
        );
    }
    assert!(world.runtime_is_at_rest());
}
