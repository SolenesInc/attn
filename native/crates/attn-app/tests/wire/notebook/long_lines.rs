use super::*;

const TILE: &str = "notebook.tile.n.editor";

fn colors() -> String {
    let pairs: Vec<String> = (0..24)
        .map(|i| format!("\"color{i}\":\"#1e{i:02}2e\""))
        .collect();
    format!(
        "%%{{init: {{\"theme\":\"base\",\"themeVariables\":{{{}}}}}}}%%",
        pairs.join(",")
    )
}

pub(in crate::wire) fn open(source: &str) -> World {
    let disk = Disk::with(&[("knowledge/long.md", source)]);
    start_with(
        &disk,
        Some(row(vec![editor_tile("n", "knowledge/long.md")])),
    )
}

#[track_caller]
fn drawn(world: &World, starts: &str) -> rune::ElementInfo {
    world
        .runtime()
        .elements()
        .into_iter()
        .find(|e| {
            e.text
                .as_deref()
                .is_some_and(|said| said.starts_with(starts))
        })
        .unwrap_or_else(|| panic!("{starts} is drawn:\n{}", world.screen()))
}

#[track_caller]
fn keyed(world: &World, key: &str) -> rune::ElementInfo {
    world
        .runtime()
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("{key} is drawn:\n{}", world.screen()))
}

fn sideways_bar(world: &World) -> [f32; 4] {
    let key = format!("{TILE}.sideways");
    world
        .runtime()
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref().is_some_and(|k| k.starts_with(&key)))
        .unwrap_or_else(|| panic!("the box has a bar:\n{}", world.screen()))
        .rect
}

#[track_caller]
fn assert_caret_shows(world: &World, when: &str) {
    let caret = keyed(world, &format!("{TILE}.caret"));
    assert!(
        caret.visible[2] > 1.0 && caret.visible[3] > 1.0,
        "the caret shows {when}: {:?} of {:?}",
        caret.visible,
        caret.rect
    );
}

fn wheel(world: &mut World, over: [f32; 4], dx: f32, dy: f32) {
    let at = (over[0] + 60.0, over[1] + over[3] / 2.0);
    world.gesture(|d| {
        d.runtime
            .wheel_event(rune::WheelEvent::new(dx, dy).at(at.0, at.1));
    });
    world.settle();
}

fn box_of(world: &World, starts: &str) -> [f32; 4] {
    drawn(world, starts).visible
}

#[test]
fn a_long_line_of_an_open_block_stays_in_its_box_and_scrolls_with_the_wheel_the_bar_and_the_caret()
{
    let after: String = (0..60).map(|i| format!("Later line {i}.\n\n")).collect();
    for language in ["mermaid", "json"] {
        let long = colors();
        let mut world = open(&format!(
            "# Colors\n\nBefore.\n\n```{language}\n{long}\nflowchart LR\n  A --> B\n```\n\n{after}"
        ));
        if language == "mermaid" {
            world.gesture(|d| d.click(Target::role("figure").name("Diagram")));
        } else {
            let code = keyed(&world, &format!("{TILE}.line.4")).rect;
            world.gesture(|d| d.click_at((code[0] + 200.0, code[1] + code[3] / 2.0)));
        }
        world.settle();
        let starts = "%%{init";
        let line = drawn(&world, starts);
        let short = drawn(&world, "flowchart LR");
        let column = keyed(&world, &format!("{TILE}.rows")).rect;
        let page = keyed(&world, &format!("{TILE}.page")).rect;
        let widest = if language == "mermaid" { column } else { page };
        assert!(
            line.rect[2] > widest[2],
            "{language}: the line is longer than its box"
        );
        assert!(
            line.visible[0] >= widest[0] - 0.5
                && line.visible[0] + line.visible[2] <= widest[0] + widest[2] + 0.5,
            "{language}: nothing is drawn outside the box: {:?} in {widest:?}",
            line.visible
        );
        assert!(
            line.rect[3] < 1.5 * short.rect[3],
            "{language}: the line does not wrap: {:?}",
            line.rect
        );

        let text = |world: &World| drawn(world, starts).rect[0];
        let rest = text(&world);
        let over = box_of(&world, starts);
        wheel(&mut world, over, -120.0, 0.0);
        assert!(
            (rest - text(&world) - 120.0).abs() < 1.0,
            "{language}: a sideways wheel scrolls the box"
        );
        assert!(
            (short.rect[0] - drawn(&world, "flowchart LR").rect[0] - 120.0).abs() < 1.0,
            "{language}: every line of the box scrolls with it"
        );
        assert!(
            world.comes_to_rest(),
            "{language}: nothing is drawn after the wheel stops"
        );
        let top = drawn(&world, starts).rect[1];
        wheel(&mut world, over, 0.0, -40.0);
        assert!(
            top - drawn(&world, starts).rect[1] > 20.0,
            "{language}: an up and down wheel scrolls the document"
        );
        assert!((rest - text(&world) - 120.0).abs() < 1.0);
        wheel(&mut world, over, 0.0, 40.0);
        wheel(&mut world, over, 5000.0, 0.0);
        assert!(
            (rest - text(&world)).abs() < 1.0,
            "{language}: the box stops at its start"
        );

        let at = box_of(&world, starts);
        world.gesture(|d| d.click_at((at[0] + 40.0, at[1] + at[3] / 2.0)));
        world.gesture(|d| d.press("end"));
        world.settle();
        assert!(
            text(&world) < rest - 100.0,
            "{language}: the box follows the caret to the end"
        );
        assert_caret_shows(&world, "at the end of the line");
        world.gesture(|d| d.type_text("wider"));
        world.settle();
        assert_caret_shows(&world, "after typing at the end");
        let typed = format!("{long}wider");
        assert!(editor_text(&world, TILE).contains(&typed) || shows_line(&world, &typed));

        world.gesture(|d| {
            d.press("down");
            d.press("up");
        });
        world.settle();
        assert_caret_shows(&world, "after passing through a shorter line");
        world.gesture(|d| d.type_text("!"));
        world.settle();
        assert!(
            shows_line(&world, &format!("{typed}!")),
            "{language}: the caret keeps its column through a shorter line"
        );
        world.gesture(|d| d.press("home"));
        world.settle();
        assert!(
            (rest - text(&world)).abs() < 1.0,
            "{language}: Home shows the start again"
        );

        let bar = sideways_bar(&world);
        world.gesture(|d| {
            d.drag_from(
                (bar[0] + 10.0, bar[1] + bar[3] / 2.0),
                (bar[0] + 110.0, bar[1] + bar[3] / 2.0),
            )
        });
        world.settle();
        assert!(
            text(&world) < rest - 100.0,
            "{language}: the bar scrolls the box"
        );
        world.gesture(|d| d.release((bar[0] + 110.0, bar[1])));

        let at = box_of(&world, starts);
        let y = at[1] + at[3] / 2.0;
        let before = text(&world);
        world.gesture(|d| d.drag_from((at[0] + 40.0, y), (at[0] + at[2] + 60.0, y)));
        world.settle();
        assert!(
            text(&world) < before - 20.0,
            "{language}: a selection past the edge scrolls the box"
        );
        assert_caret_shows(&world, "at the end of a selection past the edge");
        let held = text(&world);
        world.advance(Duration::from_millis(300));
        assert!(
            text(&world) < held - 20.0,
            "{language}: a selection held past the edge goes on"
        );
        world.gesture(|d| d.release((at[0] + at[2] + 60.0, y)));
    }
}

#[test]
fn a_long_link_name_or_property_breaks_inside_the_column_while_editing() {
    let long = "a".repeat(300);
    for (source, starts) in [
        (
            format!("See https://example.com/{long} here.\n"),
            "See https",
        ),
        (format!("Run `{long}` here.\n"), "Run "),
        (format!("- [ ] {long}\n"), "aaa"),
        (format!("> {long}\n"), "aaa"),
        (format!("| a | b |\n|---|---|\n| {long} | x |\n"), "| aaa"),
        (format!("---\nname: {long}\n---\n\nBody.\n"), "name: "),
    ] {
        let mut world = open(&source);
        world.gesture(|d| {
            d.click(Target::key(TILE));
            d.press("mod+a");
        });
        world.settle();
        if starts.starts_with('|') {
            world.gesture(|d| {
                d.press("mod+f");
                d.type_text("aaaa");
            });
            world.settle();
        }
        let page = keyed(&world, &format!("{TILE}.page")).rect;
        let line = drawn(&world, starts);
        let size = line.text_size.expect("a drawn line");
        assert!(
            line.rect[0] + size[0] <= page[0] + page[2] + 0.5,
            "{starts:?} stays in its column: {size:?} at {:?} in {page:?}",
            line.rect
        );
        assert!(size[1] > 30.0, "{starts:?} goes on below: {size:?}");
    }
}
