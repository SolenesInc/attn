use std::collections::BTreeMap;
use std::time::Duration;

use attn_app::{Action, Binding, Keymap};
use attn_protocol::{
    Desktop, DesktopPane, DesktopTileContentMessage, InitialStateMessage, Profile,
    ProfileArrangementChangedMessage, ProfileID, Session, SettingsUpdatedMessage,
};
use attn_testkit::tree::{pane, row};
use attn_testkit::{Daemon, Target, World};
use rune::prefs::Prefs;
use serde_json::{Value, json};

const HERE: &str = "work/desktop_1";
const AWAY: &str = "work/desktop_2";
const FAR: &str = "work/desktop_3";
const SIDE: &str = "side/desktop_1";
const PLAN: &str = "/repo/plan.md";
const SCROLL: &str = "notebook.tile.m.scroll";

fn document_tile(id: &str) -> Value {
    json!({
        "type": "tile",
        "tile_id": id,
        "tile_kind": "markdown",
        "tile_params": json!({ "path": PLAN }).to_string(),
    })
}

fn desktop(id: &str, tree: Value) -> Desktop {
    let slot = id.rsplit('_').next().unwrap();
    Desktop {
        id: id.into(),
        profile_id: ProfileID::new(id.split('/').next().unwrap()),
        name: format!("Desktop {slot}"),
        shortcut_slot: slot.parse().ok(),
        order_key: slot.into(),
        tree_json: tree.to_string(),
        active_pane_id: "a".into(),
        panes: vec![DesktopPane {
            desktop_id: id.into(),
            pane_id: "a".into(),
            runtime_id: attn_protocol::TerminalID::new(format!("r-{id}")),
            session_id: attn_protocol::SessionID::new("s-a"),
            kind: attn_protocol::LayoutPaneKind::Agent,
            ..DesktopPane::default()
        }],
        revision: 1,
        ..Desktop::default()
    }
}

fn profile(current: &str) -> Profile {
    let id = current.split('/').next().unwrap();
    Profile {
        id: ProfileID::new(id),
        name: id.into(),
        current_desktop_id: current.into(),
        ..Profile::default()
    }
}

fn desktops(profile: &str) -> Vec<Desktop> {
    match profile {
        "work" => vec![
            desktop(HERE, row(vec![pane("a"), document_tile("m")])),
            desktop(AWAY, row(vec![pane("a")])),
            desktop(FAR, row(vec![pane("a")])),
        ],
        _ => vec![desktop(SIDE, row(vec![pane("a")]))],
    }
}

fn paragraphs() -> String {
    (0..100)
        .map(|n| format!("Paragraph {n} of a long plan.\n\n"))
        .collect()
}

fn content(tile: &str, text: &str) -> DesktopTileContentMessage {
    DesktopTileContentMessage {
        desktop_id: HERE.into(),
        tile_id: tile.into(),
        tile_kind: "markdown".into(),
        path: PLAN.into(),
        content: text.into(),
        ..DesktopTileContentMessage::new()
    }
}

fn daemon() -> Daemon {
    super::palette::daemon(
        InitialStateMessage {
            selected_profile_id: Some(ProfileID::new("work")),
            profiles: Some(vec![profile(HERE), profile(SIDE)]),
            sessions: Some(vec![Session {
                id: attn_protocol::SessionID::new("s-a"),
                label: "Agent a".into(),
                directory: "/repo".into(),
                profile_id: ProfileID::new("work"),
                ..Session::default()
            }]),
            desktops: Some(desktops("work")),
            ..InitialStateMessage::new()
        },
        vec![],
    )
}

fn started_on(prefs: Prefs) -> World {
    let mut world = World::start_sized_with_prefs(daemon(), (1600.0, 900.0), prefs);
    world.open_desktop();
    world
}

fn start() -> World {
    let mut world = started_on(attn_app::whats_new::seen_prefs());
    world.daemon.emit(content("m", &paragraphs()));
    world.settle();
    world
}

fn arrangement(to: &str, desktops: Vec<Desktop>) -> ProfileArrangementChangedMessage {
    ProfileArrangementChangedMessage {
        profile: profile(to),
        desktops,
        ..ProfileArrangementChangedMessage::new()
    }
}

fn settings(to: &str) -> SettingsUpdatedMessage {
    SettingsUpdatedMessage {
        profile_id: to.split('/').next().map(str::to_owned).map(ProfileID::new),
        settings: Some(BTreeMap::new()),
        ..SettingsUpdatedMessage::new()
    }
}

fn go(world: &mut World, to: &str) {
    go_among(world, to, desktops(to.split('/').next().unwrap()));
}

fn go_among(world: &mut World, to: &str, desktops: Vec<Desktop>) {
    world.daemon.emit(arrangement(to, desktops));
    world.daemon.emit(settings(to));
    world.settle();
}

fn scrolled(world: &World) -> Option<f32> {
    world.screen().scrolled(Target::key(SCROLL))
}

fn scroll_to(world: &mut World, view: &'static str, y: f32) {
    world.gesture(|d| {
        d.update(move |_, tx| {
            tx.instant();
            tx.scroll_to_y(view, y);
        })
    });
    world.settle();
}

fn read_down(world: &mut World) {
    scroll_to(world, SCROLL, 1510.0);
    assert_eq!(scrolled(world), Some(1510.0));
}

/// The paragraph at the top of a tile's document, and how far below the view's top it starts.
fn top_line(world: &World, tile: &str) -> (String, f32) {
    let elements = world.runtime().elements();
    let view = format!("notebook.tile.{tile}.scroll");
    let shown = elements.iter().filter(|e| !e.exiting);
    let view = (shown.clone())
        .find(|e| e.key.as_ref() == Some(&view))
        .expect("the document");
    let inside = format!("{}/", view.path);
    shown
        .filter(|e| e.path.starts_with(&inside) && e.rect[1] + e.rect[3] > view.rect[1] + 0.5)
        .filter_map(|e| Some((e.text.clone()?, e.rect[1] - view.rect[1])))
        .filter(|(words, _)| words.starts_with("Paragraph"))
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .expect("a paragraph")
}

fn press(world: &mut World, action: Action) {
    let ev = match Keymap::from_setting(None, attn_testkit::platform()).binding(&action) {
        Some(Binding::Chord(chord)) => attn_testkit::key_event(&chord),
        other => panic!("{} has no single chord: {other:?}", action.id()),
    };
    world.gesture(|app| app.key(ev));
    world.settle();
}

#[test]
fn a_document_is_where_it_was_left_in_the_first_frame_that_shows_it_again() {
    for (case, stops) in [
        ("another desktop", vec![AWAY]),
        ("two desktops away", vec![AWAY, FAR]),
        ("another profile", vec![SIDE]),
        ("another profile, then another desktop", vec![SIDE, AWAY]),
    ] {
        let mut world = start();
        read_down(&mut world);
        for stop in stops {
            go(&mut world, stop);
            assert_eq!(scrolled(&world), None, "{case}");
        }
        world.deliver_one_frame(arrangement(HERE, desktops("work")));
        if scrolled(&world).is_none() {
            world.daemon.emit(settings(HERE));
            world.deliver_one_frame(content("m", &paragraphs()));
        }
        assert_eq!(scrolled(&world), Some(1510.0), "{case}: the first frame");
        world.settle();
        world.advance(Duration::from_secs(2));
        assert_eq!(scrolled(&world), Some(1510.0), "{case}: at rest");
        assert!(world.runtime_is_at_rest(), "{case}");
    }

    let mut world = start();
    read_down(&mut world);
    world.gesture(|d| d.click(Target::key("sidebar.home")));
    world.settle();
    assert_eq!(scrolled(&world), None, "Home");
    world.gesture(|d| d.click(Target::key("sidebar.desktop.work/desktop_1")));
    world.settle();
    assert_eq!(scrolled(&world), Some(1510.0), "after Home");

    let mut world = start();
    read_down(&mut world);
    press(&mut world, Action::TerminalToggleMaximize);
    assert_eq!(scrolled(&world), None, "the agent alone");
    press(&mut world, Action::TerminalToggleMaximize);
    assert_eq!(scrolled(&world), Some(1510.0), "after the agent alone");
}

#[test]
fn a_document_popped_out_and_brought_back_stays_at_its_paragraph() {
    let mut world = start();
    read_down(&mut world);
    let (paragraph, _) = top_line(&world, "m");
    let mut out = desktops("work");
    let mut tile = document_tile("m");
    tile["window"] = json!({"x": 60.0, "y": 60.0, "width": 900.0, "height": 700.0});
    out[0] = Desktop {
        revision: 2,
        ..desktop(HERE, row(vec![pane("a"), tile]))
    };
    world.daemon.emit(arrangement(HERE, out));
    world.settle();
    let window = world.tile_windows()[0].key.clone();
    let there = world.tile_screen(&window).scrolled(Target::key(SCROLL));
    assert!(there.is_some_and(|y| y > 1000.0), "{there:?}");
    let mut back = desktops("work");
    back[0].revision = 3;
    world.daemon.emit(arrangement(HERE, back));
    world.settle();
    assert_eq!(top_line(&world, "m").0, paragraph);
}

#[test]
fn a_document_is_where_it_was_left_after_attn_restarts() {
    let folder = tempfile::tempdir().unwrap();
    let prefs = || {
        let mut prefs = Prefs::at(folder.path().join("prefs.json"));
        let seen = attn_app::whats_new::RELEASE.to_owned();
        prefs.set(attn_app::whats_new::SEEN_PREF, &seen).unwrap();
        prefs
    };
    let mut world = started_on(prefs());
    world.daemon.emit(content("m", &paragraphs()));
    world.settle();
    read_down(&mut world);
    world.advance(Duration::from_secs(2));
    let was = top_line(&world, "m");
    drop(world);

    let stored = std::fs::read_to_string(folder.path().join("prefs.json")).unwrap();
    assert!(stored.contains("reading.places"), "{stored}");
    assert!(!stored.contains("Paragraph"), "no text is kept: {stored}");

    let mut world = started_on(prefs());
    world.deliver_one_frame(content("m", &paragraphs()));
    assert_eq!(top_line(&world, "m"), was, "the first frame");
    world.settle();
    assert_eq!(top_line(&world, "m"), was, "at rest");
    world.advance(Duration::from_secs(2));
    drop(world);

    let mut world = World::start_sized_with_prefs(daemon(), (1600.0, 900.0), prefs());
    world.daemon.emit(content("m", &paragraphs()));
    world.settle();
    world.open_desktop();
    world.settle();
    assert_eq!(top_line(&world, "m"), was, "read before its desktop opened");
}

#[test]
fn a_document_edited_while_away_comes_back_at_the_same_paragraph_or_near_it() {
    let whole = paragraphs();
    let mut world = start();
    read_down(&mut world);
    let was = top_line(&world, "m");
    let number: usize = was.0.split(' ').nth(1).unwrap().parse().unwrap();
    let paragraph = |n: usize| format!("Paragraph {n} of a long plan.\n\n");
    let next = format!("Paragraph {} of a long plan.", number + 1);
    for (case, text, want) in [
        (
            "text above grew",
            format!("{}{whole}", "Added above.\n\n".repeat(12)),
            was.0.clone(),
        ),
        (
            "text above shrank",
            whole.replace(&(0..9).map(paragraph).collect::<String>(), ""),
            was.0.clone(),
        ),
        (
            "the paragraph is gone",
            whole.replace(&paragraph(number), ""),
            next,
        ),
    ] {
        go(&mut world, SIDE);
        world.daemon.emit(arrangement(HERE, desktops("work")));
        world.daemon.emit(settings(HERE));
        world.deliver_one_frame(content("m", &text));
        assert_eq!(top_line(&world, "m").0, want, "{case}");
        if want == was.0 {
            assert_eq!(top_line(&world, "m"), was, "{case}");
        }
    }
}

#[test]
fn two_tiles_of_one_document_each_keep_their_place_and_a_new_one_starts_at_the_top() {
    let both = || {
        let mut both = desktops("work");
        both[0] = desktop(
            HERE,
            row(vec![pane("a"), document_tile("m"), document_tile("n")]),
        );
        both
    };
    let other = "notebook.tile.n.scroll";
    let at = |world: &World| [SCROLL, other].map(|v| world.screen().scrolled(Target::key(v)));
    let mut world = start();
    world.resize((2400.0, 900.0));
    world.daemon.emit(arrangement(HERE, both()));
    world.daemon.emit(content("n", &paragraphs()));
    world.settle();
    read_down(&mut world);
    assert_eq!(at(&world), [Some(1510.0), Some(0.0)], "the new tile");
    scroll_to(&mut world, other, 700.0);

    world.daemon.emit(arrangement(AWAY, both()));
    world.settle();
    world.daemon.emit(arrangement(HERE, both()));
    world.settle();
    assert_eq!(at(&world), [Some(1510.0), Some(700.0)]);

    let mut closed = both();
    closed[0] = desktop(HERE, row(vec![pane("a"), document_tile("n")]));
    world.daemon.emit(arrangement(HERE, closed));
    world.settle();
    world.daemon.emit(arrangement(HERE, both()));
    world.settle();
    world.daemon.emit(content("m", &paragraphs()));
    world.settle();
    assert_eq!(
        at(&world),
        [Some(0.0), Some(700.0)],
        "a closed tile's place"
    );
}

#[test]
fn a_link_to_a_heading_goes_to_the_heading_in_a_document_that_came_back() {
    let text = paragraphs()
        .replace("Paragraph 45 of", "[there](#the-goal) Paragraph 45 of")
        .replace("Paragraph 80 of", "## The goal\n\nParagraph 80 of");
    let mut world = start();
    world.daemon.emit(content("m", &text));
    world.settle();
    read_down(&mut world);
    go(&mut world, AWAY);
    go(&mut world, HERE);
    assert_eq!(scrolled(&world), Some(1510.0));

    let link = Target::key("notebook.tile.m.editor.line.90");
    let [x, y, _, height] = world.screen().bounds(link).expect("the link");
    let command = rune::Mods {
        cmd: true,
        logo: attn_testkit::mac(),
        ctrl: !attn_testkit::mac(),
        ..rune::Mods::default()
    };
    world.gesture(|d| d.hold(command));
    world.gesture(|d| d.click_at((x + 2.0, y + height / 2.0)));
    world.gesture(|d| d.hold(rune::Mods::default()));
    let goal = top_line(&world, "m");
    assert_eq!(goal.0, "Paragraph 80 of a long plan.");
    go(&mut world, AWAY);
    go(&mut world, HERE);
    assert_eq!(top_line(&world, "m"), goal);
}

#[test]
fn a_half_written_comment_inside_a_diagram_comes_back_beside_its_open_source() {
    const FIELD: &str = "notebook.tile.m.comment.field";
    let plan = "Before.\n\n```mermaid\nflowchart LR\n  A[Start] --> B[End]\n```\n\nAfter.\n";
    for away in [AWAY, SIDE] {
        let mut world = start();
        world.daemon.emit(content("m", plan));
        world.settle();
        world.gesture(|d| d.click(Target::role("figure").name("Flowchart")));
        world.settle();
        world.gesture(|d| d.press("shift+end"));
        world.gesture(|d| d.click(Target::key("notebook.tile.m.editor.comment-chip")));
        world.gesture(|d| d.type_text("half written"));
        let shown = |world: &World| {
            let field = world.screen().find(Target::key(FIELD));
            let elements = world.runtime().elements();
            let mut texts = elements.iter().filter_map(|e| e.text.as_deref());
            let source = texts.any(|text| text.contains("flowchart LR"));
            (field.and_then(|n| n.value), source)
        };
        let writing = shown(&world);
        assert_eq!(writing, (Some("half written".to_owned()), true), "{away}");
        go(&mut world, away);
        go(&mut world, HERE);
        world.daemon.emit(content("m", plan));
        world.settle();
        assert_eq!(shown(&world), writing, "{away}");
    }
}

#[test]
fn a_half_written_comment_the_find_field_and_the_caret_come_back_with_their_document() {
    const LINE: &str = "notebook.tile.m.editor.line.80";
    const FIELD: &str = "notebook.tile.m.comment.field";
    const FIND: &str = "notebook.tile.m.editor.find";
    let value = |world: &World, key: &str| {
        let field = world.screen().find(Target::key(key));
        field.and_then(|n| n.value)
    };
    for away in [AWAY, SIDE] {
        let mut world = start();
        read_down(&mut world);
        world.gesture(|d| {
            d.click(Target::key(LINE));
            d.press("home");
            d.press("shift+end");
        });
        world.gesture(|d| d.click(Target::key("notebook.tile.m.editor.comment-chip")));
        world.gesture(|d| d.type_text("half written"));
        go(&mut world, away);
        assert_eq!(value(&world, FIELD), None, "{away}");
        go(&mut world, HERE);
        world.daemon.emit(content("m", &paragraphs()));
        world.settle();
        assert_eq!(
            value(&world, FIELD).as_deref(),
            Some("half written"),
            "{away}"
        );
        assert_eq!(scrolled(&world), Some(1510.0), "{away}");

        let mut world = start();
        read_down(&mut world);
        world.gesture(|d| {
            d.click(Target::key(LINE));
            d.press("home");
        });
        press(&mut world, Action::TerminalFind);
        world.gesture(|d| d.type_text("plan"));
        world.settle();
        let was = scrolled(&world);
        go(&mut world, away);
        go(&mut world, HERE);
        world.daemon.emit(content("m", &paragraphs()));
        world.settle();
        assert_eq!(value(&world, FIND).as_deref(), Some("plan"), "{away}");
        assert_eq!(scrolled(&world), was, "{away}");

        let mut world = start();
        world.listen_as_screen_reader();
        read_down(&mut world);
        world.gesture(|d| {
            d.click(Target::key(LINE));
            d.press("home");
        });
        let line = |world: &World| {
            let editor = Target::key("notebook.tile.m.editor.read");
            world.screen().find(editor).and_then(|n| n.selection)
        };
        let was = line(&world);
        assert!(was.is_some());
        go(&mut world, away);
        go(&mut world, HERE);
        world.daemon.emit(content("m", &paragraphs()));
        world.settle();
        world.gesture(|d| d.update(|_, tx| tx.focus("notebook.tile.m.editor", false)));
        world.settle();
        assert_eq!(line(&world), was, "{away}: the caret");
    }
}

#[test]
fn a_narrower_window_keeps_the_paragraph_at_the_top_in_view_and_when_the_document_comes_back() {
    let long: String = (0..120)
        .map(|n| {
            format!(
                "Paragraph {n} of a plan. {}\n\n",
                "It wraps when narrow. ".repeat(12)
            )
        })
        .collect();
    let mut world = start();
    world.resize((2400.0, 900.0));
    world.daemon.emit(content("m", &long));
    world.settle();
    scroll_to(&mut world, SCROLL, 2400.0);
    let (was, _) = top_line(&world, "m");
    go(&mut world, AWAY);
    world.resize((1600.0, 900.0));
    world.settle();
    go(&mut world, HERE);
    assert_eq!(top_line(&world, "m").0, was, "came back narrower");
    world.resize((2400.0, 900.0));
    world.settle();
    assert_eq!(top_line(&world, "m").0, was, "wider while shown");
}

#[test]
fn a_plain_file_is_where_it_was_left() {
    let code: String = (0..200).map(|n| format!("let line_{n} = {n};\n")).collect();
    let tiles = || {
        let mut tiles = desktops("work");
        let mut tile = document_tile("m");
        tile["tile_params"] = json!({ "path": "/repo/main.rs" }).to_string().into();
        tiles[0] = desktop(HERE, row(vec![pane("a"), tile]));
        tiles
    };
    let file = || DesktopTileContentMessage {
        path: "/repo/main.rs".into(),
        ..content("m", &code)
    };
    let mut world = started_on(attn_app::whats_new::seen_prefs());
    world.daemon.emit(arrangement(HERE, tiles()));
    world.daemon.emit(file());
    world.settle();
    scroll_to(&mut world, SCROLL, 900.0);
    assert_eq!(scrolled(&world), Some(900.0));
    go(&mut world, SIDE);
    go_among(&mut world, HERE, tiles());
    world.daemon.emit(file());
    world.settle();
    assert_eq!(scrolled(&world), Some(900.0));
}

#[test]
fn a_long_scroll_writes_the_place_once_after_it_rests() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("prefs.json");
    let mut prefs = Prefs::at(&path);
    let seen = attn_app::whats_new::RELEASE.to_owned();
    prefs.set(attn_app::whats_new::SEEN_PREF, &seen).unwrap();
    let mut world = started_on(prefs);
    world.daemon.emit(content("m", &paragraphs()));
    world.settle();
    let stored = || {
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        text.contains("reading.places")
    };
    for step in 1..40 {
        scroll_to(&mut world, SCROLL, 30.0 * step as f32);
        world.advance(Duration::from_millis(50));
        assert!(!stored(), "step {step}");
    }
    world.advance(Duration::from_secs(1));
    assert!(stored());
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_document_that_fills_its_desktop_does_not_drift_as_its_reader_comes_and_goes() {
    let mut world = start();
    go_among(&mut world, HERE, alone());
    scroll_to(&mut world, SCROLL, 1000.0);
    let was = top_line(&world, "m");
    for _ in 0..3 {
        go_among(&mut world, AWAY, alone());
        world.deliver_one_frame(arrangement(HERE, alone()));
        assert_eq!(top_line(&world, "m"), was, "the first frame");
        world.settle();
        assert_eq!(top_line(&world, "m"), was, "at rest");
    }
    let folder = tempfile::tempdir().unwrap();
    let prefs = || {
        let mut prefs = Prefs::at(folder.path().join("prefs.json"));
        let seen = attn_app::whats_new::RELEASE.to_owned();
        prefs.set(attn_app::whats_new::SEEN_PREF, &seen).unwrap();
        prefs
    };
    let filled = || {
        let mut world = started_on(prefs());
        world.daemon.emit(arrangement(HERE, alone()));
        world.daemon.emit(content("m", &paragraphs()));
        world.settle();
        world
    };
    let mut world = filled();
    scroll_to(&mut world, SCROLL, 1000.0);
    let was = top_line(&world, "m");
    world.advance(Duration::from_secs(2));
    drop(world);
    assert_eq!(top_line(&filled(), "m"), was, "after a restart");
}

fn alone() -> Vec<Desktop> {
    let mut all = desktops("work");
    all[0] = Desktop {
        active_pane_id: "m".into(),
        panes: Vec::new(),
        ..desktop(HERE, row(vec![document_tile("m")]))
    };
    all
}

#[test]
fn a_place_deep_in_a_table_or_a_diagram_is_kept_through_a_profile_and_a_restart() {
    let cell = "The harbour team moves the crates and checks each one. ".repeat(8);
    let table = format!("| a | b |\n|---|---|\n| {cell} | {cell} |\n");
    let chains: String = (0..8)
        .map(|chain| {
            let steps: Vec<String> = (0..7)
                .map(|at| format!("c{chain}s{at}[Step {at} of {chain}]"))
                .collect();
            format!("  {}\n", steps.join(" --> "))
        })
        .collect();
    let diagram = format!("```mermaid\nflowchart LR\n{chains}```\n");
    for (case, block, further) in [("table", table, 0.0), ("diagram", diagram, 325.0)] {
        let text: String = (0..30)
            .map(|n| format!("Paragraph {n}.\n\n{block}\n"))
            .collect();
        let folder = tempfile::tempdir().unwrap();
        let started = |on: &str| {
            let mut prefs = Prefs::at(folder.path().join("prefs.json"));
            let seen = attn_app::whats_new::RELEASE.to_owned();
            prefs.set(attn_app::whats_new::SEEN_PREF, &seen).unwrap();
            let mut world = World::start_sized_with_prefs(daemon(), (1300.0, 850.0), prefs);
            world.daemon.emit(arrangement(on, alone()));
            world.settle();
            world.open_desktop();
            world.daemon.emit(content("m", &text));
            world.settle();
            world
        };
        let mut world = started(HERE);
        scroll_to(&mut world, SCROLL, 1500.0);
        let near = scrolled(&world).unwrap();
        scroll_to(&mut world, SCROLL, near + further);
        world.advance(Duration::from_secs(2));
        let was = top_line(&world, "m");
        let kept = |world: &World, when: &str| {
            let now = top_line(world, "m");
            let same = now.0 == was.0 && (now.1 - was.1).abs() < 0.1;
            assert!(same, "{case}, {when}: {was:?} became {now:?}");
        };

        go(&mut world, SIDE);
        world.daemon.emit(arrangement(HERE, alone()));
        world.daemon.emit(settings(HERE));
        world.deliver_one_frame(content("m", &text));
        kept(&world, "the first frame");
        world.settle();
        world.advance(Duration::from_secs(2));
        kept(&world, "back from a profile");
        drop(world);

        for first in [HERE, AWAY] {
            let mut world = started(first);
            go_among(&mut world, HERE, alone());
            world.advance(Duration::from_secs(2));
            kept(&world, &format!("after a restart on {first}"));
        }
    }
}

#[test]
fn a_visit_in_a_narrower_window_does_not_move_the_place_a_reader_left() {
    let chains: String = (0..8)
        .map(|chain| {
            let steps: Vec<String> = (0..7)
                .map(|at| format!("c{chain}s{at}[Step {at} of {chain}]"))
                .collect();
            format!("  {}\n", steps.join(" --> "))
        })
        .collect();
    let text: String = (0..30)
        .map(|n| format!("Paragraph {n}.\n\n```mermaid\nflowchart LR\n{chains}```\n\n"))
        .collect();
    for (away, further) in [(SIDE, 260.0), (SIDE, 325.0), (AWAY, 325.0), (AWAY, 370.0)] {
        let prefs = attn_app::whats_new::seen_prefs();
        let mut world = World::start_sized_with_prefs(daemon(), (1300.0, 850.0), prefs);
        world.daemon.emit(arrangement(HERE, alone()));
        world.settle();
        world.open_desktop();
        world.daemon.emit(content("m", &text));
        world.settle();
        scroll_to(&mut world, SCROLL, 1500.0);
        let near = scrolled(&world).unwrap();
        scroll_to(&mut world, SCROLL, near + further);
        world.advance(Duration::from_secs(2));
        let was = top_line(&world, "m");
        for width in [1000.0, 1300.0] {
            go_among(
                &mut world,
                away,
                if away == SIDE {
                    desktops("side")
                } else {
                    alone()
                },
            );
            world.resize((width, 850.0));
            world.settle();
            go_among(&mut world, HERE, alone());
            world.daemon.emit(content("m", &text));
            world.settle();
            world.advance(Duration::from_secs(2));
        }
        let now = top_line(&world, "m");
        let same = now.0 == was.0 && (now.1 - was.1).abs() < 0.1;
        assert!(same, "{away}, {further}: {was:?} became {now:?}");
    }
}
