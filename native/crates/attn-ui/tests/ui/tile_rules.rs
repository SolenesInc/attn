//! The rules the blocks a desktop's tiles draw over and around their terminals hold, read from
//! the tile gallery's stories.

use rune::{App, AppSpec, Cx, El, ElementInfo, Env, Runtime, el};

const WINDOW: (f32, f32) = (1400.0, 800.0);
const SCALE: f32 = 2.0;
/// Where the terminal's scroll bar runs, which a bar over the terminal keeps clear of.
const SCROLL_BAR_ROOM: f32 = 14.0;

fn view(_: &(), _: &mut Cx<()>) -> El {
    el()
}

fn story(name: &str, variant: &str) -> Runtime<()> {
    crate::no_system_fonts();
    let mut rt = App::new(AppSpec {
        fonts: attn_ui::FONTS,
        families: attn_ui::FAMILIES,
        ..AppSpec::new("tiles", WINDOW, || (), view)
    })
    .playground(attn_ui::playground::<()>().enabled(true))
    .headless_runtime(WINDOW, Env::new(true, SCALE));
    rt.frame(0.0);
    rt.open_playground(name, Some(variant));
    rt.frame(1.0);
    rt
}

fn element(rt: &Runtime<()>, key: &str) -> ElementInfo {
    rt.playground_element(key)
        .unwrap_or_else(|| panic!("no element {key} on the stage"))
}

fn left(e: &ElementInfo) -> f32 {
    e.rect[0]
}

fn right(e: &ElementInfo) -> f32 {
    e.rect[0] + e.rect[2]
}

fn top(e: &ElementInfo) -> f32 {
    e.rect[1]
}

fn bottom(e: &ElementInfo) -> f32 {
    e.rect[1] + e.rect[3]
}

fn middle(e: &ElementInfo) -> f32 {
    e.rect[1] + e.rect[3] / 2.0
}

fn within(rt: &Runtime<()>, outer: &ElementInfo) -> Vec<ElementInfo> {
    rt.elements()
        .into_iter()
        .filter(|e| e.path.starts_with(&outer.path) && e.path != outer.path)
        .filter(|e| e.rect[2] > 0.0 && e.rect[3] > 0.0)
        .collect()
}

const STORIES: [(&str, &[&str]); 6] = [
    ("Tiles/Annotations", &["Rest", "Long", "Smallest long"]),
    (
        "Tiles/Find bar",
        &["Rest", "Case on", "Long", "Smallest long"],
    ),
    ("Tiles/Filter", &["Rest", "Empty", "Long", "Smallest long"]),
    ("Tiles/Notices", &["Rest", "Long", "Smallest long"]),
    ("Tiles/Status", &["Rest", "Long", "Smallest long"]),
    ("Tiles/Drag", &["Rest", "Long"]),
];

#[test]
fn nothing_drawn_over_a_terminal_runs_past_its_sides_down_to_the_smallest_window() {
    for (name, variants) in STORIES {
        for variant in variants {
            let rt = story(name, variant);
            let tile = element(&rt, "story.tile");
            for e in within(&rt, &tile) {
                let below_its_foot = bottom(&e) > bottom(&tile) + 0.5 && name != "Tiles/Notices";
                assert!(
                    left(&e) >= left(&tile) - 0.5
                        && right(&e) <= right(&tile) + 0.5
                        && top(&e) >= top(&tile) - 0.5
                        && !below_its_foot,
                    "{name} {variant}: {:?} at {:?} runs past the tile at {:?}",
                    e.key,
                    e.rect,
                    tile.rect
                );
            }
        }
    }
}

#[test]
fn a_terminal_bar_keeps_clear_of_the_scroll_bar_keeps_its_field_usable_and_centres_its_parts() {
    for variant in ["Rest", "Case on", "Long", "Smallest long"] {
        let rt = story("Tiles/Find bar", variant);
        let tile = element(&rt, "story.tile");
        let bar = element(&rt, "story.tile.find");
        assert!(
            right(&bar) <= right(&tile) - SCROLL_BAR_ROOM + 0.5,
            "{variant}: the bar ends at {}, over the scroll bar past {}",
            right(&bar),
            right(&tile) - SCROLL_BAR_ROOM
        );
        let field = element(&rt, "story.tile.find.field");
        assert!(
            field.rect[2] >= 70.0,
            "{variant}: the field shrinks to {} wide, too narrow to type a query in",
            field.rect[2]
        );
        let line = middle(&field);
        for part in ["case", "count", "prev", "next", "close"] {
            let at = middle(&element(&rt, &format!("story.tile.find.{part}")));
            assert!(
                (at - line).abs() < 0.5,
                "{variant}: {part} centres at {at}, the field at {line}"
            );
        }
    }
}

#[test]
fn a_launch_tiles_steps_keep_their_times_at_their_ends_its_error_stands_under_its_step_and_its_buttons_on_its_card()
 {
    for variant in ["Rest", "Failed", "Long", "Smallest long"] {
        let rt = story("Tiles/Launch", variant);
        let tile = element(&rt, "story.tile");
        let steps = element(&rt, "story.tile.launch.steps");
        assert!(
            left(&steps) >= left(&tile) && right(&steps) <= right(&tile),
            "{variant}: the steps at {:?} run past the tile at {:?}",
            steps.rect,
            tile.rect
        );
        let step = element(&rt, "story.tile.launch.step.0");
        let time = element(&rt, "story.tile.launch.step.0.time");
        let name = element(&rt, "story.tile.launch.step.0.name");
        assert!(
            (right(&time) - right(&step)).abs() < 0.5 && right(&name) <= left(&time),
            "{variant}: the time at {:?} does not stand at the end of its step at {:?}, clear of its name at {:?}",
            time.rect,
            step.rect,
            name.rect
        );
        let long = element(&rt, "story.tile.launch.step.1.name");
        assert!(
            right(&long) <= right(&step),
            "{variant}: a long step name at {:?} runs past its line at {:?}",
            long.rect,
            step.rect
        );
        if variant == "Rest" {
            continue;
        }
        let failed = element(&rt, "story.tile.launch.failed");
        assert!(
            left(&failed) >= left(&long) - 0.5 && top(&failed) >= bottom(&long) - 0.5,
            "{variant}: the error at {:?} does not stand under the name of the step that failed at {:?}",
            failed.rect,
            long.rect
        );
        let card = element(&rt, "story.tile.launch.card");
        for key in [
            "story.tile.launch.retry",
            "story.tile.launch.change",
            "story.tile.launch.terminal",
            "story.tile.launch.close",
            "story.tile.launch.made",
        ] {
            let part = element(&rt, key);
            assert!(
                left(&part) >= left(&card)
                    && right(&part) <= right(&card)
                    && top(&part) >= bottom(&failed)
                    && bottom(&part) <= bottom(&card),
                "{variant}: {key} at {:?} stands off the card at {:?} or above the error at {:?}",
                part.rect,
                card.rect,
                failed.rect
            );
        }
    }
}

#[test]
fn a_headlines_parts_centre_on_one_line_and_never_overlap_down_to_the_narrowest_tile() {
    for variant in HEADERS {
        let rt = story("Tiles/Header", variant);
        let header = element(&rt, "story.agent.header");
        let parts: Vec<ElementInfo> = ["story.agent.settling"]
            .iter()
            .map(|key| element(&rt, key))
            .collect();
        let title_line = header.rect[1] + 15.0;
        for part in &parts {
            assert!(
                (middle(part) - title_line).abs() < 0.5,
                "{variant}: {:?} centres at {}, the headline at {title_line}",
                part.key,
                middle(part)
            );
            assert!(
                right(part) <= right(&header) + 0.5,
                "{variant}: {:?} ends at {}, past the header at {}",
                part.key,
                right(part),
                right(&header)
            );
        }
        let subline = element(&rt, "story.agent.subline");
        let first = rt
            .elements()
            .into_iter()
            .filter(|e| e.path.starts_with(&subline.path) && e.path != subline.path)
            .filter(|e| e.rect[2] > 0.0)
            .map(|e| left(&e))
            .fold(f32::MAX, f32::min);
        let title = rt
            .elements()
            .into_iter()
            .find(|e| {
                e.text.as_deref().is_some_and(|said| {
                    said.starts_with(if variant.contains("ong") {
                        "attn--"
                    } else {
                        "reviewer"
                    })
                })
            })
            .expect("the title");
        assert!(
            (first - left(&title)).abs() < 0.5,
            "{variant}: the subline starts at {first}, its title at {}",
            left(&title)
        );
        assert!(
            top(&subline) >= top(&header) + 24.0 - 0.5 && bottom(&subline) <= bottom(&header) + 0.5,
            "{variant}: the subline at {:?} stands outside its header at {:?}",
            subline.rect,
            header.rect
        );
    }
}

const HEADERS: [&str; 6] = ["Rest", "Paused", "Kept", "Long", "Smallest long", "Focus"];
