//! The rules the library's controls hold, read from the gallery's stories: rectangles from the
//! element tree, colours and clips from what the frame draws.

use attn_ui::Tokens;
use rune::{App, AppSpec, Cx, El, ElementInfo, Env, Key, KeyEvent, Mods, Runtime, el};

const WINDOW: (f32, f32) = (1400.0, 800.0);
const SCALE: f32 = 2.0;
fn view(_: &(), _: &mut Cx<()>) -> El {
    el()
}

fn story(dark: bool, name: &str, variant: &str) -> Runtime<()> {
    story_at(dark, name, Some(variant))
}

fn story_at(dark: bool, name: &str, variant: Option<&str>) -> Runtime<()> {
    crate::no_system_fonts();
    let mut rt = App::new(AppSpec {
        fonts: attn_ui::FONTS,
        families: attn_ui::FAMILIES,
        ..AppSpec::new("rules", WINDOW, || (), view)
    })
    .playground(attn_ui::playground::<()>().enabled(true))
    .headless_runtime(WINDOW, Env::new(dark, SCALE));
    rt.frame(0.0);
    rt.open_playground(name, variant);
    rt
}

fn element(rt: &Runtime<()>, key: &str) -> ElementInfo {
    rt.playground_element(key)
        .unwrap_or_else(|| panic!("no element {key} on the stage"))
}

/// Tab, as a person with keyboard navigation on does, until the keyboard is inside `key`.
fn tab_into(rt: &mut Runtime<()>, key: &str) {
    rt.set_full_keyboard_access(true);
    let path = element(rt, key).path;
    let stage = rt
        .elements()
        .into_iter()
        .find(|e| path.starts_with(&e.path) && e.path.ends_with("playground-stage-1"))
        .expect("the story has a stage");
    let (x, y) = (stage.rect[0] + 2.0, stage.rect[1] + 2.0);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.pointer_leave();
    rt.frame(1.0);
    for _ in 0..20 {
        rt.key(KeyEvent {
            key: Key::Tab,
            mods: Mods::default(),
        });
        rt.frame(1.0);
        if rt
            .elements()
            .iter()
            .any(|e| e.focused && e.path.starts_with(&path))
        {
            rt.frame(1.0);
            return;
        }
    }
    panic!("Tab never reached {key}");
}

/// The segments of the track keyed `track`, in order, each with its words.
fn segments(rt: &Runtime<()>, track: &str) -> Vec<(ElementInfo, ElementInfo)> {
    let all = rt.elements();
    let outer = element(rt, track);
    all.iter()
        .filter(|e| e.role == "radio" && e.parent.is_some_and(|p| all[p].path == outer.path))
        .map(|segment| {
            let words = all
                .iter()
                .find(|w| w.text.is_some() && w.parent.is_some_and(|p| all[p].path == segment.path))
                .cloned()
                .unwrap_or_else(|| panic!("{track}: a segment draws no words"));
            (segment.clone(), words)
        })
        .collect()
}

#[test]
fn a_stacked_segmented_control_moves_its_choice_with_every_arrow() {
    for dark in [true, false] {
        let mut rt = story(dark, "Library/Segmented", "Narrow");
        let first = tab_to(&mut rt, "segment0");
        assert!(
            first.path.contains("segmented.theme"),
            "Tab lands on {}",
            first.path
        );
        let chosen = |rt: &Runtime<()>| {
            segments(rt, "segmented.long")
                .iter()
                .position(|(s, _)| s.focused)
        };
        while chosen(&rt).is_none() {
            rt.key(KeyEvent {
                key: Key::Tab,
                mods: Mods::default(),
            });
            rt.frame(0.1);
        }
        for (arrow, to) in [
            (Key::Down, Some(1)),
            (Key::Up, Some(0)),
            (Key::Right, Some(1)),
            (Key::Left, Some(0)),
        ] {
            rt.key(KeyEvent {
                key: arrow.clone(),
                mods: Mods::default(),
            });
            rt.frame(0.1);
            assert_eq!(
                chosen(&rt),
                to,
                "dark={dark}: {arrow:?} on the stacked track"
            );
        }
    }
}

/// The element keyed `key`, focused by pressing Tab as a person does: Shift-Tab from the
/// story list onto the stage, then Tab along it.
fn tab_to(rt: &mut Runtime<()>, key: &str) -> ElementInfo {
    rt.set_full_keyboard_access(true);
    rt.key(KeyEvent {
        key: Key::Tab,
        mods: Mods {
            shift: true,
            ..Mods::default()
        },
    });
    rt.frame(0.1);
    for _ in 0..80 {
        let focused = rt
            .elements()
            .into_iter()
            .find(|e| e.focused && e.key.as_deref() == Some(key));
        if let Some(e) = focused {
            return e;
        }
        rt.key(KeyEvent {
            key: Key::Tab,
            mods: Mods::default(),
        });
        rt.frame(0.1);
    }
    panic!("Tab never reaches {key}")
}

thread_local! {
    static BOARD: std::cell::Cell<Option<(Tokens, bool, bool)>> =
        const { std::cell::Cell::new(None) };
}

const SMALL_ICON: f32 = 14.0;
const REGULAR_HEIGHT: f32 = 32.0;

#[test]
fn a_steppers_minus_and_plus_are_small_marks_on_square_buttons_in_its_tab_order() {
    for dark in [true, false] {
        let mut rt = story(dark, "Library/Stepper", "Rest");
        let all = rt.elements();
        for (dir, mark) in [("down", "−"), ("up", "+")] {
            let button = element(&rt, &format!("stepper.scale.{dir}"));
            let drawn = all
                .iter()
                .find(|e| {
                    e.text.as_deref() == Some(mark)
                        && std::iter::successors(e.parent, |&p| all[p].parent)
                            .any(|p| all[p].path == button.path)
                })
                .unwrap_or_else(|| panic!("stepper.scale.{dir} draws no {mark}"));
            assert!(
                (drawn.rect[3] - SMALL_ICON).abs() < 0.25,
                "dark={dark}: {mark} is drawn {} high, not IconSize::Small",
                drawn.rect[3]
            );
            assert!(
                [button.rect[2], button.rect[3]]
                    .iter()
                    .all(|side| (side - REGULAR_HEIGHT).abs() < 0.25),
                "dark={dark}: stepper.scale.{dir} presses over {:?}, not {REGULAR_HEIGHT} square",
                button.rect
            );
            let centre = |r: [f32; 4]| [r[0] + r[2] / 2.0, r[1] + r[3] / 2.0];
            let (a, b) = (centre(drawn.rect), centre(button.rect));
            assert!(
                (a[0] - b[0]).abs() < 0.5 && (a[1] - b[1]).abs() < 0.5,
                "dark={dark}: {mark} is centred at {a:?} in a button centred at {b:?}"
            );
        }
        let stepper = element(&rt, "stepper.scale");
        assert!(
            (stepper.rect[2] - (2.0 * REGULAR_HEIGHT + 2.0 * 4.0 + 80.0)).abs() < 0.25
                && (stepper.rect[3] - REGULAR_HEIGHT).abs() < 0.25,
            "dark={dark}: the stepper is {:?}",
            stepper.rect
        );
        tab_into(&mut rt, "stepper.scale.down");
        let mut stops = vec!["stepper.scale.down".to_owned()];
        for _ in 0..3 {
            rt.key(KeyEvent {
                key: Key::Tab,
                mods: Mods::default(),
            });
            rt.frame(1.0);
            let focused = rt.elements().into_iter().find(|e| e.focused);
            stops.push(focused.and_then(|e| e.key).unwrap_or_default());
        }
        assert_eq!(
            stops,
            [
                "stepper.scale.down",
                "stepper.scale.up",
                "stepper.match.down",
                "stepper.match.up"
            ],
            "dark={dark}: Tab through the steppers"
        );
    }
}

/// The type roles as these tests state them, apart from the library, so a test fails when the
/// library sets a role differently.
#[allow(clippy::disallowed_methods)]
mod roles {}

#[test]
fn the_context_meter_gives_up_its_numbers_before_the_composer_squeezes_the_rest_in_the_narrowest_chat()
 {
    for dark in [true, false] {
        let rt = story(dark, "Blocks/Chat", "Smallest long");
        let card = element(&rt, "chat.composer.card").rect;
        let width = |key: &str| {
            let part = element(&rt, key).rect;
            assert!(
                part[0] >= card[0] && part[0] + part[2] <= card[0] + card[2] + 0.5,
                "{key} at {part:?} leaves the composer card at {card:?}"
            );
            part[2]
        };
        let meter = width("chat.meter");
        let model = width("chat.model");
        for part in ["chat.send", "chat.stop"] {
            width(part);
        }
        assert!(
            model >= 60.0 && meter <= model + 1.0,
            "dark={dark}: context meter ({meter:.1}) squeezed the model chip ({model:.1}) inside {card:?}"
        );
    }
}

#[test]
fn what_can_be_done_about_a_place_stays_in_its_panel_in_the_narrowest_chat() {
    for dark in [true, false] {
        let rt = story(dark, "Blocks/Chat", "Smallest long");
        let panel = element(&rt, "chat.place").rect;
        for act in ["latest", "files.view", "files.restore", "summary.ask"] {
            let button = element(&rt, &format!("chat.place.{act}")).rect;
            assert!(
                button[0] >= panel[0] && button[0] + button[2] <= panel[0] + panel[2],
                "dark={dark}: {act} at {button:?} leaves the panel at {panel:?}"
            );
        }
    }
}

#[test]
fn a_compaction_line_wraps_a_long_failure_between_its_rules_in_the_narrowest_chat() {
    for dark in [true, false] {
        let rt = story(dark, "Blocks/Chat", "Smallest long");
        let (done, failed) = (
            element(&rt, "chat.compaction").rect,
            element(&rt, "chat.compaction.failed").rect,
        );
        assert!(
            failed[3] > done[3],
            "the long failure {failed:?} wraps onto more lines than the one-line line {done:?}"
        );
        assert_eq!(failed[2], done[2], "both lines span the chat");
    }
}

#[test]
fn an_approval_cards_answers_wrap_inside_it_in_the_narrowest_chat() {
    for dark in [true, false] {
        let rt = story(dark, "Blocks/Chat", "Smallest long");
        let card = element(&rt, "chat.card.selected").rect;
        let (now, reason) = (
            element(&rt, "chat.card.answer.now").rect,
            element(&rt, "chat.card.answer.reason").rect,
        );
        assert!(
            reason[1] >= now[1] + now[3],
            "the answers stay on one line, {now:?} beside {reason:?}, in a card {card:?} too narrow for them"
        );
        for answer in ["now", "refuse", "reason"] {
            let button = element(&rt, &format!("chat.card.answer.{answer}")).rect;
            assert!(
                button[0] >= card[0] && button[0] + button[2] <= card[0] + card[2],
                "{answer} at {button:?} leaves the card at {card:?}"
            );
        }
    }
}

#[test]
fn an_insert_menu_too_long_to_show_whole_cuts_a_row_above_a_foot_that_stays() {
    let rt = story(true, "Library/Insert menu", "Long");
    let menu = element(&rt, "story.insert");
    let foot = element(&rt, "story.insert.close");
    assert_eq!(foot.visible, foot.rect, "the foot is cut");
    assert!(foot.rect[1] + foot.rect[3] <= menu.rect[1] + menu.rect[3]);
    let cut: Vec<_> = (0..14)
        .map(|i| element(&rt, &format!("story.insert.{i}")))
        .filter(|row| row.visible[3] > 0.0 && row.visible[3] < row.rect[3])
        .collect();
    assert_eq!(cut.len(), 1, "no row shows that the menu scrolls");
    let shown = cut[0].visible[3] / cut[0].rect[3];
    assert!(
        (0.25..=0.75).contains(&shown),
        "{shown} of the cut row shows"
    );
}

/// The controls as drawn: buttons 26 points high over hints of 15, with 8 around and between.
const PLAYER_CONTROLS: f32 = 65.0;

#[test]
fn a_players_controls_stand_as_tall_under_its_picture_as_over_it_and_never_cut_a_hint() {
    for dark in [true, false] {
        for variant in ["Rest", "Narrow long", "Smallest long"] {
            let rt = story(dark, "Blocks/PlayerFrame", variant);
            for at in ["player.under", "player.over"] {
                let controls = element(&rt, at);
                assert!(
                    (controls.rect[3] - PLAYER_CONTROLS).abs() < 0.5,
                    "dark={dark} {variant}: {at} is {:?}",
                    controls.rect
                );
                let line = element(&rt, &format!("{at}.hints"));
                let (end, foot) = (line.rect[0] + line.rect[2], line.rect[1] + line.rect[3]);
                let elements = rt.elements();
                let hints: Vec<_> = (elements.iter())
                    .filter(|e| e.parent.is_some_and(|p| elements[p].path == line.path))
                    .collect();
                assert_eq!(hints.len(), 5, "{hints:?}");
                for hint in hints {
                    let [x, y, w, h] = hint.rect;
                    let (shown, left_out) = (x + w <= end && y + h <= foot, y >= foot);
                    assert!(
                        shown || left_out,
                        "dark={dark} {variant}: {:?} stands at {:?} in {:?}",
                        hint.label,
                        hint.rect,
                        line.rect
                    );
                }
            }
        }
    }
}

#[test]
fn a_monitor_lists_beside_its_picture_when_wide_and_under_it_when_narrow_and_cuts_neither() {
    for (variant, beside) in [
        ("Rest", true),
        ("Dry", true),
        ("Narrow", false),
        ("Narrow long", false),
    ] {
        let rt = story(true, "Blocks/Monitor", variant);
        let place = |key: &str| {
            let [x, y, w, h] = element(&rt, key).rect;
            (x, y, x + w, y + h)
        };
        let (left, top, right, bottom) = place("monitor");
        for key in ["monitor.tints", "monitor.heading", "river", "monitor.foot"] {
            let (x, y, end, foot) = place(key);
            assert!(
                x >= left && y >= top && end <= right && foot <= bottom,
                "{variant}: {key} leaves the monitor: {:?}",
                (x, y, end, foot)
            );
        }
        let (river, head, rows) = (
            place("river"),
            place("monitor.head"),
            place("monitor.scroll"),
        );
        if beside {
            assert!(head.0 >= river.2, "{variant}: {head:?} {river:?}");
        } else {
            assert!(head.1 >= river.3, "{variant}: {head:?} {river:?}");
        }
        assert!(
            rows.1 >= head.3,
            "{variant}: the rows scroll over their heading"
        );
        assert!(rows.3 - rows.1 >= 160.0, "{variant}: {rows:?}");
        assert!(rows.3 <= place("monitor.foot").1, "{variant}: {rows:?}");

        let mut names: Vec<_> = (rt.elements().into_iter())
            .filter(|e| {
                e.key
                    .as_deref()
                    .is_some_and(|k| k.starts_with("river.name."))
            })
            .map(|e| (e.rect[1], e.rect[1] + e.rect[3]))
            .collect();
        names.sort_by(|a, b| a.0.total_cmp(&b.0));
        assert_eq!(
            names.len(),
            if variant == "Dry" { 0 } else { 3 },
            "{variant}"
        );
        for pair in names.windows(2) {
            assert!(
                pair[0].1 <= pair[1].0,
                "{variant}: names overlap: {names:?}"
            );
        }
    }
}

#[test]
fn a_box_that_scrolls_sideways_cuts_its_line_and_its_bar_stands_where_the_box_does() {
    let mut rt = story(true, "Library/SideScroll", "Rest");
    let (box_, bar) = (element(&rt, "side_scroll"), element(&rt, "side_scroll.bar"));
    assert!(box_.clips, "{box_:?}");
    assert_eq!(box_.rect[2], bar.rect[2]);
    let line = |rt: &Runtime<()>| {
        rt.elements()
            .into_iter()
            .find(|e| e.text.as_deref().is_some_and(|said| said.starts_with("%%")))
            .expect("the line is drawn")
    };
    let before = line(&rt);
    assert!(before.visible[2] <= box_.rect[2] + 0.5, "{before:?}");
    let y = bar.rect[1] + bar.rect[3] / 2.0;
    let end = bar.rect[0] + bar.rect[2];
    rt.pointer_down(end - 2.0, y);
    rt.pointer_up(end - 2.0, y);
    rt.frame(1.0);
    let moved = before.rect[0] - line(&rt).rect[0];
    let left = 1.5 * box_.rect[2] - box_.rect[2] / 2.0;
    assert!(
        (moved - left).abs() < 1.0,
        "it goes to its end: {moved} of {left}"
    );
}
