use attn_protocol::{ModuleScreen, ModuleSourceEvent};
use attn_testkit::World;
use serde_json::json;

use super::{accepting, click, named, open, writes};
use crate::wire::mac;

fn tables() -> ModuleSourceEvent {
    let screen = |name: &str, title: &str| ModuleScreen {
        name: name.into(),
        title: Some(title.into()),
        place: "tile".into(),
        script: Some("tables.luau".into()),
        ..ModuleScreen::default()
    };
    ModuleSourceEvent {
        module: "tables".into(),
        title: "Tables".into(),
        profile_id: "work".into(),
        version: 1,
        screens: vec![screen("chart", "Chart"), screen("grid", "Grid")],
        ..ModuleSourceEvent::new()
    }
}

#[test]
fn a_file_type_a_module_opens_has_a_row_that_chooses_its_opener_and_goes_back_to_the_default() {
    let effective = json!({
        "csv": {"opener": "tables/chart", "default": "tables/chart", "options": ["tables/chart", "tables/grid", "notebook"]},
        "pdf": {"opener": "tables/grid", "default": "tables/grid", "options": ["tables/grid", "system"]},
        "log": {"chosen": "gone/tail", "options": ["notebook"]},
    });
    let (daemon, _) = accepting(&[
        ("modules_enabled", "true"),
        ("file_openers", r#"{"log":"gone/tail"}"#),
        ("file_openers.effective", &effective.to_string()),
    ]);
    let mut world = World::start(daemon);
    world.daemon.emit(tables());
    open(&mut world);
    click(&mut world, "settings.nav.desktop");

    assert_eq!(
        named(&world, "settings.file-opener.csv.tables/grid").as_deref(),
        Some("Tables: Grid")
    );
    assert_eq!(
        named(&world, "settings.file-opener.log.gone/tail").as_deref(),
        Some("gone/tail"),
        "a chosen screen that is gone still shows"
    );
    let chooses = [
        (
            "csv.tables/grid",
            r#"{"csv":"tables/grid","log":"gone/tail"}"#,
        ),
        (
            "pdf.system",
            r#"{"csv":"tables/grid","log":"gone/tail","pdf":"system"}"#,
        ),
        ("log.default", r#"{"csv":"tables/grid","pdf":"system"}"#),
        ("csv.default", r#"{"pdf":"system"}"#),
        ("pdf.default", ""),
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
fn a_video_type_has_a_row_only_where_the_video_module_plays() {
    let effective = json!({
        "mp4": {"opener": "video/player", "default": "video/player", "options": ["video/player", "system"]},
    });
    let (daemon, _) = accepting(&[
        ("modules_enabled", "true"),
        ("file_openers.effective", &effective.to_string()),
    ]);
    let mut world = World::start(daemon);
    open(&mut world);
    click(&mut world, "settings.nav.desktop");

    let row = named(&world, "settings.file-opener.mp4.default");
    assert_eq!(row.is_some(), mac(), "{row:?}");
}
