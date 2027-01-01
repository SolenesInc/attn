//! The rules the chrome's controls hold, read from the gallery's chrome stories: list rows, icon
//! buttons, chips and group heads.

use attn_ui::Tokens;
use attn_ui::blocks::Passage;
use attn_ui::colors::scheme_for;
use attn_ui::system::ListRow;
use rune::{App, AppSpec, Cx, El, ElementInfo, Env, Key, KeyEvent, Mods, Runtime, el};

/// Tall enough for the List row stage at its narrowest, which stands 1034 points.
const WINDOW: (f32, f32) = (1400.0, 1100.0);
const SCALE: f32 = 2.0;
const ROW_VARIANTS: [&str; 4] = ["Rest", "In view", "Long", "Narrow long"];

fn view(_: &(), _: &mut Cx<()>) -> El {
    el()
}

fn story(dark: bool, name: &str, variant: &str) -> Runtime<()> {
    crate::no_system_fonts();
    let mut rt = App::new(AppSpec {
        fonts: attn_ui::FONTS,
        families: attn_ui::FAMILIES,
        ..AppSpec::new("chrome-rules", WINDOW, || (), view)
    })
    .playground(attn_ui::playground::<()>().enabled(true))
    .headless_runtime(WINDOW, Env::new(dark, SCALE));
    rt.frame(0.0);
    rt.open_playground(name, Some(variant));
    rt.frame(0.0);
    rt
}

fn tokens(dark: bool) -> Tokens {
    scheme_for(None).colors(dark).ui
}

fn element(rt: &Runtime<()>, key: &str) -> ElementInfo {
    rt.playground_element(key)
        .unwrap_or_else(|| panic!("no element {key} on the stage"))
}

fn within(rt: &Runtime<()>, outer: &ElementInfo) -> Vec<ElementInfo> {
    let all = rt.elements();
    all.iter()
        .filter(|e| {
            std::iter::successors(e.parent, |&p| all[p].parent).any(|p| all[p].path == outer.path)
        })
        .cloned()
        .collect()
}

fn middle(e: &ElementInfo) -> (f32, f32) {
    (e.rect[0] + e.rect[2] / 2.0, e.rect[1] + e.rect[3] / 2.0)
}

fn tab_to(rt: &mut Runtime<()>, key: &str) {
    rt.set_full_keyboard_access(true);
    let target = element(rt, key);
    let stage = rt
        .elements()
        .into_iter()
        .find(|e| target.path.starts_with(&e.path) && e.path.ends_with("playground-stage-1"))
        .expect("the story has a stage");
    let (x, y) = (stage.rect[0] + 2.0, stage.rect[1] + 2.0);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.pointer_leave();
    rt.frame(1.0);
    for _ in 0..40 {
        rt.key(KeyEvent {
            key: Key::Tab,
            mods: Mods::default(),
        });
        rt.frame(1.0);
        if rt
            .elements()
            .iter()
            .any(|e| e.focus_visible && e.path == target.path)
        {
            return;
        }
    }
    panic!("Tab never reached {key}");
}

#[test]
fn a_rows_hover_controls_take_its_badges_room_and_leave_its_kept_controls_in_view_and_tab_after_them()
 {
    for dark in [true, false] {
        for variant in ROW_VARIANTS {
            let mut rt = story(dark, "Chrome/List row", variant);
            let (x, y) = middle(&element(&rt, "row.agent"));
            rt.pointer_move(x, y);
            rt.frame(1.0 / 60.0);
            let badges = element(&rt, "row.agent.badges");
            assert!(
                badges.opacity < 0.01,
                "{variant}, dark={dark}: row.agent's badges show at {} under its hover controls",
                badges.opacity
            );

            let mut rt = story(dark, "Chrome/List row", variant);
            let (x, y) = middle(&element(&rt, "row.crew"));
            rt.pointer_move(x, y);
            rt.frame(1.0 / 60.0);
            let over = element(&rt, "row.crew.controls.hover");
            let stays = element(&rt, "row.crew.start");
            assert!(
                over.rect[0] + over.rect[2] <= stays.rect[0] + 0.5,
                "{variant}, dark={dark}: row.crew's hover controls end at {} over what it keeps from {}",
                over.rect[0] + over.rect[2],
                stays.rect[0]
            );
        }
    }
    let mut rt = story(true, "Chrome/List row", "Rest");
    tab_to(&mut rt, "row.crew");
    let mut reached = Vec::new();
    for _ in 0..2 {
        rt.key(KeyEvent {
            key: Key::Tab,
            mods: Mods::default(),
        });
        rt.frame(1.0);
        let focused = rt.elements().into_iter().find(|e| e.focus_visible);
        reached.push(focused.and_then(|e| e.key).unwrap_or_default());
    }
    assert_eq!(
        reached,
        ["row.crew.start", "row.crew.actions"],
        "Tab reaches what a row keeps in view, then its hover controls, as rows tabbed before the system"
    );
}

const DISABLED: [(&str, &[&str]); 3] = [
    ("Chrome/List row", &["row.agent", "row.select"]),
    ("Chrome/Group head", &["head.empty", "head.toggle"]),
    ("Chrome/Icon button", &["icon.16-in-32"]),
];

fn presses(rt: &Runtime<()>) -> u32 {
    element(rt, "stage.presses")
        .label
        .and_then(|said| said.parse().ok())
        .expect("the stage counts its presses")
}

fn click(rt: &mut Runtime<()>, (x, y): (f32, f32)) {
    rt.pointer_move(x, y);
    rt.frame(1.0 / 60.0);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(1.0 / 60.0);
}

#[test]
fn a_disabled_piece_takes_no_tab_stop_and_no_press_on_any_part_of_it() {
    for (name, keys) in DISABLED {
        for key in keys {
            let mut rt = story(true, name, "Rest");
            let piece = element(&rt, key);
            click(&mut rt, middle(&piece));
            assert!(
                presses(&rt) > 0,
                "{key} takes no press while enabled, so the probe proves nothing"
            );

            let mut rt = story(true, name, "Disabled");
            let piece = element(&rt, key);
            rt.pointer_move(middle(&piece).0, middle(&piece).1);
            rt.frame(1.0 / 60.0);
            let parts: Vec<ElementInfo> = std::iter::once(piece.clone())
                .chain(within(&rt, &piece))
                .filter(|e| e.path == piece.path || e.role == "button" || e.focusable)
                .collect();
            for part in &parts {
                click(&mut rt, middle(part));
                assert_eq!(
                    presses(&rt),
                    0,
                    "disabled {key}: a click on {:?} ran its press",
                    part.key
                );
            }

            rt.set_full_keyboard_access(true);
            for _ in 0..40 {
                rt.key(KeyEvent {
                    key: Key::Tab,
                    mods: Mods::default(),
                });
                rt.frame(1.0);
                let all = rt.elements();
                let inside = all.iter().find(|e| {
                    e.focused
                        && (e.path == piece.path
                            || std::iter::successors(e.parent, |&p| all[p].parent)
                                .any(|p| all[p].path == piece.path))
                });
                assert!(
                    inside.is_none(),
                    "disabled {key}: Tab stops on {:?}",
                    inside.and_then(|e| e.key.clone())
                );
            }
        }
    }
}

/// Every story that draws pieces disabled, chrome and library alike, and the variant that does.
/// The library's Segmented story dims its missing agent in every variant.
const DIMMED: &[(&str, &str)] = &[
    ("Chrome/List row", "Disabled"),
    ("Chrome/Group head", "Disabled"),
    ("Chrome/Icon button", "Disabled"),
    ("Library/Button", "Disabled"),
    ("Library/Switch", "Disabled"),
    ("Library/Segmented", "Rest"),
    ("Library/Segmented", "Disabled"),
    ("Library/Stepper", "Disabled"),
    ("Library/Expander", "Disabled"),
    ("Library/Choice", "Disabled"),
    ("Library/Press area", "Disabled"),
    ("Library/Disclosure", "Disabled"),
    ("Library/Trigger", "Disabled"),
    ("Library/Field box", "Disabled"),
];

/// Disabled pieces the stories give an explanation, so the rule below has something to hold.
const EXPLAINED: [&str; 4] = ["row.agent", "head.empty", "icon.16-in-32", "segment2"];

fn rest_on(rt: &mut Runtime<()>, at: (f32, f32)) -> Option<String> {
    rt.pointer_move(at.0, at.1);
    rt.frame(1.0 / 60.0);
    rt.frame(1.0);
    rt.help_tooltip().map(|(words, _)| words.to_owned())
}

#[test]
fn a_disabled_piece_says_why_under_the_pointer_and_takes_no_press_focus_or_tab_stop() {
    let mut explained = Vec::new();
    for &(name, variant) in DIMMED {
        let shown = story(true, name, variant);
        let pieces: Vec<ElementInfo> = shown
            .elements()
            .into_iter()
            .filter(|e| e.disabled && e.help.is_some() && e.rect[2] > 0.0 && e.rect[3] > 0.0)
            .collect();
        for piece in pieces {
            let mut rt = story(true, name, variant);
            assert_eq!(
                rest_on(&mut rt, middle(&piece)),
                piece.help,
                "{name}, {variant}: the pointer resting on disabled {:?} shows no explanation",
                piece.key
            );

            rt.pointer_down(middle(&piece).0, middle(&piece).1);
            rt.frame(1.0 / 60.0);
            let held = rt
                .elements()
                .into_iter()
                .find(|e| e.path == piece.path)
                .expect("the piece is still drawn");
            assert_eq!(
                (held.hover, held.press),
                (0.0, 0.0),
                "{name}, {variant}: disabled {:?} answers the pointer",
                piece.key
            );
            rt.pointer_up(middle(&piece).0, middle(&piece).1);
            rt.frame(1.0 / 60.0);

            rt.set_full_keyboard_access(true);
            for _ in 0..40 {
                let all = rt.elements();
                let inside = all.iter().find(|e| {
                    e.focused
                        && (e.path == piece.path
                            || std::iter::successors(e.parent, |&p| all[p].parent)
                                .any(|p| all[p].path == piece.path))
                });
                assert!(
                    inside.is_none(),
                    "{name}, {variant}: focus lands in disabled {:?} on {:?}",
                    piece.key,
                    inside.and_then(|e| e.key.clone())
                );
                rt.key(KeyEvent {
                    key: Key::Tab,
                    mods: Mods::default(),
                });
                rt.frame(1.0);
            }
            explained.extend(piece.key);
        }
    }
    for key in EXPLAINED {
        assert!(
            explained.iter().any(|k| k == key),
            "disabled {key} carries no explanation, so the rule proves nothing for it; found {explained:?}"
        );
    }
}

thread_local! {
    static PILL_TOKENS: std::cell::Cell<Option<Tokens>> = const { std::cell::Cell::new(None) };
}

/// A recent place's row at 150% text in the smallest window.
const ROW_WIDTH: f32 = 477.0;

const SELECT_ROWS: [(bool, Option<bool>); 6] = [
    (false, None),
    (true, None),
    (false, Some(false)),
    (true, Some(false)),
    (false, Some(true)),
    (true, Some(true)),
];

fn select_key(selected: bool, checked: Option<bool>) -> String {
    format!("rule.select.{selected}.{checked:?}")
}

fn select_rows(_: &(), _: &mut Cx<()>) -> El {
    let t = tokens(true);
    rune::col()
        .w(ROW_WIDTH)
        .children(SELECT_ROWS.map(|(selected, checked)| {
            let key = select_key(selected, checked);
            let row = ListRow::new(format!("{key}.row"), "Nightly triage")
                .title("Nightly triage")
                .subtitle("Every day at 09:00", &t)
                .description("Every day at 09:00")
                .selected(selected)
                .select(key, "Nightly triage", |_: &mut (), _: &mut rune::Tx| {});
            match checked {
                Some(on) => row.checked(on),
                None => row,
            }
            .build(&t)
        }))
}

fn accessible(node: &rune::rune_json::Value, key: &str) -> Option<rune::rune_json::Value> {
    if node["key"].as_str() == Some(key) {
        return Some(node.clone());
    }
    node["children"]
        .as_array()
        .into_iter()
        .flatten()
        .find_map(|child| accessible(child, key))
}

#[test]
fn a_select_rows_button_is_checked_or_unchecked_only_when_told_and_says_what_it_is_in_every_state()
{
    crate::no_system_fonts();
    let mut rt = App::new(AppSpec {
        fonts: attn_ui::FONTS,
        families: attn_ui::FAMILIES,
        ..AppSpec::new("chrome-rules", WINDOW, || (), select_rows)
    })
    .headless_runtime(WINDOW, Env::new(true, 1.0));
    rt.set_full_keyboard_access(true);
    rt.frame(0.0);
    for focused in [false, true] {
        for (selected, checked) in SELECT_ROWS {
            let key = select_key(selected, checked);
            if focused {
                for _ in 0..SELECT_ROWS.len() {
                    if rt
                        .elements()
                        .iter()
                        .any(|e| e.focused && e.key.as_deref() == Some(&key))
                    {
                        break;
                    }
                    rt.key(KeyEvent {
                        key: Key::Tab,
                        mods: Mods::default(),
                    });
                    rt.frame(1.0);
                }
            }
            let node = accessible(&rt.accessibility_json(), &key)
                .unwrap_or_else(|| panic!("{key}: no select button in the tree"));
            let states: Vec<&str> = node["states"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|s| s.as_str())
                .collect();
            let toggled: Vec<&str> = states
                .iter()
                .copied()
                .filter(|s| ["checked", "unchecked"].contains(s))
                .collect();
            let told: Vec<&str> = match checked {
                Some(true) => vec!["checked"],
                Some(false) => vec!["unchecked"],
                None => vec![],
            };
            assert_eq!(
                toggled, told,
                "{key}, focused={focused}: the select button is {states:?}"
            );
            assert_eq!(
                states.contains(&"focused"),
                focused,
                "{key}: focus is {states:?}"
            );
            assert_eq!(
                node["description"].as_str(),
                Some("Every day at 09:00"),
                "{key}, focused={focused}: the select button's description"
            );
        }
    }
}

const COMING_AND_GOING: [&str; 3] = ["hover", "badge", "tag"];

type RowKind = fn(ListRow, &Tokens) -> ListRow;

fn rows_that_change(shown: &u8, _: &mut Cx<u8>) -> El {
    let t = tokens(true);
    let kinds: [(&str, RowKind); 4] = [
        ("rule.line", |row, _| row),
        ("rule.wrap", |row, _| row.wrap()),
        ("rule.two", |row, t| row.subtitle("Waiting since noon", t)),
        ("rule.select", |row, _| {
            row.select("rule.select.open", "Open shop", |_: &mut u8, _| {})
        }),
    ];
    let has = |part: usize| shown & (1 << part) != 0;
    let mut list = rune::col().w(ROW_WIDTH);
    for (key, kind) in kinds {
        let row = kind(
            ListRow::new(key, "shop")
                .lead(el().size(16.0, 16.0))
                .title("shop"),
            &t,
        )
        .controls(
            [attn_ui::system::icon_button(
                format!("{key}.start"),
                "Start",
                &attn_ui::icon::HOME,
                attn_ui::system::IconSize::Small,
            )
            .build(&t)
            .into()],
            attn_ui::system::Reveal::Always,
        );
        let row = if has(0) {
            row.hover_controls([attn_ui::system::icon_button(
                format!("{key}.more"),
                "Actions",
                &attn_ui::icon::HOME,
                attn_ui::system::IconSize::Small,
            )])
        } else {
            row
        };
        let row = if has(1) {
            row.badge(el().size(8.0, 8.0))
        } else {
            row
        };
        let row = if has(2) {
            row.tag(attn_ui::system::words(
                "Restart",
                attn_ui::system::Type::Small,
                t.text_tertiary,
            ))
        } else {
            row
        };
        list = list.child(row.build(&t));
    }
    rune::row().child(list)
}

#[test]
fn a_focused_kept_control_keeps_the_focus_while_its_rows_other_parts_come_and_go() {
    crate::no_system_fonts();
    let mut rt = App::new(AppSpec {
        fonts: attn_ui::FONTS,
        families: attn_ui::FAMILIES,
        ..AppSpec::new("chrome-rules", WINDOW, || 0b111u8, rows_that_change)
    })
    .headless_runtime(WINDOW, Env::new(true, 1.0));
    rt.set_full_keyboard_access(true);
    rt.frame(0.0);
    let focused = |rt: &Runtime<u8>| {
        rt.elements()
            .into_iter()
            .find(|e| e.focused)
            .and_then(|e| e.key)
    };
    for kind in ["rule.line", "rule.wrap", "rule.two", "rule.select"] {
        let kept = format!("{kind}.start");
        for from in 0..8u8 {
            for to in 0..8u8 {
                if from == to {
                    continue;
                }
                rt.update(|s, _| *s = from);
                rt.frame(1.0);
                let mut tabs = 0;
                while focused(&rt).as_deref() != Some(kept.as_str()) {
                    assert!(tabs < 40, "Tab never reached {kept}");
                    rt.key(KeyEvent {
                        key: Key::Tab,
                        mods: Mods::default(),
                    });
                    rt.frame(1.0);
                    tabs += 1;
                }
                rt.update(|s, _| *s = to);
                rt.frame(1.0);
                let shown = |m: u8| {
                    COMING_AND_GOING
                        .iter()
                        .enumerate()
                        .filter(|(i, _)| m & (1 << i) != 0)
                        .map(|(_, p)| *p)
                        .collect::<Vec<_>>()
                };
                assert_eq!(
                    focused(&rt).as_deref(),
                    Some(kept.as_str()),
                    "{kept} loses the focus when its row goes from {:?} to {:?}",
                    shown(from),
                    shown(to)
                );
            }
        }
    }
}

#[test]
fn a_headers_end_control_fills_its_height_with_its_face_in_the_middle_and_clear_of_the_title() {
    for variant in ["Rest", "Smallest long"] {
        let rt = story(true, "Tiles/Header", variant);
        let header = element(&rt, "story.agent.header");
        let end = element(&rt, "story.agent.end");
        assert_eq!(end.rect[1], header.rect[1], "{variant}");
        assert_eq!(end.rect[3], header.rect[3], "{variant}");
        assert_eq!(
            end.rect[0] + end.rect[2],
            header.rect[0] + header.rect[2],
            "{variant}"
        );
        let face = within(&rt, &end);
        let face = face.first().expect("the control has a face");
        let (at, centre) = (middle(face), middle(&end));
        assert!(
            (at.0 - centre.0).abs() <= 0.5 && (at.1 - centre.1).abs() <= 0.5,
            "{variant}: the face stands at {at:?}, the control's middle is {centre:?}"
        );
        for beside in ["story.agent.verdict", "story.agent.subline"] {
            let beside = element(&rt, beside);
            assert!(beside.rect[0] + beside.rect[2] <= end.rect[0], "{variant}");
        }
    }
}

#[test]
fn a_found_part_of_any_kind_fits_the_room_a_list_keeps_for_it() {
    let room = ListRow::height_with_body(Passage::tallest());
    for dark in [true, false] {
        for variant in ["Rest", "Long", "Narrow long"] {
            let rt = story(dark, "Chrome/Found passage", variant);
            let tall = ["prose", "heading", "item", "task", "code", "table"]
                .map(|kind| element(&rt, &format!("found.{kind}")).rect[3]);
            assert!(
                tall.iter().all(|tall| *tall <= room + 0.5),
                "{variant}, dark={dark}: {tall:?} against {room}"
            );
            assert!(
                tall.iter().any(|tall| *tall >= room - 0.5),
                "{variant}, dark={dark}: {tall:?} leave part of {room} unused"
            );
        }
    }
}
