use attn_protocol::SeedContinuation;
use attn_testkit::{Target, World};

use super::*;

fn pressed(world: &World, key: &str) -> bool {
    world
        .screen()
        .get(Target::key(key))
        .states
        .iter()
        .any(|s| s == "checked")
}

fn bounds(world: &World, key: &str) -> [f32; 4] {
    world
        .runtime()
        .presented(key)
        .unwrap_or_else(|| panic!("{key} is on screen"))
        .0
}

#[test]
fn the_title_bar_garden_button_reads_pressed_while_the_garden_shows() {
    let mut world = World::start(daemon(vec![seed("s-aaa111", "some work")], Vec::new()));
    assert!(!pressed(&world, "titlebar.garden"));

    click(&mut world, "Show the garden");
    assert!(pressed(&world, "titlebar.garden"));

    click(&mut world, "Hide the garden");
    assert!(!pressed(&world, "titlebar.garden"));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn the_empty_garden_says_all_of_its_sentence_inside_the_dock() {
    let world = open_garden(Vec::new());

    let [frame_x, _, frame_w, _] = bounds(&world, "drawer");
    let [x, _, w, h] = bounds(&world, "garden.empty");
    assert!(
        x + w <= frame_x + frame_w,
        "the sentence ends at {} past the dock's edge at {}",
        x + w,
        frame_x + frame_w
    );
    let [_, _, _, line] = bounds(&world, "garden.trail.here");
    assert!(
        h > line * 1.5,
        "the sentence wraps: {h} tall, a line is {line}"
    );
    assert!(world.runtime_is_at_rest());
}

#[test]
fn the_expanded_garden_lays_its_root_out_as_one_area_until_a_seed_is_walked_to() {
    let mut world = open_garden_sized(
        daemon(
            vec![
                plot("s-crown1", "a plot", ""),
                part_of("s-crown1", "s-leaf11", "a leaf"),
            ],
            Vec::new(),
        ),
        TWO_COLUMNS,
    );
    click(&mut world, "Expand the garden");

    let [_, _, columns, _] = bounds(&world, "garden.columns");
    let [_, _, root, _] = bounds(&world, "garden.column.0");
    assert_eq!(root, columns);

    open_row(&mut world, "a plot");
    let [_, _, root, _] = bounds(&world, "garden.column.0");
    assert!(
        root < columns / 2.0,
        "the walked root is a column: {root} of {columns}"
    );
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_seeds_short_title_keeps_one_line_beside_its_actions_in_the_dock() {
    let mut world = open_garden(vec![seed("s-aaa111", "Measure row heights")]);
    open_row(&mut world, "Measure row heights");

    let [_, title_y, _, title_h] = bounds(&world, "garden.head.title");
    let [_, tile_y, _, _] = bounds(&world, "garden.open-tile");
    assert!(title_h < 30.0, "the title wraps: {title_h} tall");
    assert!(
        (tile_y - title_y).abs() < 6.0,
        "Open as tile sits beside the title"
    );
    assert!(world.runtime_is_at_rest());
}

#[test]
fn every_action_beside_a_long_title_stays_inside_the_docked_page() {
    let title = "Move the cache store to the new region before the quarter closes";
    let seed = with(seed("s-aaa111", title), |s| {
        s.status = "growing".into();
        s.continuation = Some(SeedContinuation {
            agent: "claude".into(),
            cwd: "/tmp/placed".into(),
            resume_available: true,
            directory_state: "present".into(),
            ..SeedContinuation::default()
        });
    });
    let chief = Session {
        chief_of_staff: Some(true),
        ..session("chief1", "Chief")
    };
    let mut world = open_garden_with(daemon(vec![seed], vec![chief]));
    open_row(&mut world, title);

    let [page_x, _, page_w, _] = bounds(&world, "garden.page");
    for key in [
        "garden.open-tile",
        "garden.resume",
        "garden.handover.open",
        "garden.chief.open",
    ] {
        let [x, _, w, _] = bounds(&world, key);
        assert!(
            x >= page_x && x + w <= page_x + page_w,
            "{key} spans {x}..{} outside the page {page_x}..{}",
            x + w,
            page_x + page_w
        );
    }
    let [_, _, title_w, _] = bounds(&world, "garden.head.title");
    assert!(title_w >= 160.0, "the title keeps room to read: {title_w}");
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_related_seeds_state_stays_inside_the_docked_page_beside_a_long_title() {
    let plot_title = "Move every reading surface onto blocks so the garden, the review reader and the markdown reader share one system";
    let plot = with(plot("s-plot01", plot_title, ""), |s| {
        s.status = "growing".into()
    });
    let child = part_of("s-plot01", "s-part01", "One part");
    let mut world = open_garden(vec![plot, child]);
    open_row(&mut world, plot_title);
    open_row(&mut world, "One part");

    let [page_x, _, page_w, _] = bounds(&world, "garden.page");
    let screen = world.screen();
    let shown: Vec<_> = screen
        .descendants(Target::key("garden.page"))
        .into_iter()
        .filter(|n| n.role == "label")
        .filter_map(|n| n.name)
        .collect();
    assert!(shown.iter().any(|n| n == "growing"), "{shown:?}");
    for name in shown {
        let [x, _, w, _] = screen
            .bounds(Target::role("label").name(&name))
            .expect("a label on screen");
        assert!(
            x >= page_x - 0.5 && x + w <= page_x + page_w + 0.5,
            "{name} spans {x}..{} outside the page {page_x}..{}",
            x + w,
            page_x + page_w
        );
    }
}

#[test]
fn a_docked_rows_long_title_wraps_whole_and_the_next_row_starts_under_it() {
    const LONG: &str = "Catppuccin for attn-build-and-release-platform-本番の権限を移行する作業ツリー-tokyo-region-primary";
    let seeds = vec![
        seed("s-long01", LONG),
        seed("s-long02", &format!("Catppuccin color schemes-{LONG}")),
        seed("s-short1", "short"),
    ];
    let mut world = World::start_sized(daemon(seeds, Vec::new()), (1118.0, 800.0));
    click(&mut world, "Show the garden");
    assert_eq!(shown(&world), "dock");
    let one_line = bounds(&world, "garden.row.s-short1.title")[3];
    let dock = bounds(&world, "garden.body")[2];
    assert!(dock <= 381.0, "the dock is {dock} wide");
    let ids = ["s-long01", "s-long02", "s-short1"];
    for pair in ids.windows(2) {
        let row = bounds(&world, &format!("garden.row.{}", pair[0]));
        let title = bounds(&world, &format!("garden.row.{}.title", pair[0]));
        let next = bounds(&world, &format!("garden.row.{}", pair[1]));
        assert!(
            title[3] >= 2.0 * one_line - 0.5,
            "{}'s title stands {} tall, one line of {one_line}",
            pair[0],
            title[3]
        );
        assert!(
            title[1] >= row[1] - 0.5 && title[1] + title[3] <= row[1] + row[3] + 0.5,
            "{}'s title {title:?} runs out of its row {row:?}",
            pair[0]
        );
        assert!(
            next[1] >= row[1] + row[3] - 0.5,
            "{} at {next:?} starts inside {} at {row:?}",
            pair[1],
            pair[0]
        );
    }
    assert!(world.runtime_is_at_rest());
}
