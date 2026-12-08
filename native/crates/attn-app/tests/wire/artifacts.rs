use std::time::Duration;

use attn_app::Action;
use attn_app::browser::{Heard, PageId};
use attn_testkit::{Daemon, Target, World};
use rune::Mods;

use super::browser::{
    Asked, Engine, START, daemon_of, initial_state, page_says, press, start_on, with_browser,
};

const ID: &str = "art-m0qake";
const LINK: &str = "attn://artifact/art-m0qake#b";
const ON: (&str, &str) = ("artifacts_enabled", "true");
const LOAD: &str = "asks.panel.artifact.load";
const STRIP: &str = "asks.panel.question";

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
