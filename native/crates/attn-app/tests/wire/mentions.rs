use attn_protocol::{
    DesktopPane, DesktopTileContentMessage, GardenSeedsChangedMessage, ProfileID, ReviewBundle,
    Seed, Session, SessionStateChangedMessage,
};
use attn_testkit::{Target, World, tree};
use rune::{Key, Mods};
use serde_json::{Value, json};

use super::asks::{ask, open_sheet, prose, question};
use super::bots::{bot, bot_session, with_bots};
use super::copy_ids::{
    Mark, answer, click_at, key, lines_to, mark_before, menu, middle, pick, press_secondary,
    right_click_at, takes_copied,
};
use super::garden::document_reply;
use super::ledger::ledger_daemon;
use super::markdown_ids::{click, document, links, open, opened_seeds, reads, said, to};
use super::terminal::{inputs, pane, showing};
use super::terminal_ids::{
    BUILDER, BUILDER_SHORT, MAPPER, SEED, STRANGER, agent, builder, held_accelerator, looks_up,
    mapped, mapper, resolves, sessions_shown,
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
    start_as(ASSISTANT, tile, asks)
}

/// A window with Ledger's chat beside `assistant`'s, which has `tile` under it.
fn start_as(assistant: &str, tile: Value, asks: Vec<attn_protocol::Ask>) -> World {
    let chat = |id: &str, session: &str| DesktopPane {
        session_id: attn_protocol::SessionID::new(session),
        kind: attn_protocol::LayoutPaneKind::Chat,
        ..pane(id, "")
    };
    let chatting = Session {
        kind: attn_protocol::SessionKind::Chat,
        ..agent(assistant, "Assistant")
    };
    let panes = vec![chat("bot", LEDGER), chat("chat", assistant)];
    let mut state = with_bots(showing(panes, "daemon-1"), true);
    state.desktops.as_mut().unwrap()[0].tree_json =
        tree::row([tree::pane("bot"), tree::below(tree::pane("chat"), tile)]).to_string();
    let known = [builder(), agent("s-other", "Someone else")].into_iter();
    state.sessions = Some(
        [
            bot_session(LEDGER, "ledger", "Ledger", "waiting_input"),
            chatting,
        ]
        .into_iter()
        .chain(known.filter(|s| s.id.as_str() != assistant))
        .collect(),
    );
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
    shows(world, session, &[("assistant", "a1", text)]);
}

/// Shows `session`'s chat with one message for each of `said`: who said it, its id and its words.
fn shows(world: &mut World, session: &str, said: &[(&str, &str, &str)]) {
    let row = |(at, (who, id, text)): (usize, &(&str, &str, &str))| json!({"_tag": who, "id": id, "entry": at + 1, "text": text});
    let rows: Vec<Value> = said.iter().enumerate().map(row).collect();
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
    open(&mut world, &slug);
    assert_eq!(opened_seeds(&world), [OTHER_SEED]);
    open(&mut world, &format!("attn-session:{BUILDER}"));
    assert_eq!(sessions_shown(&world), [BUILDER]);

    let mut world = start(page_of(READING_CODE), vec![]);
    assert_only_whole_names_are_marked(&world, "tile.m");
    open(&mut world, &slug);
    assert_eq!(opened_seeds(&world), [OTHER_SEED]);

    let words = vec![prose(&names_in_code())];
    let asks = vec![ask("a-1", ASSISTANT, "Which one?", 30, words)];
    let mut world = start(document(), asks);
    open_sheet(&mut world);
    assert_only_whole_names_are_marked(&world, "asks.ask");
    open(&mut world, &slug);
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

const TO_SEED: &str = "attn-seed:s-7k3f9m";
const TO_BUILDER: &str = "attn-session:3f9a2c4e-8b1d-4c6e-9a7f-2d5e8c1b4a6f";

/// Long enough that two clicks at one place are not a double click, which selects a word.
const BETWEEN_CLICKS: std::time::Duration = std::time::Duration::from_secs(1);

/// What the window did since the last look: what it copied, and what it opened.
fn took(world: &mut World, seen: &mut usize) -> (Option<String>, Vec<String>) {
    let mut opened = [opened_seeds(world), sessions_shown(world)].concat();
    let new = opened.split_off((*seen).min(opened.len()));
    *seen += new.len();
    (takes_copied(world), new)
}

fn copied(id: &str) -> (Option<String>, Vec<String>) {
    (Some(id.to_owned()), vec![])
}

fn opened(id: &str) -> (Option<String>, Vec<String>) {
    (None, vec![id.to_owned()])
}

fn nothing() -> (Option<String>, Vec<String>) {
    (None, vec![])
}

#[test]
fn the_letters_of_each_id_in_a_message_copy_it_and_its_mark_or_a_held_click_opens_it() {
    let mut world = start(document(), vec![]);
    world.listen_as_screen_reader();
    let text = format!("{SEED} first, `{SEED}` second and {BUILDER_SHORT} last");
    let said = [("user", "u1", text.as_str()), ("assistant", "a1", &text)];
    shows(&mut world, ASSISTANT, &said);
    let mut seen = 0;
    for (href, kind, id, what) in [
        (TO_SEED, Mark::Seed, SEED, SEED),
        (TO_BUILDER, Mark::Agent, BUILDER_SHORT, BUILDER),
    ] {
        let links = lines_to(&world, href);
        assert_eq!(links.len(), if id == SEED { 4 } else { 2 }, "{id}");
        for (nth, lines) in links.iter().enumerate() {
            let line = lines[0];
            let mut press = |at, mods| {
                world.advance(BETWEEN_CLICKS);
                click_at(&mut world, at, mods);
                took(&mut world, &mut seen)
            };
            assert_eq!(press(middle(line), Mods::NONE), copied(id), "{nth}");
            let held = held_accelerator();
            assert_eq!(press(middle(line), held), opened(what), "{nth}");
            let mark = mark_before(line, kind);
            assert_eq!(press(mark, Mods::NONE), opened(what), "the mark of {nth}");
            let gap = (line[0] - 1.0, mark.1);
            assert_eq!(press(gap, Mods::NONE), nothing(), "the gap of {nth}");

            right_click_at(&mut world, middle(line));
            let opens = match kind {
                Mark::Seed => "Open seed",
                Mark::Agent => "Open agent",
            };
            assert_eq!(menu(&world), ["Copy ID", opens]);
            pick(&mut world, Some("Copy ID"));
            assert_eq!(took(&mut world, &mut seen), copied(id), "{nth}");
            right_click_at(&mut world, middle(line));
            pick(&mut world, Some(opens));
            assert_eq!(took(&mut world, &mut seen), opened(what), "{nth}");
        }
    }
    assert!(world.opened_links().is_empty());
    world.advance(std::time::Duration::from_secs(3));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn each_line_of_a_wrapped_id_copies_its_short_form_and_only_its_first_has_a_mark() {
    let mut world = start(document(), vec![]);
    let wrapped = (1..60).find_map(|words| {
        let text = format!("{}{BUILDER} and {BUILDER}", "word ".repeat(words));
        says(&mut world, ASSISTANT, &text);
        let first = lines_to(&world, TO_BUILDER).swap_remove(0);
        (first.len() == 2).then_some(first)
    });
    let lines = wrapped.expect("a whole id wraps at some width");
    let mut seen = 0;
    for line in &lines {
        click_at(&mut world, middle(*line), Mods::NONE);
        assert_eq!(took(&mut world, &mut seen), copied(BUILDER_SHORT));
        assert_eq!(answer(&world).as_deref(), Some("Session id copied"));
    }
    let marks = [lines[0], lines[1]].map(|line| mark_before(line, Mark::Agent));
    click_at(&mut world, marks[1], Mods::NONE);
    assert_eq!(took(&mut world, &mut seen), nothing());
    click_at(&mut world, marks[0], Mods::NONE);
    assert_eq!(took(&mut world, &mut seen), opened(BUILDER));
}

#[test]
fn what_shows_of_an_id_at_the_edge_of_a_chat_acts_and_what_is_cut_off_does_not() {
    let mut world = start(document(), vec![]);
    let more = "\n\nmore".repeat(60);
    says(&mut world, ASSISTANT, &format!("See {SEED} now{more}"));
    let chat = world
        .screen()
        .bounds(Target::key("tile.chat.chat"))
        .unwrap();
    let (edge, inside) = (chat[1], middle(chat));
    let scrolls = |world: &mut World, by: f32| {
        world.gesture(|app| app.runtime.wheel(inside.0, inside.1, by));
        world.advance(BETWEEN_CLICKS);
    };
    scrolls(&mut world, 100_000.0);
    let line = lines_to(&world, TO_SEED)[0][0];
    scrolls(&mut world, edge - middle(line).1);
    let (letters, mark) = (middle(line).0, mark_before(line, Mark::Seed).0);
    let mut seen = 0;
    for (at, does) in [
        ((letters, edge + 3.0), copied(SEED)),
        ((mark, edge + 3.0), opened(SEED)),
        ((letters, edge - 3.0), nothing()),
        ((mark, edge - 3.0), nothing()),
    ] {
        click_at(&mut world, at, Mods::NONE);
        assert_eq!(took(&mut world, &mut seen), does, "{at:?}, edge {edge}");
    }
}

#[test]
fn a_mark_opens_what_it_marks_on_the_side_that_the_direction_of_the_text_puts_it() {
    let mut world = start(document(), vec![]);
    let text =
        format!("مرحبا بالعالم {SEED} نص عربي طويل [الخريطة](attn://seed/{OTHER_SEED}) نهاية");
    says(&mut world, ASSISTANT, &text);
    let mut seen = 0;
    for (href, id) in [
        (TO_SEED.to_owned(), SEED),
        (format!("attn://seed/{OTHER_SEED}"), OTHER_SEED),
    ] {
        let line = lines_to(&world, &href)[0][0];
        let (size, gap) = Mark::Seed.size_and_gap();
        let right = (line[0] + line[2] + gap + size / 2.0, middle(line).1);
        click_at(&mut world, right, Mods::NONE);
        assert_eq!(took(&mut world, &mut seen), opened(id));
        click_at(&mut world, mark_before(line, Mark::Seed), Mods::NONE);
        assert_eq!(took(&mut world, &mut seen), nothing());
    }
    let letters = middle(lines_to(&world, TO_SEED)[0][0]);
    click_at(&mut world, letters, Mods::NONE);
    assert_eq!(took(&mut world, &mut seen), copied(SEED));
}

#[test]
fn a_link_copies_only_the_id_of_what_it_opens_and_every_other_label_opens_it() {
    let mut world = start(document(), vec![]);
    let other = format!("attn://seed/{OTHER_SEED}");
    let mut seen = 0;
    for (label, does) in [
        ("the map", opened(OTHER_SEED)),
        (SEED, opened(OTHER_SEED)),
        (BUILDER_SHORT, opened(OTHER_SEED)),
        (OTHER_SEED, copied(OTHER_SEED)),
        (SLUG, copied(OTHER_SEED)),
    ] {
        says(
            &mut world,
            ASSISTANT,
            &format!("the map: [{label}]({other})"),
        );
        assert_eq!(links(&world, ASSISTANT_CHAT), [to(label, &other)]);
        world.advance(BETWEEN_CLICKS);
        click(&mut world, &other);
        assert_eq!(took(&mut world, &mut seen), does, "{label}");
    }

    let twin = Seed {
        id: "s-tw1n77".into(),
        ..other_seed("planted")
    };
    looks_up(
        &world.daemon,
        vec![mapped(), other_seed("planted"), twin.clone()],
    );
    garden(&mut world, vec![twin], &[SEED, OTHER_SEED, "s-tw1n77"]);
    says(&mut world, ASSISTANT, &format!("`{SLUG}` names two seeds"));
    assert_eq!(links(&world, ASSISTANT_CHAT), []);
}

#[test]
fn the_keyboard_and_a_screen_reader_copy_an_id_open_it_and_reach_its_menu() {
    use rune::a11y::Action;
    let mut world = start(document(), vec![]);
    world.listen_as_screen_reader();
    says(&mut world, ASSISTANT, &format!("See {SEED} now"));
    let acts = |world: &mut World, action: Action| {
        world.gesture(|app| {
            let took = (app.runtime).accessibility_action_by_role("link", SEED, action, None);
            assert_eq!(took, Ok(true), "{action:?}");
        })
    };
    let said = Some(format!("Seed id copied, {SEED}"));
    let mut seen = 0;
    acts(&mut world, Action::Click);
    assert_eq!(took(&mut world, &mut seen), copied(SEED));
    assert_eq!(world.said(), said);

    acts(&mut world, Action::Focus);
    let space = || Key::Text(" ".into());
    for (pressed, mods, does) in [
        (Key::Enter, Mods::NONE, copied(SEED)),
        (space(), Mods::NONE, copied(SEED)),
        (Key::Enter, held_accelerator(), opened(SEED)),
        (space(), held_accelerator(), opened(SEED)),
    ] {
        key(&mut world, pressed.clone(), mods);
        assert_eq!(took(&mut world, &mut seen), does, "{pressed:?} {mods:?}");
    }

    let shift = Mods {
        shift: true,
        ..Mods::NONE
    };
    key(&mut world, Key::Function(10), shift);
    assert_eq!(menu(&world), ["Copy ID", "Open seed"]);
    key(&mut world, Key::Enter, Mods::NONE);
    assert_eq!(took(&mut world, &mut seen), copied(SEED));
    assert_eq!(world.said(), said, "the menu's copy is announced too");
    assert!(menu(&world).is_empty());
}

#[test]
fn dragging_from_or_over_an_id_selects_its_letters_and_neither_copies_nor_opens_it() {
    for start_at in [1.0, -45.0] {
        let mut world = start(document(), vec![]);
        says(&mut world, ASSISTANT, &format!("See {SEED} now"));
        let line = lines_to(&world, TO_SEED)[0][0];
        let y = middle(line).1;
        let (from, to) = ((line[0] + start_at, y), (line[0] + line[2] - 0.5, y));
        world.gesture(|app| {
            app.drag_from(from, to);
            app.release(to);
        });
        assert_eq!(took(&mut world, &mut 0), nothing());
        let selected = super::asks::copied(&mut world).unwrap_or_default();
        assert!(selected.ends_with(SEED), "{selected:?}");
        assert_eq!(answer(&world), None, "the selection is what was copied");
    }
}

#[test]
fn an_id_in_the_header_only_copies_while_a_link_to_the_same_agent_under_it_opens() {
    let mut world = start_as(BUILDER, document(), vec![]);
    let text = format!("[Heron](attn://session/{BUILDER}) is {BUILDER_SHORT}");
    says(&mut world, BUILDER, &text);
    let mut seen = 0;
    for mods in [Mods::NONE, held_accelerator()] {
        super::copy_ids::click_holding(&mut world, BUILDER_SHORT, mods);
        assert_eq!(took(&mut world, &mut seen), copied(BUILDER_SHORT));
    }
    click(&mut world, &format!("attn://session/{BUILDER}"));
    assert_eq!(took(&mut world, &mut seen), opened(BUILDER));
    click(&mut world, TO_BUILDER);
    assert_eq!(took(&mut world, &mut seen), copied(BUILDER_SHORT));
}

#[test]
fn an_id_in_a_choice_copies_and_its_mark_opens_while_the_choice_stays_unpicked() {
    let label = format!("Ship {SEED} now");
    let asks = vec![ask(
        "a-1",
        ASSISTANT,
        "Which one?",
        30,
        vec![question("q1", "one", "Which one?", &[&label, "No"])],
    )];
    let mut world = start(document(), asks);
    open_sheet(&mut world);
    let choice = "asks.q.q1.choice.0";
    let line = lines_to(&world, TO_SEED)[0][0];
    let mut seen = 0;
    click_at(&mut world, middle(line), Mods::NONE);
    assert_eq!(took(&mut world, &mut seen), copied(SEED));
    assert!(!super::asks::checked(&world, choice));
    let after = (line[0] + line[2] + 12.0, middle(line).1);
    click_at(&mut world, after, Mods::NONE);
    assert!(super::asks::checked(&world, choice));
    super::asks::click(&mut world, "asks.q.q1.choice.1");
    assert!(!super::asks::checked(&world, choice));

    click_at(&mut world, mark_before(line, Mark::Seed), Mods::NONE);
    let title = world
        .screen()
        .get(Target::key("asks.panel.seed.head.title"));
    assert_eq!(title.name.as_deref(), Some("Map the uploader"));
    assert!(!super::asks::checked(&world, choice));
}

#[test]
fn an_id_in_a_choice_of_an_answered_ask_still_copies_and_its_mark_opens() {
    let label = format!("Ship {SEED} now");
    let asked = question("q1", "one", "Which one?", &[&label, "No"]);
    let asked = ask("a-1", ASSISTANT, "Which one?", 30, vec![asked]);
    let answers = vec![super::asks::picked("q1", &[&label])];
    let mut world = start(document(), vec![super::asks::replied(asked, answers, None)]);
    open_sheet(&mut world);
    super::asks::letter(&mut world, "r");
    let choice = "asks.q.q1.choice.0";
    let stands =
        |world: &World| super::asks::checked(world, choice) && super::asks::disabled(world, choice);
    assert!(stands(&world));
    let line = lines_to(&world, TO_SEED)[0][0];
    let mut seen = 0;
    click_at(&mut world, middle(line), Mods::NONE);
    assert_eq!(took(&mut world, &mut seen), copied(SEED));
    let [x, y, _, h] = world.rect("asks.q.q1.choice.1");
    let words = ((x + 30.0) as f32, (y + h / 2.0) as f32);
    click_at(&mut world, words, Mods::NONE);
    assert!(stands(&world), "the answer stays as it was sent");

    click_at(&mut world, mark_before(line, Mark::Seed), Mods::NONE);
    let panel = Target::key("asks.panel.seed.head.title");
    let title = world.screen().get(panel).name;
    assert_eq!(title.as_deref(), Some("Map the uploader"));
}

#[test]
fn a_press_that_wakes_the_window_acts_on_the_id_under_it() {
    let mut world = start(document(), vec![]);
    says(&mut world, ASSISTANT, &format!("Look at {SEED} now"));
    let line = lines_to(&world, TO_SEED)[0][0];
    let (letters, mark) = (middle(line), mark_before(line, Mark::Seed));
    let mut seen = 0;
    for (at, does) in [(letters, copied(SEED)), (mark, opened(SEED))] {
        world.advance(BETWEEN_CLICKS);
        world.gesture(|app| {
            app.runtime.settle_all();
            app.click_at(at);
        });
        assert_eq!(took(&mut world, &mut seen), does);
    }
    world.advance(BETWEEN_CLICKS);
    world.gesture(|app| {
        app.runtime.settle_all();
        press_secondary(app, letters);
    });
    assert_eq!(menu(&world), ["Copy ID", "Open seed"]);
}
