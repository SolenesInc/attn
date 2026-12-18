use std::time::Duration;

use attn_app::Action;
use attn_app::browser::{Heard, PageId, Pick, PickLayer, Proposal, Proposed};
use attn_protocol::{AskAnswerResultMessage, AskPart};
use attn_testkit::message;
use attn_testkit::{ArtifactReceiver, Daemon, Target, World};
use rune::{Key, KeyEvent, Mods};
use serde_json::{Value, json};

use super::browser::{
    Asked, Engine, START, daemon_of, initial_state, label_of, page_says, press, start_on,
    with_browser,
};

const ID: &str = "art-m0qake";
const NAME: &str = "layouts";
const LINK: &str = "attn://artifact/art-m0qake#b";
const OFF: (&str, &str) = ("artifacts_enabled", "false");
const LOAD: &str = "asks.panel.artifact.load";
const STRIP: &str = "asks.panel.question";
const COMMENT: &str = "asks.panel.artifact.comment";
const WORDS: &str = "asks.panel.artifact.comment.words";
const ADD: &str = "asks.panel.artifact.comment.add";
const SEND: &str = "asks.panel.artifact.comment.send";
const DONE: &str = "asks.panel.artifact.comment.done";
const SENT: &str = "asks.panel.artifact.comment.sent";
const RECEIVER: &str = "asks.panel.artifact.receiver";

/// A daemon with an ask that links `LINK`, serving version 1 of artifact `ID`, with
/// `settings`.
fn daemon(settings: &[(&str, &str)]) -> Daemon {
    daemon_asking(settings, Vec::new())
}

/// A daemon with an ask that links `LINK` and asks `questions` after it, serving version 1 of
/// artifact `ID`, with `settings`.
fn daemon_asking(settings: &[(&str, &str)], questions: Vec<AskPart>) -> Daemon {
    let mut state = initial_state(with_browser(START), settings);
    let mut parts = vec![super::asks::prose(&format!("See [the layouts]({LINK})."))];
    parts.extend(questions);
    state.asks = Some(vec![super::asks::ask(
        "a-page",
        "s-a",
        "Pick a layout",
        5,
        parts,
    )]);
    let daemon = daemon_of(state);
    daemon.name_artifact(ID, NAME);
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
    let (mut world, engine) = start(&[]);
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
    world.settle_until("the tab reads the artifact's name", |w| {
        (w.screen().find(Target::key("asks.panel.tab.0"))).and_then(|tab| tab.name)
            == Some(NAME.to_owned())
    });

    page_says(
        &mut world,
        Heard::Served {
            page: PageId::Asks,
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
            page: PageId::Asks,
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
    let mut world = World::start_sized(daemon(&[]), (1600.0, 900.0));
    world.open_desktop();
    open_the_ask(&mut world);
    world.gesture(|app| app.click(Target::key(LINK)));
    world.settle();
    let port = world.daemon.address().port();
    assert_eq!(
        world.opened_links(),
        [format!("http://attn.{ID}.localhost:{port}/#b")]
    );
    assert_eq!(
        world.daemon.artifact_streams(ID),
        0,
        "the browser hears them"
    );
    drop(world);

    let (mut world, engine) = start(&[]);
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
        [format!("http://attn.{ID}.localhost:{port}/#b")]
    );
    assert!(loads(&engine).is_empty(), "no panel page");
}

#[test]
fn with_artifacts_off_an_artifact_link_opens_nothing_and_says_how_to_turn_them_on() {
    let (mut world, engine) = start(&[OFF]);
    world.gesture(|app| app.click(Target::key(LINK)));
    world.settle();
    assert!(world.opened_links().is_empty());
    assert!(loads(&engine).is_empty());
    assert_eq!(
        notice(&world).as_deref(),
        Some("Artifacts are off: turn them on in Settings › Agents and models › Session defaults")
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

/// The app on the artifact's version 1, whose comments the daemon says go to "Fix the parser".
fn start_commenting() -> (World, Engine) {
    let daemon = daemon(&[]);
    daemon.artifact_receiver(ID, ArtifactReceiver::To("Fix the parser"));
    let (mut world, engine) = start_on(daemon);
    open_the_ask(&mut world);
    world.gesture(|app| app.click(Target::key(LINK)));
    world.settle_until("the app hears the artifact", |w| {
        w.daemon.artifact_streams(ID) == 1
    });
    page_says(
        &mut world,
        Heard::Served {
            page: PageId::Asks,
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
            page: PageId::Asks,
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
fn send_takes_the_comment_being_written_with_those_gathered() {
    let (mut world, engine) = start_commenting();
    comment_on(&mut world);
    picked(&mut world, chip());
    world.gesture(|app| app.type_text("what is the x2?"));
    world.settle();
    let key = label_of(Action::MarkdownSendAnnotations);
    assert_eq!(
        said(&world, SEND),
        Some(format!("Send 1 comment  {key}")),
        "Send counts the comment being written"
    );
    enter(&mut world);
    picked(&mut world, heading());
    world.gesture(|app| app.type_text("smaller"));
    world.settle();
    assert_eq!(said(&world, SEND), Some(format!("Send 2 comments  {key}")));

    world.gesture(|app| app.click(Target::key(SEND)));
    world.settle();
    let sent = world.daemon.sent_of("artifact_comment");
    assert_eq!(sent.len(), 1, "one command for the batch");
    assert_eq!(
        sent[0]["comments"],
        json!([
            {"version": 1, "text": "oma ×3", "path": "div.as > span.mchips > span.mchip", "box": {"x": 694, "y": 380, "width": 54, "height": 18}, "words": "what is the x2?"},
            {"version": 1, "text": "Two layouts", "path": "body > h1", "box": {"x": 8, "y": 16, "width": 1084, "height": 37}, "words": "smaller"},
        ]),
        "the words in the box go with the gathered comment"
    );
    assert_eq!(layer(&engine), Some(PickLayer::Held));

    let why = "the session that published it has ended, so no agent receives your comments on artifact art-m0qake";
    world.daemon.reply_to(&sent[0], result(&sent[0], Some(why)));
    world.settle_until("the refusal shows", |w| {
        shows(w, "asks.panel.artifact.comment.refused")
    });
    assert_eq!(
        said(&world, "asks.panel.artifact.comment.1.said").as_deref(),
        Some("2. On “Two layouts”: smaller"),
        "a refused send keeps the words as a gathered comment"
    );
    assert!(!shows(&world, WORDS), "the box closed when its words went");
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
fn the_key_that_sends_annotations_sends_an_artifact_tabs_comments_from_the_words_box_and_from_the_artifact()
 {
    let (mut world, engine) = start_commenting();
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
        world.daemon.reply_to(last, result(last, None));
        world.settle_until("the comments are sent", |w| !shows(w, SEND));
    };

    comment_on(&mut world);
    picked(&mut world, chip());
    world.gesture(|app| app.type_text("from the box"));
    world.settle();
    assert_eq!(
        said(&world, SEND),
        Some(format!(
            "Send 1 comment  {}",
            label_of(Action::MarkdownSendAnnotations)
        )),
        "Send names its key"
    );
    press(&mut world, Action::MarkdownSendAnnotations);
    world.settle();
    assert_eq!(words_sent(&world), [vec![json!("from the box")]]);
    succeed(&mut world);

    comment_on(&mut world);
    picked(&mut world, heading());
    write(&mut world, "from the artifact");
    press(&mut world, Action::TerminalFocusRight);
    assert_eq!(
        engine.of(&PageId::Asks).last(),
        Some(&Asked::Focus(true)),
        "the keyboard is in the artifact"
    );
    press(&mut world, Action::MarkdownSendAnnotations);
    world.settle();
    assert_eq!(
        words_sent(&world).last(),
        Some(&vec![json!("from the artifact")])
    );
    assert!(
        world.daemon.sent_of("ask_answer").is_empty(),
        "the key sends the comments, not an answer to the ask"
    );
}

fn comment_disabled(world: &World) -> bool {
    world.screen().get(Target::key(COMMENT)).is("disabled")
}

#[test]
fn the_artifact_tab_names_who_receives_comments_beside_comment_and_send_and_follows_the_daemon() {
    let (mut world, _engine) = start_commenting();
    assert_eq!(
        said(&world, RECEIVER).as_deref(),
        Some("Comments go to Fix the parser")
    );
    assert!(!comment_disabled(&world));

    world
        .daemon
        .artifact_receiver(ID, ArtifactReceiver::To("Lay out the launcher"));
    world.settle_until("the tab names the new receiver", |w| {
        said(w, RECEIVER).as_deref() == Some("Comments go to Lay out the launcher")
    });

    comment_on(&mut world);
    picked(&mut world, chip());
    world.gesture(|app| app.type_text("smaller"));
    world.settle();
    assert!(shows(&world, SEND));
    assert_eq!(
        said(&world, RECEIVER).as_deref(),
        Some("Comments go to Lay out the launcher"),
        "beside Send in comment mode"
    );
}

#[test]
fn an_artifact_nobody_receives_comments_on_says_why_beside_a_disabled_comment() {
    let (mut world, engine) = start_commenting();
    world.daemon.artifact_receiver(
        ID,
        ArtifactReceiver::Nobody("the session that published it has ended"),
    );
    world.settle_until("the tab says nobody receives comments", |w| {
        said(w, RECEIVER).as_deref()
            == Some("Nobody receives comments: the session that published it has ended")
    });
    assert!(comment_disabled(&world));
    comment_on(&mut world);
    press(&mut world, Action::NotebookComment);
    world.settle();
    assert!(
        picks(&engine).is_empty(),
        "neither Comment nor the comment key arms anything"
    );
    picked(&mut world, chip());
    assert!(!shows(&world, WORDS));

    world
        .daemon
        .artifact_receiver(ID, ArtifactReceiver::To("Lay out the launcher"));
    world.settle_until("the tab offers comments again", |w| !comment_disabled(w));
}

/// The app on an ask with two questions that links the artifact, which the person has not
/// opened, the daemon taking its answer.
fn start_answering_unopened() -> (World, Engine) {
    let daemon = daemon_asking(
        &[],
        vec![
            super::asks::question(
                "q1",
                "one",
                "Which layout reads better?",
                &["Option A", "Option B"],
            ),
            super::asks::question("q2", "text", "What should the heading say?", &[]),
        ],
    );
    daemon.on("ask_answer", |r| {
        message(AskAnswerResultMessage {
            request_id: r["request_id"].as_str().unwrap().into(),
            ask_id: r["ask_id"].as_str().unwrap().into(),
            success: true,
            ..AskAnswerResultMessage::new()
        })
    });
    let (mut world, engine) = start_on(daemon);
    open_the_ask(&mut world);
    (world, engine)
}

/// The app on an ask with two questions and the artifact open at version 1, the daemon taking
/// its answer.
fn start_answering() -> (World, Engine) {
    let (mut world, engine) = start_answering_unopened();
    world.gesture(|app| app.click(Target::key(LINK)));
    world.settle_until("the app hears the artifact", |w| {
        w.daemon.artifact_streams(ID) == 1
    });
    page_says(
        &mut world,
        Heard::Served {
            page: PageId::Asks,
            url: page("#b"),
            version: 1,
        },
    );
    world.settle();
    (world, engine)
}

/// The artifact's document at `url` calls `window.attn.answer` for the `reply`th time, and the
/// app settles it.
fn proposes_from(
    world: &mut World,
    engine: &Engine,
    reply: u64,
    url: String,
    question: &str,
    answer: Proposed,
) -> Result<(), String> {
    page_says(
        world,
        Heard::Proposed {
            page: PageId::Asks,
            url,
            proposal: Proposal {
                question: question.into(),
                answer,
            },
            reply,
        },
    );
    world.settle();
    (engine.of(&PageId::Asks).into_iter())
        .find_map(|asked| match asked {
            Asked::Proposed(n, outcome) if n == reply => Some(outcome),
            _ => None,
        })
        .expect("the app settles every call")
}

/// The document `start_answering` loaded, version 1 at the artifact's latest address, calls
/// `window.attn.answer`.
fn proposes(
    world: &mut World,
    engine: &Engine,
    reply: u64,
    question: &str,
    answer: Proposed,
) -> Result<(), String> {
    proposes_from(world, engine, reply, page("#b"), question, answer)
}

fn choice(label: &str) -> Proposed {
    Proposed::Choice(label.into())
}

fn text(text: &str) -> Proposed {
    Proposed::Text(text.into())
}

fn checked(world: &World, key: &str) -> bool {
    super::asks::checked(world, key)
}

fn sent(world: &World) -> Vec<Value> {
    (world.daemon.sent_of("ask_answer").into_iter())
        .map(|sent| sent["answers"].clone())
        .collect()
}

fn send(world: &mut World) {
    world.gesture(|app| app.click(Target::key("asks.send")));
    world.settle();
}

fn clear(world: &mut World, key: &str) {
    super::asks::click(world, key);
    world.gesture(|app| app.press("mod+a"));
    world.gesture(|app| {
        app.key(KeyEvent {
            key: Key::Backspace,
            mods: Mods::default(),
        })
    });
    world.settle();
}

#[test]
fn an_answer_names_each_artifact_the_person_opened_at_the_version_it_last_showed() {
    let (mut world, _engine) = start_answering();
    world.daemon.publish_artifact(ID, 2);
    world.settle_until("the panel offers version 2", |w| shows(w, LOAD));
    world.gesture(|app| app.click(Target::key(LOAD)));
    world.settle();
    page_says(
        &mut world,
        Heard::Served {
            page: PageId::Asks,
            url: page("v/2#b"),
            version: 2,
        },
    );
    world.daemon.publish_artifact(ID, 3);
    world.settle_until("the panel offers version 3", |w| shows(w, LOAD));
    world.gesture(|app| app.click(Target::key("asks.panel.close-tab")));
    world.settle();

    super::asks::click(&mut world, "asks.q.q1.choice.0");
    send(&mut world);
    let answered = world.daemon.sent_of("ask_answer");
    assert_eq!(
        answered[0]["artifacts_seen"],
        json!([{"artifact_id": ID, "version": 2}]),
        "the person saw version 2, though the agent published version 3 and the tab is closed"
    );
}

#[test]
fn an_answer_names_no_artifact_the_person_never_opened() {
    let (mut world, _engine) = start_answering_unopened();
    super::asks::click(&mut world, "asks.q.q1.choice.0");
    send(&mut world);
    let answered = world.daemon.sent_of("ask_answer");
    assert_eq!(
        answered[0]["answers"],
        json!([{"key": "q1", "picked": ["Option A"]}])
    );
    assert!(answered[0].get("artifacts_seen").is_none());
}

#[test]
fn a_proposal_fills_an_empty_question_marked_as_the_pages_and_goes_only_with_the_persons_send() {
    let (mut world, engine) = start_answering();
    assert_eq!(
        proposes(&mut world, &engine, 1, "q1", choice("Option B")),
        Ok(())
    );
    assert!(checked(&world, "asks.q.q1.choice.1"));
    assert!(shows(&world, "asks.q.q1.choice.1.proposed"));
    assert_eq!(
        proposes(&mut world, &engine, 2, "q2", text("Two layouts")),
        Ok(())
    );
    assert!(shows(&world, "asks.q.q2.proposed"));
    assert_eq!(
        proposes(&mut world, &engine, 3, "q1", choice("Option A")),
        Ok(()),
        "a page that proposes again updates its proposal"
    );
    assert!(checked(&world, "asks.q.q1.choice.0") && !checked(&world, "asks.q.q1.choice.1"));
    world.advance(Duration::from_secs(5));
    assert!(sent(&world).is_empty(), "nothing goes before Send");

    send(&mut world);
    let seen = json!({"artifact_id": ID, "version": 1});
    assert_eq!(
        sent(&world),
        [json!([
            {"key": "q1", "picked": ["Option A"], "artifact": seen},
            {"key": "q2", "picked": [], "text": "Two layouts", "artifact": seen},
        ])]
    );
}

#[test]
fn a_proposal_waits_beside_the_persons_own_answer_and_taking_it_keeps_theirs_to_restore() {
    let (mut world, engine) = start_answering();
    super::asks::click(&mut world, "asks.q.q1.choice.0");
    super::asks::type_into(&mut world, "asks.q.q2.text.field", "Pick one");
    for (reply, proposal) in [
        (1, ("q1", choice("Option B"))),
        (2, ("q2", text("Two layouts"))),
        (3, ("q1", choice("Option B"))),
    ] {
        assert_eq!(
            proposes(&mut world, &engine, reply, proposal.0, proposal.1),
            Ok(())
        );
    }
    assert!(checked(&world, "asks.q.q1.choice.0") && !checked(&world, "asks.q.q1.choice.1"));
    assert!(!shows(&world, "asks.q.q1.choice.1.proposed"));
    assert_eq!(
        said(&world, "asks.q.q1.proposal").as_deref(),
        Some("The page proposes Option B: take it")
    );
    assert_eq!(
        said(&world, "asks.q.q2.proposal").as_deref(),
        Some("The page proposes “Two layouts”: take it")
    );

    super::asks::click(&mut world, "asks.q.q1.proposal");
    world.settle();
    assert!(checked(&world, "asks.q.q1.choice.1"));
    assert!(shows(&world, "asks.q.q1.choice.1.proposed"));
    assert!(!shows(&world, "asks.q.q1.proposal"));
    assert_eq!(
        said(&world, "asks.q.q1.restore").as_deref(),
        Some("Restore your answer: Option A")
    );

    super::asks::click(&mut world, "asks.q.q1.restore");
    world.settle();
    assert!(checked(&world, "asks.q.q1.choice.0") && !checked(&world, "asks.q.q1.choice.1"));
    assert_eq!(
        said(&world, "asks.q.q1.proposal").as_deref(),
        Some("The page proposes Option B: take it"),
        "the page's proposal waits beside the restored answer"
    );

    super::asks::click(&mut world, "asks.q.q1.proposal");
    world.settle();
    send(&mut world);
    assert_eq!(
        sent(&world),
        [json!([
            {"key": "q1", "picked": ["Option B"], "artifact": {"artifact_id": ID, "version": 1}},
            {"key": "q2", "picked": [], "text": "Pick one"},
        ])],
        "the written answer stays the person's own"
    );
}

#[test]
fn restoring_the_persons_answer_after_taking_a_proposal_brings_back_their_condition() {
    let (mut world, engine) = start_answering();
    super::asks::click(&mut world, "asks.q.q1.choice.0");
    super::asks::click(&mut world, "asks.q.q1.condition");
    super::asks::type_into(
        &mut world,
        "asks.q.q1.condition.field",
        "only if B ships first",
    );
    assert_eq!(
        proposes(&mut world, &engine, 1, "q1", choice("Option B")),
        Ok(())
    );
    super::asks::click(&mut world, "asks.q.q1.proposal");
    world.settle();
    assert_eq!(
        said(&world, "asks.q.q1.restore").as_deref(),
        Some("Restore your answer: Option A, “only if B ships first”")
    );

    super::asks::click(&mut world, "asks.q.q1.restore");
    world.settle();
    send(&mut world);
    assert_eq!(
        sent(&world),
        [json!([
            {"key": "q1", "picked": ["Option A"], "condition": "only if B ships first"},
        ])],
        "the restored answer keeps the condition the person wrote under their pick"
    );
}

#[test]
fn once_the_person_clears_what_a_proposal_filled_the_pages_next_proposal_waits_beside_it() {
    let (mut world, engine) = start_answering();
    assert_eq!(
        proposes(&mut world, &engine, 1, "q2", text("Two layouts")),
        Ok(())
    );
    assert!(shows(&world, "asks.q.q2.proposed"));
    clear(&mut world, "asks.q.q2.text.field");
    assert_eq!(
        proposes(&mut world, &engine, 2, "q2", text("Three layouts")),
        Ok(())
    );
    assert!(!shows(&world, "asks.q.q2.proposed"));
    assert_eq!(
        said(&world, "asks.q.q2.proposal").as_deref(),
        Some("The page proposes “Three layouts”: take it")
    );

    super::asks::click(&mut world, "asks.q.q1.choice.0");
    send(&mut world);
    assert_eq!(
        sent(&world),
        [json!([{"key": "q1", "picked": ["Option A"]}])],
        "the cleared question stays blank"
    );
}

#[test]
fn a_choice_the_person_picks_themselves_is_theirs_though_the_page_proposed_it() {
    let (mut world, engine) = start_answering();
    assert_eq!(
        proposes(&mut world, &engine, 1, "q1", choice("Option B")),
        Ok(())
    );
    super::asks::click(&mut world, "asks.q.q1.choice.0");
    super::asks::click(&mut world, "asks.q.q1.choice.1");
    world.settle();
    assert!(checked(&world, "asks.q.q1.choice.1"));
    assert!(!shows(&world, "asks.q.q1.choice.1.proposed"));

    send(&mut world);
    assert_eq!(
        sent(&world),
        [json!([{"key": "q1", "picked": ["Option B"]}])]
    );
}

#[test]
fn a_proposal_the_persons_own_answer_already_holds_offers_nothing_to_take() {
    let (mut world, engine) = start_answering();
    super::asks::click(&mut world, "asks.q.q1.choice.1");
    super::asks::type_into(&mut world, "asks.q.q2.text.field", "Two layouts");
    assert_eq!(
        proposes(&mut world, &engine, 1, "q1", choice("Option B")),
        Ok(())
    );
    assert_eq!(
        proposes(&mut world, &engine, 2, "q2", text("Two layouts")),
        Ok(())
    );
    assert!(!shows(&world, "asks.q.q1.proposal"));
    assert!(!shows(&world, "asks.q.q2.proposal"));

    send(&mut world);
    assert_eq!(
        sent(&world),
        [json!([
            {"key": "q1", "picked": ["Option B"]},
            {"key": "q2", "picked": [], "text": "Two layouts"},
        ])],
        "the person's own answers go as theirs"
    );
}

#[test]
fn a_proposal_belongs_to_the_document_that_made_it_and_waits_only_while_that_document_shows() {
    let (mut world, engine) = start_answering();
    super::asks::click(&mut world, "asks.q.q1.choice.0");
    assert_eq!(
        proposes(&mut world, &engine, 1, "q1", choice("Option B")),
        Ok(())
    );
    assert!(shows(&world, "asks.q.q1.proposal"));

    world.daemon.publish_artifact(ID, 2);
    world.settle_until("the panel offers version 2", |w| shows(w, LOAD));
    world.gesture(|app| app.click(Target::key(LOAD)));
    world.settle();
    assert!(
        !shows(&world, "asks.q.q1.proposal"),
        "the proposal of a document no longer shown is gone"
    );
    assert_eq!(
        proposes(&mut world, &engine, 2, "q2", text("Two layouts")),
        Ok(()),
        "version 1's document still calls while version 2 loads"
    );
    assert_eq!(
        proposes_from(
            &mut world,
            &engine,
            3,
            "attn-artifact://art-m1other/#b".into(),
            "q1",
            choice("Option A"),
        ),
        Err("this page is no longer shown".into())
    );

    page_says(
        &mut world,
        Heard::Served {
            page: PageId::Asks,
            url: page("v/2#b"),
            version: 2,
        },
    );
    assert_eq!(
        proposes_from(
            &mut world,
            &engine,
            4,
            page("v/2#b"),
            "q1",
            choice("Option B")
        ),
        Ok(())
    );
    super::asks::click(&mut world, "asks.q.q1.proposal");
    world.settle();
    send(&mut world);
    assert_eq!(
        sent(&world),
        [json!([
            {"key": "q1", "picked": ["Option B"], "artifact": {"artifact_id": ID, "version": 2}},
            {"key": "q2", "picked": [], "text": "Two layouts", "artifact": {"artifact_id": ID, "version": 1}},
        ])]
    );
}

#[test]
fn the_strip_of_an_artifact_that_holds_the_sheet_says_the_page_proposed_the_answer() {
    let (mut world, engine) = start_answering();
    press(&mut world, Action::TerminalToggleMaximize);
    world.settle();
    assert!(shows(&world, STRIP));
    assert!(!shows(&world, "asks.panel.question.proposed"));

    assert_eq!(
        proposes(&mut world, &engine, 1, "q1", choice("Option B")),
        Ok(())
    );
    assert!(shows(&world, "asks.panel.question.proposed"));
}

#[test]
fn a_proposal_the_ask_cannot_take_is_refused_with_why_for_the_artifact_to_read() {
    let (mut world, engine) = start_answering();
    let refused = |outcome: Result<(), String>| outcome.expect_err("refused");
    let unknown = refused(proposes(&mut world, &engine, 1, "q9", choice("Option A")));
    assert_eq!(
        unknown,
        r#"the ask has no question "q9"; its questions are "q1", "q2""#
    );
    let label = refused(proposes(&mut world, &engine, 2, "q1", choice("Option C")));
    assert_eq!(
        label,
        r#"question q1 has no choice "Option C"; its choices are "Option A", "Option B""#
    );
    let written = refused(proposes(&mut world, &engine, 3, "q1", text("B")));
    assert_eq!(written, "question q1 takes a choice: pass choice");
    assert!(!checked(&world, "asks.q.q1.choice.0") && !checked(&world, "asks.q.q1.choice.1"));

    let (mut world, engine) = start_on_the_artifact();
    page_says(
        &mut world,
        Heard::Served {
            page: PageId::Asks,
            url: page("#b"),
            version: 1,
        },
    );
    assert_eq!(
        proposes(&mut world, &engine, 1, "q1", choice("Option A")),
        Err("the ask this page was opened from asks no questions".into())
    );
}
