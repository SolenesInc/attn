use attn_protocol::SettingsUpdatedMessage;
use attn_testkit::{Target, World};

use super::{asks, garden, notebook};

const PARAGRAPH: &str = "A lantern keeps its light behind glass, so the wind that puts out a candle leaves it burning. People carried them along the harbour at night and hung them by the door for whoever came home last, and in the morning somebody walked the whole quay again to put every one of them out before the boats left.";
const TABLE: &str = "| Part | What it does |\n|---|---|\n| Glass | Keeps the wind out |\n";
const STEPS: [(&str, f32); 6] = [
    ("narrow", 440.0),
    ("wide", 760.0),
    ("900", 900.0),
    ("full", f32::INFINITY),
    ("default", 560.0),
    ("", 560.0),
];

pub(super) fn choose(world: &mut World, width: &str) {
    world.daemon.emit(SettingsUpdatedMessage {
        settings: Some(
            [
                ("document_width".to_owned(), width.to_owned()),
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

/// Walks through every width: the paragraph takes it, up to the `room` its document has.
#[track_caller]
fn assert_every_width(world: &mut World, room: impl Fn(&World) -> f32, place: &str) {
    for (width, line) in STEPS {
        choose(world, width);
        let (took, widest) = (paragraph(world)[2], line.min(room(world)));
        assert!(
            (took - widest).abs() < 1.0,
            "{place} at {width:?}: lines run {took} of {widest}"
        );
    }
}

fn note(size: (f32, f32)) -> World {
    let mut world = notebook::long_note(&format!("# Lanterns\n\n{PARAGRAPH}\n\n{TABLE}\nLast.\n"));
    world.resize(size);
    world.settle();
    world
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

#[test]
fn a_note_runs_as_wide_as_the_setting_says_while_read_and_while_edited_and_no_wider_than_its_tile()
{
    for size in [(1900.0, 900.0), (620.0, 900.0)] {
        let mut world = note(size);
        let page = |world: &World| keyed(world, "notebook.tile.n.editor.page")[2];
        assert_every_width(&mut world, page, "a read note");

        let at = paragraph(&world);
        world.gesture(|d| d.click_at((at[0] + 40.0, at[1] + 10.0)));
        world.settle();
        let edited = |world: &World| world.screen().focused().and_then(|n| n.key);
        assert_eq!(edited(&world).as_deref(), Some("notebook.tile.n.editor"));
        assert_every_width(&mut world, page, "an edited note");
        assert_eq!(edited(&world).as_deref(), Some("notebook.tile.n.editor"));
        assert!(world.comes_to_rest());
    }
}

#[test]
fn a_narrower_width_keeps_the_caret_of_a_long_diagram_line_in_sight() {
    let long = "lantern ".repeat(60);
    let mut world = notebook::long_note(&format!(
        "# Lanterns\n\n```mermaid\n%% {long}\nflowchart LR\n  A --> B\n```\n"
    ));
    world.gesture(|d| d.click(Target::role("figure").name("Diagram")));
    world.settle();
    world.gesture(|d| d.press(if super::mac() { "mod+right" } else { "end" }));
    world.settle();
    for width in ["full", "narrow"] {
        choose(&mut world, width);
        let caret = keyed(&world, "notebook.tile.n.editor.caret")[0];
        let column = keyed(&world, "notebook.tile.n.editor.rows");
        assert!(
            caret > column[0] && caret < column[0] + column[2],
            "the caret shows at {width}: {caret} in {column:?}"
        );
    }
}

#[test]
fn a_seed_runs_as_wide_as_the_setting_says() {
    let mut world = garden::linking(format!("{PARAGRAPH}\n\n{TABLE}"));
    world.resize((3200.0, 900.0));
    world.settle();
    choose(&mut world, "full");
    let card = paragraph(&world)[2];
    assert!(card > 1300.0, "the tile is wide enough to tell: {card}");
    assert_every_width(&mut world, |_| card, "a seed");
}

#[test]
fn an_ask_runs_as_wide_as_the_setting_says_with_its_answers_under_it() {
    let mut world = asks::start(
        vec![asks::ask(
            "ask-lantern",
            "s-api",
            "Lanterns",
            3,
            vec![
                asks::prose(PARAGRAPH),
                asks::question("q1", "one", "Light them?", &["Yes", "No"]),
            ],
        )],
        vec![asks::api_working()],
    );
    world.resize((1900.0, 900.0));
    asks::open_sheet(&mut world);
    world.settle();
    let answer = |world: &World| starting(world, "Yes")[0];
    let mut lines = Vec::new();
    for (width, line) in STEPS {
        choose(&mut world, width);
        let [left, _, took, tall] = paragraph(&world);
        assert!(
            took >= line.min(1500.0) - 1.0 && took <= line.max(620.0) + 1.0,
            "an ask at {width:?} runs {took}"
        );
        assert!(
            answer(&world) >= left - 1.0 && answer(&world) < left + 60.0,
            "the answers stand under the text at {width:?}"
        );
        lines.push(tall);
    }
    let [narrow, wide, _, full, default, unset] = lines[..] else {
        panic!("one height a step: {lines:?}")
    };
    assert!(
        narrow > default && default > wide && wide > full,
        "{lines:?}"
    );
    assert!((default - unset).abs() < 0.5);
}
