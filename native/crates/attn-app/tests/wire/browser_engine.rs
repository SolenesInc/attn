//! Browser tiles' pages run on Chromium when the person turned it on as the app started and the
//! app's bundle carries its engine; Chromium starts with the first browser tile's page. The Asks
//! panel's page and artifact tiles stay on WebKit.
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use attn_app::Action;
use attn_app::browser::engine::FRAMEWORK;
use attn_app::browser::extensions::{Added, ExtensionId};
use attn_app::browser::{
    self, Awaits, Chromium, Devices, Heard, MacRefusal, PageId, Question, Tab, Wish,
};
use attn_client::TileKey;
use attn_protocol::{Profile, SettingsUpdatedMessage};
use attn_testkit::tree::row;
use attn_testkit::{Target, World};
use serde_json::{Value, json};

use super::browser::{
    Asked, Engine, START, browser_at, chord_of, daemon_of, idles, initial_state, lay_out, page_of,
    page_says, press, scripted_host, show_of_many, show_profile_home,
};

const DESKTOP: &str = "work/desktop_1";
const BROWSER: &str = "tile-browser";
const LATER: &str = "tile-browser-later";
const ARTIFACT: &str = "tile-artifact-art-m0qake";
const ID: &str = "art-m0qake";
const LINK: &str = "attn://artifact/art-m0qake#b";
pub(super) const ON: (&str, &str) = ("browser_chromium_enabled", "true");

pub(super) struct Engines {
    webkit: Engine,
    pub(super) chromium: Engine,
    started: Rc<Cell<u32>>,
    refusal: Rc<RefCell<Option<String>>>,
    unready: Rc<RefCell<Option<String>>>,
    pub(super) guard: PathBuf,
    pub(super) _folder: tempfile::TempDir,
    pub(super) _profiles: tempfile::TempDir,
}

fn tile_page(tile: &str) -> PageId {
    PageId::Tile(TileKey {
        desktop: DESKTOP.into(),
        tile: tile.into(),
    })
}

fn artifact_tile() -> Value {
    let mut artifact = attn_testkit::tree::tile(ARTIFACT, "artifact");
    artifact["tile_params"] = json!(LINK);
    artifact
}

/// A bundle's frameworks folder, holding the Chromium engine when `bundled`.
pub(super) fn frameworks_folder(bundled: bool) -> tempfile::TempDir {
    let folder = tempfile::tempdir().expect("a temporary folder");
    if bundled {
        std::fs::create_dir(folder.path().join(FRAMEWORK)).expect("make the engine's folder");
    }
    folder
}

/// The app with a browser tile and an artifact tile, Asks open on an ask that links the
/// artifact, and `settings`; WebKit and Chromium are scripted engines, and the app's bundle
/// holds Chromium's engine when `bundled`.
fn start(settings: &[(&str, &str)], bundled: bool) -> (World, Engines) {
    start_in(
        settings,
        frameworks_folder(bundled),
        tempfile::tempdir().expect("a temporary folder"),
        both_tiles(),
    )
}

pub(super) fn both_tiles() -> Value {
    row(vec![browser_at(START), artifact_tile()])
}

/// As `start`, with Chromium's profiles and launch guard in `profiles`, kept from a run before,
/// and the desktop laid out as `tree`.
pub(super) fn start_in(
    settings: &[(&str, &str)],
    folder: tempfile::TempDir,
    profiles: tempfile::TempDir,
    tree: Value,
) -> (World, Engines) {
    start_beside(settings, folder, profiles, tree, vec![])
}

fn start_beside(
    settings: &[(&str, &str)],
    folder: tempfile::TempDir,
    profiles: tempfile::TempDir,
    tree: Value,
    other_profiles: Vec<Profile>,
) -> (World, Engines) {
    let guard = profiles.path().join("starting");
    let (webkit, chromium, started) = (Engine::default(), Engine::default(), Rc::default());
    let refusal: Rc<RefCell<Option<String>>> = Rc::default();
    let unready: Rc<RefCell<Option<String>>> = Rc::default();
    browser::use_hosts(
        scripted_host(&webkit),
        Some(Chromium {
            framework: folder.path().join(FRAMEWORK),
            profiles: profiles.path().to_path_buf(),
            guard: guard.clone(),
            chrome: None,
            ready: Box::new({
                let (unready, guard) = (Rc::clone(&unready), guard.clone());
                move || {
                    assert!(
                        !exists(&guard),
                        "attn may end here without blaming Chromium"
                    );
                    unready.borrow().clone().map_or(Ok(()), Err)
                }
            }),
            start: Box::new({
                let (chromium, started, refusal): (Engine, Rc<Cell<u32>>, _) =
                    (chromium.clone(), Rc::clone(&started), Rc::clone(&refusal));
                move || {
                    started.set(started.get() + 1);
                    match refusal.borrow().clone() {
                        Some(why) => Err(why),
                        None => Ok(scripted_host(&chromium)),
                    }
                }
            }),
        }),
    );
    let mut state = initial_state(tree, settings);
    (state.profiles.get_or_insert_default()).extend(other_profiles);
    state.asks = Some(vec![super::asks::ask(
        "a-page",
        "s-a",
        "Pick a layout",
        5,
        vec![super::asks::prose(&format!("See [the layouts]({LINK})."))],
    )]);
    let daemon = daemon_of(state);
    daemon.name_artifact(ID, "layouts");
    daemon.publish_artifact(ID, 1);
    let mut world = World::start_sized(daemon, (1600.0, 900.0));
    world.open_desktop();
    super::asks::open_sheet(&mut world);
    world.gesture(|app| app.click(Target::key(LINK)));
    world.settle();
    let engines = Engines {
        webkit,
        chromium,
        started,
        refusal,
        unready,
        guard,
        _folder: folder,
        _profiles: profiles,
    };
    (world, engines)
}

/// The app's next launch after `engines`' run ended without Chromium settling, as when it
/// stopped the app.
fn relaunch(settings: &[(&str, &str)], world: World, engines: Engines) -> (World, Engines) {
    drop(world);
    start_in(settings, engines._folder, engines._profiles, both_tiles())
}

fn turn_off(world: &mut World) {
    world.daemon.emit(SettingsUpdatedMessage {
        settings: Some([(ON.0.to_owned(), "false".to_owned())].into()),
        ..SettingsUpdatedMessage::new()
    });
    world.settle();
}

pub(super) fn open_browser_settings(world: &mut World) {
    world.gesture(|app| {
        app.update(|state, tx| {
            attn_app::dispatch(state, Action::UiOpenSettings, tx);
        })
    });
    world
        .automate("press", json!({"target": {"key": "settings.nav.browser"}}))
        .expect("Settings shows Browser");
    world.settle();
}

/// What Settings → Browser says under the Chromium switch.
fn engine_notice(world: &mut World) -> Option<String> {
    open_browser_settings(world);
    let notice = world
        .screen()
        .find(Target::key("settings.chromium.engine"))?;
    notice.name.or(notice.description).or(notice.value)
}

const FAILED: &str = "Chromium failed when attn last started, so browser tiles run on WebKit. Turn Chromium off and on, then restart attn, to try again.";

fn exists(path: &Path) -> bool {
    path.try_exists().expect("the guard's folder is readable")
}

fn opened(engine: &Engine, page: &PageId) -> Vec<String> {
    (engine.of(page).into_iter())
        .filter_map(|asked| match asked {
            Asked::Open(url) => Some(url),
            _ => None,
        })
        .collect()
}

fn artifact_page() -> String {
    format!("attn-artifact://{ID}/#b")
}

fn assert_all_on_webkit(engines: &Engines) {
    assert_eq!(engines.started.get(), 0, "Chromium never starts");
    assert_eq!(opened(&engines.webkit, &tile_page(BROWSER)), [START]);
    assert_eq!(
        opened(&engines.webkit, &tile_page(ARTIFACT)),
        [artifact_page()]
    );
    assert_eq!(opened(&engines.webkit, &PageId::Asks), [artifact_page()]);
    assert!(engines.chromium.of(&tile_page(BROWSER)).is_empty());
}

#[test]
fn with_chromium_on_and_its_engine_in_the_bundle_a_browser_tiles_page_runs_on_chromium_and_the_asks_page_and_artifact_tiles_on_webkit()
 {
    let (_world, engines) = start(&[ON], true);
    assert_eq!(engines.started.get(), 1, "Chromium starts once");
    assert_eq!(opened(&engines.chromium, &tile_page(BROWSER)), [START]);
    assert_eq!(engines.webkit.of(&tile_page(BROWSER)), []);
    assert_eq!(
        opened(&engines.webkit, &tile_page(ARTIFACT)),
        [artifact_page()]
    );
    assert_eq!(opened(&engines.webkit, &PageId::Asks), [artifact_page()]);
    assert!(engines.chromium.of(&tile_page(ARTIFACT)).is_empty());
    assert!(engines.chromium.of(&PageId::Asks).is_empty());
    assert!(
        (engines.chromium.of(&tile_page(BROWSER)).iter())
            .any(|asked| matches!(asked, Asked::Place(Some(_)))),
        "Chromium places the tile's page"
    );
}

#[test]
fn with_chromium_off_every_page_runs_on_webkit_and_the_bundled_engine_never_starts() {
    let (_world, engines) = start(&[], true);
    assert_all_on_webkit(&engines);
}

const NO_ENGINE: &str =
    "This build of attn has no Chromium engine, so browser tiles run on WebKit.";

fn turn_on(world: &mut World) {
    world.daemon.emit(SettingsUpdatedMessage {
        settings: Some([(ON.0.to_owned(), ON.1.to_owned())].into()),
        ..SettingsUpdatedMessage::new()
    });
    world.settle();
}

#[test]
fn with_chromium_on_and_no_engine_in_the_bundle_every_page_runs_on_webkit_and_settings_says_why() {
    let (mut world, engines) = start(&[ON], false);
    assert_all_on_webkit(&engines);
    assert_eq!(engine_notice(&mut world).as_deref(), Some(NO_ENGINE));
}

#[test]
fn turning_chromium_on_in_a_build_with_no_engine_says_the_build_has_none() {
    let (mut world, engines) = start(&[], false);
    turn_on(&mut world);
    assert_all_on_webkit(&engines);
    assert_eq!(engine_notice(&mut world).as_deref(), Some(NO_ENGINE));
}

#[test]
fn turning_chromium_on_while_the_app_runs_keeps_browser_tiles_on_webkit_until_it_starts_again() {
    let (mut world, engines) = start(&[], true);
    turn_on(&mut world);
    let mut later = attn_testkit::tree::tile(LATER, "browser");
    later["tile_params"] = json!(START);
    lay_out(
        &mut world,
        row(vec![browser_at(START), artifact_tile(), later]),
        2,
    );
    world.settle();
    assert_all_on_webkit(&engines);
    assert_eq!(opened(&engines.webkit, &tile_page(LATER)), [START]);
    assert_eq!(
        engine_notice(&mut world).as_deref(),
        Some("Browser tiles run on Chromium when attn next starts.")
    );
}

#[test]
fn when_chromium_failed_as_attn_last_started_browser_tiles_run_on_webkit_until_it_is_turned_off_and_on()
 {
    let (world, engines) = start(&[ON], true);
    assert_eq!(engines.started.get(), 1);
    assert!(
        exists(&engines.guard),
        "the guard stands until Chromium settles"
    );

    let (mut world, engines) = relaunch(&[ON], world, engines);
    assert_all_on_webkit(&engines);
    assert_eq!(engine_notice(&mut world).as_deref(), Some(FAILED));

    turn_off(&mut world);
    assert!(!exists(&engines.guard));
    let (world, engines) = relaunch(&[ON], world, engines);
    assert_eq!(engines.started.get(), 1);
    assert_eq!(opened(&engines.chromium, &tile_page(BROWSER)), [START]);
    drop(world);
}

#[test]
fn a_launch_with_chromium_off_clears_the_guard_a_failed_start_left() {
    let (world, engines) = start(&[ON], true);
    let (world, engines) = relaunch(&[], world, engines);
    assert!(!exists(&engines.guard));
    let (world, engines) = relaunch(&[ON], world, engines);
    assert_eq!(engines.started.get(), 1);
    assert_eq!(opened(&engines.chromium, &tile_page(BROWSER)), [START]);
    drop(world);
}

#[test]
fn with_chromium_on_and_no_browser_tile_chromium_waits_for_the_first_one() {
    let (mut world, engines) = start_in(
        &[ON],
        frameworks_folder(true),
        tempfile::tempdir().expect("a temporary folder"),
        row(vec![artifact_tile()]),
    );
    assert_eq!(engines.started.get(), 0, "no browser tile, no Chromium");
    assert!(!exists(&engines.guard));
    assert_eq!(
        engine_notice(&mut world).as_deref(),
        Some("Browser tiles run on Chromium.")
    );

    lay_out(&mut world, both_tiles(), 2);
    world.settle();
    assert_eq!(engines.started.get(), 1, "the first browser tile starts it");
    assert_eq!(opened(&engines.chromium, &tile_page(BROWSER)), [START]);
    assert!(exists(&engines.guard));
}

#[test]
fn an_app_that_stops_before_any_browser_tile_opened_keeps_chromium_for_the_next_launch() {
    let (world, engines) = start_in(
        &[ON],
        frameworks_folder(true),
        tempfile::tempdir().expect("a temporary folder"),
        row(vec![artifact_tile()]),
    );
    let (_world, engines) = relaunch(&[ON], world, engines);
    assert_eq!(engines.started.get(), 1);
    assert_eq!(opened(&engines.chromium, &tile_page(BROWSER)), [START]);
}

#[test]
fn a_chromium_that_cannot_start_for_the_first_browser_tile_leaves_it_on_webkit_and_settings_says_why()
 {
    let (mut world, engines) = start_in(
        &[ON],
        frameworks_folder(true),
        tempfile::tempdir().expect("a temporary folder"),
        row(vec![artifact_tile()]),
    );
    engines.refusal.replace(Some("the sandbox refused".into()));

    lay_out(&mut world, both_tiles(), 2);
    world.settle();
    assert_eq!(opened(&engines.webkit, &tile_page(BROWSER)), [START]);
    assert!(engines.chromium.of(&tile_page(BROWSER)).is_empty());
    assert!(!exists(&engines.guard));
    assert_eq!(
        engine_notice(&mut world).as_deref(),
        Some("Chromium did not start: the sandbox refused. Browser tiles run on WebKit.")
    );
}

#[test]
fn chromium_never_starts_when_the_keychain_refuses_its_key() {
    let (mut world, engines) = start_in(
        &[ON],
        frameworks_folder(true),
        tempfile::tempdir().expect("a temporary folder"),
        row(vec![artifact_tile()]),
    );
    engines.unready.replace(Some("no key".into()));

    lay_out(&mut world, both_tiles(), 2);
    world.settle();
    assert_all_on_webkit(&engines);
    assert!(!exists(&engines.guard));
    assert_eq!(
        engine_notice(&mut world).as_deref(),
        Some("Chromium did not start: no key. Browser tiles run on WebKit.")
    );
}

/// What the browser tile says above its page about its engine.
fn tile_notice(world: &World) -> Option<String> {
    let key = format!("tile.{BROWSER}.engine.{DESKTOP}");
    world.screen().find(Target::key(&key))?.name
}

#[test]
fn a_browser_tile_that_falls_back_to_webkit_says_why_and_one_that_runs_as_chosen_says_nothing() {
    let says = |world: &World, why: &str| {
        let said = tile_notice(world).unwrap_or_default();
        assert!(said.contains(why), "the tile says {said:?}, not {why:?}");
    };

    let (mut world, _engines) = start(&[ON], false);
    press(&mut world, Action::DockAsks);
    says(&world, "no Chromium engine");
    drop(world);

    let (mut world, engines) = start_in(
        &[ON],
        frameworks_folder(true),
        tempfile::tempdir().expect("a temporary folder"),
        row(vec![artifact_tile()]),
    );
    engines.unready.replace(Some("no key".into()));
    lay_out(&mut world, both_tiles(), 2);
    press(&mut world, Action::DockAsks);
    says(&world, "no key");
    drop(world);

    let (world, engines) = start_on_desktop(&[ON]);
    assert_eq!(tile_notice(&world), None, "Chromium runs");
    let (mut world, _engines) = relaunch(&[ON], world, engines);
    press(&mut world, Action::DockAsks);
    says(&world, "failed when attn last started");
    turn_off(&mut world);
    assert_eq!(tile_notice(&world), None, "the person chose WebKit");
}

const DEVTOOLS: &str = "tile.tile-browser.devtools";

fn devtools_asked(engine: &Engine, page: &PageId) -> usize {
    (engine.of(page).iter())
        .filter(|asked| **asked == Asked::DevTools)
        .count()
}

fn offers(world: &World, key: &str) -> bool {
    world.screen().find(Target::key(key)).is_some()
}

/// `start`, with the Asks panel closed again so the desktop's tiles show.
fn start_on_desktop(settings: &[(&str, &str)]) -> (World, Engines) {
    let (mut world, engines) = start(settings, true);
    press(&mut world, Action::DockAsks);
    assert!(offers(&world, &format!("tile.{BROWSER}.reload")));
    (world, engines)
}

#[test]
fn a_browser_tile_on_chromium_offers_devtools_in_its_header_and_shows_or_hides_them_from_its_focused_page()
 {
    let (mut world, engines) = start_on_desktop(&[ON]);
    let page = tile_page(BROWSER);
    assert!(offers(&world, DEVTOOLS), "the header offers DevTools");
    assert!(
        !offers(&world, &format!("tile.{ARTIFACT}.devtools")),
        "an artifact tile runs on WebKit and offers none"
    );

    page_says(&mut world, Heard::Focused { page: page.clone() });
    press(&mut world, Action::BrowserDevTools);
    assert_eq!(devtools_asked(&engines.chromium, &page), 1);
    assert_eq!(devtools_asked(&engines.webkit, &page), 0);

    let key = chord_of(Action::BrowserDevTools);
    assert!(
        browser::chromium_claims_key(&key),
        "a Chromium page hands the key to attn"
    );
    assert!(
        !browser::claims_key(&key),
        "a WebKit page keeps the key, as it has no DevTools"
    );
}

/// A desktop's next browser tile has the id of the one closed before it, so it would read what
/// that one's page left.
#[test]
fn a_browser_tile_on_chromium_keeps_what_its_closed_page_left_only_while_the_tile_is_there() {
    let (mut world, engines) = start_on_desktop(&[ON]);
    let kept = |of: [usize; 4]| of.map(|number| engines.chromium.keeps(&page_of(number)));
    for current in [4, 3, 1, 2] {
        show_of_many(&mut world, current, 4);
    }
    assert_eq!(kept([1, 2, 3, 4]), [false, false, true, true]);

    show_profile_home(&mut world);
    assert_eq!(kept([1, 2, 3, 4]), [true; 4], "another profile shows");

    show_of_many(&mut world, 3, 3);
    assert_eq!(
        kept([1, 2, 3, 4]),
        [true, true, false, false],
        "desktop 3 took its own back, and desktop 4 closed with its tile"
    );

    show_of_many(&mut world, 1, 2);
    assert_eq!(
        kept([1, 2, 3, 4]),
        [false, true, false, false],
        "desktop 3 closed while its page was loaded"
    );
}

#[test]
fn what_a_closed_tiles_page_left_goes_before_chromium_starts() {
    let profiles = tempfile::tempdir().expect("a temporary folder");
    let left = profiles.path().join("work/attn-session-storage/left.json");
    std::fs::create_dir_all(left.parent().unwrap()).expect("make the folder");
    std::fs::write(&left, "[]").expect("leave a file");
    let tree = row(vec![artifact_tile()]);
    let (_world, engines) = start_in(&[ON], frameworks_folder(true), profiles, tree);
    assert_eq!(engines.started.get(), 0);
    assert!(!exists(&left));
}

#[test]
fn with_chromium_off_a_browser_tile_offers_no_devtools_from_its_header_or_its_page_key() {
    let (mut world, engines) = start_on_desktop(&[]);
    let page = tile_page(BROWSER);
    assert!(!offers(&world, DEVTOOLS));

    page_says(&mut world, Heard::Focused { page: page.clone() });
    press(&mut world, Action::BrowserDevTools);
    assert_eq!(devtools_asked(&engines.webkit, &page), 0);
    assert_eq!(devtools_asked(&engines.chromium, &page), 0);
    assert_eq!(
        world.screen().find(Target::key("notice.text")),
        None,
        "the key says nothing"
    );
}

const RESTARTS: (&str, &str) = ("browser_restart_enabled", "true");

fn palette_offers(world: &mut World, typed: &str, command: &str) -> bool {
    world
        .daemon
        .on("get_command_usage", |r| super::palette::history(r, vec![]));
    press(world, Action::UiCommandPalette);
    world.gesture(|app| app.type_text(typed));
    let offered = offers(world, &format!("palette.row.command:{command}"));
    super::palette::press(world, rune::Key::Escape);
    super::palette::press(world, rune::Key::Escape);
    offered
}

fn offers_a_restart(world: &mut World) -> bool {
    palette_offers(world, "Restart browser", "browser-restart")
}

fn restart_browser(world: &mut World) {
    world.gesture(|app| {
        app.update(|state, tx| {
            attn_app::dispatch(state, Action::RestartBrowser, tx);
        })
    });
    world.settle();
}

#[test]
fn restart_browser_restarts_the_profile_on_screen_and_shows_its_page_again() {
    let (mut world, engines) = start_on_desktop(&[ON, RESTARTS]);
    let page = tile_page(BROWSER);
    page_says(&mut world, Heard::Focused { page: page.clone() });
    let placed = engines.chromium.shown_of(&page);
    assert!(placed.is_some(), "the page shows");
    assert!(offers_a_restart(&mut world));

    restart_browser(&mut world);
    assert_eq!(engines.chromium.restarted(), ["work"]);
    assert_eq!(engines.chromium.shown_of(&page), placed);
    let asked = engines.chromium.of(&page);
    assert!(asked.contains(&Asked::Focus(true)), "{asked:?}");
}

#[test]
fn restart_browser_is_offered_only_when_turned_on_while_chromium_runs() {
    for settings in [&[ON][..], &[RESTARTS][..]] {
        let (mut world, engines) = start_on_desktop(settings);
        assert!(!offers_a_restart(&mut world), "{settings:?}");
        restart_browser(&mut world);
        assert!(engines.chromium.restarted().is_empty(), "{settings:?}");
    }
}

fn stuck_key() -> String {
    format!("tile.{BROWSER}.stuck.{DESKTOP}")
}

fn tab_awaits(world: &mut World, on: Option<Awaits>) {
    let PageId::Tile(tile) = tile_page(BROWSER) else {
        unreachable!("a tile's page")
    };
    page_says(world, Heard::Awaits { tile, on });
}

fn nothing_answers(world: &mut World, on: Awaits) {
    let PageId::Tile(tile) = tile_page(BROWSER) else {
        unreachable!("a tile's page")
    };
    page_says(world, Heard::Unanswered { tile, on });
}

fn checks(engines: &Engines) -> usize {
    (engines.chromium.of(&tile_page(BROWSER)).iter())
        .filter(|asked| matches!(asked, Asked::CheckAnswers(_)))
        .count()
}

#[test]
fn a_tab_with_no_page_after_five_seconds_offers_a_restart_until_the_page_comes() {
    let (mut world, engines) = start_on_desktop(&[ON, RESTARTS]);
    tab_awaits(&mut world, Some(Awaits::Page(1)));
    world.advance(Duration::from_secs(4));
    assert!(!offers(&world, &stuck_key()));
    world.advance(Duration::from_secs(2));
    assert!(offers(&world, &stuck_key()));
    idles(&mut world);

    tab_awaits(&mut world, None);
    assert!(!offers(&world, &stuck_key()));
    assert_eq!(checks(&engines), 0);
}

#[test]
fn a_page_still_loading_after_ten_seconds_offers_a_restart_only_when_chromium_does_not_answer() {
    let (mut world, engines) = start_on_desktop(&[ON, RESTARTS]);
    let (slow, stuck) = (Awaits::Load(1), Awaits::Load(2));
    tab_awaits(&mut world, Some(slow));
    world.advance(Duration::from_secs(9));
    assert_eq!(checks(&engines), 0);
    world.advance(Duration::from_secs(2));
    assert_eq!(checks(&engines), 1);
    world.advance(Duration::from_secs(30));
    assert_eq!(checks(&engines), 1, "a load is checked once");
    assert!(!offers(&world, &stuck_key()), "a slow site is no fault");
    idles(&mut world);

    tab_awaits(&mut world, Some(stuck));
    nothing_answers(&mut world, slow);
    assert!(!offers(&world, &stuck_key()), "that load is over");
    world.advance(Duration::from_secs(11));
    assert_eq!(checks(&engines), 2);
    nothing_answers(&mut world, stuck);
    assert!(offers(&world, &stuck_key()));

    let restart = format!("{}.restart", stuck_key());
    world.gesture(|app| app.click(Target::key(&restart)));
    assert!(
        engines.chromium.restarted().is_empty(),
        "a press meant for what was there before the offer restarts nothing"
    );
    world.advance(Duration::from_secs(1));
    world.gesture(|app| app.click(Target::key(&restart)));
    assert_eq!(engines.chromium.restarted(), ["work"]);
    assert!(!offers(&world, &stuck_key()));
}

#[test]
fn with_restart_browser_off_a_stuck_page_is_neither_checked_nor_offered_a_restart() {
    let (mut world, engines) = start_on_desktop(&[ON]);
    tab_awaits(&mut world, Some(Awaits::Page(1)));
    world.advance(Duration::from_secs(6));
    tab_awaits(&mut world, Some(Awaits::Load(2)));
    world.advance(Duration::from_secs(11));
    assert_eq!(checks(&engines), 0);
    nothing_answers(&mut world, Awaits::Load(2));
    assert!(!offers(&world, &stuck_key()));
}

#[test]
fn a_restart_pressed_in_a_popped_out_tile_shows_the_main_windows_page_again_too() {
    let mut popped = browser_at(START);
    popped["window"] = json!({"x": 10.0, "y": 20.0, "width": 500.0, "height": 400.0});
    let mut docked = browser_at("https://docked.example/");
    docked["tile_id"] = json!(LATER);
    let (mut world, engines) = start_in(
        &[ON, RESTARTS],
        frameworks_folder(true),
        tempfile::tempdir().expect("a temporary folder"),
        row(vec![docked, popped]),
    );
    show_tile(&mut world);
    let window = world.tile_windows()[0].key.clone();
    let (inside, outside) = (tile_page(LATER), tile_page(BROWSER));
    let placed = engines.chromium.shown_of(&inside);
    assert!(placed.is_some(), "the docked page shows");

    tab_awaits(&mut world, Some(Awaits::Page(1)));
    world.advance(Duration::from_secs(6));
    world.advance(Duration::from_secs(1));
    let restart = format!("{}.restart", stuck_key());
    world.tile_gesture(&window, |app| app.click(Target::key(&restart)));
    world.settle();
    assert_eq!(engines.chromium.restarted(), ["work"]);
    assert_eq!(engines.chromium.shown_of(&inside), placed);
    let shown = engines.chromium.shown_of(&outside);
    assert_eq!(shown.and_then(|at| at.window), Some(window));
}

const DARK_READER: &str = "eimadpbcbfnmbkopoojfekhnkhdbieeh";
const ONE_PASSWORD: &str = "aeblfdkhhhdcdjpifhhbdiojplfjncoa";

/// The folder of the list that profiles share.
const SHARED: &str = ".shared";

/// An extension the person added to the list at `list`: the shared one, or the one a profile's
/// Chromium folder holds, as before lists were shared.
fn put_extension(profiles: &Path, list: &str, id: &str, name: &str) {
    let unpacked = profiles.join(list).join("attn-extensions").join(id);
    std::fs::create_dir_all(&unpacked).expect("make the extension's folder");
    let manifest = json!({"name": name, "version": "1.0", "manifest_version": 3});
    std::fs::write(unpacked.join("manifest.json"), manifest.to_string())
        .expect("write the manifest");
}

pub(super) fn said(world: &mut World, key: &str) -> Option<String> {
    let found = world.screen().find(Target::key(key))?;
    found.name.or(found.value)
}

fn extension_row(world: &mut World, id: &str) -> Option<String> {
    said(world, &format!("settings.chromium.extensions.{id}"))
}

fn press_extension(world: &mut World, id: &str, button: &str) {
    let key = format!("settings.chromium.extensions.{id}.{button}");
    world
        .automate("press", json!({"target": {"key": key}}))
        .expect("the row has the button");
    world.settle();
}

/// The person switches the selected profile between a list of its own and the shared one.
fn choose_own_list(world: &mut World, own: bool) {
    let segment = if own { "segment1" } else { "segment0" };
    world.gesture(|app| app.click(Target::key(segment)));
    world.settle();
}

#[test]
fn extensions_added_before_lists_were_shared_run_in_every_profile_and_a_removed_one_is_gone_at_the_next_launch()
 {
    let profiles = tempfile::tempdir().expect("a temporary folder");
    put_extension(profiles.path(), "work", DARK_READER, "Dark Reader");
    put_extension(profiles.path(), "home", ONE_PASSWORD, "1Password");
    let (mut world, engines) = start_beside(
        &[ON],
        frameworks_folder(true),
        profiles,
        both_tiles(),
        vec![super::browser::profile_home()],
    );
    open_browser_settings(&mut world);
    let rows = |world: &mut World| [DARK_READER, ONE_PASSWORD].map(|id| extension_row(world, id));
    assert_eq!(
        rows(&mut world),
        [Some("Dark Reader".into()), Some("1Password".into())]
    );

    press_extension(&mut world, DARK_READER, "remove");
    let when = said(
        &mut world,
        &format!("settings.chromium.extensions.{DARK_READER}.when"),
    );
    assert_eq!(when.as_deref(), Some("Removed when attn next starts"));
    assert_eq!(engines.chromium.extensions_changed(), ["work", "home"]);

    drop(world);
    std::fs::remove_file(&engines.guard).expect("Chromium takes down its launch guard");
    let no_browser_tile = row(vec![artifact_tile()]);
    let (mut world, engines) = start_in(&[ON], engines._folder, engines._profiles, no_browser_tile);
    open_browser_settings(&mut world);
    assert_eq!(engines.started.get(), 0, "no browser tile started Chromium");
    assert_eq!(rows(&mut world), [None, Some("1Password".into())]);
}

#[test]
fn a_profiles_own_list_starts_as_a_copy_of_the_shared_one_and_changes_only_there() {
    let profiles = tempfile::tempdir().expect("a temporary folder");
    put_extension(profiles.path(), SHARED, DARK_READER, "Dark Reader");
    let (mut world, engines) = start_in(&[ON], frameworks_folder(true), profiles, both_tiles());
    super::browser::show_profile_home(&mut world);
    open_browser_settings(&mut world);

    choose_own_list(&mut world, true);
    assert_eq!(
        extension_row(&mut world, DARK_READER).as_deref(),
        Some("Dark Reader")
    );
    press_extension(&mut world, DARK_READER, "remove");
    let when = format!("settings.chromium.extensions.{DARK_READER}.when");
    assert_eq!(
        said(&mut world, &when).as_deref(),
        Some("Removed when attn next starts")
    );
    assert_eq!(engines.chromium.extensions_changed(), ["home", "home"]);

    choose_own_list(&mut world, false);
    assert_eq!(said(&mut world, &when), None, "the shared one stays");
    choose_own_list(&mut world, true);
    assert_eq!(
        said(&mut world, &when).as_deref(),
        Some("Removed when attn next starts"),
        "its own list waited for the switch back"
    );
}

#[test]
fn settings_says_which_extensions_run_from_chromiums_next_start_and_why_chromium_refused_them() {
    let profiles = tempfile::tempdir().expect("a temporary folder");
    put_extension(profiles.path(), "work", DARK_READER, "Dark Reader");
    put_extension(profiles.path(), "work", ONE_PASSWORD, "1Password");
    let (mut world, _engines) = start_in(&[ON], frameworks_folder(true), profiles, both_tiles());
    let waiting = ExtensionId::parse(ONE_PASSWORD).expect("an extension id");
    page_says(
        &mut world,
        Heard::ExtensionsSettled {
            profile: "work".into(),
            result: Ok(vec![waiting]),
        },
    );
    open_browser_settings(&mut world);
    let when = |world: &mut World, id: &str| {
        said(world, &format!("settings.chromium.extensions.{id}.when"))
    };
    assert_eq!(
        when(&mut world, ONE_PASSWORD).as_deref(),
        Some("Runs when attn next starts")
    );
    assert_eq!(when(&mut world, DARK_READER), None, "Dark Reader runs now");

    page_says(
        &mut world,
        Heard::ExtensionsSettled {
            profile: "work".into(),
            result: Err("Chromium refused extensions.settings".into()),
        },
    );
    assert_eq!(
        said(&mut world, "settings.chromium.extensions.settled").as_deref(),
        Some("Chromium did not take Work's extensions: Chromium refused extensions.settings")
    );
}

const WINDOW: &str = "tile.tile-browser.extensions";

/// Whether the tile's header and the palette each offer the page in a window.
fn offers_a_window(world: &mut World) -> [bool; 2] {
    let header = offers(world, WINDOW);
    [
        header,
        palette_offers(world, "Open page with extension buttons", "browser-window"),
    ]
}

#[test]
fn a_page_opens_in_a_window_with_extension_buttons_once_an_extension_of_its_profile_runs() {
    let profiles = tempfile::tempdir().expect("a temporary folder");
    put_extension(profiles.path(), SHARED, DARK_READER, "Dark Reader");
    let (mut world, engines) = start_in(&[ON], frameworks_folder(true), profiles, both_tiles());
    press(&mut world, Action::DockAsks);
    let settled = |waiting: Vec<ExtensionId>| Heard::ExtensionsSettled {
        profile: "work".into(),
        result: Ok(waiting),
    };
    page_says(&mut world, settled(vec![]));
    assert_eq!(offers_a_window(&mut world), [true; 2]);
    assert!(!offers(&world, &format!("tile.{ARTIFACT}.extensions")));

    world.gesture(|app| app.click(Target::key(WINDOW)));
    world.gesture(|app| {
        app.update(|state, tx| {
            attn_app::dispatch(state, Action::OpenBrowserWindow, tx);
        })
    });
    world.settle();
    let windows = (engines.chromium.of(&tile_page(BROWSER)).iter())
        .filter(|asked| **asked == Asked::Window)
        .count();
    assert_eq!(windows, 2, "one from the header, one from the palette");

    let narrowed = (400..1600).rev().step_by(20).find(|width| {
        world.resize((*width as f32, 900.0));
        !offers(&world, WINDOW)
    });
    assert!(narrowed.is_some(), "a narrow tile leaves the button out");
    assert!(offers(&world, DEVTOOLS), "before its other buttons");
    world.resize((1600.0, 900.0));

    let waiting = ExtensionId::parse(DARK_READER).expect("an extension id");
    page_says(&mut world, settled(vec![waiting]));
    assert_eq!(
        offers_a_window(&mut world),
        [false; 2],
        "the extension runs from the next start"
    );
}

#[test]
fn no_page_is_offered_in_a_window_without_an_extension_or_chromium() {
    let (mut world, _engines) = start_on_desktop(&[ON]);
    assert_eq!(offers_a_window(&mut world), [false; 2], "no extension");

    let profiles = tempfile::tempdir().expect("a temporary folder");
    put_extension(profiles.path(), SHARED, DARK_READER, "Dark Reader");
    let (mut world, _engines) = start_in(&[], frameworks_folder(true), profiles, both_tiles());
    press(&mut world, Action::DockAsks);
    assert_eq!(offers_a_window(&mut world), [false; 2], "on WebKit");
}

#[test]
fn a_store_pages_bar_names_an_extension_only_by_its_package_and_adds_it_once_the_person_has_read_that()
 {
    let (mut world, engines) = start_on_tile();
    let shared = engines._profiles.path().join(SHARED);
    put_extension(engines._profiles.path(), SHARED, DARK_READER, "Dark Reader");
    let removed = shared.join(format!("attn-extensions/{DARK_READER}.removed"));
    std::fs::write(&removed, "").expect("mark the extension as removed");
    let id = ExtensionId::parse(DARK_READER).expect("an extension id");
    let bar = format!("tile.{BROWSER}.extension.{DESKTOP}");
    let press_add = |world: &mut World| {
        world.gesture(|app| app.click(Target::key(format!("{bar}.add"))));
    };
    page_says(
        &mut world,
        Heard::Tabs {
            page: tile_page(BROWSER),
            tabs: vec![Tab {
                title: "1Password - Chrome Web Store".into(),
                ..Tab::at(&format!(
                    "https://chromewebstore.google.com/detail/1password/{DARK_READER}"
                ))
            }],
            shown: 0,
            agents: 0,
        },
    );
    let asked = said(&mut world, &bar).expect("the store page has a bar");
    assert!(
        !asked.contains("1Password"),
        "the page names nothing: {asked}"
    );

    world.advance(Duration::from_secs(1));
    page_says(
        &mut world,
        Heard::ExtensionPrepared {
            profile: "work".into(),
            result: Ok(Added {
                id,
                name: "Dark Reader".into(),
                version: "1.0".into(),
                removed: true,
            }),
        },
    );
    let asked = said(&mut world, &bar).expect("the bar asks again");
    assert!(asked.starts_with("Add Dark Reader 1.0 to Work?"), "{asked}");
    press_add(&mut world);
    assert!(
        exists(&removed),
        "a press meant for the bar before adds nothing"
    );

    world.advance(Duration::from_secs(1));
    press_add(&mut world);
    assert!(!exists(&removed));
    assert_eq!(engines.chromium.extensions_changed(), ["work"]);
}

#[test]
fn a_download_the_last_run_cut_short_is_told_at_launch_and_leaves_no_part_of_the_file() {
    let (folder, profiles) = (frameworks_folder(true), tempfile::tempdir().unwrap());
    let partial = profiles.path().join("report.html.part");
    std::fs::write(&partial, "half").unwrap();
    let work = profiles.path().join("work");
    std::fs::create_dir(&work).unwrap();
    let unfinished = json!([{
        "id": 4,
        "desktop": DESKTOP,
        "tile": BROWSER,
        "name": "report.html",
        "partial": partial,
    }]);
    std::fs::write(work.join("attn-downloads.json"), unfinished.to_string()).unwrap();

    let (mut world, _engines) = start_in(&[ON], folder, profiles, both_tiles());
    world.gesture(|app| app.press("escape"));
    world.settle();
    let row = Target::key(format!("tile.{BROWSER}.downloads.{DESKTOP}.4"));
    let told = world.screen().descendants(row);
    let said: Vec<_> = told.iter().filter_map(|n| n.name.as_deref()).collect();
    assert!(said.contains(&"report.html"), "{said:?}");
    assert!(
        said.iter()
            .any(|words| words.contains("attn quit before it ended.")),
        "{said:?}"
    );
    assert!(!exists(&partial));
}

const CALLS: &str = "https://calls.example";
const MICROPHONE: Devices = Devices {
    camera: false,
    microphone: true,
};
const BOTH: Devices = Devices {
    camera: true,
    microphone: true,
};

pub(super) fn show_tile(world: &mut World) {
    world.gesture(|app| app.click(Target::key("asks.close")));
    world.settle();
}

/// The app with the browser tile on Chromium and nothing over it.
pub(super) fn start_on_tile() -> (World, Engines) {
    let profiles = tempfile::tempdir().expect("a temporary folder");
    for profile in ["work", "home"] {
        std::fs::create_dir(profiles.path().join(profile)).expect("make the profile's folder");
    }
    let (mut world, engines) = start_in(&[ON], frameworks_folder(true), profiles, both_tiles());
    show_tile(&mut world);
    (world, engines)
}

fn asks_for(id: u64, devices: Devices) -> Question {
    Question {
        id,
        profile: "work".into(),
        tile: TileKey {
            desktop: DESKTOP.into(),
            tile: BROWSER.into(),
        },
        site: CALLS.into(),
        inside: None,
        wish: Wish::Capture(devices),
    }
}

fn question(world: &mut World) -> Option<String> {
    said(world, &format!("tile.{BROWSER}.permission.{DESKTOP}"))
}

/// The person reads the question and presses `button`.
fn answers(world: &mut World, button: &str) {
    world.advance(Duration::from_secs(1));
    let key = format!("tile.{BROWSER}.permission.{DESKTOP}.{button}");
    world.gesture(|app| app.click(Target::key(key)));
}

fn choice(world: &mut World, device: &str) -> Option<String> {
    let key = format!("settings.chromium.permissions.{CALLS}.{device}.choice");
    said(world, &key)
}

/// The person presses `button` in the site's microphone row in Settings.
fn change(world: &mut World, button: &str) {
    let key = format!("settings.chromium.permissions.{CALLS}.microphone.{button}");
    world
        .automate("press", json!({"target": {"key": key}}))
        .expect("the row has the button");
    world.settle();
}

#[test]
fn a_page_uses_the_microphone_only_once_the_person_allows_it_and_their_choice_lasts_until_changed()
{
    let (mut world, engines) = start_on_tile();
    assert_eq!(
        question(&mut world),
        None,
        "a page that asks nothing shows nothing"
    );
    page_says(&mut world, Heard::Asked(asks_for(1, MICROPHONE)));
    assert_eq!(
        question(&mut world).as_deref(),
        Some("calls.example wants to use your microphone.")
    );
    let allow = format!("tile.{BROWSER}.permission.{DESKTOP}.allow");
    world.gesture(|app| app.click(Target::key(allow)));
    assert_eq!(
        engines.chromium.take_answers(),
        [],
        "a press meant for what was there before the question allows nothing"
    );
    answers(&mut world, "allow");
    assert_eq!(engines.chromium.take_answers(), [(1, true)]);
    assert_eq!(question(&mut world), None);

    page_says(&mut world, Heard::Asked(asks_for(2, BOTH)));
    assert_eq!(
        question(&mut world).as_deref(),
        Some("calls.example wants to use your camera and microphone.")
    );
    idles(&mut world);
    assert_eq!(engines.chromium.take_answers(), []);
    page_says(&mut world, Heard::Unasked { id: 2 });
    assert_eq!(question(&mut world), None, "the page that asked is gone");

    std::fs::remove_file(&engines.guard).expect("Chromium takes down its launch guard");
    let (mut world, engines) = relaunch(&[ON], world, engines);
    show_tile(&mut world);
    page_says(&mut world, Heard::Asked(asks_for(3, MICROPHONE)));
    assert_eq!(engines.chromium.take_answers(), [(3, true)]);
    assert_eq!(question(&mut world), None);

    open_browser_settings(&mut world);
    assert_eq!(choice(&mut world, "microphone").as_deref(), Some("Allowed"));
    assert_eq!(choice(&mut world, "camera"), None);
    change(&mut world, "block");
    page_says(&mut world, Heard::Asked(asks_for(4, MICROPHONE)));
    assert_eq!(engines.chromium.take_answers(), [(4, false)]);
    change(&mut world, "remove");
    assert_eq!(choice(&mut world, "microphone"), None);
    page_says(&mut world, Heard::Asked(asks_for(5, MICROPHONE)));
    assert_eq!(engines.chromium.take_answers(), [], "the site asks again");
}

#[test]
fn a_blocked_site_is_refused_without_a_question_and_a_frame_of_another_site_asks_each_time() {
    let (mut world, engines) = start_on_tile();
    let framed = |id| Question {
        inside: Some("https://news.example".into()),
        ..asks_for(id, MICROPHONE)
    };
    page_says(&mut world, Heard::Asked(framed(1)));
    assert_eq!(
        question(&mut world).as_deref(),
        Some("calls.example, inside news.example, wants to use your microphone.")
    );
    answers(&mut world, "allow");
    page_says(&mut world, Heard::Asked(asks_for(2, MICROPHONE)));
    assert_eq!(engines.chromium.take_answers(), [(1, true)]);
    answers(&mut world, "block");
    page_says(&mut world, Heard::Asked(asks_for(3, BOTH)));
    assert_eq!(engines.chromium.take_answers(), [(2, false), (3, false)]);
    let elsewhere = Question {
        profile: "home".into(),
        ..asks_for(5, MICROPHONE)
    };
    page_says(&mut world, Heard::Asked(elsewhere));
    assert_eq!(
        engines.chromium.take_answers(),
        [],
        "another profile has its own choices"
    );
    page_says(&mut world, Heard::Unasked { id: 5 });
    page_says(&mut world, Heard::Asked(framed(4)));
    assert!(question(&mut world).is_some());
    assert_eq!(engines.chromium.take_answers(), []);
}

#[test]
fn a_tile_says_when_macos_refuses_what_the_person_allowed_until_they_dismiss_it() {
    let (mut world, _engines) = start_on_tile();
    page_says(
        &mut world,
        Heard::MacRefused(MacRefusal {
            tile: asks_for(0, BOTH).tile,
            site: CALLS.into(),
            devices: MICROPHONE,
        }),
    );
    let refusal = format!("tile.{BROWSER}.mac-refusal.{DESKTOP}");
    let told = said(&mut world, &refusal).expect("the tile says macOS refused");
    assert!(
        told.contains("System Settings") && told.contains("microphone"),
        "{told}"
    );
    world.gesture(|app| app.click(Target::key(format!("{refusal}.dismiss"))));
    assert_eq!(said(&mut world, &refusal), None);
}
