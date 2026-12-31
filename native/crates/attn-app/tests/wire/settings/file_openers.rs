use attn_protocol::{ModuleScreen, ModuleSourceEvent, ProfileID};
use attn_testkit::{Target, World};
use serde_json::json;

use super::{accepting, click, named, open, writes};
use crate::wire::mac;

fn tables() -> ModuleSourceEvent {
    let screen = |name: &str, title: &str| ModuleScreen {
        name: name.into(),
        title: Some(title.into()),
        place: attn_protocol::ModulePlace::Tile,
        script: Some("tables.luau".into()),
        ..ModuleScreen::default()
    };
    ModuleSourceEvent {
        module: "tables".into(),
        title: "Tables".into(),
        profile_id: ProfileID::new("work"),
        version: 1,
        screens: vec![screen("chart", "Chart"), screen("grid", "Grid")],
        ..ModuleSourceEvent::new()
    }
}

fn files_page(settings: &[(&str, &str)]) -> World {
    let (daemon, _) = accepting(settings);
    let mut world = World::start(daemon);
    world.daemon.emit(tables());
    open(&mut world);
    click(&mut world, "settings.nav.desktop");
    world
}

fn chosen(world: &World, row: &str, opener: &str) -> bool {
    let key = format!("settings.file-opener.{row}.{opener}");
    let button = world.screen().find(Target::key(&*key));
    button.unwrap_or_else(|| panic!("no {key}")).is("checked")
}

fn row_says(world: &World, first: &str, words: &str) -> bool {
    let row = format!("settings.row.file-opener.{first}");
    (world.screen().descendants(Target::key(&*row)).iter())
        .any(|part| part.name.as_deref() == Some(words))
}

#[test]
fn a_file_type_a_module_opens_has_a_row_that_chooses_its_opener_and_goes_back_to_the_default() {
    let effective = json!({
        "csv": {"opener": "tables/grid", "default": "tables/chart", "chosen": "tables/grid", "options": ["tables/chart", "tables/grid", "notebook"]},
        "pdf": {"opener": "tables/grid", "default": "tables/grid", "options": ["tables/grid", "system"]},
        "log": {"chosen": "gone/tail", "options": ["notebook"]},
    });
    let mut world = files_page(&[
        ("modules_enabled", "true"),
        ("file_openers", r#"{"csv":"tables/grid","log":"gone/tail"}"#),
        ("file_openers.effective", &effective.to_string()),
    ]);

    assert_eq!(
        named(&world, "settings.file-opener.csv.tables/grid").as_deref(),
        Some("Tables: Grid")
    );
    assert_eq!(
        named(&world, "settings.file-opener.log.gone/tail").as_deref(),
        Some("gone/tail"),
        "a chosen screen that is gone still shows"
    );
    let gone = "gone/tail is gone, so attn's editor opens these files.";
    assert!(row_says(&world, "log", gone));
    let chooses = [
        ("csv.tables/chart", r#"{"log":"gone/tail"}"#),
        ("pdf.system", r#"{"log":"gone/tail","pdf":"system"}"#),
        ("log.notebook", r#"{"pdf":"system"}"#),
    ];
    for (choice, _) in chooses {
        click(&mut world, &format!("settings.file-opener.{choice}"));
    }
    let wrote: Vec<(String, String)> = (chooses.iter())
        .map(|(_, value)| ("file_openers".to_owned(), (*value).to_owned()))
        .collect();
    assert_eq!(writes(&world), wrote);
}

#[test]
fn a_kind_of_file_has_one_row_that_names_its_opener_and_chooses_for_all_its_types() {
    let video = json!({"opener": "video/player", "default": "video/player", "options": ["video/player", "system"]});
    let effective = json!({"mp4": video, "mov": video, "m4v": video});
    let mut world = files_page(&[
        ("modules_enabled", "true"),
        ("file_openers.effective", &effective.to_string()),
    ]);

    for (first, opener, name) in [
        ("md", "markdown", "Formatted page"),
        ("txt", "notebook", "attn's editor"),
        ("bmp", "gallery", "attn's gallery"),
    ] {
        let key = format!("settings.file-opener.{first}.{opener}");
        assert_eq!(named(&world, &key).as_deref(), Some(name));
        assert!(chosen(&world, first, opener), "{key} is not chosen");
    }
    let player = named(&world, "settings.file-opener.m4v.video/player");
    assert_eq!(player.as_deref(), mac().then_some("attn's player"));
    let videos = if mac() {
        ".m4v, .mov, .mp4"
    } else {
        ".m4v, .mov, .mp4, .webm"
    };
    assert!(row_says(&world, "m4v", videos));
    assert!(row_says(&world, "pdf", "System app"));
    assert!(row_says(&world, "any-other", "Shown in its folder"));

    let heading = named(&world, "settings.block.file-openers.heading");
    assert_eq!(heading.as_deref(), Some("Opening files"));

    click(&mut world, "settings.file-opener.txt.notebook");
    click(&mut world, "settings.file-opener.txt.system");
    let wrote = r#"{"text":"system","txt":"system"}"#;
    assert_eq!(
        writes(&world),
        [("file_openers".to_owned(), wrote.to_owned())]
    );
}

#[test]
fn a_choice_saved_for_one_type_shows_on_a_row_of_its_own() {
    let effective = json!({"png": {"chosen": "system", "options": ["system"]}});
    let mut world = files_page(&[
        ("modules_enabled", "true"),
        ("file_openers", r#"{"png":"system"}"#),
        ("file_openers.effective", &effective.to_string()),
    ]);

    assert!(chosen(&world, "png", "system"));
    assert!(chosen(&world, "bmp", "gallery"));
    let others = ".bmp, .gif, .jpg, .tif, .jpeg, .tiff, .webp";
    assert!(row_says(&world, "bmp", others));

    click(&mut world, "settings.file-opener.png.gallery");
    assert_eq!(writes(&world), [("file_openers".to_owned(), String::new())]);
}

#[test]
fn without_modules_nothing_chooses_what_opens_a_file() {
    let world = files_page(&[]);
    assert_eq!(named(&world, "settings.block.file-openers.heading"), None);
}
