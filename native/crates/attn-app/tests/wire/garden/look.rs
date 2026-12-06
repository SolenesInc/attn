use attn_protocol::SeedContinuation;
use attn_testkit::World;

use super::*;

fn bounds(world: &World, key: &str) -> [f32; 4] {
    world
        .runtime()
        .presented(key)
        .unwrap_or_else(|| panic!("{key} is on screen"))
        .0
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
