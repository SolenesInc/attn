//! An artifact opens in a desktop tile beside the terminal, document or seed that linked it.

use attn_app::Action;
use attn_app::browser::{Heard, PageId, Pick, PickLayer};
use attn_client::TileKey;
use attn_protocol::DesktopTileContentMessage;
use attn_testkit::tree::{pane, row, tile};
use attn_testkit::{ArtifactReceiver, Daemon, Target, World};
use serde_json::{Value, json};

use super::browser::{
    Asked, Engine, daemon_of, docks, initial_state, label_of, lay_out, link_click, page_says,
    press, rest, start_on,
};
use super::terminal::output_frame_to;

const DESKTOP: &str = "work/desktop_1";
const ID: &str = "art-m0qake";
const NAME: &str = "layouts";
const LINK: &str = "attn://artifact/art-m0qake#b";
const TILE: &str = "tile-artifact-art-m0qake";
const RECEIVER: &str = "Lay out the launcher";
/// A terminal line with the artifact's link in state b at column 4 and in state c at column 37.
const PRINTED: &[u8] = b"see attn://artifact/art-m0qake#b and attn://artifact/art-m0qake#c\r\n";
const AT_B: u16 = 10;
const AT_C: u16 = 45;

fn artifact_tile(link: &str) -> Value {
    let mut artifact = tile(TILE, "artifact");
    artifact["tile_params"] = json!(link);
    artifact
}

fn page_id() -> PageId {
    PageId::Tile(TileKey {
        desktop: DESKTOP.into(),
        tile: TILE.into(),
    })
}

/// The key of the artifact tile's element `name`.
fn key(name: &str) -> String {
    format!("tile.{TILE}.artifact.{name}.{DESKTOP}")
}

fn page(path: &str) -> String {
    format!("attn-artifact://{ID}/{path}")
}

/// A daemon whose desktop is laid out as `tree`, serving version 1 of artifact `ID`.
fn serving(tree: Value) -> Daemon {
    let daemon = daemon_of(initial_state(tree, &[]));
    docks(&daemon);
    daemon.name_artifact(ID, NAME);
    daemon.publish_artifact(ID, 1);
    daemon
}

/// The addresses the tile's page was asked to load, by opening or navigating.
fn loads(engine: &Engine, page: &PageId) -> Vec<Asked> {
    (engine.of(page).into_iter())
        .filter(|asked| matches!(asked, Asked::Open(_) | Asked::Navigate(_) | Asked::Close))
        .collect()
}

fn shows(world: &World, key: &str) -> bool {
    world.screen().find(Target::key(key)).is_some()
}

fn said(world: &World, key: &str) -> Option<String> {
    world.screen().find(Target::key(key)).and_then(|n| n.name)
}

fn served(world: &mut World, page: PageId, path: &str, version: u32) {
    page_says(
        world,
        Heard::Served {
            page,
            url: self::page(path),
            version,
        },
    );
}

fn docked(world: &World) -> Vec<Value> {
    world.daemon.sent_of("desktop_dock_tile")
}

fn assert_docked_beside(world: &mut World, anchor: &str) {
    let docked = docked(world);
    assert_eq!(docked.len(), 1, "{docked:?}");
    assert_eq!(docked[0]["desktop_id"], DESKTOP);
    assert_eq!(docked[0]["tile_id"], TILE);
    assert_eq!(docked[0]["tile_kind"], "artifact");
    assert_eq!(docked[0]["tile_params"], LINK);
    assert_eq!(docked[0]["anchor_id"], anchor);
    assert_eq!(docked[0]["edge"], "right");
    assert_eq!(
        world
            .daemon
            .sent_of("desktop_show_leaf")
            .last()
            .map(|r| r["leaf_id"].clone()),
        Some(json!(TILE))
    );
    assert!(world.opened_links().is_empty(), "no system browser");
}

#[test]
fn a_command_click_on_an_artifact_link_in_a_terminal_docks_its_tile_to_the_right_and_a_second_one_shows_it_in_its_state()
 {
    let (mut world, engine) = start_on(serving(row(vec![pane("a")])));
    world.daemon.emit_frame(output_frame_to("r-a", 1, PRINTED));
    world.settle();

    link_click(&mut world, AT_B, false);
    assert_docked_beside(&mut world, "a");
    lay_out(&mut world, row(vec![pane("a"), artifact_tile(LINK)]), 2);
    assert_eq!(loads(&engine, &page_id()), [Asked::Open(page("#b"))]);
    assert!(
        engine.shown_of(&page_id()).is_some(),
        "the page shows in its tile"
    );
    world.settle_until("the app hears the artifact's versions", |w| {
        w.daemon.artifact_streams(ID) == 1
    });
    let row_key = format!("sidebar.tile.{DESKTOP}.{TILE}");
    world.settle_until("the sidebar row names the artifact", |w| {
        crate::wire::drawn_words(w, &row_key).is_some_and(|words| words.contains(NAME))
    });
    served(&mut world, page_id(), "#b", 1);

    link_click(&mut world, AT_C, false);
    assert_eq!(docked(&world).len(), 1, "one tile per artifact");
    let updated = world.daemon.sent_of("desktop_update_tile");
    assert_eq!(updated.len(), 1, "{updated:?}");
    assert_eq!(updated[0]["tile_id"], TILE);
    assert_eq!(updated[0]["tile_params"], "attn://artifact/art-m0qake#c");
    assert_eq!(world.daemon.sent_of("desktop_show_leaf").len(), 2);
    assert_eq!(
        loads(&engine, &page_id()),
        [Asked::Open(page("#b")), Asked::Navigate(page("#c"))],
        "the tile goes to the state the link names at the latest version"
    );
    lay_out(
        &mut world,
        row(vec![
            pane("a"),
            artifact_tile("attn://artifact/art-m0qake#c"),
        ]),
        3,
    );
    assert_eq!(
        loads(&engine, &page_id()).len(),
        2,
        "the stored link loads nothing more"
    );

    press(&mut world, Action::DesktopOverview);
    world.settle();
    let card = format!("overview.miniature.{TILE}");
    assert!(
        crate::wire::drawn_words(&world, &card).is_some_and(|words| words.contains(NAME)),
        "the overview's card names the artifact: {:?}",
        crate::wire::drawn_words(&world, &card)
    );
    world.gesture(|app| app.press("Escape"));
    rest(&mut world);
}

#[test]
fn without_a_web_engine_an_artifact_tile_offers_the_artifact_in_the_default_browser() {
    let mut world = World::start_sized(
        serving(row(vec![pane("a"), artifact_tile(LINK)])),
        (1600.0, 900.0),
    );
    world.open_desktop();
    assert_eq!(
        said(&world, &key("elsewhere")).as_deref(),
        Some("Artifacts open in your browser on this platform")
    );
    world.gesture(|app| app.click(Target::key(key("open-in-browser"))));
    world.settle();
    let port = world.daemon.address().port();
    assert_eq!(
        world.opened_links(),
        [format!("http://attn.{ID}.localhost:{port}/#b")]
    );
    rest(&mut world);
}

/// The app with a web engine on a desktop holding an agent beside the artifact's tile at
/// `LINK`, beside an ask that links it too, which asks whose comments the agent receives.
fn start_beside_an_ask() -> (World, Engine) {
    let mut state = initial_state(row(vec![pane("a"), artifact_tile(LINK)]), &[]);
    state.asks = Some(vec![super::asks::ask(
        "a-page",
        "s-a",
        "Pick a layout",
        5,
        vec![super::asks::prose(&format!("See [the layouts]({LINK})."))],
    )]);
    let daemon = daemon_of(state);
    daemon.name_artifact(ID, NAME);
    daemon.publish_artifact(ID, 1);
    daemon.artifact_receiver(ID, ArtifactReceiver::To(RECEIVER));
    let (mut world, engine) = start_on(daemon);
    world.settle_until("the app hears the artifact", |w| {
        w.daemon.artifact_streams(ID) == 1
    });
    (world, engine)
}

fn chip() -> Pick {
    Pick {
        text: "oma ×3".into(),
        path: "div.as > span.mchips > span.mchip".into(),
        rect: [694, 380, 54, 18],
        window: [1100, 813],
    }
}

fn picks(engine: &Engine, page: &PageId) -> Vec<PickLayer> {
    (engine.of(page).into_iter())
        .filter_map(|asked| match asked {
            Asked::Pick(layer) => Some(layer),
            _ => None,
        })
        .collect()
}

#[test]
fn an_artifact_tile_and_a_panel_tab_of_one_artifact_each_offer_its_new_version_from_one_stream_and_the_tile_sends_comments_with_their_version()
 {
    let (mut world, engine) = start_beside_an_ask();
    assert_eq!(loads(&engine, &page_id()), [Asked::Open(page("#b"))]);
    served(&mut world, page_id(), "#b", 1);

    super::asks::open_sheet(&mut world);
    world.gesture(|app| app.click(Target::key(LINK)));
    world.settle();
    assert_eq!(loads(&engine, &PageId::Asks), [Asked::Open(page("#b"))]);
    served(&mut world, PageId::Asks, "#b", 1);
    assert_eq!(world.daemon.artifact_streams(ID), 1, "one stream for both");

    world.daemon.publish_artifact(ID, 2);
    world.settle_until("the panel offers version 2", |w| {
        shows(w, "asks.panel.artifact.load")
    });
    assert_eq!(
        said(&world, "asks.panel.artifact.said").as_deref(),
        Some("Version 1")
    );
    world.gesture(|app| app.press("Escape"));
    world.settle_until("the tile offers version 2", |w| shows(w, &key("load")));
    assert_eq!(said(&world, &key("said")).as_deref(), Some("Version 1"));
    assert_eq!(
        said(&world, &key("receiver")).as_deref(),
        Some("Comments go to Lay out the launcher")
    );
    world.gesture(|app| app.click(Target::key(key("load"))));
    world.settle();
    assert_eq!(
        loads(&engine, &page_id()).last(),
        Some(&Asked::Navigate(page("v/2#b")))
    );
    served(&mut world, page_id(), "v/2#b", 2);
    assert!(!shows(&world, &key("load")), "nothing newer to offer");
    assert!(
        !(loads(&engine, &PageId::Asks).iter()).any(|asked| matches!(asked, Asked::Navigate(_))),
        "the panel tab kept the version it showed"
    );

    world.gesture(|app| app.click(Target::key(key("comment"))));
    world.settle();
    assert_eq!(picks(&engine, &page_id()).last(), Some(&PickLayer::Armed));
    page_says(
        &mut world,
        Heard::Picked {
            page: page_id(),
            pick: chip(),
        },
    );
    world.settle();
    assert_eq!(
        world.screen().focused().and_then(|n| n.key),
        Some(key("comment.words"))
    );
    world.gesture(|app| app.type_text("what is the x3?"));
    world.gesture(|app| app.click(Target::key(key("comment.send"))));
    world.settle();
    let sent = world.daemon.sent_of("artifact_comment");
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["artifact_id"], ID);
    assert_eq!(
        sent[0]["comments"],
        json!([{"version": 2, "text": "oma ×3", "path": "div.as > span.mchips > span.mchip", "box": {"x": 694, "y": 380, "width": 54, "height": 18}, "words": "what is the x3?"}])
    );
    assert!(
        picks(&engine, &PageId::Asks).is_empty(),
        "the panel tab's page hears nothing of the tile's comments"
    );
    world.daemon.reply_to(
        &sent[0],
        json!({"event": "artifact_comment_result", "request_id": sent[0]["request_id"], "success": true}),
    );
    world.settle_until("the comments are sent", |w| !shows(w, &key("comment.send")));
}

#[test]
fn a_popped_out_artifact_tile_shows_its_version_and_comments_from_its_window() {
    let daemon = serving(row(vec![pane("a"), popped_artifact_tile()]));
    daemon.artifact_receiver(ID, ArtifactReceiver::To(RECEIVER));
    let (mut world, engine) = start_on(daemon);
    let windows = world.tile_windows();
    assert_eq!(windows.len(), 1, "{windows:?}");
    let window = windows[0].key.clone();
    assert_eq!(loads(&engine, &page_id()), [Asked::Open(page("#b"))]);
    served(&mut world, page_id(), "#b", 1);
    world.daemon.publish_artifact(ID, 2);
    world.settle_until("the tile window offers version 2", |w| {
        w.tile_screen(&window)
            .find(Target::key(key("load")))
            .is_some()
    });
    assert_eq!(
        said_in(&world, &window, "said").as_deref(),
        Some("Version 1")
    );
    assert_eq!(
        said_in(&world, &window, "receiver").as_deref(),
        Some("Comments go to Lay out the launcher")
    );

    world.tile_gesture(&window, |app| app.click(Target::key(key("comment"))));
    world.settle();
    assert_eq!(picks(&engine, &page_id()).last(), Some(&PickLayer::Armed));
    page_says(
        &mut world,
        Heard::Picked {
            page: page_id(),
            pick: chip(),
        },
    );
    world.settle();
    assert!(
        world
            .tile_screen(&window)
            .find(Target::key(key("comment.words")))
            .is_some(),
        "the words go in the tile window's box"
    );
    world.tile_gesture(&window, |app| app.type_text("what is the x3?"));
    world.tile_gesture(&window, |app| app.click(Target::key(key("comment.send"))));
    world.settle();
    let sent = world.daemon.sent_of("artifact_comment");
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!(sent[0]["comments"][0]["version"], 1);
    assert_eq!(sent[0]["comments"][0]["words"], "what is the x3?");

    lay_out(&mut world, row(vec![pane("a"), artifact_tile(LINK)]), 2);
    assert!(!world.tile_windows()[0].shown, "the tile window hid");
    let shown = (engine.shown_of(&page_id())).expect("the page shows on its desktop again");
    assert_eq!(shown.window, None);
    assert_eq!(
        loads(&engine, &page_id()),
        [Asked::Open(page("#b"))],
        "without loading again"
    );
    world.settle_until("the tile offers version 2 on the desktop", |w| {
        shows(w, &key("load"))
    });
    rest(&mut world);
    assert!(world.tile_windows_are_at_rest());
}

fn popped_artifact_tile() -> Value {
    let mut popped = artifact_tile(LINK);
    popped["window"] = json!({"x": 10.0, "y": 20.0, "width": 700.0, "height": 500.0});
    popped
}

fn docked_and_loaded() -> (World, Engine) {
    let daemon = serving(row(vec![pane("a"), artifact_tile(LINK)]));
    daemon.artifact_receiver(ID, ArtifactReceiver::To(RECEIVER));
    let (mut world, engine) = start_on(daemon);
    served(&mut world, page_id(), "#b", 1);
    world.settle_until("the tile hears the receiver", |w| {
        shows(w, &key("receiver"))
    });
    (world, engine)
}

#[test]
fn the_key_that_sends_annotations_sends_an_artifact_tiles_comments_from_the_words_box_and_from_its_page()
 {
    let (mut world, _engine) = docked_and_loaded();
    let comment_on_the_chip = |world: &mut World, words: &str| {
        world.gesture(|app| app.click(Target::key(key("comment"))));
        world.settle();
        page_says(
            world,
            Heard::Picked {
                page: page_id(),
                pick: chip(),
            },
        );
        world.settle();
        world.gesture(|app| app.type_text(words));
        world.settle();
    };
    let words_sent = |world: &World| -> Vec<Vec<Value>> {
        (world.daemon.sent_of("artifact_comment").iter())
            .map(|sent| {
                (sent["comments"].as_array().unwrap().iter())
                    .map(|comment| comment["words"].clone())
                    .collect()
            })
            .collect()
    };
    let succeed = |world: &mut World| {
        let sent = world.daemon.sent_of("artifact_comment");
        let last = sent.last().unwrap();
        world.daemon.reply_to(
            last,
            json!({"event": "artifact_comment_result", "request_id": last["request_id"], "success": true}),
        );
        world.settle_until("the comments are sent", |w| !shows(w, &key("comment.send")));
    };

    comment_on_the_chip(&mut world, "from the box");
    let send_key = label_of(Action::MarkdownSendAnnotations);
    assert!(
        said(&world, &key("comment.send")).is_some_and(|send| send.ends_with(&send_key)),
        "Send names its key"
    );
    press(&mut world, Action::MarkdownSendAnnotations);
    world.settle();
    assert_eq!(words_sent(&world), [vec![json!("from the box")]]);
    succeed(&mut world);

    comment_on_the_chip(&mut world, "from the page");
    world.gesture(|app| app.press("Enter"));
    world.settle();
    page_says(&mut world, Heard::Focused { page: page_id() });
    press(&mut world, Action::MarkdownSendAnnotations);
    world.settle();
    assert_eq!(
        words_sent(&world).last(),
        Some(&vec![json!("from the page")]),
        "the page passes the key up while comment mode is on"
    );
    succeed(&mut world);

    comment_on_the_chip(&mut world, "kept");
    world.gesture(|app| app.press("Enter"));
    world.settle();
    world.gesture(|app| app.click(Target::key(key("comment.done"))));
    world.settle();
    assert!(
        said(&world, &key("comment.send")).is_some_and(|send| !send.contains(&send_key)),
        "outside comment mode Send names no key"
    );
    press(&mut world, Action::MarkdownSendAnnotations);
    world.settle();
    assert_eq!(
        words_sent(&world).len(),
        2,
        "outside comment mode the key sends nothing"
    );
}

fn pop_out_the_tile(world: &mut World) -> String {
    lay_out(world, row(vec![pane("a"), popped_artifact_tile()]), 2);
    world.tile_windows()[0].key.clone()
}

fn said_in(world: &World, window: &str, name: &str) -> Option<String> {
    (world.tile_screen(window).find(Target::key(key(name)))).and_then(|n| n.name)
}

#[test]
fn a_loaded_artifact_tile_keeps_its_version_and_unsent_comments_as_it_pops_out_and_comes_back() {
    let (mut world, engine) = docked_and_loaded();
    let pick = |world: &mut World| {
        page_says(
            world,
            Heard::Picked {
                page: page_id(),
                pick: chip(),
            },
        );
        world.settle();
    };
    world.gesture(|app| app.click(Target::key(key("comment"))));
    world.settle();
    pick(&mut world);
    world.gesture(|app| app.type_text("written docked"));
    world.gesture(|app| app.press("Enter"));
    world.settle();

    world.daemon.publish_artifact(ID, 2);
    world.settle_until("the tile offers version 2", |w| shows(w, &key("load")));

    let window = pop_out_the_tile(&mut world);
    world.settle_until("the window holds the comment and offers version 2", |w| {
        said_in(w, &window, "comment.0.said").is_some_and(|said| said.ends_with("written docked"))
            && said_in(w, &window, "load").is_some()
    });
    assert_eq!(
        said_in(&world, &window, "said").as_deref(),
        Some("Version 1")
    );
    assert_eq!(
        loads(&engine, &page_id()),
        [Asked::Open(page("#b"))],
        "without loading again"
    );
    pick(&mut world);
    world.tile_gesture(&window, |app| app.type_text("written popped out"));
    world.tile_gesture(&window, |app| app.press("Enter"));
    world.settle();

    lay_out(&mut world, row(vec![pane("a"), artifact_tile(LINK)]), 3);
    world.settle_until("the desktop holds both comments", |w| {
        said(w, &key("comment.1.said")).is_some_and(|said| said.ends_with("written popped out"))
    });
    world.gesture(|app| app.click(Target::key(key("comment.send"))));
    world.settle();
    let sent = world.daemon.sent_of("artifact_comment");
    assert_eq!(sent.len(), 1, "{sent:?}");
    let words: Vec<&Value> = (sent[0]["comments"].as_array().unwrap().iter())
        .map(|comment| &comment["words"])
        .collect();
    assert_eq!(words, ["written docked", "written popped out"]);
}

#[test]
fn an_in_progress_artifact_comment_draft_survives_pop_out_and_bring_back() {
    let (mut world, _engine) = docked_and_loaded();
    world.gesture(|app| app.click(Target::key(key("comment"))));
    world.settle();
    page_says(
        &mut world,
        Heard::Picked {
            page: page_id(),
            pick: chip(),
        },
    );
    world.settle();
    world.gesture(|app| app.type_text("mid-comment"));
    world.settle();

    let window = pop_out_the_tile(&mut world);
    world.settle_until("the pop-out shows the in-progress draft", |w| {
        w.tile_screen(&window)
            .find(Target::key(key("comment.words")))
            .and_then(|n| n.value)
            .as_deref()
            == Some("mid-comment")
    });
    assert!(
        said_in(&world, &window, "comment.send").is_some(),
        "the pop-out enables Send for the shared draft"
    );
    world.tile_gesture(&window, |app| app.click(Target::key(key("comment.words"))));
    world.tile_gesture(&window, |app| app.type_text(" edited"));
    world.settle();
    assert_eq!(
        world
            .tile_screen(&window)
            .find(Target::key(key("comment.words")))
            .and_then(|n| n.value)
            .as_deref(),
        Some("mid-comment edited")
    );

    lay_out(&mut world, row(vec![pane("a"), artifact_tile(LINK)]), 3);
    world.settle_until("main shows the edited draft from the pop-out", |w| {
        w.screen()
            .find(Target::key(key("comment.words")))
            .and_then(|n| n.value)
            .as_deref()
            == Some("mid-comment edited")
    });
    world.gesture(|app| app.click(Target::key(key("comment.send"))));
    world.settle();
    let sent = world.daemon.sent_of("artifact_comment");
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!(sent[0]["comments"][0]["words"], "mid-comment edited");
}

#[test]
fn an_artifact_link_in_a_markdown_tile_or_a_seed_tile_docks_its_tile_beside_that_tile() {
    let mut document = tile("m", "markdown");
    document["tile_params"] = json!({ "path": "/work/a/plan.md" }).to_string().into();
    let (mut world, engine) = start_on(serving(row(vec![pane("a"), document])));
    world.daemon.emit(DesktopTileContentMessage {
        desktop_id: DESKTOP.into(),
        tile_id: "m".into(),
        tile_kind: "markdown".into(),
        path: "/work/a/plan.md".into(),
        content: format!("See [the layouts]({LINK})."),
        ..DesktopTileContentMessage::new()
    });
    world.settle();
    world.gesture(|app| app.click(Target::key(LINK)));
    world.settle();
    assert_docked_beside(&mut world, "m");
    drop((world, engine));

    let mut seed = super::garden::seed("s-linked1", "a seed with a link");
    seed.body = format!("See [the layouts]({LINK}).");
    let mut initial = initial_state(
        row(vec![
            pane("a"),
            json!({"type": "tile", "tile_id": "t", "tile_kind": "seed", "tile_params": "s-linked1"}),
        ]),
        &[("garden_v2_enabled", "true")],
    );
    initial.seeds_total = Some(1);
    initial.seeds = Some(vec![seed.clone()]);
    let sessions = initial.sessions.clone().unwrap_or_default();
    let daemon = daemon_of(initial);
    super::garden::attach_garden_handlers(&daemon, vec![seed], sessions, Vec::new());
    docks(&daemon);
    daemon.name_artifact(ID, NAME);
    daemon.publish_artifact(ID, 1);
    let (mut world, _engine) = start_on(daemon);
    world.settle_until("the seed tile shows the link", |w| shows(w, LINK));
    world.gesture(|app| app.click(Target::key(LINK)));
    world.settle();
    assert_docked_beside(&mut world, "t");
    rest(&mut world);
}

#[test]
fn two_artifact_tiles_each_load_their_artifact_and_an_idle_window_commits_nothing() {
    const OTHER: &str = "art-x2p7rq";
    let mut other = tile("tile-artifact-art-x2p7rq", "artifact");
    other["tile_params"] = json!("attn://artifact/art-x2p7rq");
    let daemon = serving(row(vec![artifact_tile(LINK), other]));
    daemon.publish_artifact(OTHER, 3);
    let (mut world, engine) = start_on(daemon);
    let other_page = PageId::Tile(TileKey {
        desktop: DESKTOP.into(),
        tile: "tile-artifact-art-x2p7rq".into(),
    });
    assert_eq!(loads(&engine, &page_id()), [Asked::Open(page("#b"))]);
    assert_eq!(
        loads(&engine, &other_page),
        [Asked::Open(format!("attn-artifact://{OTHER}/"))]
    );
    world.settle_until("the app hears both artifacts", |w| {
        w.daemon.artifact_streams(ID) == 1 && w.daemon.artifact_streams(OTHER) == 1
    });
    for page in [page_id(), other_page] {
        assert!(engine.shown_of(&page).is_some(), "{page:?} shows");
    }
    served(&mut world, page_id(), "#b", 1);
    rest(&mut world);
}

#[test]
fn the_new_terminal_key_works_from_an_artifacts_page_in_its_tile_and_in_the_ask_panel() {
    let (mut world, engine) = start_beside_an_ask();
    served(&mut world, page_id(), "#b", 1);
    super::asks::open_sheet(&mut world);
    world.gesture(|app| app.click(Target::key(LINK)));
    world.settle();
    page_says(&mut world, Heard::Focused { page: PageId::Asks });
    press(&mut world, Action::SessionNewTerminal);
    assert!(!opens_tab(&engine), "the ask panel's page takes no new tab");

    let (mut world, engine) = start_beside_an_ask();
    served(&mut world, page_id(), "#b", 1);
    page_says(&mut world, Heard::Focused { page: page_id() });
    press(&mut world, Action::SessionNewTerminal);
    assert!(!opens_tab(&engine), "an artifact's tile takes no new tab");
    assert!(world.screen().find(Target::role("dialog")).is_some());
}

fn opens_tab(engine: &Engine) -> bool {
    [page_id(), PageId::Asks]
        .iter()
        .flat_map(|page| engine.of(page))
        .any(|asked| matches!(asked, Asked::OpenTab(_)))
}
