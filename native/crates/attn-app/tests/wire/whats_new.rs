use std::path::{Path, PathBuf};
use std::time::Duration;

use attn_app::whats_new::{BANNER_PREF, RELEASE, SEEN_PREF};
use attn_app::{Action, Keymap};
use attn_testkit::{Daemon, Target, World};
use rune::motion_gate;
use rune::prefs::Prefs;
use rune::{Key, KeyEvent, Mods};

use super::keys::{chord, state, two_terminals};

const STEPS: usize = 3;
const FIRST: &str = "A new look";
const SECOND: &str = "More colors";
const LAST: &str = "A new launcher";

fn daemon(settings: &[(&str, &str)]) -> Daemon {
    super::palette::daemon(state(two_terminals(), settings), vec![])
}

/// A prefs file whose app last showed an earlier release's tour.
fn after_update(dir: &Path) -> PathBuf {
    let path = dir.join("prefs.json");
    let mut prefs = Prefs::at(&path);
    prefs
        .set(SEEN_PREF, &"an-earlier-release".to_owned())
        .unwrap();
    prefs.set(BANNER_PREF, &RELEASE.to_owned()).unwrap();
    path
}

fn launch(path: &Path, settings: &[(&str, &str)]) -> World {
    World::start_with_prefs(daemon(settings), Prefs::at(path))
}

fn open(world: &World) -> bool {
    world
        .screen()
        .find(Target::role("dialog").name("What's new"))
        .is_some()
}

fn name(world: &World, key: &str) -> Option<String> {
    world.screen().find(Target::key(key)).and_then(|n| n.name)
}

fn title(world: &World) -> String {
    name(world, "whats-new.title").expect("the tour shows a step")
}

fn keys(world: &World) -> Vec<String> {
    world
        .screen()
        .children(Target::key("whats-new.keys"))
        .into_iter()
        .filter_map(|n| n.name)
        .collect()
}

fn press(world: &mut World, key: Key) {
    world.gesture(|app| {
        app.key(KeyEvent {
            key,
            mods: Mods::default(),
        })
    });
}

fn press_action(world: &mut World, action: &Action) {
    let ev = chord(action);
    world.gesture(|app| app.key(ev));
}

fn replay_from_palette(world: &mut World) {
    press_action(world, &Action::UiCommandPalette);
    world.gesture(|app| app.type_text("What's new"));
    press(world, Key::Enter);
}

#[test]
fn the_first_launch_after_an_update_opens_on_the_first_step_and_an_up_to_date_launch_never_does() {
    let dir = tempfile::tempdir().unwrap();
    let world = launch(&after_update(dir.path()), &[]);
    assert!(open(&world));
    assert_eq!(title(&world), FIRST);
    assert_eq!(
        name(&world, "whats-new.count").as_deref(),
        Some(format!("1 of {STEPS}").as_str())
    );
    assert!(world.runtime_is_at_rest());
    drop(world);

    let world = World::start(daemon(&[]));
    assert!(!open(&world));
}

#[test]
fn right_enter_and_next_step_forward_and_left_and_back_step_back() {
    let dir = tempfile::tempdir().unwrap();
    let mut world = launch(&after_update(dir.path()), &[]);

    press(&mut world, Key::Right);
    assert_eq!(title(&world), SECOND);
    press(&mut world, Key::Left);
    assert_eq!(title(&world), FIRST);
    press(&mut world, Key::Enter);
    assert_eq!(title(&world), SECOND);
    world.gesture(|app| app.click(Target::key("whats-new.back")));
    assert_eq!(title(&world), FIRST);
    world.gesture(|app| app.click(Target::key("whats-new.primary")));
    assert_eq!(title(&world), SECOND);

    press(&mut world, Key::Left);
    press(&mut world, Key::Left);
    assert_eq!(title(&world), FIRST);
    assert!(world.screen().find(Target::key("whats-new.back")).is_none());
    world.advance(Duration::from_secs(1));
    assert!(world.runtime_is_at_rest());
}

/// How the element keyed `key` looked on each frame `rec` drew from the gesture on: its rect
/// and opacity.
fn looks(rec: &motion_gate::Recording, key: &str) -> Vec<([f32; 4], f32)> {
    let from = rec.inputs[0].0;
    rec.tracks
        .iter()
        .find(|t| t.path.ends_with(&format!("/{key}")))
        .unwrap_or_else(|| panic!("{key} is on screen"))
        .frames
        .iter()
        .filter(|(k, _)| *k >= from)
        .map(|(_, s)| (s.rect, s.op))
        .collect()
}

#[test]
fn a_new_step_slides_in_from_the_right_and_its_dot_widens_then_both_rest() {
    let dir = tempfile::tempdir().unwrap();
    let mut world = launch(&after_update(dir.path()), &[]);
    world.advance(Duration::from_secs(1));
    let ([rest_x, ..], _) = world.runtime().presented("whats-new.step.0").unwrap();

    let rec = world.record(60.0, 0.5, |_, app| {
        app.key(KeyEvent {
            key: Key::Right,
            mods: Mods::default(),
        })
    });

    let step = looks(&rec, "whats-new.step.1");
    let ([first_x, ..], first_op) = step[0];
    assert!(
        first_x > rest_x && first_x <= rest_x + 8.0 && first_op < 1.0,
        "the step enters at x {first_x}, opacity {first_op}; it rests at x {rest_x}"
    );
    let ([last_x, ..], last_op) = *step.last().unwrap();
    assert_eq!((last_x, last_op), (rest_x, 1.0));
    let widths: Vec<f32> = looks(&rec, "whats-new.dot.1")
        .iter()
        .map(|(r, _)| r[2])
        .collect();
    let at_150ms = widths[9];
    assert!(
        widths[1] < 18.0 && at_150ms >= 17.5 && widths.iter().all(|w| *w <= 18.0),
        "the current dot widens over about 160 ms without overshooting: {widths:?}"
    );
    world.advance(Duration::from_secs(1));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn the_dialog_its_next_button_and_its_centered_step_dots_hold_still_from_step_to_step() {
    let dir = tempfile::tempdir().unwrap();
    let mut world = launch(&after_update(dir.path()), &[]);
    let place = |world: &mut World| {
        world.advance(Duration::from_secs(1));
        let screen = world.screen();
        let next = screen
            .bounds(Target::key("whats-new.primary"))
            .map(|[x, y, w, h]| (x + w, y, h));
        (
            screen.bounds(Target::role("dialog").name("What's new")),
            next,
            screen.bounds(Target::key("whats-new.dots")),
        )
    };
    let first = place(&mut world);
    let (Some([dialog_x, _, dialog_w, _]), Some(_), Some([dots_x, _, dots_w, _])) = first else {
        panic!("the tour shows its dialog, Next and the step dots: {first:?}");
    };
    let off_center = (dots_x + dots_w / 2.0) - (dialog_x + dialog_w / 2.0);
    assert!(
        off_center.abs() <= 0.5,
        "the step dots sit {off_center} pt off the dialog's center"
    );
    for step in 1..STEPS {
        press(&mut world, Key::Right);
        assert_eq!(
            place(&mut world),
            first,
            "step {}: {}",
            step + 1,
            title(&world)
        );
    }
}

#[test]
fn a_window_too_short_for_the_tour_keeps_next_inside_it() {
    let dir = tempfile::tempdir().unwrap();
    let mut world = launch(&after_update(dir.path()), &[]);
    world.resize((900.0, 480.0));
    world.advance(Duration::from_secs(1));
    let [_, y, _, h] = world
        .screen()
        .bounds(Target::key("whats-new.primary"))
        .expect("the Next button");
    assert!(y + h <= 480.0, "Next ends at {} in a 480 pt window", y + h);
    press(&mut world, Key::Enter);
    assert_eq!(title(&world), SECOND);
}

#[test]
fn got_it_ends_the_tour_and_a_relaunch_keeps_it_closed() {
    let dir = tempfile::tempdir().unwrap();
    let path = after_update(dir.path());
    let mut world = launch(&path, &[]);
    for _ in 1..STEPS {
        press(&mut world, Key::Right);
    }
    assert_eq!(title(&world), LAST);
    assert_eq!(name(&world, "whats-new.primary").as_deref(), Some("Got it"));

    press(&mut world, Key::Right);
    assert_eq!(title(&world), LAST);

    world.gesture(|app| app.click(Target::key("whats-new.primary")));
    assert!(!open(&world));
    drop(world);

    let world = launch(&path, &[]);
    assert!(!open(&world));
}

#[test]
fn escape_part_way_marks_the_release_seen() {
    let dir = tempfile::tempdir().unwrap();
    let path = after_update(dir.path());
    let mut world = launch(&path, &[]);
    press(&mut world, Key::Right);

    press(&mut world, Key::Escape);
    assert!(!open(&world));
    drop(world);

    let world = launch(&path, &[]);
    assert!(!open(&world));
}

#[test]
fn view_all_shortcuts_hands_off_to_the_shortcut_list() {
    let dir = tempfile::tempdir().unwrap();
    let mut world = launch(&after_update(dir.path()), &[]);

    world.gesture(|app| app.click(Target::key("whats-new.shortcuts")));

    assert!(!open(&world));
    assert!(
        world
            .screen()
            .find(Target::role("dialog").name("Keyboard Shortcuts"))
            .is_some()
    );
}

#[test]
fn the_command_palette_replays_the_tour_from_the_first_step() {
    let dir = tempfile::tempdir().unwrap();
    let mut world = launch(&after_update(dir.path()), &[]);
    press(&mut world, Key::Right);
    press(&mut world, Key::Escape);
    assert!(!open(&world));

    replay_from_palette(&mut world);

    assert_eq!(title(&world), FIRST);
    world.advance(Duration::from_secs(1));
    assert!(world.runtime_is_at_rest());
}

fn key_label(keybindings: Option<&str>, action: Action) -> String {
    let keymap = Keymap::from_setting(keybindings, attn_testkit::platform());
    keymap.label(keymap.binding(&action).expect("the action has a key"))
}

#[test]
fn keys_show_the_users_own_settings_binding() {
    let dir = tempfile::tempdir().unwrap();
    let rebound =
        r#"{"version":1,"overrides":{"ui.openSettings":{"key":"y","meta":true,"alt":true}}}"#;
    let settings = key_label(Some(rebound), Action::UiOpenSettings);
    let mut world = launch(
        &after_update(dir.path()),
        &[("keybindings_config", rebound)],
    );
    assert_ne!(settings, key_label(None, Action::UiOpenSettings));
    assert_eq!(keys(&world), [format!("{settings} Settings")]);

    press(&mut world, Key::Right);
    assert_eq!(keys(&world), [format!("{settings} Settings")]);
}

#[test]
fn the_last_step_shows_new_agents_key_and_opens_the_launcher_with_its_tips() {
    let dir = tempfile::tempdir().unwrap();
    let mut world = launch(&after_update(dir.path()), &[]);
    for _ in 1..STEPS {
        press(&mut world, Key::Right);
    }
    assert_eq!(title(&world), LAST);
    let new_agent = key_label(None, Action::SessionNew);
    assert_eq!(keys(&world), [format!("{new_agent} New agent")]);

    world.gesture(|app| app.click(Target::key("whats-new.launcher")));

    assert!(!open(&world));
    assert!(
        world
            .screen()
            .find(Target::key("new-session.tips"))
            .is_some()
    );
}

fn scheme_button(world: &World) -> String {
    name(world, "whats-new.scheme").expect("the step offers a color scheme")
}

fn scheme_writes(world: &World) -> Vec<String> {
    world
        .daemon
        .sent_of("set_setting")
        .iter()
        .filter(|r| r["key"] == "color_scheme")
        .map(|r| r["value"].as_str().unwrap().to_owned())
        .collect()
}

fn scheme_is(world: &mut World, id: &str) {
    world.daemon.emit(attn_protocol::SettingsUpdatedMessage {
        settings: Some([("color_scheme".to_owned(), id.to_owned())].into()),
        ..attn_protocol::SettingsUpdatedMessage::new()
    });
    world.settle();
}

#[test]
fn each_step_puts_its_scheme_on_and_then_offers_the_default_back() {
    let dir = tempfile::tempdir().unwrap();
    let mut world = launch(&after_update(dir.path()), &[]);
    assert_eq!(scheme_button(&world), "Switch back to Classic");

    world.gesture(|app| app.click(Target::key("whats-new.scheme")));
    assert_eq!(scheme_writes(&world), ["classic"]);
    scheme_is(&mut world, "classic");
    assert!(open(&world));
    assert_eq!(scheme_button(&world), "Use the new colors");

    world.gesture(|app| app.click(Target::key("whats-new.scheme")));
    assert_eq!(scheme_writes(&world), ["classic", ""]);
    scheme_is(&mut world, "");

    press(&mut world, Key::Right);
    assert_eq!(scheme_button(&world), "Try Catppuccin");
    world.gesture(|app| app.click(Target::key("whats-new.scheme")));
    assert_eq!(scheme_writes(&world), ["classic", "", "catppuccin"]);
    scheme_is(&mut world, "catppuccin");
    assert_eq!(scheme_button(&world), "Use the default colors");
}

#[test]
fn its_arrow_keys_stay_away_from_the_terminal_underneath() {
    let mut world = World::start(daemon(&[]));
    world.open_desktop();
    replay_from_palette(&mut world);
    let before = world.daemon.sent_of("pty_input").len();

    press(&mut world, Key::Right);
    press(&mut world, Key::Left);

    assert_eq!(title(&world), FIRST);
    assert!(world.daemon.sent_of("pty_input")[before..].is_empty());
}

/// A prefs file for someone who saw this release's tour but not its banner.
fn banner_unseen(dir: &Path) -> PathBuf {
    let path = dir.join("prefs.json");
    Prefs::at(&path)
        .set(SEEN_PREF, &RELEASE.to_owned())
        .unwrap();
    path
}

#[test]
fn homes_banner_offers_a_new_release_and_replays_it_from_the_first_step() {
    let dir = tempfile::tempdir().unwrap();
    let mut world = launch(&banner_unseen(dir.path()), &[]);
    assert!(!open(&world));

    world.gesture(|app| app.click(Target::key("home.intro-banner.replay")));

    assert_eq!(title(&world), FIRST);
}

#[test]
fn a_dismissed_banner_stays_away_across_launches_and_the_palette_still_replays() {
    let dir = tempfile::tempdir().unwrap();
    let path = banner_unseen(dir.path());
    let mut world = launch(&path, &[]);

    world.gesture(|app| app.click(Target::key("home.intro-banner.dismiss")));
    assert!(
        world
            .screen()
            .find(Target::key("home.intro-banner"))
            .is_none()
    );
    drop(world);

    let mut world = launch(&path, &[]);
    assert!(
        world
            .screen()
            .find(Target::key("home.intro-banner"))
            .is_none()
    );
    replay_from_palette(&mut world);
    assert_eq!(title(&world), FIRST);
}

#[test]
fn a_failed_migration_shows_its_screen_and_not_the_tour() {
    let dir = tempfile::tempdir().unwrap();
    let daemon = daemon(&[]);
    daemon.fail_migration(attn_testkit::Marker::Text(
        r#"{"error":"conversion aborted"}"#,
    ));
    let world = World::start_with_prefs(daemon, Prefs::at(after_update(dir.path())));

    assert!(
        world
            .screen()
            .find(Target::key("migration-failure"))
            .is_some()
    );
    assert!(!open(&world));
}

#[test]
fn homes_banner_is_announced_politely_with_its_whole_sentence() {
    let dir = tempfile::tempdir().unwrap();
    let world = launch(&banner_unseen(dir.path()), &[]);
    let banner = world.screen().get(Target::key("home.intro-banner"));
    assert_eq!(banner.role, "status", "{banner:?}");
    let said: String = world
        .screen()
        .descendants(Target::key("home.intro-banner"))
        .into_iter()
        .chain([banner.clone()])
        .filter_map(|n| n.name)
        .collect::<Vec<_>>()
        .join(" ");
    assert!(
        said.contains("New in attn: a new look, how to switch back, and a new launcher."),
        "{said}"
    );
}
