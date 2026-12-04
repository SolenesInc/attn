//! Every surface that reads markdown holds it to one rule: its paragraphs stay within the
//! surface's measure, centred on its column, while its tables, pictures and diagrams reach the
//! column's edges, at the top level and inside a list. A surface added here, or a change to how one sets
//! its widths, meets the rule through `attn_ui::system::laid_out`.

use std::collections::BTreeMap;

use attn_protocol::{
    ActorView, Ask, AskReference, Desktop, DesktopPane, InitialStateMessage, Profile, Seed,
    SeedArtifact, SeedArtifactTargetResult, SeedArtifactTargetResultMessage, SeedDocument,
    SeedDocumentGetResultMessage, Session, TileAssetReadResultMessage,
    TileDocumentReadResultMessage,
};
use attn_testkit::tree::{pane, row};
use attn_testkit::{Daemon, Request, Target, World, message};
use base64::Engine;
use rune::ElementInfo;
use serde_json::{Value, json};

use super::asks::{api_working, ask, click, open_sheet, prose, start, start_on};
use super::queue::one_desktop;

const WINDOW: (f32, f32) = (2560.0, 1440.0);
const PROFILE: &str = "work";
/// The column the Garden's seed page reads in, which its head, its sections and its plan's prose
/// keep to: its 760 pt page less the page's 32 pt sides.
const GARDEN_PAGE: f32 = 696.0;
const DESKTOP: &str = "work/desktop_1";
const WIDE_STRIP: &[u8] = include_bytes!("../fixtures/wide-strip.png");
/// How wide `WIDE_STRIP`'s own pixels run: the most a picture of it can hold.
const WIDE_STRIP_PIXELS: f32 = 3200.0;

const PARAGRAPH: &str = "Prose keeps to the measure of its surface so a line stays easy to follow from its end back to the start of the next one, however wide the room around it grows, while what is wide by nature runs on.";
const ITEM: &str = "An item reads as prose does, so it wraps at the measure like any paragraph of the document, however wide the column around it grows, and then some more words.";
const QUOTE: &str = "A quote reads as prose does too, so it wraps at the measure like any paragraph of the document, however wide the column around it grows, and more words.";
/// The measure the asks sheet reads an ask at.
const ASK_MEASURE: f32 = 620.0;
const ROW: &str = "| Placement in the document | Before the change landed | After the change landed | Points across the column | Window size it was read at | Keymap in use | Notes on what it showed |";

/// The document every surface reads: a paragraph, then a wide picture, table and diagram,
/// then each of them again inside a list item, then a picture in a quote, its pictures all
/// `wide.png`.
fn fixture() -> String {
    let table = format!("{ROW}\n|---|---|---|---|---|---|---|\n{ROW}\n");
    let nested = table
        .lines()
        .map(|l| format!("  {l}\n"))
        .collect::<String>();
    let diagram = "flowchart LR\n  A[Read the brief] --> B[Find the owner] --> C[Move the call sites] --> D[Ban the setters] --> E[Hold every surface] --> F[Land it] --> G[Report it]";
    let nested_diagram = diagram
        .lines()
        .map(|l| format!("  {l}\n"))
        .collect::<String>();
    format!(
        "# Wide blocks\n\n{PARAGRAPH}\n\n![top picture](wide.png)\n\n{table}\n```mermaid\n{diagram}\n```\n\n- {ITEM}\n\n  ![listed picture](wide.png)\n\n{nested}\n  ```mermaid\n{nested_diagram}  ```\n\n> {QUOTE}\n>\n> ![quoted picture](wide.png)\n"
    )
}

/// A surface that reads markdown: how to open the fixture on it, the key of the element its
/// reading lays out in, the widest its prose runs, and the part of its page around the reading
/// that keeps to that measure too, where the page reads at one.
struct Surface {
    name: &'static str,
    open: fn() -> World,
    column: &'static str,
    measure: f32,
    page: Option<&'static str>,
}

macro_rules! surfaces {
    ($($test:ident { open: $open:expr, column: $column:expr, measure: $measure:expr $(, page: $page:expr)? $(,)? })*) => {
        $(
            #[test]
            fn $test() {
                holds_to_the_rule(Surface {
                    name: stringify!($test),
                    open: $open,
                    column: $column,
                    measure: $measure,
                    page: None $(.or(Some($page)))?,
                });
            }
        )*
    };
}

surfaces! {
    in_a_document_tile {
        open: document_tile,
        column: "tile.m.document.md",
        measure: attn_ui::blocks::DOCUMENT,
    }
    in_a_seed_tile {
        open: seed_tile,
        column: "tile.t.document.md",
        measure: attn_ui::blocks::DOCUMENT,
    }
    in_the_asks_panels_document {
        open: asks_panel_document,
        column: "asks.panel.reading",
        measure: attn_ui::blocks::DOCUMENT,
    }
    on_the_garden_seed_page {
        open: garden_seed_page,
        column: "garden.plan.s-wide1",
        measure: GARDEN_PAGE,
        page: "garden.log",
    }
    in_the_asks_panels_seed_page {
        open: asks_panel_seed_page,
        column: "asks.panel.seed.plan.s-wide1",
        measure: attn_ui::blocks::DOCUMENT,
    }
    in_an_ask {
        open: ask_prose,
        column: "asks.reading.column",
        measure: ASK_MEASURE,
    }
    in_a_questions_context {
        open: question_context,
        column: "asks.reading.column",
        measure: ASK_MEASURE,
    }
    in_an_ask_beside_its_panel {
        open: ask_beside_panel,
        column: "asks.reading.column",
        measure: ASK_MEASURE,
    }
}

/// Six steps a little wider than the document tile's column at 2560 points: they shrink below
/// the share a diagram reads at fitted, but not so far that they turn top-down.
const LARGE_ACROSS: &str = "flowchart LR\n  A[Step number 0 of itx] --> B[Step number 1 of itx] --> C[Step number 2 of itx] --> D[Step number 3 of itx] --> E[Step number 4 of itx] --> G[Step number 5 of itx]";

#[test]
fn focus_diagram_opens_a_diagram_laid_out_for_the_room_its_card_was() {
    let mut world = document_tile_with(format!("```mermaid\n{LARGE_ACROSS}\n```\n"));
    let elements = world.runtime().elements();
    let [(card, across)] = diagrams(&elements)[..] else {
        panic!("one diagram draws");
    };
    assert!(
        across,
        "the steps keep left to right in the column, {card:?}; retune LARGE_ACROSS if the column or the diagram's type moved"
    );
    assert!(
        world
            .screen()
            .find(Target::role("button").name("Focus diagram"))
            .is_some(),
        "the steps are too wide to read fitted, so the card offers to focus them"
    );

    world.gesture(|app| app.click(Target::role("button").name("Focus diagram")));
    world.settle();
    let elements = world.runtime().elements();
    let drawing = rect(&elements, |e| {
        e.key.as_deref() == Some("diagram-preview.drawing")
    })
    .expect("the diagram opens over the window");
    let [(_, _), (_, focused_across)] = diagrams(&elements)[..] else {
        panic!("the card and the focused diagram draw");
    };
    assert!(
        focused_across && (drawing[2] - card[2]).abs() < 1.0,
        "focused, the steps keep the card's left to right at its natural size {card:?}: {drawing:?}"
    );
}

fn holds_to_the_rule(surface: Surface) {
    let world = (surface.open)();
    let elements = world.runtime().elements();
    let column = rect(&elements, |e| e.key.as_deref() == Some(surface.column))
        .unwrap_or_else(|| panic!("{}: nothing keyed {}", surface.name, surface.column));
    let name = surface.name;
    let middle = |r: [f32; 4]| r[0] + r[2] / 2.0;
    let right = |r: [f32; 4]| r[0] + r[2];
    let near = |a: f32, b: f32| (a - b).abs() <= 1.0;

    let paragraph = text(&elements, PARAGRAPH, name);
    assert!(
        paragraph[2] <= surface.measure + 0.5,
        "{name}: the paragraph runs {} across, past the measure {}",
        paragraph[2],
        surface.measure
    );
    assert!(
        near(middle(paragraph), middle(column)),
        "{name}: the paragraph {paragraph:?} is centred on the column {column:?}"
    );
    if let Some(key) = surface.page {
        let part = rect(&elements, |e| e.key.as_deref() == Some(key))
            .unwrap_or_else(|| panic!("{name}: nothing keyed {key}"));
        assert!(
            near(part[2], surface.measure) && near(middle(part), middle(column)),
            "{name}: {key} {part:?} keeps to the measure {}, centred on the column {column:?}",
            surface.measure
        );
    }
    for (what, words) in [("list item", ITEM), ("quote", QUOTE)] {
        let line = text(&elements, words, name);
        assert!(
            line[2] <= surface.measure + 0.5,
            "{name}: the {what} runs {} across, past the measure",
            line[2]
        );
    }

    let tables: Vec<[f32; 4]> = (elements.iter())
        .filter(|e| !e.exiting && e.role == "table")
        .map(|e| e.rect)
        .collect();
    let [top_table, listed_table] = tables[..] else {
        panic!("{name}: two tables draw, not {tables:?}");
    };
    let [top_picture, listed_picture, quoted_picture] =
        ["top picture", "listed picture", "quoted picture"].map(|label| {
            let picture = picture(&elements, label, name);
            let (held, _) = picture.picture.expect("the picture holds pixels");
            let need = (picture.rect[2] * attn_app::PICTURE_SCALE).ceil();
            assert!(
                held as f32 >= need.min(WIDE_STRIP_PIXELS),
                "{name}: drawn {} points across, the {label} holds {held} pixels, under the {need} it needs",
                picture.rect[2]
            );
            picture.rect
        });
    for (what, r) in [("table", top_table), ("picture", top_picture)] {
        assert!(
            near(r[0], column[0]) && near(right(r), right(column)),
            "{name}: the {what} {r:?} reaches the column's edges {column:?}"
        );
    }
    for (what, r) in [
        ("table in the list", listed_table),
        ("picture in the list", listed_picture),
        ("picture in the quote", quoted_picture),
    ] {
        assert!(
            near(right(r), right(column)),
            "{name}: the {what} {r:?} runs to the column's end {column:?}"
        );
    }
    let diagrams = diagrams(&elements);
    let [(top_diagram, top_across), (listed_diagram, _)] = diagrams[..] else {
        panic!("{name}: two diagrams draw, not {diagrams:?}");
    };
    assert!(
        near(top_diagram[0], column[0]) && near(right(top_diagram), right(column)),
        "{name}: the diagram {top_diagram:?} reaches the column's edges {column:?}"
    );
    assert!(
        near(right(listed_diagram), right(column)),
        "{name}: the diagram in the list {listed_diagram:?} runs to the column's end {column:?}"
    );
    assert!(
        top_across,
        "{name}: laid out for the column, the diagram {top_diagram:?} keeps left to right"
    );
    assert!(
        column[2] > surface.measure + 200.0,
        "{name}: the column {column:?} is wide enough to tell the rule apart"
    );
}

/// Each drawn diagram's card, and whether it runs left to right: its first node `A` and its
/// last node `G` on one line, `G` after `A`.
fn diagrams(elements: &[ElementInfo]) -> Vec<([f32; 4], bool)> {
    (elements.iter())
        .filter(|e| !e.exiting && e.role == "figure")
        .map(|card| {
            let node = |n: &str| {
                rect(elements, |e| {
                    e.key.as_deref() == Some(n) && e.path.starts_with(&card.path)
                })
                .unwrap_or_else(|| panic!("the diagram {} has no node {n}", card.path))
            };
            let (first, last) = (node("n:A"), node("n:G"));
            (
                card.rect,
                last[1] == first[1] && last[0] > first[0] + first[2],
            )
        })
        .collect()
}

fn rect(elements: &[ElementInfo], is: impl Fn(&ElementInfo) -> bool) -> Option<[f32; 4]> {
    elements
        .iter()
        .find(|e| !e.exiting && is(e))
        .map(|e| e.rect)
}

fn text(elements: &[ElementInfo], words: &str, surface: &str) -> [f32; 4] {
    let start = &words[..30];
    rect(elements, |e| {
        e.text.as_deref().is_some_and(|t| t.starts_with(start))
    })
    .unwrap_or_else(|| panic!("{surface}: no text starting {start:?}"))
}

fn picture<'e>(elements: &'e [ElementInfo], label: &str, surface: &str) -> &'e ElementInfo {
    (elements.iter())
        .find(|e| !e.exiting && e.role == "image" && e.label.as_deref() == Some(label))
        .unwrap_or_else(|| panic!("{surface}: no picture {label:?} draws"))
}

fn wide_strip(r: &Request) -> Value {
    let data = base64::engine::general_purpose::STANDARD.encode(WIDE_STRIP);
    serde_json::to_value(TileAssetReadResultMessage {
        request_id: r["request_id"].as_str().map(str::to_owned),
        success: true,
        data_uri: Some(format!("data:image/png;base64,{data}")),
        ..TileAssetReadResultMessage::new()
    })
    .unwrap()
}

fn profile() -> Profile {
    Profile {
        id: PROFILE.into(),
        name: "Work".into(),
        current_desktop_id: DESKTOP.into(),
        ..Profile::default()
    }
}

fn desktop(tile: Value) -> Desktop {
    Desktop {
        id: DESKTOP.into(),
        profile_id: PROFILE.into(),
        name: "Desktop 1".into(),
        shortcut_slot: Some(1),
        order_key: "1".into(),
        tree_json: row(vec![pane("a"), tile]).to_string(),
        active_pane_id: "a".into(),
        panes: vec![DesktopPane {
            desktop_id: DESKTOP.into(),
            pane_id: "a".into(),
            runtime_id: "r-a".into(),
            session_id: "s-a".into(),
            kind: "agent".into(),
            ..DesktopPane::default()
        }],
        revision: 1,
        ..Desktop::default()
    }
}

fn on_desktop(tile: Value, extra: InitialStateMessage) -> Daemon {
    Daemon::scripted().state(InitialStateMessage {
        selected_profile_id: Some(PROFILE.into()),
        profiles: Some(vec![profile()]),
        sessions: Some(vec![Session {
            id: "s-a".into(),
            label: "Agent a".into(),
            agent: "claude".into(),
            state: "idle".into(),
            directory: "/work/a".into(),
            profile_id: PROFILE.into(),
            ..Session::default()
        }]),
        settings: Some(BTreeMap::new()),
        desktops: Some(vec![desktop(tile)]),
        ..extra
    })
}

fn opened(daemon: Daemon) -> World {
    let mut world = World::start_sized(daemon, WINDOW);
    world.open_desktop();
    world.settle();
    world
}

fn document_tile() -> World {
    document_tile_with(fixture())
}

fn document_tile_with(content: String) -> World {
    const PLAN: &str = "/work/a/plan.md";
    let tile = json!({
        "type": "tile",
        "tile_id": "m",
        "tile_kind": "markdown",
        "tile_params": json!({ "path": PLAN }).to_string(),
    });
    let daemon = on_desktop(tile, InitialStateMessage::new());
    daemon.on("tile_asset_read", wide_strip);
    let mut world = opened(daemon);
    world.daemon.emit(attn_protocol::DesktopTileContentMessage {
        desktop_id: DESKTOP.into(),
        tile_id: "m".into(),
        tile_kind: "markdown".into(),
        path: PLAN.into(),
        content,
        ..attn_protocol::DesktopTileContentMessage::new()
    });
    world.settle();
    world
}

fn wide_seed() -> Seed {
    Seed {
        profile_id: PROFILE.into(),
        id: "s-wide1".into(),
        title: "Wide blocks".into(),
        status: "planted".into(),
        planter: ActorView {
            name: "the user".into(),
            r#ref: "user".into(),
        },
        body: fixture(),
        created_at: "2026-11-13T09:00:00Z".into(),
        updated_at: "2026-11-13T09:00:00Z".into(),
        rev: 1,
        ..Seed::default()
    }
}

/// `daemon` answers reads of the wide seed's document and of its `wide.png`.
fn serves_wide_seed(daemon: &Daemon) {
    daemon.on("seed_document_get", move |r: &Request| {
        message(SeedDocumentGetResultMessage {
            request_id: r["request_id"].as_str().unwrap().into(),
            success: true,
            document: Some(SeedDocument {
                seed: wide_seed(),
                artifacts: vec![SeedArtifact {
                    filename: "wide.png".into(),
                    relative_target: "wide.png".into(),
                    size: WIDE_STRIP.len() as i64,
                    modified_at: "2026-11-19T16:51:00Z".into(),
                }],
                ..SeedDocument::default()
            }),
            ..SeedDocumentGetResultMessage::new()
        })
    });
    daemon.on("seed_artifact_target", |r: &Request| {
        message(SeedArtifactTargetResultMessage {
            request_id: r["request_id"].as_str().unwrap().into(),
            success: true,
            result: Some(SeedArtifactTargetResult {
                relative_target: "wide.png".into(),
                mime_type: Some("image/png".into()),
                data_base64: Some(base64::engine::general_purpose::STANDARD.encode(WIDE_STRIP)),
                ..SeedArtifactTargetResult::default()
            }),
            ..SeedArtifactTargetResultMessage::new()
        })
    });
}

fn seed_tile() -> World {
    let seed = wide_seed();
    let tile = json!({
        "type": "tile",
        "tile_id": "t",
        "tile_kind": "seed",
        "tile_params": seed.id,
    });
    let daemon = on_desktop(
        tile,
        InitialStateMessage {
            seeds_total: Some(1),
            seeds: Some(vec![seed]),
            ..InitialStateMessage::new()
        },
    );
    serves_wide_seed(&daemon);
    opened(daemon)
}

fn asked(parts: Vec<attn_protocol::AskPart>) -> Ask {
    let mut asked = ask("a-wide", "api", "Wide blocks", 5, parts);
    asked.base_dir = "/tmp/api".into();
    asked
}

fn asks_sheet(asked: Ask) -> World {
    let mut world = start(vec![asked], vec![api_working()]);
    world.daemon.on("ask_image", |r| {
        json!({
            "event": "ask_image_result",
            "request_id": r["request_id"],
            "success": true,
            "mime_type": "image/png",
            "data_base64": base64::engine::general_purpose::STANDARD.encode(WIDE_STRIP),
        })
    });
    world.resize(WINDOW);
    open_sheet(&mut world);
    world.settle();
    world
}

fn garden_seed_page() -> World {
    let seeds = vec![wide_seed()];
    let daemon = Daemon::scripted().state(super::garden::initial(seeds.clone(), Vec::new()));
    super::garden::attach_garden_handlers(&daemon, seeds, Vec::new(), Vec::new());
    serves_wide_seed(&daemon);
    let mut world = super::garden::open_garden_sized(daemon, WINDOW);
    world.gesture(|app| app.click(Target::role("button").name("Expand the garden")));
    super::garden::open_row(&mut world, "Wide blocks");
    world.settle();
    world
}

fn asks_panel_seed_page() -> World {
    let seed = wide_seed();
    let asked = Ask {
        seed_id: Some(seed.id.clone()),
        seed_title: Some(seed.title.clone()),
        seed_slug: Some("wide-blocks".into()),
        ..ask("a-seed", "api", "Seed", 5, vec![prose("Read the seed.")])
    };
    let mut state = one_desktop(vec![api_working()]);
    state.seeds = Some(vec![seed]);
    let mut world = start_on(state, vec![asked], &[]);
    serves_wide_seed(&world.daemon);
    world.resize(WINDOW);
    open_sheet(&mut world);
    click(&mut world, "asks.open-seed");
    world.settle();
    world
}

fn ask_prose() -> World {
    asks_sheet(asked(vec![prose(&fixture())]))
}

fn question_context() -> World {
    asks_sheet(asked(vec![attn_protocol::AskPart {
        question: Some(attn_protocol::AskQuestion {
            key: "q1".into(),
            kind: "text".into(),
            prompt: "Ship it?".into(),
            context: Some(fixture()),
            ..attn_protocol::AskQuestion::default()
        }),
        ..attn_protocol::AskPart::default()
    }]))
}

fn ask_beside_panel() -> World {
    let mut asked = asked(vec![
        prose(&fixture()),
        prose("Read [the notes](notes.md)."),
    ]);
    asked.references = Some(vec![AskReference {
        kind: "file".into(),
        text: "notes.md".into(),
        host: None,
        path: "/tmp/api/notes.md".into(),
        line: 1,
    }]);
    let mut world = asks_sheet(asked);
    world.daemon.on("tile_document_read", |r| {
        message(TileDocumentReadResultMessage {
            request_id: r["request_id"].as_str().map(str::to_owned),
            success: true,
            content: Some("# Notes\n\nShort.".into()),
            ..TileDocumentReadResultMessage::new()
        })
    });
    world.gesture(|app| app.click(Target::key("notes.md")));
    world.settle();
    assert!(
        (world.runtime().elements().iter()).any(|e| e.key.as_deref() == Some("asks.panel")),
        "the panel opens beside the ask"
    );
    world
}

fn asks_panel_document() -> World {
    let mut asked: Ask = ask(
        "a-plan",
        "api",
        "Plan",
        5,
        vec![prose("Read [the plan](plan.md).")],
    );
    asked.base_dir = "/tmp/api".into();
    asked.references = Some(vec![AskReference {
        kind: "file".into(),
        text: "plan.md".into(),
        host: None,
        path: "/tmp/api/plan.md".into(),
        line: 1,
    }]);
    let mut world = start(vec![asked], vec![api_working()]);
    world.daemon.on("tile_document_read", |r| {
        message(TileDocumentReadResultMessage {
            request_id: r["request_id"].as_str().map(str::to_owned),
            success: true,
            content: Some(fixture()),
            ..TileDocumentReadResultMessage::new()
        })
    });
    world.daemon.on("tile_asset_read", wide_strip);
    world.resize(WINDOW);
    open_sheet(&mut world);
    world.gesture(|app| app.click(Target::key("plan.md")));
    world.settle();
    world
}

/// A document tile, `m`, holding one picture of `WIDE_STRIP`.
const PICTURED: &str = "# Pictured\n\n![tile picture](wide.png)\n";
/// A window whose tile column holds the tile's picture at half its own pixels, while the asks
/// sheet's column is wider.
const SMALL_WINDOW: (f32, f32) = (1800.0, 1000.0);

fn pictured_tile(asks: Vec<Ask>) -> World {
    const PLAN: &str = "/work/a/plan.md";
    let tile = json!({
        "type": "tile",
        "tile_id": "m",
        "tile_kind": "markdown",
        "tile_params": json!({ "path": PLAN }).to_string(),
    });
    let daemon = on_desktop(
        tile,
        InitialStateMessage {
            asks: Some(asks),
            ..InitialStateMessage::new()
        },
    );
    daemon.on("tile_asset_read", wide_strip);
    let mut world = World::start_sized(daemon, SMALL_WINDOW);
    world.open_desktop();
    world.settle();
    world.daemon.emit(attn_protocol::DesktopTileContentMessage {
        desktop_id: DESKTOP.into(),
        tile_id: "m".into(),
        tile_kind: "markdown".into(),
        path: PLAN.into(),
        content: PICTURED.into(),
        ..attn_protocol::DesktopTileContentMessage::new()
    });
    world.settle();
    world
}

fn words_only() -> Ask {
    ask("a-text", "s-a", "Words only", 5, vec![prose(PARAGRAPH)])
}

fn tile_picture(world: &World) -> ([f32; 4], u32) {
    let elements = world.runtime().elements();
    let picture = picture(&elements, "tile picture", "document tile");
    let (held, _) = picture.picture.expect("the tile picture holds pixels");
    (picture.rect, held)
}

fn laid_out(world: &World, key: &str) -> [f32; 4] {
    rect(&world.runtime().elements(), |e| {
        e.key.as_deref() == Some(key)
    })
    .unwrap_or_else(|| panic!("nothing keyed {key}"))
}

fn reads(world: &World) -> usize {
    world.daemon.sent_of("tile_asset_read").len()
}

#[test]
fn opening_a_wider_ask_without_pictures_reads_no_tile_picture_again() {
    let mut world = pictured_tile(vec![words_only()]);
    let before = reads(&world);
    assert_eq!(before, 1, "the tile's picture is read once");
    let tile = laid_out(&world, "tile.m.document.gutter");

    open_sheet(&mut world);
    world.settle();
    let part = laid_out(&world, "asks.part.0");
    assert!(
        part[2] > tile[2],
        "the ask's column {part:?} is wider than the tile's {tile:?}"
    );
    assert_eq!(
        reads(&world),
        before,
        "opening the ask read the tile's picture again"
    );
}

#[test]
fn a_tiles_picture_sharpens_when_its_own_column_grows() {
    let mut world = pictured_tile(vec![words_only()]);
    open_sheet(&mut world);
    world.settle();
    let part = laid_out(&world, "asks.part.0");
    open_sheet(&mut world);
    world.settle();
    let (_, before_growing) = tile_picture(&world);
    let ask_needs = (part[2] * attn_app::PICTURE_SCALE).ceil();
    assert!(
        (before_growing as f32) < ask_needs,
        "the tile's picture holds {before_growing} pixels, read for the ask's column of {} points",
        part[2]
    );
    let before = reads(&world);

    world.resize(WINDOW);
    world.settle();
    assert!(
        reads(&world) > before,
        "the grown column read the picture again"
    );
    let (drawn, held) = tile_picture(&world);
    let need = (drawn[2] * attn_app::PICTURE_SCALE).ceil();
    assert!(
        held as f32 >= need.min(WIDE_STRIP_PIXELS),
        "drawn {} points across, the picture holds {held} pixels, under the {need} it needs",
        drawn[2]
    );
}

#[test]
fn a_shown_picture_stays_when_reading_it_sharper_fails() {
    let mut world = pictured_tile(Vec::new());
    let (_, held) = tile_picture(&world);
    let before = reads(&world);

    world.daemon.on("tile_asset_read", |r: &Request| {
        serde_json::to_value(TileAssetReadResultMessage {
            request_id: r["request_id"].as_str().map(str::to_owned),
            success: false,
            error: Some("the host is unreachable".into()),
            ..TileAssetReadResultMessage::new()
        })
        .unwrap()
    });
    world.resize(WINDOW);
    world.settle();
    assert!(
        reads(&world) > before,
        "the grown column read the picture again"
    );
    let (_, still) = tile_picture(&world);
    assert_eq!(still, held, "the picture shows as it was read before");
}
