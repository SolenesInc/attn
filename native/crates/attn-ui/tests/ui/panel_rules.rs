//! The rules the blocks of panels and drawers hold, read from the panel gallery's stories.

use attn_ui::panel_gallery::{PANEL_SUBJECTS, PANEL_VARIANTS};
use rune::{App, AppSpec, Cx, El, ElementInfo, Env, Key, KeyEvent, Mods, Runtime, el};

const WINDOW: (f32, f32) = (1400.0, 800.0);
const SCALE: f32 = 2.0;
const WIDTHS: [&str; 6] = [
    "Rest",
    "Long",
    "Narrow",
    "Narrow long",
    "Smallest long",
    "Focus",
];
const SLACK: f32 = 0.5;
/// How much more a measured width may say than its box draws. Receipt: on CI's ubuntu-24.04
/// runner the long ask chip draws 515 and says 516, with text measures rounded to 1/256 pt;
/// macOS and the Linux desktops agree to the half point.
const ONE_POINT: f32 = 1.0 + SLACK;

fn view(_: &(), _: &mut Cx<()>) -> El {
    el()
}

fn story(name: &str, variant: &str) -> Runtime<()> {
    crate::no_system_fonts();
    let mut rt = App::new(AppSpec {
        fonts: attn_ui::FONTS,
        families: attn_ui::FAMILIES,
        ..AppSpec::new("panel rules", WINDOW, || (), view)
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

fn variants(story: &str) -> Vec<&'static str> {
    let extra = PANEL_VARIANTS
        .iter()
        .find(|(name, _)| *name == story)
        .map_or(&[][..], |(_, extra)| extra);
    WIDTHS.iter().chain(extra).copied().collect()
}

fn right(r: [f32; 4]) -> f32 {
    r[0] + r[2]
}

fn bottom(r: [f32; 4]) -> f32 {
    r[1] + r[3]
}

fn holds(outer: [f32; 4], inner: [f32; 4]) -> bool {
    inner[0] >= outer[0] - SLACK
        && inner[1] >= outer[1] - SLACK
        && right(inner) <= right(outer) + SLACK
        && bottom(inner) <= bottom(outer) + SLACK
}

fn within(rt: &Runtime<()>, outer: &ElementInfo) -> Vec<ElementInfo> {
    let prefix = format!("{}/", outer.path);
    rt.elements()
        .iter()
        .filter(|e| e.path.starts_with(&prefix) && e.rect[2] > 0.0 && e.rect[3] > 0.0)
        .cloned()
        .collect()
}

#[test]
fn a_sheets_title_line_and_footer_stay_in_view_whatever_its_body_holds() {
    for variant in variants("Panels/Sheet") {
        let rt = story("Panels/Sheet", variant);
        let sheet = element(&rt, "sheet").rect;
        let header = element(&rt, "sheet.header").rect;
        let body = element(&rt, "sheet.body").rect;
        assert!(
            (header[1] - sheet[1]).abs() <= SLACK,
            "{variant}: the title line starts at {} in a sheet from {}",
            header[1],
            sheet[1]
        );
        assert!(
            body[1] >= bottom(header) - SLACK && body[3] > 0.0,
            "{variant}: the body at {body:?} is not under the title line at {header:?}"
        );
        if let Some(notices) = rt.playground_element("sheet.notices") {
            assert!(
                notices.rect[1] >= bottom(header) - SLACK
                    && bottom(notices.rect) <= body[1] + SLACK,
                "{variant}: the notices at {:?} are not between the title line and the body",
                notices.rect
            );
            assert!(
                holds(notices.rect, element(&rt, "sheet.overwrite").rect),
                "{variant}: the notice's controls leave its band"
            );
        }
        if let Some(footer) = rt.playground_element("sheet.actions") {
            assert!(
                (bottom(footer.rect) - bottom(sheet)).abs() <= SLACK,
                "{variant}: the footer ends at {} in a sheet ending at {}",
                bottom(footer.rect),
                bottom(sheet)
            );
            assert!(
                bottom(body) <= footer.rect[1] + SLACK,
                "{variant}: the body runs under the footer"
            );
        }
        let close = element(&rt, "sheet.close").rect;
        assert!(
            right(close) <= right(sheet) + SLACK,
            "{variant}: the close button leaves the sheet at {close:?}"
        );
    }
}

#[test]
fn no_part_of_a_panel_runs_past_its_sides_its_controls_box_or_its_scroll_bar_at_any_width() {
    let mut bars = 0;
    for &(story_name, subjects) in PANEL_SUBJECTS {
        for variant in variants(story_name) {
            let rt = story(story_name, variant);
            for key in subjects {
                let panel = element(&rt, key);
                for part in within(&rt, &panel) {
                    assert!(
                        part.rect[0] >= panel.rect[0] - SLACK
                            && right(part.rect) <= right(panel.rect) + SLACK,
                        "{story_name} {variant}: {} at {:?} leaves {key} at {:?}",
                        part.path,
                        part.rect,
                        panel.rect
                    );
                }
            }
            let elements = rt.elements();
            for control in elements.iter().filter(|e| e.focusable) {
                for part in within(&rt, control)
                    .into_iter()
                    .filter(|part| part.visible[2] > 0.0 && part.visible[3] > 0.0)
                {
                    assert!(
                        holds(control.rect, part.visible),
                        "{story_name} {variant}: {} draws at {:?}, outside its control {} at {:?}",
                        part.path,
                        part.visible,
                        control.path,
                        control.rect
                    );
                }
            }
            for bar in elements
                .iter()
                .filter(|e| e.path.ends_with("/scroll-bar") && e.rect[2] > 0.0)
            {
                bars += 1;
                let area = bar.path.trim_end_matches("/scroll-bar");
                for part in elements.iter().filter(|e| {
                    e.path.starts_with(&format!("{area}/"))
                        && !e.path.starts_with(&bar.path)
                        && e.role == "text"
                        && e.rect[2] > 0.0
                }) {
                    assert!(
                        right(part.rect) <= bar.rect[0] + SLACK,
                        "{story_name} {variant}: {} at {:?} lies under its scroll bar at {:?}",
                        part.path,
                        part.rect,
                        bar.rect
                    );
                }
            }
        }
    }
    assert!(
        bars > 0,
        "no panel story shows a scroll bar to hold this to"
    );
}

#[test]
fn every_tab_stop_in_a_panel_has_a_key_and_a_name() {
    for (story_name, _) in PANEL_SUBJECTS {
        for variant in variants(story_name) {
            let mut rt = story(story_name, variant);
            rt.set_full_keyboard_access(true);
            let stage = rt
                .elements()
                .into_iter()
                .find(|e| e.path.ends_with("playground-stage-1"))
                .expect("the story has a stage");
            let (x, y) = (stage.rect[0] + 2.0, stage.rect[1] + 2.0);
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.pointer_leave();
            rt.frame(1.0);
            let mut seen: Vec<String> = Vec::new();
            for _ in 0..40 {
                rt.key(KeyEvent {
                    key: Key::Tab,
                    mods: Mods::default(),
                });
                rt.frame(1.0);
                let Some(stop) = rt
                    .elements()
                    .into_iter()
                    .find(|e| e.focused && e.path.starts_with(&stage.path))
                else {
                    continue;
                };
                if seen.contains(&stop.path) {
                    break;
                }
                assert!(
                    stop.key.is_some() && stop.label.as_deref().is_some_and(|l| !l.is_empty()),
                    "{story_name} {variant}: a Tab stop with no key or no name: {} {:?} {:?}",
                    stop.role,
                    stop.key,
                    stop.label
                );
                seen.push(stop.path);
            }
        }
    }
}

static SCROLLING: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

fn scrolling_variant() -> usize {
    SCROLLING.load(std::sync::atomic::Ordering::Relaxed)
}

fn scrolling_list(variant: &usize, cx: &mut Cx<usize>) -> El {
    use attn_ui::blocks::List;
    use attn_ui::system::ListRow;
    let t = attn_ui::colors::scheme_for(None)
        .colors(cx.system_dark())
        .ui;
    let list = (0..40).fold(List::new("rows", "Rows"), |list, i| {
        list.row(ListRow::new(format!("rows.{i}"), format!("Row {i}")).build(&t))
    });
    let shown = match variant {
        0 => list.scrolling(&t),
        1 => list
            .heading()
            .count(40)
            .find(Some(attn_ui::system::words(
                "Find",
                attn_ui::system::Type::Body,
                t.text_primary,
            )))
            .scrolling(&t),
        2 => list.scrolling_up_to(200.0, &t),
        _ => list
            .scrolls_as("files", "navigation", "Files")
            .scrolling(&t),
    };
    rune::col().w(360.0).h(300.0).child(shown)
}

#[test]
fn a_scrolling_list_s_key_names_the_node_that_scrolls() {
    let window = (600.0, 400.0);
    for (variant, key, role) in [
        (0, "rows", "list"),
        (1, "rows", "list"),
        (2, "rows", "list"),
        (3, "files", "navigation"),
    ] {
        SCROLLING.store(variant, std::sync::atomic::Ordering::Relaxed);
        crate::no_system_fonts();
        let mut rt = App::new(AppSpec {
            fonts: attn_ui::FONTS,
            families: attn_ui::FAMILIES,
            ..AppSpec::new("scrolling", window, scrolling_variant, scrolling_list)
        })
        .headless_runtime(window, Env::new(true, SCALE));
        while rt.frame(1.0 / 60.0) {}
        let node = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(key))
            .unwrap_or_else(|| panic!("variant {variant}: no {key}"));
        assert_eq!(
            node.role, role,
            "variant {variant}: {key} is a {}",
            node.role
        );
        assert!(
            rt.accessibility_action(key, rune::accesskit::Action::ScrollDown, None),
            "variant {variant}: {key} does not scroll down though its 40 rows overflow"
        );
    }
}

#[test]
fn an_ask_chip_never_draws_wider_than_it_says_with_its_mark_a_step_in_from_every_edge() {
    use attn_ui::panel_gallery::{Drawer, Panels, ask_chip};
    let cases = [
        ("Rest", Drawer::Wide, false, false),
        ("Long", Drawer::Wide, true, false),
        ("Narrow", Drawer::Narrow, false, false),
        ("Narrow long", Drawer::Narrow, true, false),
        ("Smallest long", Drawer::Smallest, true, false),
        ("Several", Drawer::Wide, false, true),
    ];
    for (variant, size, long, several) in cases {
        let rt = story("Panels/Ask chip", variant);
        let chip = element(&rt, "askchip");
        let said = ask_chip(&Panels {
            size,
            long,
            several,
            ..Panels::default()
        })
        .width();
        assert!(
            chip.rect[2] <= said + SLACK && said - chip.rect[2] <= ONE_POINT,
            "{variant}: the chip draws {} wide and says {said}",
            chip.rect[2]
        );
        let mark = within(&rt, &chip)
            .into_iter()
            .min_by(|a, b| a.rect[0].total_cmp(&b.rect[0]))
            .expect("the chip draws its mark");
        let start = mark.rect[0] - chip.rect[0];
        let top = mark.rect[1] - chip.rect[1];
        let end = bottom(chip.rect) - bottom(mark.rect);
        assert!(
            (start - top).abs() <= SLACK && (top - end).abs() <= SLACK,
            "{variant}: the mark stands {start} in from the start, {top} from the top and {end} from the bottom"
        );
    }
}

#[test]
fn an_inspector_before_the_content_is_navigation_ruled_on_its_far_edge() {
    let before = story("Panels/Inspector", "Before");
    let beside = story("Panels/Inspector", "Rest");
    let (before, beside) = (element(&before, "inspector"), element(&beside, "inspector"));
    assert_eq!(before.role, "navigation");
    assert_eq!(beside.role, "complementary");
    assert!(before.border_color.is_some() && beside.border_color.is_some());
}
