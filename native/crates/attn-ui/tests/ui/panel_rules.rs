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
            rt.accessibility_action(key, rune::a11y::Action::ScrollDown, None),
            "variant {variant}: {key} does not scroll down though its 40 rows overflow"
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

#[test]
fn an_inspector_that_is_read_keeps_its_name_in_view_while_its_reading_scrolls() {
    let mut rt = story("Panels/Inspector", "Reading");
    let (column, reading) = (element(&rt, "inspector"), element(&rt, "inspector.reading"));
    let fact = element(&rt, "inspector.focus").rect;
    let first = element(&rt, "inspector.message.0").rect;
    assert!(
        (column.rect[1] + column.rect[3] - reading.rect[1] - reading.rect[3]).abs() < 1.5,
        "the reading fills the column"
    );
    let (x, y) = (reading.rect[0] + 20.0, reading.rect[1] + 20.0);
    rt.wheel_xy(x, y, 0.0, -200.0);
    rt.frame(1.0);
    assert!(element(&rt, "inspector.message.0").rect[1] < first[1] - 50.0);
    assert_eq!(element(&rt, "inspector.focus").rect, fact);
}
