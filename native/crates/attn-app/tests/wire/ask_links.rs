use attn_app::browser::PageId;
use attn_protocol::{
    ModuleDataChange, ModuleDataChangedEvent, ProfileID, Seed, SettingsUpdatedMessage,
};
use attn_testkit::{Daemon, Target, World};
use rune::Mods;
use serde_json::{Value, json};

use super::asks::{ask, click, field_text, has, name, open_sheet, prose, question, type_into};
use super::browser::{daemon_of, initial_state, start_on};
use super::copy_ids::{click_at, lines_to, middle, takes_copied};
use crate::wire::mac;

const ARTIFACT: &str = "attn://artifact/art-m0qake#b";
const SURFACE: &str = "attn://surface/sf-ask001";
const SEED: &str = "attn://seed/s-cache1";
const PAGE: &str = "https://example.com/notes";
const ANSWER: &str = "asks.q.q1.text.field";

fn daemon() -> Daemon {
    let words = format!(
        "[the plan](/far/plan.md), [the log](/far/run.log), [the clip](/far/clip.mp4), \
         [the shot](/far/shot.png), [the seed]({SEED}), [the items]({SURFACE}), \
         [the layouts]({ARTIFACT}) and [the notes]({PAGE})"
    );
    let parts = vec![prose(&words), question("q1", "text", "Ready?", &[])];
    let mut state = initial_state(attn_testkit::tree::pane("a"), &[]);
    (state.settings.get_or_insert_default()).extend(super::video_player::video_openers());
    let mut asked = ask("a-1", "s-a", "First", 5, parts);
    asked.base_dir = "/far".into();
    state.asks = Some(vec![asked]);
    state.seeds = Some(vec![super::garden::seed(
        "s-cache1",
        "Cache store migration",
    )]);
    let daemon = daemon_of(state);
    daemon.name_artifact("art-m0qake", "layouts");
    daemon.publish_artifact("art-m0qake", 1);
    daemon.on_file_open(|at| {
        let path = at["path"]["path"].as_str().unwrap_or_default();
        Ok(match path {
            "/far/shot.png" => super::chat_pictures::png(4, 3),
            _ => b"words\n".to_vec(),
        })
    });
    daemon.on("tile_document_read", |asked| {
        json!({"event": "tile_document_read_result", "request_id": asked["request_id"], "success": true, "content": "words\n", "hash": "h-1"})
    });
    daemon.on("desktop_dock_tile", |asked| {
        json!({"event": "profile_action_result", "request_id": asked["request_id"], "success": true})
    });
    daemon
}

fn half_answered() -> World {
    let (mut world, _engine) = start_on(daemon());
    world.daemon.emit(super::video_player::video_module());
    world.settle();
    open_sheet(&mut world);
    type_into(&mut world, ANSWER, "half a ");
    world
}

fn press(world: &mut World, link: &str) {
    world.gesture(|app| app.click(Target::key(link)));
    world.settle();
}

fn docked(world: &World) -> Vec<Value> {
    (world.daemon.sent_of("desktop_dock_tile").into_iter())
        .map(|sent| sent["tile_kind"].clone())
        .collect()
}

fn links() -> Vec<(&'static str, &'static str, &'static str)> {
    let mut links = vec![
        ("/far/plan.md", "plan.md", "markdown"),
        ("/far/run.log", "run.log", "notebook"),
        (SEED, "Cache store migration", "seed"),
        (SURFACE, "sf-ask001", "surface"),
        (ARTIFACT, "layouts", "artifact"),
        (PAGE, "example.com", "browser"),
    ];
    if mac() {
        links.push(("/far/clip.mp4", "clip.mp4", "module"));
    }
    links
}

#[test]
fn everything_an_ask_links_opens_as_a_tab_beside_it_and_a_half_written_answer_stays() {
    let mut world = half_answered();
    for (at, (link, tab, _)) in links().into_iter().enumerate() {
        press(&mut world, link);
        let key = format!("asks.panel.tab.{at}");
        assert!(has(&world, &key), "{link}:\n{}", world.screen());
        world.settle_until("the tab says what it shows", |world| {
            name(world, &key) == tab
        });
        assert_eq!(field_text(&world, ANSWER), "half a ", "{link}");
        assert_eq!(docked(&world), Vec::<Value>::new(), "{link}");
    }

    press(&mut world, "/far/shot.png");
    let caption = name(&world, "gallery.caption.0");
    assert!(caption.contains("shot.png"), "{caption}");
    world.gesture(|app| app.press("escape"));
    assert!(!has(&world, "gallery.caption.0"));
    assert_eq!(field_text(&world, ANSWER), "half a ");
    assert!(world.opened_links().is_empty());
}

fn with_a_drawn_surface() -> World {
    let mut world = half_answered();
    world.daemon.emit(ModuleDataChangedEvent {
        module: "_surface".into(),
        profile_id: ProfileID::new("work"),
        changes: vec![ModuleDataChange {
            path: vec!["sf-ask001".into()],
            value: Some(json!({"title": "Release review", "nodes": {
                "tag": {"k": "field", "parent": "", "at": "a0", "p": {"label": "Release tag"}},
                "who": {"k": "field", "parent": "", "at": "a1", "p": {"label": "Released by"}},
            }})),
        }],
        ..ModuleDataChangedEvent::new()
    });
    press(&mut world, SURFACE);
    assert_eq!(name(&world, "asks.panel.tab.0"), "Release review");
    world
}

fn surface_field(world: &World, node: &str) -> Option<String> {
    let name = format!("a-1-surface-sf-ask001/_surface.sf-ask001/{node}");
    let field = Target::role("text-input").name(&name);
    world.screen().find(field).and_then(|field| field.value)
}

#[test]
fn a_surface_an_ask_links_takes_the_keyboard_and_escape_gives_it_back_to_the_question() {
    let mut world = with_a_drawn_surface();
    world.gesture(|app| app.type_text("v2.4.0"));
    world.gesture(|app| app.press("tab"));
    world.gesture(|app| app.type_text("Robin"));
    world.gesture(|app| app.press("escape"));
    world.gesture(|app| app.press("escape"));
    world.gesture(|app| app.type_text("thought"));
    assert_eq!(field_text(&world, ANSWER), "half a thought");
    assert_eq!(surface_field(&world, "tag"), Some("v2.4.0".into()));
    assert_eq!(surface_field(&world, "who"), Some("Robin".into()));
}

#[test]
fn an_answer_typed_after_a_surface_opened_stays_in_the_answer_when_the_daemon_reports_something() {
    let mut world = with_a_drawn_surface();
    world.gesture(|app| app.click(Target::key(ANSWER)));
    let settings = [("theme", "dark")];
    world.daemon.emit(SettingsUpdatedMessage {
        settings: Some(settings.map(|(k, v)| (k.to_owned(), v.to_owned())).into()),
        ..SettingsUpdatedMessage::new()
    });
    world.settle();
    world.gesture(|app| app.type_text("thought"));
    let answer = field_text(&world, ANSWER);
    assert!(answer.contains("thought"), "{answer}");
}

#[test]
fn move_to_desktop_makes_a_tile_of_any_tab_and_the_ask_keeps_its_half_written_answer() {
    for (link, _, kind) in links() {
        let mut world = half_answered();
        press(&mut world, link);
        click(&mut world, "asks.panel.move");
        assert!(!has(&world, "asks.sheet"), "{link}");
        match kind {
            "markdown" => {
                let sent = world.daemon.sent_of("open_markdown");
                assert_eq!(sent.len(), 1, "{link}");
                assert_eq!(sent[0]["path"], link);
            }
            "seed" => {
                let sent = world.daemon.sent_of("open_seed");
                assert_eq!(sent.len(), 1, "{link}");
                assert_eq!(sent[0]["seed_id"], "s-cache1");
            }
            _ => assert_eq!(docked(&world), [kind], "{link}"),
        }
        open_sheet(&mut world);
        assert!(!has(&world, "asks.panel"), "{link}");
        assert_eq!(field_text(&world, ANSWER), "half a ", "{link}");
    }
}

#[test]
fn a_link_in_a_seed_open_beside_two_asks_opens_beside_the_ask_on_screen() {
    let words = format!("[the seed]({SEED})");
    let mut state = initial_state(attn_testkit::tree::pane("a"), &[]);
    let asked = |id: &str| ask(id, "s-a", id, 5, vec![prose(&words)]);
    state.asks = Some(vec![asked("a-1"), asked("a-2")]);
    state.seeds = Some(vec![super::garden::seed(
        "s-cache1",
        "Cache store migration",
    )]);
    let daemon = daemon_of(state);
    daemon.on("seed_document_get", |request| {
        let seed = Seed {
            body: "Read [the plan](file:///far/plan.md).".into(),
            ..super::garden::seed("s-cache1", "Cache store migration")
        };
        super::garden::logged(request, seed, "[the log](file:///far/log.md)")
    });
    daemon.on("tile_document_read", |asked| {
        json!({"event": "tile_document_read_result", "request_id": asked["request_id"], "success": true, "content": "words\n", "hash": "h-1"})
    });
    let (mut world, _engine) = start_on(daemon);
    open_sheet(&mut world);
    for row in ["asks.row.a-1", "asks.row.a-2"] {
        click(&mut world, row);
        press(&mut world, SEED);
    }

    click(&mut world, "asks.row.a-1");
    press(&mut world, "file:///far/plan.md");
    assert!(has(&world, "asks.panel.tab.1"));
    assert_eq!(name(&world, "asks.panel.tab.1"), "plan.md");

    click(&mut world, "asks.panel.tab.0");
    click(&mut world, "asks.row.a-2");
    press(&mut world, "file:///far/log.md");
    assert!(has(&world, "asks.panel.tab.1"));
    assert_eq!(name(&world, "asks.panel.tab.1"), "log.md");
}

#[test]
fn a_link_in_an_ask_that_a_tile_draws_opens_beside_that_tile_while_the_asks_are_closed() {
    let mut drawn = super::ask_terminals::the_drawn_ask();
    drawn.parts = vec![prose(&format!("[the layouts]({ARTIFACT})"))];
    let mut state = super::ask_terminals::drawing_state(None);
    state.asks = Some(vec![drawn]);
    let daemon = daemon_of(state);
    daemon.name_artifact("art-m0qake", "layouts");
    daemon.publish_artifact("art-m0qake", 1);
    let (mut world, _engine) = start_on(daemon);
    world.open_desktop();
    super::ask_terminals::draw_the_ask(&mut world);
    press(&mut world, ARTIFACT);
    let sent = world.daemon.sent_of("desktop_dock_tile");
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["tile_kind"], "artifact");
    assert_eq!(sent[0]["anchor_id"], "choice-tile");
    open_sheet(&mut world);
    assert!(has(&world, "asks.ask") && !has(&world, "asks.panel"));
}

#[test]
fn both_addresses_of_a_seed_open_it_beside_an_ask_and_its_saved_reply_without_a_browser() {
    const ID: &str = "s-cache1";
    let here = format!("http://attn.localhost/#seed/{ID}");
    let words = format!("[the migration]({SEED}), [the same one]({here})");
    let parts = vec![prose(&words), question("q1", "text", "Ready?", &[])];
    let asked = ask("a-1", "s-a", "First", 5, parts);
    let answer = attn_protocol::AskAnswer {
        key: "q1".into(),
        text: Some(format!("Yes, **after** {ID}")),
        ..attn_protocol::AskAnswer::default()
    };
    let reply = super::asks::replied(asked.clone(), vec![answer], Some(&format!("{ID} first")));
    for (ask, saved) in [(asked, false), (reply, true)] {
        let mut state = initial_state(attn_testkit::tree::pane("a"), &[]);
        state.asks = Some(vec![ask]);
        state.seeds = Some(vec![super::garden::seed(ID, "Cache store migration")]);
        let (mut world, engine) = start_on(daemon_of(state));
        open_sheet(&mut world);
        if saved {
            super::asks::letter(&mut world, "r");
            let typed = world.screen().get(Target::key("asks.q.q1.text"));
            let typed = typed.value.unwrap_or_default();
            assert_eq!(typed, format!("Yes, **after** {ID}"));
            let ids = lines_to(&world, &format!("attn-seed:{ID}"));
            assert_eq!(ids.len(), 2, "one in the answer and one in the note");
            for lines in ids {
                click_at(&mut world, middle(lines[0]), Mods::NONE);
                assert_eq!(takes_copied(&mut world).as_deref(), Some(ID));
            }
        }
        for href in [SEED, here.as_str()] {
            press(&mut world, href);
            assert_eq!(name(&world, "asks.panel.tab.0"), "Cache store migration");
            assert!(!has(&world, "asks.panel.tab.1"), "{href} is the same seed");
        }
        assert_eq!(docked(&world), Vec::<Value>::new());
        assert!(world.opened_links().is_empty());
        assert_eq!(engine.of(&PageId::Asks), [], "no web preview opens");
    }
}
