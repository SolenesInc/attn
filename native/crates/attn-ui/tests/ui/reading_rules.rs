//! The rules the reading blocks hold, read from their gallery stories' element trees.

use attn_ui::reading_gallery::{KEY_HINTS, KEY_TABS, READING_SUBJECTS};
use rune::{App, AppSpec, Cx, El, ElementInfo, Env, Runtime, el};

const WINDOW: (f32, f32) = (1500.0, 1100.0);
const SCALE: f32 = 2.0;
const WIDTHS: [&str; 5] = ["Rest", "Long", "Narrow", "Narrow long", "Smallest long"];
/// The farthest a reading part's box hangs past the text around it: a list row's inset.
const HANG: f32 = 8.0;

fn view(_: &(), _: &mut Cx<()>) -> El {
    el()
}

fn story(name: &str, variant: &str) -> Runtime<()> {
    crate::no_system_fonts();
    let mut rt = App::new(AppSpec {
        fonts: attn_ui::FONTS,
        families: attn_ui::FAMILIES,
        ..AppSpec::new("reading rules", WINDOW, || (), view)
    })
    .playground(attn_ui::playground::<()>().enabled(true))
    .headless_runtime(WINDOW, Env::new(true, SCALE));
    rt.frame(0.0);
    rt.open_playground(name, Some(variant));
    rt
}

fn element(rt: &Runtime<()>, key: &str) -> ElementInfo {
    rt.playground_element(key)
        .unwrap_or_else(|| panic!("no element {key} on the stage"))
}

/// What `outer` holds that is drawn: the parts its ancestors' clips leave visible.
fn drawn_under<'a>(
    all: &'a [ElementInfo],
    outer: &ElementInfo,
) -> impl Iterator<Item = &'a ElementInfo> {
    let prefix = format!("{}/", outer.path);
    all.iter()
        .filter(move |e| e.path.starts_with(&prefix) && e.visible[2] > 0.0 && e.visible[3] > 0.0)
}

#[test]
fn a_reading_story_draws_inside_its_blocks_and_controls_at_any_width_and_rests() {
    for &(name, keys, _) in READING_SUBJECTS {
        for variant in WIDTHS {
            let mut rt = story(name, variant);
            let all = rt.elements();
            for key in keys {
                let block = element(&rt, key);
                for part in drawn_under(&all, &block) {
                    assert!(
                        part.visible[0] >= block.rect[0] - HANG - 0.5
                            && part.visible[0] + part.visible[2]
                                <= block.rect[0] + block.rect[2] + HANG + 0.5,
                        "{name} {variant} {key}: {} at {:?} hangs past the block at {:?}",
                        part.path,
                        part.visible,
                        block.rect
                    );
                }
            }
            for control in all.iter().filter(|e| e.focusable) {
                for part in drawn_under(&all, control) {
                    let r = (control.rect, part.visible);
                    assert!(
                        r.1[0] >= r.0[0] - 0.5
                            && r.1[1] >= r.0[1] - 0.5
                            && r.1[0] + r.1[2] <= r.0[0] + r.0[2] + 0.5
                            && r.1[1] + r.1[3] <= r.0[1] + r.0[3] + 0.5,
                        "{name} {variant}: {} at {:?} reaches outside its control {} at {:?}",
                        part.path,
                        part.visible,
                        control.path,
                        control.rect
                    );
                }
            }
            if name == "Blocks/Toolbar" {
                assert_eq!(element(&rt, "toolbar").role, "toolbar", "{name} {variant}");
            }
            if variant == "Rest" {
                rt.frame(1.0 / 60.0);
                assert!(
                    !rt.animating && rt.wake_deadline().is_none(),
                    "{name} asks for another frame at rest"
                );
            }
        }
    }
}

#[test]
fn a_key_lines_measured_widths_are_never_narrower_than_it_draws_and_within_a_point() {
    let rt = story("Blocks/KeyLine", "Long");
    let drawn = |key: &str| element(&rt, key).rect[2];
    for (keys, name) in KEY_TABS {
        let key = format!("keys.tab.{keys}");
        let measured = attn_ui::blocks::key_choice_width(keys, name);
        assert!(
            (0.0..=1.0).contains(&(measured - drawn(&key))),
            "{key} draws {} wide, measured {measured}",
            drawn(&key)
        );
    }
    for (keys, what) in KEY_HINTS {
        let key = format!("keys.hint.{what}");
        let measured = attn_ui::system::keys_hint_width(keys.iter().copied(), what);
        assert!(
            (0.0..=1.0).contains(&(measured - drawn(&key))),
            "{key} draws {} wide, measured {measured}",
            drawn(&key)
        );
    }
}

#[test]
fn a_data_tables_cells_line_up_under_their_headers_at_every_width() {
    for variant in WIDTHS {
        let rt = story("Blocks/Data table", variant);
        let all = rt.elements();
        let starts = |line: &str| -> Vec<f32> {
            let line = element(&rt, line);
            let mut cells: Vec<f32> = (all.iter())
                .filter(|e| e.parent.is_some_and(|p| all[p].path == line.path))
                .map(|e| e.rect[0])
                .collect();
            cells.sort_by(f32::total_cmp);
            cells
        };
        let head = starts("table.head");
        assert_eq!(head.len(), 4, "{variant}: {head:?}");
        for row in 0..3 {
            let cells = starts(&format!("table.row.{row}"));
            let apart = head
                .iter()
                .zip(&cells)
                .map(|(h, c)| (h - c).abs())
                .fold(0.0, f32::max);
            assert!(
                apart <= 0.5,
                "{variant}: row {row} starts {cells:?}, its head {head:?}"
            );
        }
    }
}

#[test]
fn a_remarks_words_move_under_who_said_them_before_they_get_too_narrow_to_read() {
    for variant in WIDTHS {
        let rt = story("Blocks/Remark", variant);
        for n in 0..4 {
            let said = element(&rt, &format!("remarks.{n}.said")).rect;
            assert!(
                said[2] >= 160.0 - 0.5,
                "{variant}: remark {n}'s words are {} wide",
                said[2]
            );
        }
    }
}

#[test]
fn a_cards_action_and_a_lanes_control_draw_their_words_whole_at_every_width() {
    for (name, key) in [
        ("Blocks/Card", "cards.resting.open"),
        ("Blocks/Lane", "board.lane.2.show"),
    ] {
        let [whole, line] = control_words(&story(name, "Rest"), key);
        for variant in WIDTHS {
            let [w, h] = control_words(&story(name, variant), key);
            assert!(
                w >= whole - 0.5 || h > line + 0.5,
                "{name} {variant}: {key}'s words draw {w} of their {whole} on one line"
            );
        }
    }
}

/// How wide and how tall the words of the control keyed `key` draw.
fn control_words(rt: &Runtime<()>, key: &str) -> [f32; 2] {
    let all = rt.elements();
    let control = element(rt, key);
    drawn_under(&all, &control)
        .find(|e| e.text.is_some())
        .map(|e| [e.visible[2], e.visible[3]])
        .unwrap_or_else(|| panic!("{key} draws no words"))
}
