use std::time::Duration;

use attn_app::Action;
use attn_app::browser::{Heard, PageId, Pick, PickLayer};
use attn_testkit::{Daemon, Target, World};
use rune::{Key, KeyEvent, Mods};
use serde_json::{Value, json};

use super::browser::{
    Asked, Engine, START, daemon_of, initial_state, page_says, press, start_on, with_browser,
};

const ID: &str = "art-m0qake";
const LINK: &str = "attn://artifact/art-m0qake#b";
const ON: (&str, &str) = ("artifacts_enabled", "true");
const LOAD: &str = "asks.panel.artifact.load";
const STRIP: &str = "asks.panel.question";
const COMMENT: &str = "asks.panel.artifact.comment";
const WORDS: &str = "asks.panel.artifact.comment.words";
const ADD: &str = "asks.panel.artifact.comment.add";
const SEND: &str = "asks.panel.artifact.comment.send";
const DONE: &str = "asks.panel.artifact.comment.done";
const SENT: &str = "asks.panel.artifact.comment.sent";

/// A daemon with an ask that links `LINK`, serving version 1 of artifact `ID`, with
/// `settings`.
fn daemon(settings: &[(&str, &str)]) -> Daemon {
    let mut state = initial_state(with_browser(START), settings);
    state.asks = Some(vec![super::asks::ask(
        "a-page",
        "s-a",
        "Pick a layout",
        5,
        vec![super::asks::prose(&format!("See [the layouts]({LINK})."))],
    )]);
    let daemon = daemon_of(state);
    daemon.publish_artifact(ID, 1);
    daemon
}

/// Asks open on the ask that links `LINK`.
fn open_the_ask(world: &mut World) {
    world.settle();
    super::asks::open_sheet(world);
}

/// The app with a scripted web engine, on Asks with an ask that links `LINK`.
fn start(settings: &[(&str, &str)]) -> (World, Engine) {
    let (mut world, engine) = start_on(daemon(settings));
    open_the_ask(&mut world);
    (world, engine)
}

/// The app with the artifact open in the panel's page.
fn start_on_the_artifact() -> (World, Engine) {
    let (mut world, engine) = start(&[ON]);
    world.gesture(|app| app.click(Target::key(LINK)));
    world.settle_until("the app hears the artifact's versions", |w| {
        w.daemon.artifact_streams(ID) == 1
    });
    (world, engine)
}

/// The addresses the panel's page was asked to load, by opening or navigating.
fn loads(engine: &Engine) -> Vec<Asked> {
    (engine.of(&PageId::Asks).into_iter())
        .filter(|asked| matches!(asked, Asked::Open(_) | Asked::Navigate(_) | Asked::Close))
        .collect()
}

fn page(path: &str) -> String {
    format!("attn-artifact://{ID}/{path}")
}

fn shows(world: &World, key: &str) -> bool {
    world.screen().find(Target::key(key)).is_some()
}

fn notice(world: &World) -> Option<String> {
    world
        .screen()
        .find(Target::key("notice.text"))
        .and_then(|n| n.name)
}

#[test]
fn an_artifact_link_opens_in_the_panels_page_and_keeps_its_version_until_the_person_loads_a_newer_one()
 {
    let (mut world, engine) = start_on_the_artifact();
    assert!(world.opened_links().is_empty(), "no system browser");
    assert_eq!(loads(&engine), [Asked::Open(page("#b"))]);
    assert_eq!(
        (world.screen().find(Target::key("asks.panel.tab.0"))).and_then(|tab| tab.name),
        Some(ID.to_owned())
    );

    page_says(
        &mut world,
        Heard::Served {
            url: page("#b"),
            version: 1,
        },
    );
    world.daemon.publish_artifact(ID, 2);
    world.settle_until("the panel offers version 2", |w| shows(w, LOAD));
    assert_eq!(
        loads(&engine),
        [Asked::Open(page("#b"))],
        "the page keeps the version it loaded"
    );

    world.gesture(|app| app.click(Target::key(LOAD)));
    world.settle();
    assert_eq!(loads(&engine).last(), Some(&Asked::Navigate(page("v/2#b"))));
    assert!(!shows(&world, LOAD), "nothing newer to offer");

    page_says(
        &mut world,
        Heard::Located {
            page: PageId::Asks,
            url: page("v/2#c"),
        },
    );
    world.daemon.publish_artifact(ID, 3);
    world.settle_until("the panel offers version 3", |w| shows(w, LOAD));
    press(&mut world, Action::SessionRefreshPrs);
    world.settle();
    assert_eq!(
        loads(&engine),
        [
            Asked::Open(page("#b")),
            Asked::Navigate(page("v/2#b")),
            Asked::Navigate(page("v/3#c")),
        ],
        "the reload key loads the offered version in the state the page is in"
    );

    world.daemon.withdraw_artifact(ID);
    world.settle_until("the tab says the artifact was withdrawn", |w| {
        shows(w, "asks.panel.artifact.withdrawn")
    });

    world.gesture(|app| app.click(Target::key("asks.panel.close-tab")));
    world.settle();
    assert_eq!(loads(&engine).last(), Some(&Asked::Close));
    world.advance(Duration::from_secs(2));
    let wake = (world.runtime().wake_deadline()).map(|at| at - world.now().as_secs_f64());
    assert!(
        !world.runtime().animating && wake.is_none_or(|s| s > 25.0),
        "Asks repaints while idle: animating={} wake={wake:?}",
        world.runtime().animating
    );
}

#[test]
fn an_open_artifact_hears_its_versions_again_once_the_daemon_link_comes_back() {
    let (mut world, _engine) = start_on_the_artifact();
    page_says(
        &mut world,
        Heard::Served {
            url: page("#b"),
            version: 1,
        },
    );

    world.daemon.end_artifact_streams();
    world.settle_until("the stream ends", |w| w.daemon.artifact_streams(ID) == 0);
    world.advance(Duration::from_secs(60));
    assert_eq!(
        world.daemon.artifact_streams(ID),
        0,
        "no timer asks again while the link stays"
    );

    world.reconnect();
    world.settle_until("the app asks again", |w| w.daemon.artifact_streams(ID) == 1);
    world.daemon.publish_artifact(ID, 2);
    world.settle_until("the panel offers version 2", |w| shows(w, LOAD));
}

#[test]
fn closing_the_artifacts_tab_ends_its_stream() {
    let (mut world, _engine) = start_on_the_artifact();
    world.gesture(|app| app.click(Target::key("asks.panel.close-tab")));
    world.settle_until("the stream ends", |w| w.daemon.artifact_streams(ID) == 0);
}

#[test]
fn an_artifact_link_opens_the_default_browser_at_the_apps_daemon_without_a_web_engine_or_with_command()
 {
    let mut world = World::start_sized(daemon(&[ON]), (1600.0, 900.0));
    world.open_desktop();
    open_the_ask(&mut world);
    world.gesture(|app| app.click(Target::key(LINK)));
    world.settle();
    let port = world.daemon.address().port();
    assert_eq!(
        world.opened_links(),
        [format!("http://{ID}.localhost:{port}/#b")]
    );
    assert_eq!(
        world.daemon.artifact_streams(ID),
        0,
        "the browser hears them"
    );
    drop(world);

    let (mut world, engine) = start(&[ON]);
    let cmd = Mods {
        cmd: true,
        logo: crate::wire::mac(),
        ctrl: !crate::wire::mac(),
        ..Mods::default()
    };
    world.gesture(|app| app.hold(cmd));
    world.gesture(|app| app.click(Target::key(LINK)));
    world.gesture(|app| app.hold(Mods::default()));
    world.settle();
    let port = world.daemon.address().port();
    assert_eq!(
        world.opened_links(),
        [format!("http://{ID}.localhost:{port}/#b")]
    );
    assert!(loads(&engine).is_empty(), "no panel page");
}

#[test]
fn with_artifacts_off_an_artifact_link_opens_nothing_and_says_how_to_turn_them_on() {
    let (mut world, engine) = start(&[]);
    world.gesture(|app| app.click(Target::key(LINK)));
    world.settle();
    assert!(world.opened_links().is_empty());
    assert!(loads(&engine).is_empty());
    assert_eq!(
        notice(&world).as_deref(),
        Some("Artifacts are off: turn on artifacts_enabled in Settings › Experimental")
    );
}

#[test]
fn the_focus_key_gives_the_artifact_the_whole_sheet_and_the_pane_keys_move_the_keyboard_without_reloading()
 {
    let (mut world, engine) = start_on_the_artifact();
    let beside = engine
        .shown_of(&PageId::Asks)
        .expect("the page shows")
        .frame;

    press(&mut world, Action::TerminalToggleMaximize);
    world.settle();
    assert!(shows(&world, STRIP), "the question folds into a strip");
    assert!(
        !shows(&world, "asks.ask"),
        "the question's column gives way"
    );
    let wide = engine
        .shown_of(&PageId::Asks)
        .expect("the page shows")
        .frame;
    assert!(
        wide[2] > beside[2] && wide[0] < beside[0],
        "the page {wide:?} takes the room the question had beside it {beside:?}"
    );

    press(&mut world, Action::TerminalFocusRight);
    assert_eq!(
        engine.of(&PageId::Asks).last(),
        Some(&Asked::Focus(true)),
        "the keyboard moves into the artifact"
    );
    press(&mut world, Action::TerminalFocusLeft);
    world.settle();
    assert_eq!(
        engine.of(&PageId::Asks).last(),
        Some(&Asked::Focus(false)),
        "and back to the question"
    );

    press(&mut world, Action::TerminalToggleMaximize);
    world.settle();
    assert!(!shows(&world, STRIP));
    assert!(shows(&world, "asks.ask"));
    assert_eq!(
        engine
            .shown_of(&PageId::Asks)
            .expect("the page shows")
            .frame,
        beside
    );
    assert_eq!(loads(&engine), [Asked::Open(page("#b"))], "nothing reloads");
}

#[test]
fn an_artifact_opened_after_a_wide_one_closed_keeps_the_question_beside_it() {
    let (mut world, engine) = start_on_the_artifact();
    press(&mut world, Action::TerminalToggleMaximize);
    world.settle();
    assert!(shows(&world, STRIP));

    world.gesture(|app| app.click(Target::key("asks.panel.close-tab")));
    world.settle();
    world.gesture(|app| app.click(Target::key(LINK)));
    world.settle();
    assert_eq!(loads(&engine).last(), Some(&Asked::Open(page("#b"))));
    assert!(!shows(&world, STRIP), "the question stays a column");
    assert!(shows(&world, "asks.ask"));
}

/// The app on the artifact's version 1, which the daemon says someone receives comments on.
fn start_commenting() -> (World, Engine) {
    let daemon = daemon(&[ON]);
    daemon.artifact_receiver(ID, true);
    let (mut world, engine) = start_on(daemon);
    open_the_ask(&mut world);
    world.gesture(|app| app.click(Target::key(LINK)));
    world.settle_until("the app hears the artifact", |w| {
        w.daemon.artifact_streams(ID) == 1
    });
    page_says(
        &mut world,
        Heard::Served {
            url: page("#b"),
            version: 1,
        },
    );
    world.settle_until("the tab offers comments", |w| shows(w, COMMENT));
    (world, engine)
}

/// What the app told the pick layer of the panel's page, in order.
fn picks(engine: &Engine) -> Vec<PickLayer> {
    (engine.of(&PageId::Asks).into_iter())
        .filter_map(|asked| match asked {
            Asked::Pick(layer) => Some(layer),
            _ => None,
        })
        .collect()
}

fn layer(engine: &Engine) -> Option<PickLayer> {
    picks(engine).last().copied()
}

fn chip() -> Pick {
    Pick {
        text: "oma ×3".into(),
        path: "div.as > span.mchips > span.mchip".into(),
        rect: [694, 380, 54, 18],
        window: [1100, 813],
    }
}

fn heading() -> Pick {
    Pick {
        text: "Two layouts".into(),
        path: "body > h1".into(),
        rect: [8, 16, 1084, 37],
        window: [1100, 813],
    }
}

fn picked(world: &mut World, pick: Pick) {
    page_says(
        world,
        Heard::Picked {
            page: PageId::Asks,
            pick,
        },
    );
    world.settle();
}

fn layer_loads(world: &mut World) {
    page_says(world, Heard::PickLayerLoaded { page: PageId::Asks });
    world.settle();
}

fn focused(world: &World) -> Option<String> {
    world.screen().focused().and_then(|n| n.key)
}

fn said(world: &World, key: &str) -> Option<String> {
    world.screen().find(Target::key(key)).and_then(|n| n.name)
}

fn enter(world: &mut World) {
    world.gesture(|app| {
        app.key(KeyEvent {
            key: Key::Enter,
            mods: Mods::default(),
        })
    });
    world.settle();
}

fn write(world: &mut World, words: &str) {
    world.gesture(|app| app.type_text(words));
    enter(world);
}

fn comment_on(world: &mut World) {
    world.gesture(|app| app.click(Target::key(COMMENT)));
    world.settle();
}

fn result(request: &Value, error: Option<&str>) -> Value {
    let mut reply = json!({"event": "artifact_comment_result", "request_id": request["request_id"], "success": error.is_none()});
    if let Some(error) = error {
        reply["error"] = json!(error);
    }
    reply
}

#[test]
fn comments_on_picked_elements_are_written_in_attns_box_and_sent_as_one_command_each_with_its_version()
 {
    let (mut world, engine) = start_commenting();
    comment_on(&mut world);
    assert_eq!(
        layer(&engine),
        Some(PickLayer::Armed),
        "comment mode arms the layer"
    );
    assert!(!shows(&world, WORDS), "no box before a pick");

    picked(&mut world, chip());
    assert_eq!(
        layer(&engine),
        Some(PickLayer::Marked),
        "the pick stays outlined"
    );
    assert_eq!(
        focused(&world).as_deref(),
        Some(WORDS),
        "the words go in attn's box"
    );
    assert_eq!(
        said(&world, "asks.panel.artifact.comment.on").as_deref(),
        Some("On “oma ×3”")
    );
    write(&mut world, "what is the x2, x3 in the machines?");
    assert_eq!(
        layer(&engine),
        Some(PickLayer::Armed),
        "adding arms the layer again"
    );
    assert_eq!(
        said(&world, "asks.panel.artifact.comment.0.said").as_deref(),
        Some("1. On “oma ×3”: what is the x2, x3 in the machines?")
    );

    world.daemon.publish_artifact(ID, 2);
    world.settle_until("the panel offers version 2", |w| shows(w, LOAD));
    world.gesture(|app| app.click(Target::key(LOAD)));
    world.settle();
    layer_loads(&mut world);
    page_says(
        &mut world,
        Heard::Served {
            url: page("v/2#b"),
            version: 2,
        },
    );
    picked(&mut world, heading());
    world.gesture(|app| app.type_text("make the heading smaller"));
    world.gesture(|app| app.click(Target::key(ADD)));
    world.settle();
    assert!(
        world.daemon.sent_of("artifact_comment").is_empty(),
        "nothing goes before Send"
    );
    assert_eq!(
        [0, 1].map(|n| said(&world, &format!("asks.panel.artifact.comment.{n}.said"))),
        [
            Some("1. On “oma ×3” (v1): what is the x2, x3 in the machines?".into()),
            Some("2. On “Two layouts” (v2): make the heading smaller".into()),
        ],
        "a batch over two versions names each comment's"
    );

    world.gesture(|app| app.click(Target::key(SEND)));
    world.settle();
    let sent = world.daemon.sent_of("artifact_comment");
    assert_eq!(sent.len(), 1, "one command for the batch");
    assert_eq!(sent[0]["artifact_id"], ID);
    assert_eq!(sent[0]["window"], json!({"width": 1100, "height": 813}));
    assert_eq!(
        sent[0]["comments"],
        json!([
            {"version": 1, "text": "oma ×3", "path": "div.as > span.mchips > span.mchip", "box": {"x": 694, "y": 380, "width": 54, "height": 18}, "words": "what is the x2, x3 in the machines?"},
            {"version": 2, "text": "Two layouts", "path": "body > h1", "box": {"x": 8, "y": 16, "width": 1084, "height": 37}, "words": "make the heading smaller"},
        ]),
        "each comment names the version it was picked on"
    );
    world.daemon.reply_to(&sent[0], result(&sent[0], None));
    world.settle_until("the comments are sent", |w| !shows(w, SEND));
    assert_eq!(layer(&engine), Some(PickLayer::Off), "the outline clears");
    assert!(shows(&world, COMMENT), "comment mode ends");
    assert_eq!(
        said(&world, SENT).as_deref(),
        Some("Sent 2 comments."),
        "where comment mode was"
    );
    comment_on(&mut world);
    assert!(!shows(&world, SENT), "until comment mode comes on again");
}

#[test]
fn a_pick_outside_comment_mode_is_ignored_and_nothing_reaches_the_daemon() {
    let (mut world, engine) = start_commenting();
    picked(&mut world, chip());
    assert!(
        !shows(&world, WORDS),
        "a pick outside comment mode opens no box"
    );
    assert_eq!(
        layer(&engine),
        Some(PickLayer::Off),
        "the layer hears it picks nothing"
    );

    comment_on(&mut world);
    picked(&mut world, chip());

    world.gesture(|app| {
        app.key(KeyEvent {
            key: Key::Escape,
            mods: Mods::default(),
        })
    });
    world.settle();
    assert!(!shows(&world, WORDS), "Escape leaves comment mode");
    assert_eq!(layer(&engine), Some(PickLayer::Off));
    picked(&mut world, heading());
    assert!(!shows(&world, WORDS));
    assert!(world.daemon.sent_of("artifact_comment").is_empty());
}

#[test]
fn adding_a_comment_with_no_words_keeps_the_pick_and_the_box() {
    let (mut world, engine) = start_commenting();
    comment_on(&mut world);
    picked(&mut world, chip());
    enter(&mut world);
    assert_eq!(
        focused(&world).as_deref(),
        Some(WORDS),
        "Enter in an empty box keeps the keyboard there"
    );
    world.gesture(|app| app.click(Target::key(ADD)));
    world.settle();
    assert!(
        !shows(&world, "asks.panel.artifact.comment.0"),
        "nothing gathered"
    );
    assert_eq!(
        layer(&engine),
        Some(PickLayer::Marked),
        "the layer still outlines the pick"
    );
    world.gesture(|app| app.click(Target::key(WORDS)));
    write(&mut world, "what is the x2?");
    assert!(shows(&world, "asks.panel.artifact.comment.0"));
    assert_eq!(layer(&engine), Some(PickLayer::Armed));
}

#[test]
fn a_new_document_of_the_artifact_hears_from_the_app_what_its_layer_does() {
    let (mut world, engine) = start_commenting();
    layer_loads(&mut world);
    assert_eq!(
        layer(&engine),
        Some(PickLayer::Off),
        "outside comment mode it picks nothing"
    );

    comment_on(&mut world);
    let told = picks(&engine).len();
    layer_loads(&mut world);
    assert_eq!(picks(&engine).len(), told + 1);
    assert_eq!(
        layer(&engine),
        Some(PickLayer::Armed),
        "a reload in comment mode arms it again"
    );

    picked(&mut world, chip());
    layer_loads(&mut world);
    assert_eq!(
        layer(&engine),
        Some(PickLayer::Marked),
        "a pick being written stays outlined"
    );
}

#[test]
fn a_pick_during_a_send_is_ignored_and_a_refusal_arms_the_layer_again() {
    let (mut world, engine) = start_commenting();
    comment_on(&mut world);
    picked(&mut world, chip());
    write(&mut world, "what is the x2?");
    world.gesture(|app| app.click(Target::key(SEND)));
    world.settle();
    assert_eq!(
        layer(&engine),
        Some(PickLayer::Held),
        "nothing picks while the comments go, and no click reaches the page"
    );
    picked(&mut world, heading());
    assert!(!shows(&world, WORDS), "a pick during the send opens no box");

    let why = "the session that published it has ended, so no agent receives your comments on artifact art-m0qake";
    let sent = world.daemon.sent_of("artifact_comment");
    world.daemon.reply_to(&sent[0], result(&sent[0], Some(why)));
    world.settle_until("the refusal shows", |w| {
        shows(w, "asks.panel.artifact.comment.refused")
    });
    assert_eq!(
        said(&world, "asks.panel.artifact.comment.refused").as_deref(),
        Some(why)
    );
    assert!(
        shows(&world, "asks.panel.artifact.comment.0"),
        "the comment stays"
    );
    assert_eq!(
        layer(&engine),
        Some(PickLayer::Armed),
        "the layer picks again"
    );
    picked(&mut world, heading());
    assert_eq!(
        said(&world, "asks.panel.artifact.comment.on").as_deref(),
        Some("On “Two layouts”")
    );
}

#[test]
fn a_click_on_another_element_moves_the_comment_being_written_there_with_its_words() {
    let (mut world, engine) = start_commenting();
    comment_on(&mut world);
    picked(&mut world, chip());
    world.gesture(|app| app.type_text("make it bigger"));
    picked(&mut world, heading());
    assert_eq!(
        said(&world, "asks.panel.artifact.comment.on").as_deref(),
        Some("On “Two layouts”")
    );
    assert_eq!(
        layer(&engine),
        Some(PickLayer::Marked),
        "the layer keeps every click from the page"
    );
    assert_eq!(focused(&world).as_deref(), Some(WORDS));
    enter(&mut world);
    assert_eq!(
        said(&world, "asks.panel.artifact.comment.0.said").as_deref(),
        Some("1. On “Two layouts”: make it bigger")
    );
}

#[test]
fn leaving_comment_mode_drops_the_comment_being_written_and_keeps_those_gathered() {
    let (mut world, engine) = start_commenting();
    comment_on(&mut world);
    picked(&mut world, chip());
    write(&mut world, "what is the x2?");
    picked(&mut world, heading());
    world.gesture(|app| app.type_text("smaller"));
    world.gesture(|app| app.click(Target::key(DONE)));
    world.settle();
    assert_eq!(
        layer(&engine),
        Some(PickLayer::Off),
        "clicks reach the page"
    );
    assert!(shows(&world, "asks.panel.artifact.comment.0"));

    comment_on(&mut world);
    assert!(!shows(&world, WORDS), "the dropped pick does not come back");
    assert_eq!(layer(&engine), Some(PickLayer::Armed), "nothing outlined");
    picked(&mut world, heading());
    enter(&mut world);
    assert!(
        !shows(&world, "asks.panel.artifact.comment.1"),
        "nor its words"
    );
}

#[test]
fn the_key_that_comments_on_a_selection_turns_comment_mode_on_and_off_on_an_artifact_tab() {
    let (mut world, engine) = start_commenting();
    press(&mut world, Action::NotebookComment);
    world.settle();
    assert_eq!(layer(&engine), Some(PickLayer::Armed), "from the question");
    press(&mut world, Action::NotebookComment);
    world.settle();
    assert_eq!(layer(&engine), Some(PickLayer::Off));

    press(&mut world, Action::TerminalFocusRight);
    assert_eq!(
        engine.of(&PageId::Asks).last(),
        Some(&Asked::Focus(true)),
        "the keyboard is in the artifact"
    );
    press(&mut world, Action::NotebookComment);
    world.settle();
    assert_eq!(
        layer(&engine),
        Some(PickLayer::Armed),
        "and from the artifact"
    );
}

#[test]
fn an_artifact_nobody_receives_comments_on_offers_no_comment_mode() {
    let (mut world, engine) = start_commenting();
    world.daemon.artifact_receiver(ID, false);
    world.settle_until("the tab stops offering comments", |w| !shows(w, COMMENT));
    press(&mut world, Action::NotebookComment);
    world.settle();
    assert!(picks(&engine).is_empty(), "the comment key arms nothing");
    picked(&mut world, chip());
    assert!(!shows(&world, WORDS));
}
