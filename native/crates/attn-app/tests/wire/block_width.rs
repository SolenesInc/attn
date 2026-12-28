use std::time::Duration;

use attn_protocol::SettingsUpdatedMessage;
use attn_testkit::World;
use attn_testkit::tree::{pane, row};

use super::{asks, chat_pictures, garden, notebook};

const PARAGRAPH: &str = "A lantern keeps its light behind glass, so the wind that puts out a candle leaves it burning. People carried them along the harbour at night and hung them by the door for whoever came home last, and in the morning somebody walked the whole quay again to put every one of them out before the boats left.";

pub(super) fn choose(world: &mut World, blocks: &str) {
    world.daemon.emit(SettingsUpdatedMessage {
        settings: Some(
            [
                ("document_block_width".to_owned(), blocks.to_owned()),
                (
                    "notebook.root.effective".to_owned(),
                    notebook::NOTEBOOK.to_owned(),
                ),
            ]
            .into(),
        ),
        ..SettingsUpdatedMessage::new()
    });
    world.settle();
    world.settle();
}

/// The box of the widest element whose text starts with `words`.
#[track_caller]
fn starting(world: &World, words: &str) -> [f32; 4] {
    world
        .runtime()
        .elements()
        .into_iter()
        .filter(|e| e.text.as_deref().is_some_and(|t| t.starts_with(words)))
        .map(|e| e.rect)
        .max_by(|a, b| a[2].total_cmp(&b[2]))
        .unwrap_or_else(|| panic!("{words} is drawn:\n{}", world.screen()))
}

#[track_caller]
fn paragraph(world: &World) -> [f32; 4] {
    starting(world, "A lantern keeps")
}

#[track_caller]
fn keyed(world: &World, key: &str) -> [f32; 4] {
    world
        .runtime()
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("{key} is drawn:\n{}", world.screen()))
        .rect
}

const TEXT: f32 = 560.0;
/// The width of the wide blocks, and how wide they then run in a tile wider than that.
const HELD: [(&str, f32); 7] = [
    ("narrow", 800.0),
    ("medium", 1200.0),
    ("wide", 1600.0),
    ("1000", 1000.0),
    ("320", TEXT),
    ("full", f32::INFINITY),
    ("", f32::INFINITY),
];
const DOT: (u32, u32) = (40, 30);

pub(super) fn every_kind() -> String {
    let cell = "keeps the wind out and the light in ".repeat(12);
    let long = "lantern ".repeat(400);
    let nodes: String = (0..40)
        .map(|n| format!("  N{n} --> N{}\n", n + 1))
        .collect();
    format!(
        "# Lanterns\n\n{PARAGRAPH}\n\n| Part | What it does |\n|---|---|\n| Glass | {cell} |\n\n```mermaid\nflowchart LR\n{nodes}```\n\n```text\n{long}\n```\n\n![Harbour](shots/harbour.png)\n\n![Dot](shots/dot.png)\n\nLast.\n"
    )
}

pub(super) fn serve_pictures(world: &World) {
    world.daemon.on_file_open(|at| {
        Ok(match at.to_string().contains("dot.png") {
            true => chat_pictures::png(DOT.0, DOT.1),
            false => chat_pictures::png(5000, 40),
        })
    });
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Pictures {
    Shown,
    None,
}

pub(super) fn role(world: &World, role: &str, label: Option<&str>) -> [f32; 4] {
    world
        .runtime()
        .elements()
        .into_iter()
        .filter(|e| e.role == role && (label.is_none() || e.label.as_deref() == label))
        .map(|e| e.rect)
        .max_by(|a, b| a[2].total_cmp(&b[2]))
        .unwrap_or_else(|| panic!("{role} {label:?} is drawn:\n{}", world.screen()))
}

/// The box of each block that is wider than the text once it has the room.
pub(super) fn wide_blocks(world: &World, pictures: Pictures) -> Vec<(&'static str, [f32; 4])> {
    let mut blocks = vec![
        ("table", role(world, "table", None)),
        ("diagram", role(world, "figure", None)),
        ("code", role(world, "code", None)),
    ];
    if pictures == Pictures::Shown {
        blocks.push(("picture", role(world, "image", Some("Harbour"))));
    }
    blocks
}

fn middle(rect: [f32; 4]) -> f32 {
    rect[0] + rect[2] / 2.0
}

/// Walks through the widths of the wide blocks while the text keeps its own: each kind takes the
/// width, up to the `room` its document has, in the middle of the text.
#[track_caller]
fn assert_every_block_width(world: &mut World, room: f32, pictures: Pictures, place: &str) {
    for (held, widest) in HELD {
        choose(world, held);
        let words = paragraph(world);
        let line = TEXT.min(room);
        assert!(
            (words[2] - line).abs() < 1.0,
            "{place} at {held:?}: the text runs {} of {line}",
            words[2]
        );
        let widest = widest.min(room);
        for (kind, rect) in wide_blocks(world, pictures) {
            assert!(
                (rect[2] - widest).abs() < 3.0,
                "{place} at {held:?}: the {kind} runs {} of {widest}",
                rect[2]
            );
            assert!(
                (middle(rect) - middle(words)).abs() < 1.5,
                "{place} at {held:?}: the {kind} stands in the middle of the text: {rect:?} {words:?}"
            );
        }
        if pictures == Pictures::Shown {
            let dot = role(world, "image", Some("Dot"));
            assert_eq!([dot[2], dot[3]], [DOT.0 as f32, DOT.1 as f32], "{place}");
        }
    }
}

fn pictured_note(size: (f32, f32), source: &str) -> World {
    let disk = notebook::Disk::with(&[("knowledge/long.md", source)]);
    let mut world = notebook::start_with(&disk, Some(row(vec![pane("a")])));
    serve_pictures(&world);
    world.resize(size);
    let note = notebook::editor_tile("n", "knowledge/long.md");
    notebook::arrange(&mut world, row(vec![note]), 2);
    choose(&mut world, "");
    world.advance(Duration::from_millis(200));
    world.settle();
    world
}

#[test]
fn the_wide_blocks_of_a_note_run_as_wide_as_their_setting_says_and_never_narrower_than_its_text() {
    for size in [(3000.0, 6000.0), (620.0, 6000.0)] {
        let mut world = pictured_note(size, &every_kind());
        let room = keyed(&world, "notebook.tile.n.editor.page")[2];
        assert_every_block_width(&mut world, room, Pictures::Shown, "a read note");

        let at = paragraph(&world);
        world.gesture(|d| d.click_at((at[0] + 40.0, at[1] + 10.0)));
        world.settle();
        assert_every_block_width(&mut world, room, Pictures::Shown, "an edited note");
        world.advance(Duration::from_secs(1));
        assert!(world.comes_to_rest());
    }
}

#[test]
fn a_small_picture_stands_in_the_middle_of_the_text_only_while_the_wide_blocks_are_held() {
    let mut world = pictured_note((3000.0, 2400.0), &every_kind());
    choose(&mut world, "medium");
    let dot = role(&world, "image", Some("Dot"));
    assert!((middle(dot) - middle(paragraph(&world))).abs() < 1.5);

    let mut world = pictured_note((1100.0, 6000.0), &every_kind());
    let full = role(&world, "image", Some("Dot"));
    choose(&mut world, "medium");
    assert_eq!(role(&world, "image", Some("Dot")), full, "a narrower tile");
}

#[test]
fn an_open_table_grid_and_an_open_code_block_follow_the_width_of_the_wide_blocks() {
    let mut world = pictured_note((3000.0, 2400.0), &every_kind());
    choose(&mut world, "medium");
    let grid = |world: &World| {
        let cells: Vec<[f32; 4]> = (world.runtime().elements().into_iter())
            .filter(|e| e.key.as_deref().is_some_and(|k| k.contains(".table.")))
            .map(|e| e.rect)
            .collect();
        let left = cells.iter().map(|r| r[0]).fold(f32::INFINITY, f32::min);
        let right = cells.iter().map(|r| r[0] + r[2]).fold(0.0, f32::max);
        [left, 0.0, right - left, 0.0]
    };
    let table = role(&world, "table", None);
    world.gesture(|d| d.click_at((table[0] + 60.0, table[1] + table[3] - 10.0)));
    world.settle();
    for (held, widest) in [("medium", 1200.0), ("narrow", 800.0), ("wide", 1600.0)] {
        choose(&mut world, held);
        let (cells, words) = (grid(&world), paragraph(&world));
        assert!(
            cells[2] <= widest + 1.0 && cells[2] > widest - 60.0,
            "the grid runs {} of {widest}",
            cells[2]
        );
        assert!((cells[0] - (middle(words) - widest / 2.0)).abs() < 30.0);
    }

    let long = "lantern ".repeat(400);
    let source = format!("# Lanterns\n\n{PARAGRAPH}\n\n```text\n{long}\n```\n");
    let mut world = pictured_note((3000.0, 1200.0), &source);
    choose(&mut world, "medium");
    let code = role(&world, "code", None);
    world.gesture(|d| d.click_at((code[0] + 200.0, code[1] + 20.0)));
    world.settle();
    world.gesture(|d| d.press(if super::mac() { "mod+right" } else { "end" }));
    world.settle();
    for (held, widest) in [("medium", 1200.0), ("narrow", 800.0)] {
        choose(&mut world, held);
        let caret = keyed(&world, "notebook.tile.n.editor.caret")[0];
        let left = middle(paragraph(&world)) - widest / 2.0;
        assert!(
            caret > left && caret < left + widest,
            "the caret shows at {held}: {caret} from {left}"
        );
    }
}

#[test]
fn a_seed_and_an_ask_hold_their_wide_blocks_to_the_setting() {
    let mut world = garden::linking(every_kind());
    world.resize((5000.0, 2400.0));
    world.settle();
    choose(&mut world, "");
    let room = role(&world, "code", None)[2];
    assert!(room > 1700.0, "the tile is wide enough to tell: {room}");
    assert_every_block_width(&mut world, room, Pictures::None, "a seed");

    let mut asked = asks::ask(
        "ask-lantern",
        "s-api",
        "Lanterns",
        3,
        vec![asks::prose(&every_kind())],
    );
    asked.base_dir = "/tmp/api".into();
    let mut world = asks::start(vec![asked], vec![asks::api_working()]);
    serve_pictures(&world);
    world.resize((3400.0, 2400.0));
    asks::open_sheet(&mut world);
    world.settle();
    for (held, widest) in [("medium", 1200.0), ("narrow", 800.0), ("320", 620.0)] {
        choose(&mut world, held);
        for (kind, rect) in wide_blocks(&world, Pictures::Shown) {
            assert!(
                (rect[2] - widest).abs() < 1.5,
                "an ask at {held}: the {kind} runs {} of {widest}",
                rect[2]
            );
        }
    }
}

#[test]
fn the_toolbar_of_a_selection_in_a_seed_stays_by_its_words_when_the_wide_blocks_are_held() {
    let mut world = garden::linking(every_kind());
    world.resize((5000.0, 2400.0));
    world.settle();
    let mut from_words = Vec::new();
    for held in ["full", "narrow"] {
        choose(&mut world, held);
        let [x, y, ..] = paragraph(&world);
        world.gesture(|d| {
            d.drag_from((x + 2.0, y + 8.0), (x + 200.0, y + 8.0));
            d.release((x + 200.0, y + 8.0));
        });
        world.settle();
        world.settle();
        let toolbar = keyed(&world, "tile.t.document.toolbar");
        from_words.push(toolbar[0] - x);
    }
    assert!(
        (from_words[0] - from_words[1]).abs() < 2.0,
        "the toolbar stands by the words: {from_words:?}"
    );
}

#[test]
fn changing_the_width_of_the_wide_blocks_keeps_the_line_at_the_top_of_a_note() {
    const SCROLL: &str = "notebook.tile.n.scroll";
    let source: String = (0..12)
        .map(|n| format!("Paragraph {n} of a long note.\n\n{}\n\n", every_kind()))
        .collect();
    let mut world = pictured_note((2600.0, 900.0), &source);
    world.gesture(|d| {
        d.update(|_, tx| {
            tx.instant();
            tx.scroll_to_y(SCROLL, 3000.0);
        })
    });
    world.settle();
    let top = keyed(&world, SCROLL)[1];
    let first = |world: &World| {
        (world.runtime().elements().into_iter())
            .filter(|e| {
                (e.key.as_deref()).is_some_and(|k| {
                    k.strip_prefix("notebook.tile.n.editor.line.")
                        .is_some_and(|id| id.parse::<u64>().is_ok())
                })
            })
            .filter(|e| e.rect[3] > 1.0 && e.rect[1] + e.rect[3] > top + 0.5)
            .min_by(|a, b| a.rect[1].total_cmp(&b.rect[1]))
            .map(|e| (e.key.unwrap(), e.rect[1] - top))
            .unwrap()
    };
    let (line, was) = first(&world);
    for held in ["narrow", "wide", "700", "full"] {
        choose(&mut world, held);
        world.advance(Duration::from_secs(1));
        world.settle();
        let (now, at) = first(&world);
        assert_eq!(now, line, "{held}: {at}");
        assert!((at - was).abs() < 1.0, "{held}: {was} then {at}");
    }
}

/// Scrolls `view` to a paragraph far down and holds it there through every width.
#[track_caller]
pub(super) fn assert_the_place_is_kept(world: &mut World, view: &'static str) {
    choose(world, "full");
    let at = |world: &World| starting(world, "Paragraph 6 of")[1] - keyed(world, view)[1];
    let down = at(world) - 5.0;
    world.gesture(|d| {
        d.update(move |_, tx| {
            tx.instant();
            tx.scroll_to_y(view, down);
        })
    });
    world.settle();
    let was = at(world);
    assert!((0.0..40.0).contains(&was), "it starts at the top: {was}");
    for held in ["narrow", "900", "full"] {
        choose(world, held);
        world.advance(Duration::from_secs(1));
        world.settle();
        let now = at(world);
        assert!(
            (now - was).abs() < 3.0,
            "{view} at {held}: {was} then {now}"
        );
    }
}

pub(super) fn long_document() -> String {
    (0..12)
        .map(|n| format!("Paragraph {n} of a long one.\n\n{}\n\n", every_kind()))
        .collect()
}

#[test]
fn changing_the_width_of_the_wide_blocks_keeps_the_place_in_a_seed() {
    let mut world = garden::linking(long_document());
    world.resize((5000.0, 900.0));
    world.settle();
    assert_the_place_is_kept(&mut world, "seed-tile.t.viewport");
}
