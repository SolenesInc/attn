use std::collections::BTreeMap;
use std::time::Duration;

use attn_protocol::{
    Desktop, DesktopPane, FsEntry, GardenSeedsUpdatedMessage, InitialStateMessage, Profile,
    ProfileArrangementChangedMessage, ProfileID, Seed, Session, SettingsUpdatedMessage,
};
use attn_testkit::tree::{pane, row};
use attn_testkit::{Daemon, Target, World};
use serde_json::{Value, json};

use super::{Disk, NOTEBOOK, arrange, editor_tile, start_with};

fn element_rect(world: &World, key: &str) -> [f32; 4] {
    world
        .runtime()
        .elements()
        .iter()
        .find(|e| e.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("element {key} not found in layout"))
        .rect
}

fn element_center(world: &World, key: &str) -> (f32, f32) {
    let rect = element_rect(world, key);
    (rect[0] + rect[2] * 0.5, rect[1] + rect[3] * 0.5)
}

fn input_value(world: &World, key: &str) -> String {
    world
        .screen()
        .get(Target::key(key))
        .value
        .clone()
        .unwrap_or_default()
}

fn persisted_doc(disk: &Disk, path: &str) -> Value {
    let raw = disk.get(path).expect("saved .attndoc on disk");
    serde_json::from_str(&raw).expect("valid canonical .attndoc JSON")
}

fn find_block_by_type<'a>(doc: &'a Value, block_type: &str) -> Option<&'a Value> {
    fn walk<'a>(blocks: &'a [Value], t: &str) -> Option<&'a Value> {
        for b in blocks {
            if b["t"].as_str() == Some(t) {
                return Some(b);
            }
            if let Some(kids) = b["kids"].as_array()
                && let Some(found) = walk(kids, t)
            {
                return Some(found);
            }
        }
        None
    }
    walk(doc["blocks"].as_array()?, block_type)
}

fn table_col_width(table: &Value, col_idx: usize) -> f64 {
    let col_id = table["attrs"]["col_order"][col_idx]
        .as_str()
        .expect("table attrs.col_order must hold column IDs");
    table["attrs"]["cols"][col_id]["w"]
        .as_f64()
        .expect("table attrs.cols[col_id].w must be numeric")
}

fn flush_autosave(world: &mut World) {
    world.advance(Duration::from_secs(2));
}

#[test]
fn attndoc_editor_tables_columns_slash_markdown_handles_undo_redo_and_rest() {
    let initial = r#"{"v":1,"blocks":[
  {"id":"b_01","t":"p"},
  {"id":"b_02","t":"p","c":["Keep second"]}
]}
"#;
    let disk = Disk::with(&[("design.attndoc", initial)]);
    let mut world = start_with(
        &disk,
        Some(row(vec![pane("a"), editor_tile("n", "design.attndoc")])),
    );
    let prefix = "notebook.tile.n.editor";

    world.gesture(|d| {
        d.click(Target::key(format!("{prefix}.block.b_01.input")));
        d.type_text("# Architecture Plan");
    });
    flush_autosave(&mut world);
    let saved = persisted_doc(&disk, "design.attndoc");
    assert_eq!(saved["blocks"][0]["t"], "h1");
    assert_eq!(saved["blocks"][0]["c"][0], "Architecture Plan");

    world.gesture(|d| {
        d.click(Target::key(format!("{prefix}.block.b_01.input")));
        d.press("mod+a");
        d.press("mod+e");
    });
    flush_autosave(&mut world);
    let saved = persisted_doc(&disk, "design.attndoc");
    assert_eq!(
        saved["blocks"][0]["c"][0][1][0][0], "code",
        "inline code formatting must serialize canonical Shape A1 'code' mark"
    );

    world.gesture(|d| {
        d.click(Target::key(format!("{prefix}.block.b_01.input")));
        d.press("enter");
        d.type_text("[] Ship A1 editor");
    });
    flush_autosave(&mut world);
    let saved = persisted_doc(&disk, "design.attndoc");
    let todo = find_block_by_type(&saved, "todo").expect("markdown [] shortcut creates todo block");
    let todo_id = todo["id"].as_str().unwrap().to_owned();
    assert_eq!(todo["attrs"]["checked"], false);

    world.gesture(|d| {
        d.click(Target::key(format!("{prefix}.block.{todo_id}.check")));
    });
    flush_autosave(&mut world);
    let saved = persisted_doc(&disk, "design.attndoc");
    let todo = find_block_by_type(&saved, "todo").unwrap();
    assert_eq!(todo["attrs"]["checked"], true);

    let before_split_ids: Vec<String> = saved["blocks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| b["id"].as_str().unwrap().to_owned())
        .collect();
    world.gesture(|d| {
        d.click(Target::key(format!("{prefix}.block.b_02.input")));
        d.press("enter");
    });
    flush_autosave(&mut world);
    let after_split = persisted_doc(&disk, "design.attndoc");
    assert_eq!(
        after_split["blocks"].as_array().unwrap().len(),
        before_split_ids.len() + 1,
        "Enter should split into a new sibling block"
    );
    world.gesture(|d| {
        d.click(Target::key(format!("{prefix}.undo")));
    });
    flush_autosave(&mut world);
    let after_split_undo = persisted_doc(&disk, "design.attndoc");
    let after_split_undo_ids: Vec<String> = after_split_undo["blocks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| b["id"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(
        after_split_undo_ids, before_split_ids,
        "undo should cleanly reverse block split"
    );

    world.gesture(|d| {
        d.click(Target::key(format!("{prefix}.block.b_02.input")));
        d.press("enter");
        d.type_text("/divider");
    });
    assert!(
        world
            .screen()
            .find(Target::key(format!("{prefix}.slash-menu.divider")))
            .is_some(),
        "typing /divider should open slash menu for canonical 'divider' block"
    );
    world.gesture(|d| {
        d.press("enter");
    });
    flush_autosave(&mut world);
    let saved = persisted_doc(&disk, "design.attndoc");
    assert!(
        find_block_by_type(&saved, "divider").is_some(),
        "slash /divider must serialize canonical 'divider' block type"
    );

    world.gesture(|d| {
        d.click(Target::key(format!("{prefix}.block.b_02.input")));
        d.press("enter");
        d.type_text("/quote");
        d.press("enter");
    });
    flush_autosave(&mut world);
    let saved = persisted_doc(&disk, "design.attndoc");
    let quote = find_block_by_type(&saved, "quote").expect("slash /quote creates a quote block");
    assert_eq!(
        quote["kids"][0]["t"], "p",
        "canonical Shape A1 quote must hold child paragraph(s) in kids"
    );

    world.gesture(|d| {
        d.click(Target::key(format!("{prefix}.block.b_02.input")));
        d.press("enter");
        d.type_text("/table");
    });
    assert!(
        world
            .screen()
            .find(Target::key(format!("{prefix}.slash-menu.table")))
            .is_some(),
        "typing /table should open the slash command menu"
    );
    world.gesture(|d| {
        d.press("enter");
    });
    flush_autosave(&mut world);
    let saved = persisted_doc(&disk, "design.attndoc");
    let table = find_block_by_type(&saved, "table").expect("slash /table creates a table block");
    let table_id = table["id"].as_str().unwrap().to_owned();
    let td0_id = table["kids"][0]["kids"][0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(table["kids"][0]["attrs"]["header"], true);
    let initial_w0 = table_col_width(table, 0);
    let initial_w1 = table_col_width(table, 1);

    world.gesture(|d| {
        d.click(Target::key(format!("{prefix}.block.{td0_id}.input")));
        d.press("mod+a");
        d.type_text("Cell line 1");
        d.press("enter");
        d.type_text("Cell line 2");
    });
    assert_eq!(
        input_value(&world, &format!("{prefix}.block.{td0_id}.input")),
        "Cell line 1\nCell line 2"
    );

    let (rx, ry) = element_center(&world, &format!("{prefix}.table.{table_id}.col-resize.0"));
    world.gesture(|d| {
        d.drag_from((rx, ry), (rx + 90.0, ry));
        d.runtime.pointer_up(rx + 90.0, ry);
    });
    flush_autosave(&mut world);
    let saved = persisted_doc(&disk, "design.attndoc");
    let table = find_block_by_type(&saved, "table").unwrap();
    assert_eq!(
        table["kids"][0]["kids"][0]["c"][0],
        "Cell line 1\nCell line 2"
    );
    let resized_w0 = table_col_width(table, 0);
    let resized_w1 = table_col_width(table, 1);
    assert!(
        resized_w0 > initial_w0 + 0.05 && resized_w1 < initial_w1 - 0.05,
        "column border drag should update canonical attrs.cols weights: before=({initial_w0},{initial_w1}) after=({resized_w0},{resized_w1})"
    );

    world.gesture(|d| {
        d.click(Target::key(format!("{prefix}.table.{table_id}.add-row")));
        d.click(Target::key(format!("{prefix}.table.{table_id}.add-col")));
        d.click(Target::key(format!("{prefix}.table.{table_id}.header")));
    });
    flush_autosave(&mut world);
    let saved = persisted_doc(&disk, "design.attndoc");
    let table = find_block_by_type(&saved, "table").unwrap();
    assert_eq!(table["kids"].as_array().unwrap().len(), 3);
    assert_eq!(table["attrs"]["col_order"].as_array().unwrap().len(), 3);
    assert_eq!(table["attrs"]["cols"].as_object().unwrap().len(), 3);
    assert!(
        table["kids"][0]["attrs"]["header"].is_null(),
        "toggling header off must clear tr[0].attrs.header"
    );

    world.gesture(|d| {
        d.click(Target::key(format!("{prefix}.block.b_02.handle")));
    });
    assert!(
        world
            .screen()
            .find(Target::key(format!("{prefix}.block-menu.split.cols")))
            .is_some(),
        "clicking block handle should open the block actions menu"
    );
    world.gesture(|d| {
        d.click(Target::key(format!("{prefix}.block-menu.split.cols")));
    });
    flush_autosave(&mut world);
    let saved = persisted_doc(&disk, "design.attndoc");
    let cols = find_block_by_type(&saved, "columns").expect("block handle split creates columns");
    let cols_id = cols["id"].as_str().unwrap().to_owned();
    assert_eq!(cols["kids"].as_array().unwrap().len(), 2);

    world.gesture(|d| {
        d.click(Target::key(format!("{prefix}.undo")));
    });
    flush_autosave(&mut world);
    let undone_cols = persisted_doc(&disk, "design.attndoc");
    assert!(
        find_block_by_type(&undone_cols, "columns").is_none(),
        "undo should cleanly reverse split-into-columns"
    );
    world.gesture(|d| {
        d.click(Target::key(format!("{prefix}.redo")));
    });
    flush_autosave(&mut world);
    let redone_cols = persisted_doc(&disk, "design.attndoc");
    assert!(
        find_block_by_type(&redone_cols, "columns").is_some(),
        "redo should reapply split-into-columns"
    );

    world.gesture(|d| {
        d.click(Target::key(format!("{prefix}.columns.{cols_id}.add-col")));
    });
    flush_autosave(&mut world);
    let saved = persisted_doc(&disk, "design.attndoc");
    let cols = find_block_by_type(&saved, "columns").unwrap();
    assert_eq!(cols["kids"].as_array().unwrap().len(), 3);

    let (sx, sy) = element_center(&world, &format!("{prefix}.columns.{cols_id}.split.0"));
    world.gesture(|d| {
        d.drag_from((sx, sy), (sx + 80.0, sy));
        d.runtime.pointer_up(sx + 80.0, sy);
    });
    flush_autosave(&mut world);
    let saved = persisted_doc(&disk, "design.attndoc");
    let cols = find_block_by_type(&saved, "columns").unwrap();
    let cw0 = cols["attrs"]["widths"][0].as_f64().unwrap();
    let cw1 = cols["attrs"]["widths"][1].as_f64().unwrap();
    assert!(
        cw0 > cw1 + 0.05,
        "column splitter drag should rebalance canonical attrs.widths: cw0={cw0} cw1={cw1}"
    );

    let before_move: Vec<String> = saved["blocks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| b["id"].as_str().unwrap().to_owned())
        .collect();
    world.gesture(|d| {
        d.click(Target::key(format!("{prefix}.block.b_01.handle")));
    });
    world.gesture(|d| {
        d.click(Target::key(format!("{prefix}.block-menu.move.down")));
    });
    flush_autosave(&mut world);
    let after_move_doc = persisted_doc(&disk, "design.attndoc");
    let after_move: Vec<String> = after_move_doc["blocks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| b["id"].as_str().unwrap().to_owned())
        .collect();
    assert_ne!(
        after_move, before_move,
        "move down should reorder root blocks"
    );

    world.gesture(|d| {
        d.click(Target::key(format!("{prefix}.undo")));
    });
    flush_autosave(&mut world);
    let after_undo_doc = persisted_doc(&disk, "design.attndoc");
    let after_undo: Vec<String> = after_undo_doc["blocks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| b["id"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(
        after_undo, before_move,
        "undo should restore block order across move"
    );

    world.gesture(|d| {
        d.click(Target::key(format!("{prefix}.redo")));
    });
    flush_autosave(&mut world);
    let after_redo_doc = persisted_doc(&disk, "design.attndoc");
    let after_redo: Vec<String> = after_redo_doc["blocks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| b["id"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(after_redo, after_move, "redo should reapply the block move");

    world.gesture(|d| {
        d.click(Target::key(format!("{prefix}.page-width")));
    });
    flush_autosave(&mut world);
    let wide_doc = persisted_doc(&disk, "design.attndoc");
    assert_eq!(wide_doc["page"]["width"], "wide");

    world.advance(Duration::from_secs(3));
    assert!(
        world.runtime_is_at_rest(),
        "A1 block editor must settle with zero continuous repaints at rest"
    );

    let golden_raw =
        include_str!("../../../../../../internal/attndoc/testdata/golden/full.attndoc");
    let golden_disk = Disk::with(&[("full.attndoc", golden_raw)]);
    let mut golden_world = start_with(
        &golden_disk,
        Some(row(vec![pane("a"), editor_tile("n", "full.attndoc")])),
    );
    assert_eq!(
        input_value(&golden_world, &format!("{prefix}.block.b_01.input")),
        "Relay reconnect design"
    );
    assert_eq!(
        input_value(&golden_world, &format!("{prefix}.block.b_19.input")),
        "Keep it simple."
    );
    assert_eq!(
        input_value(&golden_world, &format!("{prefix}.block.c_04.input")),
        "Keepalive"
    );
    assert!(
        golden_world
            .screen()
            .find(Target::key(format!("{prefix}.block.b_22")))
            .is_some(),
        "golden divider block must render"
    );
    golden_world.advance(Duration::from_secs(2));
    assert!(golden_world.runtime_is_at_rest());
}

#[test]
fn attndoc_entity_chips_isolate_profiles_and_degrade_to_fallback_labels() {
    let doc_json = r#"{"v":1,"blocks":[
  {"id":"b_01","t":"p","c":[
    "See ",
    ["Archived seed ref",[["seed","s-alpha1"]]],
    " and ",
    ["Archived doc ref",[["doc","knowledge/alpha-plan.attndoc"]]],
    " and ",
    ["Owned doc ref",[["doc","knowledge/shared-name.attndoc","prof-a"]]]
  ]}
]}
"#;
    let alpha_root = format!("{NOTEBOOK}-alpha");
    let beta_root = format!("{NOTEBOOK}-beta");
    let mut settings_a = BTreeMap::new();
    settings_a.insert("notebook.root.effective".into(), alpha_root.clone());

    let alpha_seed = Seed {
        id: "s-alpha1".into(),
        profile_id: ProfileID::new("prof-a"),
        title: "Secret Alpha Roadmap".into(),
        status: "planted".into(),
        ..Seed::default()
    };

    let prof_a = Profile {
        id: ProfileID::new("prof-a"),
        name: "Alpha".into(),
        current_desktop_id: "prof-a/desk_1".into(),
        ..Profile::default()
    };
    let prof_b = Profile {
        id: ProfileID::new("prof-b"),
        name: "Beta".into(),
        current_desktop_id: "prof-b/desk_1".into(),
        ..Profile::default()
    };

    let make_desktop = |profile: &str, id: &str| Desktop {
        id: id.into(),
        profile_id: ProfileID::new(profile),
        name: "Desk".into(),
        shortcut_slot: Some(1),
        order_key: "1".into(),
        tree_json: row(vec![pane("a"), editor_tile("n", "shared.attndoc")]).to_string(),
        active_pane_id: "a".into(),
        panes: vec![DesktopPane {
            desktop_id: id.into(),
            pane_id: "a".into(),
            runtime_id: attn_protocol::TerminalID::new("r-a"),
            session_id: attn_protocol::SessionID::new("s-a"),
            kind: attn_protocol::LayoutPaneKind::Agent,
            ..DesktopPane::default()
        }],
        revision: 1,
        ..Desktop::default()
    };

    let daemon = Daemon::scripted().state(InitialStateMessage {
        settings: Some(settings_a),
        profiles: Some(vec![prof_a.clone(), prof_b.clone()]),
        selected_profile_id: Some(ProfileID::new("prof-a")),
        sessions: Some(vec![Session {
            id: attn_protocol::SessionID::new("s-a"),
            label: "Agent a".into(),
            directory: "/work/a".into(),
            profile_id: ProfileID::new("prof-a"),
            ..Session::default()
        }]),
        seeds: Some(vec![alpha_seed.clone()]),
        desktops: Some(vec![make_desktop("prof-a", "prof-a/desk_1")]),
        ..InitialStateMessage::new()
    });

    let disk = Disk::with(&[
        ("shared.attndoc", doc_json),
        (
            "knowledge/alpha-plan.attndoc",
            "{\"v\":1,\"blocks\":[{\"id\":\"b_01\",\"t\":\"h1\",\"c\":[\"Alpha Private Plan\"]}]}\n",
        ),
        (
            "knowledge/shared-name.attndoc",
            "{\"v\":1,\"blocks\":[{\"id\":\"b_01\",\"t\":\"h1\",\"c\":[\"Shared Name Doc\"]}]}\n",
        ),
    ]);
    disk.serve(&daemon);
    let active_profile = std::sync::Arc::new(std::sync::Mutex::new(String::from("prof-a")));
    let list_profile = active_profile.clone();
    daemon.on("fs_list", move |req| {
        let entries = if req["path"].as_str().unwrap_or("").is_empty() {
            if *list_profile.lock().unwrap() == "prof-a" {
                vec![
                    FsEntry {
                        name: "alpha-plan.attndoc".into(),
                        path: "knowledge/alpha-plan.attndoc".into(),
                        is_dir: false,
                        ..FsEntry::default()
                    },
                    FsEntry {
                        name: "shared-name.attndoc".into(),
                        path: "knowledge/shared-name.attndoc".into(),
                        is_dir: false,
                        ..FsEntry::default()
                    },
                ]
            } else {
                vec![FsEntry {
                    name: "shared-name.attndoc".into(),
                    path: "knowledge/shared-name.attndoc".into(),
                    is_dir: false,
                    ..FsEntry::default()
                }]
            }
        } else {
            Vec::new()
        };
        json!({ "event": "fs_list_result", "success": true, "entries": entries })
    });
    daemon.on("fs_watch", |req| {
        let root = req["root"].as_str().unwrap_or("");
        json!({ "event": "fs_watch_result", "success": true, "root": format!("/private{root}") })
    });
    daemon.on(
        "fs_unwatch",
        |req| json!({ "event": "fs_unwatch_result", "success": true, "root": req["root"] }),
    );
    daemon.on(
        "desktop_update_tile",
        |_| json!({ "event": "profile_action_result", "success": true }),
    );
    daemon.on(
        "desktop_dock_tile",
        |_| json!({ "event": "profile_action_result", "success": true }),
    );

    let mut world = World::start_sized(daemon, (1600.0, 900.0));
    world.open_desktop();
    world.daemon.emit(GardenSeedsUpdatedMessage {
        profile_id: ProfileID::new("prof-a"),
        seeds: vec![alpha_seed.clone()],
        ..GardenSeedsUpdatedMessage::new()
    });
    world.settle();

    let seed_chip_key = "notebook.tile.n.editor.block.b_01.chip.0";
    let doc_chip_key = "notebook.tile.n.editor.block.b_01.chip.1";
    let owned_doc_chip_key = "notebook.tile.n.editor.block.b_01.chip.2";

    let seed_chip_a = world.screen().get(Target::key(seed_chip_key));
    assert_eq!(
        seed_chip_a.name.as_deref(),
        Some("s-alpha1 · Secret Alpha Roadmap"),
        "same-profile @seed chip should resolve live title"
    );
    assert_eq!(seed_chip_a.role, "button");
    crate::wire::copy_ids::click(&mut world, "s-alpha1");
    let copied = crate::wire::copy_ids::takes_copied(&mut world);
    assert_eq!(copied.as_deref(), Some("s-alpha1"));
    assert!(world.screen().find(Target::key(seed_chip_key)).is_some());

    let doc_chip_a = world.screen().get(Target::key(doc_chip_key));
    assert_eq!(
        doc_chip_a.name.as_deref(),
        Some("alpha-plan"),
        "same-profile @doc chip should resolve live document title"
    );
    assert_eq!(doc_chip_a.role, "button");

    let owned_chip_a = world.screen().get(Target::key(owned_doc_chip_key));
    assert_eq!(owned_chip_a.name.as_deref(), Some("shared-name"));
    assert_eq!(owned_chip_a.role, "button");

    *active_profile.lock().unwrap() = "prof-b".into();
    let mut settings_b = BTreeMap::new();
    settings_b.insert("notebook.root.effective".into(), beta_root);
    world.daemon.emit(ProfileArrangementChangedMessage {
        profile: prof_b,
        desktops: vec![make_desktop("prof-b", "prof-b/desk_1")],
        ..ProfileArrangementChangedMessage::new()
    });
    world.daemon.emit(SettingsUpdatedMessage {
        settings: Some(settings_b),
        ..SettingsUpdatedMessage::new()
    });
    world.daemon.emit(GardenSeedsUpdatedMessage {
        profile_id: ProfileID::new("prof-b"),
        seeds: Vec::new(),
        ..GardenSeedsUpdatedMessage::new()
    });
    world.settle();

    let seed_chip_b = world.screen().get(Target::key(seed_chip_key));
    assert_eq!(
        seed_chip_b.name.as_deref(),
        Some("Archived seed ref"),
        "cross-profile @seed chip must degrade to its stored static fallback label even when prof-a seeds are in memory"
    );
    assert_eq!(seed_chip_b.role, "note");

    let doc_chip_b = world.screen().get(Target::key(doc_chip_key));
    assert_eq!(
        doc_chip_b.name.as_deref(),
        Some("Archived doc ref"),
        "cross-profile @doc chip must degrade to its stored static fallback label even when prof-a visited paths are in memory"
    );
    assert_eq!(doc_chip_b.role, "note");

    let owned_chip_b = world.screen().get(Target::key(owned_doc_chip_key));
    assert_eq!(
        owned_chip_b.name.as_deref(),
        Some("Owned doc ref"),
        "cross-profile @doc chip tagged with owner_profile must degrade even when the relative path exists in prof-b"
    );
    assert_eq!(owned_chip_b.role, "note");

    world.advance(Duration::from_secs(2));
    assert!(world.runtime_is_at_rest());
}

fn block_ot_ack(req: &Value, rev: i64) -> Value {
    json!({
        "event": "doc_block_ops",
        "doc": req["doc"],
        "client": req["client"],
        "rev": rev,
        "op_id": req["op_id"],
        "stamp": format!("s{rev}"),
        "ops_json": req["ops_json"],
        "sidecar_json": "{}"
    })
}

fn block_ot_daemon(
    initial: &'static str,
    on_open: impl Fn(usize) -> (i64, String) + Send + 'static,
    on_op: impl Fn(&Value) -> Option<Value> + Send + 'static,
) -> (Daemon, Disk) {
    block_ot_daemon_with_applied(
        initial,
        move |opens, _| {
            let (rev, doc_json) = on_open(opens);
            (rev, doc_json, Some(false))
        },
        on_op,
    )
}

fn block_ot_daemon_with_applied(
    initial: &'static str,
    on_open: impl Fn(usize, Option<&str>) -> (i64, String, Option<bool>) + Send + 'static,
    on_op: impl Fn(&Value) -> Option<Value> + Send + 'static,
) -> (Daemon, Disk) {
    let mut settings = BTreeMap::new();
    settings.insert("notebook.root.effective".into(), NOTEBOOK.into());
    let daemon = Daemon::scripted().state(InitialStateMessage {
        selected_profile_id: Some(ProfileID::new("work")),
        profiles: Some(vec![Profile {
            id: ProfileID::new("work"),
            name: "Work".into(),
            current_desktop_id: "work/desktop_1".into(),
            ..Profile::default()
        }]),
        settings: Some(settings),
        sessions: Some(vec![Session {
            id: attn_protocol::SessionID::new("s-a"),
            label: "Agent a".into(),
            directory: "/work/a".into(),
            profile_id: ProfileID::new("work"),
            ..Session::default()
        }]),
        desktops: Some(vec![Desktop {
            id: "work/desktop_1".into(),
            profile_id: ProfileID::new("work"),
            name: "Desktop 1".into(),
            shortcut_slot: Some(1),
            order_key: "1".into(),
            tree_json: row(vec![pane("a"), editor_tile("n", "live.attndoc")]).to_string(),
            active_pane_id: "a".into(),
            panes: vec![DesktopPane {
                desktop_id: "work/desktop_1".into(),
                pane_id: "a".into(),
                runtime_id: attn_protocol::TerminalID::new("r-a"),
                session_id: attn_protocol::SessionID::new("s-a"),
                kind: attn_protocol::LayoutPaneKind::Agent,
                ..DesktopPane::default()
            }],
            revision: 1,
            ..Desktop::default()
        }]),
        ..InitialStateMessage::new()
    });
    let disk = Disk::with(&[("live.attndoc", initial)]);
    disk.serve(&daemon);
    let opens = std::sync::atomic::AtomicUsize::new(0);
    daemon.on("doc_block_open", move |req| {
        let pending_op_id = req.get("pending_op_id").and_then(Value::as_str);
        let (rev, doc_json, pending_op_applied) = on_open(
            opens.fetch_add(1, std::sync::atomic::Ordering::SeqCst),
            pending_op_id,
        );
        let mut snap = json!({
            "event": "doc_block_snapshot",
            "request_id": req["request_id"],
            "success": true,
            "doc": "bd-live",
            "path": "live.attndoc",
            "client": "c-app",
            "rev": rev,
            "stamp": format!("s{rev}"),
            "doc_json": doc_json,
            "sidecar_json": "{}"
        });
        if pending_op_id.is_some()
            && let Some(applied) = pending_op_applied
        {
            snap["pending_op_applied"] = json!(applied);
        }
        snap
    });
    daemon.on("doc_block_op", on_op);
    daemon.on("fs_watch", |req| {
        let root = req["root"].as_str().unwrap_or("");
        json!({ "event": "fs_watch_result", "success": true, "root": format!("/private{root}") })
    });
    daemon.on(
        "fs_unwatch",
        |req| json!({ "event": "fs_unwatch_result", "success": true, "root": req["root"] }),
    );
    daemon.on(
        "desktop_update_tile",
        |_| json!({ "event": "profile_action_result", "success": true }),
    );
    daemon.on(
        "desktop_dock_tile",
        |_| json!({ "event": "profile_action_result", "success": true }),
    );
    (daemon, disk)
}

fn spliced_text(req: &Value) -> Vec<String> {
    let ops: Value = serde_json::from_str(req["ops_json"].as_str().unwrap()).unwrap();
    ops.as_array()
        .unwrap()
        .iter()
        .filter(|op| op["op"] == "splice")
        .map(|op| op["ins"].as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn attndoc_editor_syncs_live_block_ot_ops_and_receives_remote_edits() {
    let initial = r#"{"v":1,"blocks":[
  {"id":"b_01","t":"p","c":["Hello"]}
]}
"#;
    let mut settings = BTreeMap::new();
    settings.insert("notebook.root.effective".into(), NOTEBOOK.into());
    let daemon = Daemon::scripted().state(InitialStateMessage {
        selected_profile_id: Some(ProfileID::new("work")),
        profiles: Some(vec![Profile {
            id: ProfileID::new("work"),
            name: "Work".into(),
            current_desktop_id: "work/desktop_1".into(),
            ..Profile::default()
        }]),
        settings: Some(settings),
        sessions: Some(vec![Session {
            id: attn_protocol::SessionID::new("s-a"),
            label: "Agent a".into(),
            directory: "/work/a".into(),
            profile_id: ProfileID::new("work"),
            ..Session::default()
        }]),
        desktops: Some(vec![Desktop {
            id: "work/desktop_1".into(),
            profile_id: ProfileID::new("work"),
            name: "Desktop 1".into(),
            shortcut_slot: Some(1),
            order_key: "1".into(),
            tree_json: row(vec![pane("a"), editor_tile("n", "live.attndoc")]).to_string(),
            active_pane_id: "a".into(),
            panes: vec![DesktopPane {
                desktop_id: "work/desktop_1".into(),
                pane_id: "a".into(),
                runtime_id: attn_protocol::TerminalID::new("r-a"),
                session_id: attn_protocol::SessionID::new("s-a"),
                kind: attn_protocol::LayoutPaneKind::Agent,
                ..DesktopPane::default()
            }],
            revision: 1,
            ..Desktop::default()
        }]),
        ..InitialStateMessage::new()
    });
    let disk = Disk::with(&[("live.attndoc", initial)]);
    disk.serve(&daemon);
    let initial_copy = initial.to_owned();
    daemon.on("doc_block_open", move |req| {
        json!({
            "event": "doc_block_snapshot",
            "request_id": req["request_id"],
            "success": true,
            "doc": "bd-live",
            "path": "live.attndoc",
            "client": "c-app",
            "rev": 1,
            "stamp": "s1",
            "doc_json": initial_copy,
            "sidecar_json": "{}"
        })
    });
    let rev = std::sync::Arc::new(std::sync::atomic::AtomicI64::new(1));
    let rev_op = rev.clone();
    daemon.on("doc_block_op", move |req| {
        let next = rev_op.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
        json!({
            "event": "doc_block_ops",
            "doc": req["doc"],
            "client": req["client"],
            "rev": next,
            "op_id": req["op_id"],
            "stamp": format!("s{next}"),
            "ops_json": req["ops_json"],
            "sidecar_json": "{}"
        })
    });
    daemon.on("fs_watch", |req| {
        let root = req["root"].as_str().unwrap_or("");
        json!({ "event": "fs_watch_result", "success": true, "root": format!("/private{root}") })
    });
    daemon.on(
        "fs_unwatch",
        |req| json!({ "event": "fs_unwatch_result", "success": true, "root": req["root"] }),
    );
    daemon.on(
        "desktop_update_tile",
        |_| json!({ "event": "profile_action_result", "success": true }),
    );
    daemon.on(
        "desktop_dock_tile",
        |_| json!({ "event": "profile_action_result", "success": true }),
    );

    let mut world = World::start_sized(daemon, (1600.0, 900.0));
    world.open_desktop();
    let prefix = "notebook.tile.n.editor";

    world.gesture(|d| {
        d.click(Target::key(format!("{prefix}.block.b_01.input")));
        d.type_text(" world");
    });
    world.settle();
    assert_eq!(
        input_value(&world, &format!("{prefix}.block.b_01.input")),
        "Hello world"
    );

    world.gesture(|d| {
        d.click(Target::key(format!("{prefix}.block.b_01.input")));
        d.press("mod+a");
        d.press("mod+e");
    });
    world.settle();

    world.gesture(|d| {
        d.click(Target::key(format!("{prefix}.page-width")));
    });
    world.settle();

    let sent_ops = world.daemon.sent_of("doc_block_op");
    assert!(
        sent_ops.len() >= 3,
        "expected splice, format, and page.width doc_block_op messages, got {}",
        sent_ops.len()
    );
    let mut saw_splice = false;
    let mut saw_format_code = false;
    let mut saw_page_width = false;
    for msg in &sent_ops {
        assert_eq!(msg["doc"], "bd-live");
        assert_eq!(msg["client"], "c-app");
        assert!(msg["base_rev"].as_i64().unwrap_or(0) >= 1);
        let ops: Value =
            serde_json::from_str(msg["ops_json"].as_str().unwrap()).expect("valid ops_json array");
        for op in ops.as_array().unwrap() {
            match op["op"].as_str() {
                Some("splice") if op["block_id"] == "b_01" => saw_splice = true,
                Some("format")
                    if op["block_id"] == "b_01"
                        && op["mode"] == "add"
                        && op["mark"][0] == "code" =>
                {
                    saw_format_code = true;
                }
                Some("set_attr")
                    if op.get("block_id").is_none()
                        && op["key"] == "page.width"
                        && op["value"] == "wide" =>
                {
                    saw_page_width = true;
                }
                _ => {}
            }
        }
    }
    assert!(saw_splice, "must emit valid splice BlockOp over WS");
    assert!(
        saw_format_code,
        "must emit format BlockOp with canonical mode='add' and mark=['code']"
    );
    assert!(
        saw_page_width,
        "must emit set_attr BlockOp for page.width over WS"
    );

    let remote_rev = rev.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
    world.daemon.emit(attn_protocol::DocBlockOpsMessage {
        doc: "bd-live".into(),
        client: "c-app".into(),
        rev: remote_rev,
        op_id: "remote-op-1".into(),
        stamp: format!("s{remote_rev}"),
        ops_json: r#"[{"op":"splice","block_id":"b_01","at":11,"del":0,"ins":"!"}]"#.into(),
        ..attn_protocol::DocBlockOpsMessage::new()
    });
    world.settle();
    assert_eq!(
        input_value(&world, &format!("{prefix}.block.b_01.input")),
        "Hello world!"
    );

    world.gesture(|d| {
        d.click(Target::key(format!("{prefix}.undo")));
        d.click(Target::key(format!("{prefix}.undo")));
        d.click(Target::key(format!("{prefix}.undo")));
    });
    world.settle();
    assert_eq!(
        input_value(&world, &format!("{prefix}.block.b_01.input")),
        "Hello!",
        "local inverse-op undo after remote OT edit must revert only local text and preserve remote '!'"
    );

    world.gesture(|d| {
        d.click(Target::key(format!("{prefix}.block.b_01.input")));
        d.press("enter");
    });
    world.settle();
    let split: Value = world
        .daemon
        .sent_of("doc_block_op")
        .iter()
        .flat_map(|msg| {
            serde_json::from_str::<Vec<Value>>(msg["ops_json"].as_str().unwrap()).unwrap()
        })
        .find(|op| op["op"] == "split")
        .expect("Enter sends a split");
    let new_id = split["new_id"].as_str().unwrap();
    let right = &"Hello!"[split["at"].as_u64().unwrap_or(0) as usize..];
    let remote_rev = rev.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
    world.daemon.emit(attn_protocol::DocBlockOpsMessage {
        doc: "bd-live".into(),
        client: "c-app".into(),
        rev: remote_rev,
        op_id: "remote-op-2".into(),
        stamp: format!("s{remote_rev}"),
        ops_json: json!([{
            "op": "replace",
            "block_id": new_id,
            "block": { "id": new_id, "t": "h2", "c": [format!("{right} and more")] },
            "old_text": right,
        }])
        .to_string(),
        ..attn_protocol::DocBlockOpsMessage::new()
    });
    world.settle();
    world.gesture(|d| {
        d.click(Target::key(format!("{prefix}.undo")));
    });
    world.settle();
    assert_eq!(
        input_value(&world, &format!("{prefix}.block.b_01.input")),
        "Hello! and more",
        "undo of Enter must join the block a remote client replaced"
    );
    assert!(
        world.daemon.sent_of("fs_write").is_empty(),
        "live Block OT session must not trigger concurrent raw fs_write autosaves"
    );

    world.advance(Duration::from_secs(2));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn attndoc_editor_resyncs_when_the_daemon_says_the_file_changed_and_typing_lands_in_the_new_text() {
    let initial = r#"{"v":1,"blocks":[
  {"id":"b_01","t":"p","c":["Hello"]}
]}
"#;
    let rewritten = r#"{"v":1,"blocks":[
  {"id":"b_01","t":"p","c":["Heartbeat Hello"]}
]}
"#;
    let mut settings = BTreeMap::new();
    settings.insert("notebook.root.effective".into(), NOTEBOOK.into());
    let daemon = Daemon::scripted().state(InitialStateMessage {
        selected_profile_id: Some(ProfileID::new("work")),
        profiles: Some(vec![Profile {
            id: ProfileID::new("work"),
            name: "Work".into(),
            current_desktop_id: "work/desktop_1".into(),
            ..Profile::default()
        }]),
        settings: Some(settings),
        sessions: Some(vec![Session {
            id: attn_protocol::SessionID::new("s-a"),
            label: "Agent a".into(),
            directory: "/work/a".into(),
            profile_id: ProfileID::new("work"),
            ..Session::default()
        }]),
        desktops: Some(vec![Desktop {
            id: "work/desktop_1".into(),
            profile_id: ProfileID::new("work"),
            name: "Desktop 1".into(),
            shortcut_slot: Some(1),
            order_key: "1".into(),
            tree_json: row(vec![pane("a"), editor_tile("n", "live.attndoc")]).to_string(),
            active_pane_id: "a".into(),
            panes: vec![DesktopPane {
                desktop_id: "work/desktop_1".into(),
                pane_id: "a".into(),
                runtime_id: attn_protocol::TerminalID::new("r-a"),
                session_id: attn_protocol::SessionID::new("s-a"),
                kind: attn_protocol::LayoutPaneKind::Agent,
                ..DesktopPane::default()
            }],
            revision: 1,
            ..Desktop::default()
        }]),
        ..InitialStateMessage::new()
    });
    let disk = Disk::with(&[("live.attndoc", initial)]);
    disk.serve(&daemon);
    let initial_copy = initial.to_owned();
    let rewritten_copy = rewritten.to_owned();
    let opens = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let opens_seen = opens.clone();
    daemon.on("doc_block_open", move |req| {
        let nth = opens_seen.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let (client, rev, doc_json) = if nth == 0 {
            ("c-app-1", 1, initial_copy.clone())
        } else {
            ("c-app-2", 3, rewritten_copy.clone())
        };
        json!({
            "event": "doc_block_snapshot",
            "request_id": req["request_id"],
            "success": true,
            "doc": "bd-live",
            "path": "live.attndoc",
            "client": client,
            "rev": rev,
            "stamp": "s1",
            "doc_json": doc_json,
            "sidecar_json": "{}"
        })
    });
    daemon.on("doc_block_op", |req| {
        json!({
            "event": "doc_block_ops",
            "doc": req["doc"],
            "client": req["client"],
            "rev": 4,
            "op_id": req["op_id"],
            "stamp": "s4",
            "ops_json": req["ops_json"],
            "sidecar_json": "{}"
        })
    });
    daemon.on("fs_watch", |req| {
        let root = req["root"].as_str().unwrap_or("");
        json!({ "event": "fs_watch_result", "success": true, "root": format!("/private{root}") })
    });
    daemon.on(
        "fs_unwatch",
        |req| json!({ "event": "fs_unwatch_result", "success": true, "root": req["root"] }),
    );
    daemon.on(
        "desktop_update_tile",
        |_| json!({ "event": "profile_action_result", "success": true }),
    );
    daemon.on(
        "desktop_dock_tile",
        |_| json!({ "event": "profile_action_result", "success": true }),
    );

    let mut world = World::start_sized(daemon, (1600.0, 900.0));
    world.open_desktop();
    let prefix = "notebook.tile.n.editor";
    let input = format!("{prefix}.block.b_01.input");
    assert_eq!(input_value(&world, &input), "Hello");

    world.daemon.emit(attn_protocol::DocBlockRefusedMessage {
        doc: "bd-live".into(),
        client: "c-app-1".into(),
        error: "document changed on disk; reopen to resync".into(),
        ..attn_protocol::DocBlockRefusedMessage::new()
    });
    world.settle();
    assert_eq!(
        input_value(&world, &input),
        "Heartbeat Hello",
        "the editor must show the rewritten file after the daemon's resync notice"
    );
    assert_eq!(opens.load(std::sync::atomic::Ordering::SeqCst), 2);

    world.gesture(|d| {
        d.click(Target::key(input.clone()));
        d.press("end");
        d.type_text("!");
    });
    world.settle();
    assert_eq!(input_value(&world, &input), "Heartbeat Hello!");
    let sent = world.daemon.sent_of("doc_block_op");
    let last = sent.last().expect("typing after the resync sends an op");
    assert_eq!(last["client"], "c-app-2");
    assert_eq!(last["base_rev"], 3);
    let ops: Value = serde_json::from_str(last["ops_json"].as_str().unwrap()).unwrap();
    assert_eq!(
        ops[0]["at"], 15,
        "the splice must land at the end of the new text"
    );

    world.advance(Duration::from_secs(2));
    assert!(world.runtime_is_at_rest());
}

#[derive(Default)]
struct OpLog {
    rev: i64,
    replies: BTreeMap<String, (i64, String)>,
    applied: Vec<String>,
    stale_next: bool,
}

fn block_ot_world(client: &'static str, log: std::sync::Arc<std::sync::Mutex<OpLog>>) -> World {
    let initial = r#"{"v":1,"blocks":[
  {"id":"b_01","t":"p","c":["Hello"]}
]}
"#;
    let mut settings = BTreeMap::new();
    settings.insert("notebook.root.effective".into(), NOTEBOOK.into());
    let daemon = Daemon::scripted().state(InitialStateMessage {
        selected_profile_id: Some(ProfileID::new("work")),
        profiles: Some(vec![Profile {
            id: ProfileID::new("work"),
            name: "Work".into(),
            current_desktop_id: "work/desktop_1".into(),
            ..Profile::default()
        }]),
        settings: Some(settings),
        sessions: Some(vec![Session {
            id: attn_protocol::SessionID::new("s-a"),
            label: "Agent a".into(),
            directory: "/work/a".into(),
            profile_id: ProfileID::new("work"),
            ..Session::default()
        }]),
        desktops: Some(vec![Desktop {
            id: "work/desktop_1".into(),
            profile_id: ProfileID::new("work"),
            name: "Desktop 1".into(),
            shortcut_slot: Some(1),
            order_key: "1".into(),
            tree_json: row(vec![pane("a"), editor_tile("n", "live.attndoc")]).to_string(),
            active_pane_id: "a".into(),
            panes: vec![DesktopPane {
                desktop_id: "work/desktop_1".into(),
                pane_id: "a".into(),
                runtime_id: attn_protocol::TerminalID::new("r-a"),
                session_id: attn_protocol::SessionID::new("s-a"),
                kind: attn_protocol::LayoutPaneKind::Agent,
                ..DesktopPane::default()
            }],
            revision: 1,
            ..Desktop::default()
        }]),
        ..InitialStateMessage::new()
    });
    let disk = Disk::with(&[("live.attndoc", initial)]);
    disk.serve(&daemon);

    let initial_copy = initial.to_owned();
    let open_log = log.clone();
    daemon.on("doc_block_open", move |req| {
        json!({
            "event": "doc_block_snapshot",
            "request_id": req["request_id"],
            "success": true,
            "doc": "bd-live",
            "path": "live.attndoc",
            "client": client,
            "rev": open_log.lock().unwrap().rev,
            "stamp": "s",
            "doc_json": initial_copy,
            "sidecar_json": "{}"
        })
    });
    daemon.on("doc_block_op", move |req| {
        let mut log = log.lock().unwrap();
        let op_id = req["op_id"].as_str().unwrap_or_default().to_owned();
        let (rev, ops) = if log.stale_next {
            log.stale_next = false;
            (1, "[]".to_owned())
        } else if let Some((rev, ops)) = log.replies.get(&op_id) {
            (*rev, ops.clone())
        } else {
            log.rev += 1;
            let ops = req["ops_json"].as_str().unwrap_or_default().to_owned();
            let rev = log.rev;
            log.replies.insert(op_id.clone(), (rev, ops.clone()));
            log.applied.push(ops.clone());
            (rev, ops)
        };
        json!({
            "event": "doc_block_ops",
            "doc": req["doc"],
            "client": req["client"],
            "rev": rev,
            "op_id": op_id,
            "stamp": format!("s{rev}"),
            "ops_json": ops,
            "sidecar_json": "{}"
        })
    });
    daemon.on("fs_watch", |req| {
        let root = req["root"].as_str().unwrap_or("");
        json!({ "event": "fs_watch_result", "success": true, "root": format!("/private{root}") })
    });
    daemon.on(
        "fs_unwatch",
        |req| json!({ "event": "fs_unwatch_result", "success": true, "root": req["root"] }),
    );
    daemon.on(
        "desktop_update_tile",
        |_| json!({ "event": "profile_action_result", "success": true }),
    );
    daemon.on(
        "desktop_dock_tile",
        |_| json!({ "event": "profile_action_result", "success": true }),
    );

    let mut world = World::start_sized(daemon, (1600.0, 900.0));
    world.open_desktop();
    world
}

fn type_into_first_block(world: &mut World, text: &str) {
    let key = "notebook.tile.n.editor.block.b_01.input";
    world.gesture(|d| {
        d.click(Target::key(key));
        d.type_text(text);
    });
    world.settle();
}

#[test]
fn attndoc_edits_after_an_app_restart_reach_the_daemon_despite_the_ops_an_earlier_run_sent() {
    let log = std::sync::Arc::new(std::sync::Mutex::new(OpLog {
        rev: 1,
        ..OpLog::default()
    }));
    {
        let mut first = block_ot_world("c-first", log.clone());
        type_into_first_block(&mut first, " one");
    }
    let applied_before = log.lock().unwrap().applied.len();
    assert!(
        applied_before > 0,
        "the first run's edit must reach the daemon"
    );

    let mut second = block_ot_world("c-second", log.clone());
    type_into_first_block(&mut second, " two");
    type_into_first_block(&mut second, " more");
    let applied = log.lock().unwrap().applied.clone();
    assert!(
        applied.len() >= applied_before + 2,
        "both gestures of the second run must reach the daemon, got {applied:?}"
    );
}

#[test]
fn attndoc_a_reply_with_no_newer_rev_for_the_op_in_flight_does_not_stop_later_ops() {
    let log = std::sync::Arc::new(std::sync::Mutex::new(OpLog {
        rev: 1,
        stale_next: true,
        ..OpLog::default()
    }));
    let mut world = block_ot_world("c-app", log.clone());
    type_into_first_block(&mut world, " first");
    type_into_first_block(&mut world, " second");
    assert!(
        world.daemon.sent_of("doc_block_op").len() >= 2,
        "an op after a stale-rev ack must still be sent"
    );
    assert!(
        !log.lock().unwrap().applied.is_empty(),
        "the later op must reach the daemon"
    );
}

#[test]
fn a_refused_block_op_keeps_the_typed_text_and_sends_it_again_on_the_new_snapshot() {
    let initial = r#"{"v":1,"blocks":[
  {"id":"b_01","t":"p","c":["Hello"]}
]}
"#;
    let ops_seen = std::sync::atomic::AtomicUsize::new(0);
    let (daemon, _disk) = block_ot_daemon(
        initial,
        |_| (1, initial.to_owned()),
        move |req| {
            if ops_seen.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0 {
                Some(json!({
                    "event": "doc_block_refused",
                    "doc": req["doc"],
                    "client": req["client"],
                    "op_id": req["op_id"],
                    "error": "document changed on disk; reopen to resync"
                }))
            } else {
                Some(block_ot_ack(req, 2))
            }
        },
    );
    let mut world = World::start_sized(daemon, (1600.0, 900.0));
    world.open_desktop();
    let key = "notebook.tile.n.editor.block.b_01.input";

    world.gesture(|d| {
        d.click(Target::key(key));
        d.type_text(" world");
    });
    world.settle();

    assert_eq!(input_value(&world, key), "Hello world");
    let sent = world.daemon.sent_of("doc_block_op");
    assert!(sent.len() >= 2, "refused op must be resent: {sent:?}");
    assert_eq!(
        sent[1]["op_id"], sent[0]["op_id"],
        "retry after refusal must keep the stable op_id"
    );
    assert_eq!(sent[1]["base_rev"], 1);
    let resent_text: String = sent[1..].iter().flat_map(spliced_text).collect();
    assert_eq!(resent_text, " world");
}

#[test]
fn text_typed_while_the_daemon_is_away_survives_the_reconnect_and_reaches_the_daemon() {
    let initial = r#"{"v":1,"blocks":[
  {"id":"b_01","t":"p","c":["Hello"]}
]}
"#;
    let (daemon, _disk) = block_ot_daemon(
        initial,
        move |opens| {
            if opens == 0 {
                (1, initial.to_owned())
            } else {
                (2, initial.replace("Hello", "Hello!"))
            }
        },
        |req| Some(block_ot_ack(req, 2)),
    );
    let mut world = World::start_sized(daemon, (1600.0, 900.0));
    world.open_desktop();
    let key = "notebook.tile.n.editor.block.b_01.input";

    world.gesture(|d| {
        d.click(Target::key(key));
        d.type_text("!");
    });
    world.settle();
    world.daemon.refuse_connections(true);
    world.daemon.disconnect();
    world.settle();
    world.gesture(|d| {
        d.click(Target::key(key));
        d.type_text(" offline");
    });
    world.settle();
    let before = world.daemon.connections();
    world.daemon.refuse_connections(false);
    world.wait_for_reconnect(before);
    world.settle();

    assert_eq!(input_value(&world, key), "Hello! offline");
    let sent = world.daemon.sent_of("doc_block_op");
    let resent = sent.last().expect("the offline text goes to the daemon");
    assert_eq!(resent["base_rev"], 2);
    assert_eq!(spliced_text(resent).concat(), " offline");
}

#[test]
fn a_reconnect_after_the_daemon_kept_the_unacknowledged_op_does_not_type_it_twice() {
    let initial = r#"{"v":1,"blocks":[
  {"id":"b_01","t":"p","c":["Hello"]}
]}
"#;
    let (daemon, _disk) = block_ot_daemon_with_applied(
        initial,
        move |opens, _| {
            if opens == 0 {
                (1, initial.to_owned(), Some(false))
            } else {
                (2, initial.replace("Hello", "Hello!"), Some(true))
            }
        },
        |_| None,
    );
    let mut world = World::start_sized(daemon, (1600.0, 900.0));
    world.open_desktop();
    let key = "notebook.tile.n.editor.block.b_01.input";

    world.gesture(|d| {
        d.click(Target::key(key));
        d.type_text("!");
    });
    world.settle();
    world.reconnect();
    world.settle();

    assert_eq!(input_value(&world, key), "Hello!");
    let sent_ops = world.daemon.sent_of("doc_block_op");
    assert_eq!(sent_ops.len(), 1);
    let opens = world.daemon.sent_of("doc_block_open");
    assert_eq!(opens[1]["pending_op_id"], sent_ops[0]["op_id"]);
}

#[test]
fn a_resync_rebases_typed_text_onto_a_block_the_snapshot_changed() {
    let initial = r#"{"v":1,"blocks":[
  {"id":"b_01","t":"p","c":["Hello"]},
  {"id":"b_02","t":"p","c":["World"]}
]}
"#;
    let ops_seen = std::sync::atomic::AtomicUsize::new(0);
    let (daemon, _disk) = block_ot_daemon(
        initial,
        move |opens| {
            if opens == 0 {
                (1, initial.to_owned())
            } else {
                (2, initial.replace("Hello", "Hello there"))
            }
        },
        move |req| {
            if ops_seen.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0 {
                Some(json!({
                    "event": "doc_block_refused",
                    "doc": req["doc"],
                    "client": req["client"],
                    "op_id": req["op_id"],
                    "error": "document changed on disk; reopen to resync"
                }))
            } else {
                Some(block_ot_ack(req, 3))
            }
        },
    );
    let mut world = World::start_sized(daemon, (1600.0, 900.0));
    world.open_desktop();
    let first = "notebook.tile.n.editor.block.b_01.input";
    let second = "notebook.tile.n.editor.block.b_02.input";

    world.gesture(|d| {
        d.click(Target::key(first));
        d.type_text("!");
        d.click(Target::key(second));
        d.type_text("!");
    });
    world.settle();

    assert_eq!(input_value(&world, first), "Hello there!");
    assert_eq!(input_value(&world, second), "World!");
}

#[test]
fn a_batch_the_daemon_refuses_twice_halts_without_evicting_typed_text() {
    let initial = r#"{"v":1,"blocks":[
  {"id":"b_01","t":"p","c":["Hello"]}
]}
"#;
    let (daemon, _disk) = block_ot_daemon(
        initial,
        |_| (1, initial.to_owned()),
        |req| {
            Some(json!({
                "event": "doc_block_refused",
                "doc": req["doc"],
                "client": req["client"],
                "op_id": req["op_id"],
                "error": "invalid op"
            }))
        },
    );
    let mut world = World::start_sized(daemon, (1600.0, 900.0));
    world.open_desktop();
    let key = "notebook.tile.n.editor.block.b_01.input";

    world.gesture(|d| {
        d.click(Target::key(key));
        d.type_text("!");
    });
    world.settle();

    assert_eq!(world.daemon.sent_of("doc_block_op").len(), 2);
    assert_eq!(input_value(&world, key), "Hello!");
    let notice = world.screen().get(Target::key("notebook.save-error"));
    assert!(
        notice.name.as_deref().unwrap_or("").contains("invalid op"),
        "halted refusal must surface an error notice: {notice:?}"
    );
    world.advance(Duration::from_secs(2));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_broadcast_resync_does_not_consume_the_in_flight_ops_refusal_budget() {
    let initial = r#"{"v":1,"blocks":[
  {"id":"b_01","t":"p","c":["Hello"]}
]}
"#;
    let ops_seen = std::sync::atomic::AtomicUsize::new(0);
    let (daemon, _disk) = block_ot_daemon(
        initial,
        |_| (1, initial.to_owned()),
        move |req| match ops_seen.fetch_add(1, std::sync::atomic::Ordering::SeqCst) {
            0 => None,
            1 => Some(json!({
                "event": "doc_block_refused",
                "doc": req["doc"],
                "client": req["client"],
                "op_id": req["op_id"],
                "error": "conflict"
            })),
            _ => Some(block_ot_ack(req, 2)),
        },
    );
    let mut world = World::start_sized(daemon, (1600.0, 900.0));
    world.open_desktop();
    let key = "notebook.tile.n.editor.block.b_01.input";

    world.gesture(|d| {
        d.click(Target::key(key));
        d.type_text("!");
    });
    world.settle();

    world.daemon.emit(attn_protocol::DocBlockRefusedMessage {
        doc: "bd-live".into(),
        client: "c-app".into(),
        error: "resync".into(),
        ..attn_protocol::DocBlockRefusedMessage::new()
    });
    world.settle();

    assert_eq!(input_value(&world, key), "Hello!");
    let sent = world.daemon.sent_of("doc_block_op");
    assert_eq!(
        sent.len(),
        3,
        "broadcast resync + 1 conflict refusal + ack: {sent:?}"
    );
    assert_eq!(sent[0]["op_id"], sent[1]["op_id"]);
    assert_eq!(sent[1]["op_id"], sent[2]["op_id"]);
    assert!(
        world
            .screen()
            .find(Target::key("notebook.save-error"))
            .is_none()
    );
}

#[test]
fn a_reconnect_with_since_ops_falls_back_to_diff_rebase_when_disk_changed_outside_sidecar() {
    let initial = r#"{"v":1,"blocks":[
  {"id":"b_01","t":"p","c":["Hello world"]},
  {"id":"b_02","t":"p","c":["Tail"]}
]}
"#;
    let externally_changed = r#"{"v":1,"blocks":[
  {"id":"b_01","t":"p","c":["PREFIX: Hello world"]},
  {"id":"b_02","t":"p","c":["Tail!"]}
]}
"#;
    let disk = Disk::with(&[("live.attndoc", initial)]);
    let daemon = Daemon::scripted().state(InitialStateMessage {
        selected_profile_id: Some(ProfileID::new("work")),
        profiles: Some(vec![Profile {
            id: ProfileID::new("work"),
            name: "Work".into(),
            current_desktop_id: super::DESKTOP.into(),
            ..Profile::default()
        }]),
        desktops: Some(vec![super::desktop(
            row(vec![pane("a"), editor_tile("n", "live.attndoc")]),
            1,
        )]),
        settings: Some(BTreeMap::from([(
            "notebook.root.effective".into(),
            NOTEBOOK.into(),
        )])),
        ..InitialStateMessage::new()
    });
    disk.serve(&daemon);
    let opens = std::sync::atomic::AtomicUsize::new(0);
    let first_op_id = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
    let open_first_op = first_op_id.clone();
    daemon.on("doc_block_open", move |req| {
        let idx = opens.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        if idx == 0 {
            json!({
                "event": "doc_block_snapshot",
                "request_id": req["request_id"],
                "success": true,
                "doc": "bd-live",
                "path": "live.attndoc",
                "client": "c-app",
                "rev": 1,
                "stamp": "s1",
                "doc_json": initial,
                "sidecar_json": "{}"
            })
        } else {
            let applied_id = open_first_op.lock().unwrap().clone();
            assert_eq!(req["since_rev"], 1);
            assert_eq!(req["pending_op_id"], applied_id);
            json!({
                "event": "doc_block_snapshot",
                "request_id": req["request_id"],
                "success": true,
                "doc": "bd-live",
                "path": "live.attndoc",
                "client": "c-app",
                "rev": 2,
                "stamp": "s2",
                "doc_json": externally_changed,
                "sidecar_json": "{}",
                "pending_op_applied": true,
                "since_ops": [{
                    "rev": 2,
                    "op_id": applied_id,
                    "ops_json": "[{\"op\":\"splice\",\"block_id\":\"b_02\",\"at\":4,\"del\":0,\"ins\":\"!\"}]"
                }]
            })
        }
    });
    let op_first = first_op_id.clone();
    let op_calls = std::sync::atomic::AtomicUsize::new(0);
    daemon.on("doc_block_op", move |req| {
        let n = op_calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        if n == 0 {
            *op_first.lock().unwrap() = req["op_id"].as_str().unwrap_or_default().to_owned();
            None
        } else {
            Some(block_ot_ack(req, 3))
        }
    });
    daemon.on("fs_watch", |req| {
        let root = req["root"].as_str().unwrap_or("");
        json!({ "event": "fs_watch_result", "success": true, "root": format!("/private{root}") })
    });
    daemon.on(
        "fs_unwatch",
        |req| json!({ "event": "fs_unwatch_result", "success": true, "root": req["root"] }),
    );

    let mut world = World::start_sized(daemon, (1600.0, 900.0));
    world.open_desktop();
    let b1 = "notebook.tile.n.editor.block.b_01.input";
    let b2 = "notebook.tile.n.editor.block.b_02.input";

    world.gesture(|d| {
        d.click(Target::key(b2));
        d.type_text("!");
        d.click(Target::key(b1));
        d.type_text("?");
    });
    world.settle();
    world.reconnect();
    world.settle();

    assert_eq!(input_value(&world, b1), "PREFIX: Hello world?");
    assert_eq!(input_value(&world, b2), "Tail!");
}

#[test]
fn a_reconnect_after_the_daemon_kept_the_in_flight_op_still_sends_the_text_queued_behind_it() {
    let initial = r#"{"v":1,"blocks":[
  {"id":"b_01","t":"p","c":["Hello"]}
]}
"#;
    let (daemon, _disk) = block_ot_daemon_with_applied(
        initial,
        move |opens, _| {
            if opens == 0 {
                (1, initial.to_owned(), Some(false))
            } else {
                (2, initial.replace("Hello", "Helloa"), Some(true))
            }
        },
        |_| None,
    );
    let mut world = World::start_sized(daemon, (1600.0, 900.0));
    world.open_desktop();
    let key = "notebook.tile.n.editor.block.b_01.input";

    world.gesture(|d| {
        d.click(Target::key(key));
        d.type_text("abc");
    });
    world.settle();
    world.reconnect();
    world.settle();

    assert_eq!(input_value(&world, key), "Helloabc");
    let sent = world.daemon.sent_of("doc_block_op");
    let opens = world.daemon.sent_of("doc_block_open");
    assert_eq!(opens[1]["pending_op_id"], sent[0]["op_id"]);
    let resent = sent.last().expect("the queued text goes to the daemon");
    assert_eq!(resent["base_rev"], 2);
    assert_eq!(spliced_text(resent).concat(), "bc");
}

#[test]
fn notebook_convert_export_and_sync_conflict_header_actions() {
    let md_src = "# Spec\n\nBody text.\n";
    let attndoc_src = r#"{"v":1,"blocks":[
  {"id":"b_01","t":"h1","c":["Spec"]},
  {"id":"b_02","t":"p","c":["Primary copy"]},
  {"id":"b_02_conflict","t":"p","attrs":{"sync_conflict":true},"c":["Conflict copy"]}
]}
"#;
    let disk = Disk::with(&[("spec.md", md_src), ("spec.attndoc", attndoc_src)]);
    let mut world = start_with(
        &disk,
        Some(row(vec![pane("a"), editor_tile("n", "spec.md")])),
    );
    world.daemon.emit(SettingsUpdatedMessage {
        settings: Some(BTreeMap::from([
            ("notebook.root.effective".into(), NOTEBOOK.into()),
            ("attn_docs_enabled".into(), "true".into()),
        ])),
        ..SettingsUpdatedMessage::new()
    });
    world.settle();

    world.daemon.on("doc_convert", |req| {
        let target = req["target"].as_str().unwrap_or_default();
        let next_path = if target == "attndoc" {
            "spec.attndoc"
        } else {
            "spec.md"
        };
        json!({
            "event": "doc_convert_result",
            "request_id": req["request_id"],
            "success": true,
            "path": next_path
        })
    });
    world.daemon.on("doc_block_open", move |req| {
        json!({
            "event": "doc_block_snapshot",
            "request_id": req["request_id"],
            "success": true,
            "doc": "bd-conv",
            "path": req["path"],
            "client": "c-conv",
            "rev": 1,
            "stamp": "s-1",
            "doc_json": attndoc_src,
            "sync_conflict": true
        })
    });
    world.daemon.on("doc_block_op", |req| block_ot_ack(req, 2));
    world.daemon.on("doc_export_markdown", |req| {
        json!({
            "event": "doc_export_markdown_result",
            "request_id": req["request_id"],
            "success": true,
            "markdown": "# Spec\n\nPrimary copy\n"
        })
    });

    world.gesture(|d| d.click(Target::key("notebook.tile.n.doc.convert-to-attndoc")));
    world.settle();
    let convs = world.daemon.sent_of("doc_convert");
    assert_eq!(convs.len(), 1);
    assert_eq!(convs[0]["path"], json!("spec.md"));
    assert_eq!(convs[0]["target"], json!("attndoc"));

    assert!(
        world
            .screen()
            .find(Target::key("notebook.tile.n.attndoc.sync-conflict"))
            .is_some(),
        "sync_conflict banner should render on merged conflict doc:\n{}",
        world.screen()
    );
    world.advance(Duration::from_secs(2));
    assert!(world.runtime_is_at_rest());

    world.gesture(|d| d.click(Target::key("notebook.tile.n.attndoc.resolve-sync-conflict")));
    world.settle();
    assert!(
        world
            .screen()
            .find(Target::key("notebook.tile.n.attndoc.sync-conflict"))
            .is_none(),
        "Mark resolved should clear the sync conflict banner immediately"
    );
    let block_ops = world.daemon.sent_of("doc_block_op");
    assert_eq!(block_ops.len(), 1);
    assert!(
        block_ops[0]["ops_json"]
            .as_str()
            .unwrap_or_default()
            .contains("\"sync_conflict\""),
        "Mark resolved should emit set_attr clearing sync_conflict: {:?}",
        block_ops[0]
    );

    assert!(
        world
            .screen()
            .find(Target::key("notebook.tile.n.doc.export-markdown"))
            .is_some()
    );
    assert!(
        world
            .screen()
            .find(Target::key("notebook.tile.n.doc.convert-to-markdown"))
            .is_some()
    );

    world.gesture(|d| d.click(Target::key("notebook.tile.n.doc.export-markdown")));
    world.settle();
    let exports = world.daemon.sent_of("doc_export_markdown");
    assert_eq!(exports.len(), 1);
    assert_eq!(exports[0]["path"], json!("spec.attndoc"));

    world.gesture(|d| d.click(Target::key("notebook.tile.n.doc.convert-to-markdown")));
    world.settle();
    let convs = world.daemon.sent_of("doc_convert");
    assert_eq!(convs.len(), 2);
    assert_eq!(convs[1]["path"], json!("spec.attndoc"));
    assert_eq!(convs[1]["target"], json!("markdown"));
    assert!(
        world
            .screen()
            .find(Target::key("notebook.tile.n.doc.convert-to-attndoc"))
            .is_some(),
        "converting back to Markdown should reopen spec.md:\n{}",
        world.screen()
    );
    assert!(
        world
            .screen()
            .find(Target::key("notebook.tile.n.attndoc.sync-conflict"))
            .is_none()
    );
    world.advance(Duration::from_secs(6));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn repo_tile_copy_to_notebook_imports_standalone_attndoc_with_one_way_export() {
    let repo_file = "/Users/victor/repo/docs/spec.md";
    let repo_md = "# Repo Spec\n\nSee [API](./api.md).\n\n![Diagram](./diagram.png)\n";
    let imported_doc = r#"{"v":1,"blocks":[
  {"id":"b_01","t":"h1","c":["Repo Spec"]},
  {"id":"b_02","t":"p","c":["See ",["API",[["link","./api.md"]]]]},
  {"id":"b_03","t":"image","attrs":{"src":"./diagram.png"}}
]}
"#;
    let disk = Disk::with(&[("imported/spec.attndoc", imported_doc)]);
    let mut world = start_with(
        &disk,
        Some(row(vec![
            pane("a"),
            json!({
                "type": "tile",
                "tile_id": "t-repo",
                "tile_kind": "markdown",
                "tile_params": json!({ "path": repo_file }).to_string(),
                "tile_session_id": "s-a",
            }),
        ])),
    );
    world.daemon.emit(SettingsUpdatedMessage {
        settings: Some(BTreeMap::from([
            ("notebook.root.effective".into(), NOTEBOOK.into()),
            ("attn_docs_enabled".into(), "true".into()),
        ])),
        ..SettingsUpdatedMessage::new()
    });
    world.daemon.emit(attn_protocol::DesktopTileContentMessage {
        desktop_id: super::DESKTOP.into(),
        tile_id: "t-repo".into(),
        tile_kind: "markdown".into(),
        path: repo_file.into(),
        content: repo_md.into(),
        ..attn_protocol::DesktopTileContentMessage::new()
    });
    world.settle();

    assert!(
        world
            .screen()
            .find(Target::key("notebook.tile.t-repo.doc.copy-to-notebook"))
            .is_some(),
        "repo markdown tile should default to Copy to Notebook as attn doc:\n{}",
        world.screen()
    );
    assert!(
        world
            .screen()
            .find(Target::key("notebook.tile.t-repo.doc.convert-in-place"))
            .is_some(),
        "repo markdown tile should also offer secondary Convert in place"
    );

    world.daemon.on("doc_copy_to_notebook", move |req| {
        json!({
            "event": "doc_copy_to_notebook_result",
            "request_id": req["request_id"],
            "success": true,
            "notebook_path": "imported/spec.attndoc"
        })
    });
    world.daemon.on("doc_block_open", move |req| {
        json!({
            "event": "doc_block_snapshot",
            "request_id": req["request_id"],
            "success": true,
            "doc": "bd-imported",
            "path": req["path"],
            "client": "c-imported",
            "rev": 1,
            "stamp": "s-imported",
            "doc_json": imported_doc
        })
    });

    world.gesture(|d| d.click(Target::key("notebook.tile.t-repo.doc.copy-to-notebook")));
    world.settle();

    let copy_reqs = world.daemon.sent_of("doc_copy_to_notebook");
    assert_eq!(copy_reqs.len(), 1);
    assert_eq!(copy_reqs[0]["path"], json!(repo_file));

    let docked = world.daemon.sent_of("desktop_dock_tile");
    assert_eq!(docked.len(), 1);
    let nb_tile = "nb-imported";
    super::arrange(
        &mut world,
        row(vec![
            pane("a"),
            editor_tile(nb_tile, "imported/spec.attndoc"),
        ]),
        2,
    );
    world.settle();

    assert!(
        world
            .screen()
            .find(Target::key(format!(
                "notebook.tile.{nb_tile}.doc.export-markdown"
            )))
            .is_some(),
        "imported .attndoc should offer one-way Export Markdown:\n{}",
        world.screen()
    );
    assert!(
        world
            .screen()
            .find(Target::key(format!(
                "notebook.tile.{nb_tile}.doc.convert-to-markdown"
            )))
            .is_some(),
        "imported .attndoc should offer Convert to Markdown:\n{}",
        world.screen()
    );
    world.advance(Duration::from_secs(6));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn converting_a_files_tile_leaves_the_move_to_the_daemon_and_titles_the_tile_by_its_heading() {
    let markdown = "/Users/victor/repo/docs/guide.md";
    let attndoc = "/Users/victor/repo/docs/guide.attndoc";
    let headed = r#"{"v":1,"blocks":[{"id":"b_01","t":"h1","c":["Field guide"]}]}"#;
    let unheaded = r#"{"v":1,"blocks":[{"id":"b_01","t":"p","c":["No heading yet"]}]}"#;
    let tree = |path: &str| {
        row(vec![
            pane("a"),
            json!({
                "type": "tile",
                "tile_id": "t-pin",
                "tile_kind": "markdown",
                "tile_params": path,
                "tile_session_id": "s-a",
            }),
        ])
    };
    let show = |world: &mut World, path: &str, content: &str| {
        world.daemon.emit(attn_protocol::DesktopTileContentMessage {
            desktop_id: super::DESKTOP.into(),
            tile_id: "t-pin".into(),
            tile_kind: "markdown".into(),
            path: path.into(),
            content: content.into(),
            ..attn_protocol::DesktopTileContentMessage::new()
        });
        world.settle();
    };
    let title = |world: &World| {
        world
            .screen()
            .get(Target::key("tile.t-pin"))
            .name
            .unwrap_or_default()
    };
    let disk = Disk::with(&[]);
    let mut world = start_with(&disk, Some(tree(markdown)));
    world.daemon.emit(SettingsUpdatedMessage {
        settings: Some(BTreeMap::from([
            ("notebook.root.effective".into(), NOTEBOOK.into()),
            ("attn_docs_enabled".into(), "true".into()),
        ])),
        ..SettingsUpdatedMessage::new()
    });
    show(&mut world, markdown, "# Guide\n");
    assert_eq!(title(&world), "Guide");

    world.daemon.on("doc_convert", move |req| {
        json!({
            "event": "doc_convert_result",
            "request_id": req["request_id"],
            "success": true,
            "path": attndoc
        })
    });
    world.gesture(|d| d.click(Target::key("notebook.tile.t-pin.doc.convert-in-place")));
    world.settle();
    assert!(
        world.daemon.sent_of("desktop_update_tile").is_empty()
            && world.daemon.sent_of("open_markdown").is_empty(),
        "the daemon moves the tile with the file it converted"
    );

    world.daemon.emit(ProfileArrangementChangedMessage {
        profile: super::profile(),
        desktops: vec![super::desktop(tree(attndoc), 2)],
        ..ProfileArrangementChangedMessage::new()
    });
    show(&mut world, attndoc, headed);
    assert_eq!(title(&world), "Field guide");
    assert!(
        world
            .screen()
            .find(Target::key("notebook.tile.t-pin.doc.convert-to-markdown"))
            .is_some(),
        "the tile shows the attn doc its file became"
    );

    show(&mut world, attndoc, unheaded);
    assert_eq!(title(&world), "guide.attndoc");
    world.advance(Duration::from_secs(2));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn attndoc_page_is_horizontally_centered_in_normal_and_wide_modes() {
    let raw = r#"{"v":1,"blocks":[{"id":"b1","t":"p","c":["Centered reading column."]}]}"#;
    let disk = Disk::with(&[("centered.attndoc", raw)]);
    let mut world = start_with(&disk, Some(editor_tile("n", "centered.attndoc")));
    world.resize((1400.0, 900.0));
    world.settle();

    let scroll = world
        .screen()
        .bounds(Target::key("notebook.tile.n.scroll"))
        .expect("notebook scroll container");
    let editor_normal = world
        .screen()
        .bounds(Target::key("notebook.tile.n.editor"))
        .expect("attndoc editor region in normal mode");
    let left_normal = editor_normal[0] - scroll[0];
    let right_normal = (scroll[0] + scroll[2]) - (editor_normal[0] + editor_normal[2]);
    assert!(
        editor_normal[2] <= 641.0,
        "normal mode should stay at reading measure, got width {}",
        editor_normal[2]
    );
    assert!(
        left_normal > 100.0 && (left_normal - right_normal).abs() <= 2.0,
        "normal mode must be horizontally centered: left={left_normal}, right={right_normal}, editor={editor_normal:?}, scroll={scroll:?}"
    );

    world.gesture(|d| d.click(Target::key("notebook.tile.n.editor.page-width")));
    flush_autosave(&mut world);

    let editor_wide = world
        .screen()
        .bounds(Target::key("notebook.tile.n.editor"))
        .expect("attndoc editor region in wide mode");
    let left_wide = editor_wide[0] - scroll[0];
    let right_wide = (scroll[0] + scroll[2]) - (editor_wide[0] + editor_wide[2]);
    assert!(
        editor_wide[2] > 900.0 && editor_wide[2] <= 1081.0,
        "wide mode should expand up to wide measure, got width {}",
        editor_wide[2]
    );
    assert!(
        (left_wide - right_wide).abs() <= 2.0,
        "wide mode must stay horizontally centered in wider viewports: left={left_wide}, right={right_wide}, editor={editor_wide:?}, scroll={scroll:?}"
    );
    world.advance(Duration::from_secs(3));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_remote_replace_on_the_same_block_preserves_concurrent_local_typing() {
    let initial = r#"{"v":1,"blocks":[
  {"id":"b_01","t":"p","c":["Hello world"]}
]}
"#;
    let (daemon, _disk) = block_ot_daemon(initial, |_| (1, initial.to_owned()), |_| None);
    let mut world = World::start_sized(daemon, (1600.0, 900.0));
    world.open_desktop();
    let key = "notebook.tile.n.editor.block.b_01.input";

    world.gesture(|d| {
        d.click(Target::key(key));
        d.type_text("!");
    });
    world.settle();
    assert_eq!(input_value(&world, key), "Hello world!");

    world.gesture(|d| {
        d.type_text("?");
    });
    world.settle();
    assert_eq!(input_value(&world, key), "Hello world!?");

    let sent_before = world.daemon.sent_of("doc_block_op");
    assert_eq!(sent_before.len(), 1);
    let first_op_id = sent_before[0]["op_id"].as_str().unwrap().to_owned();

    world.daemon.emit(attn_protocol::DocBlockOpsMessage {
        doc: "bd-live".into(),
        client: "c-app".into(),
        rev: 2,
        op_id: "remote-replace".into(),
        ops_json: r#"[{"op":"replace","block_id":"b_01","block":{"id":"b_01","t":"h2","c":["Say: Hello world"]}}]"#.into(),
        ..attn_protocol::DocBlockOpsMessage::new()
    });
    world.settle();

    assert_eq!(
        input_value(&world, key),
        "Say: Hello world!?",
        "concurrent local typing must survive a remote BlockOp::Replace on the same block"
    );

    world.daemon.emit(attn_protocol::DocBlockOpsMessage {
        doc: "bd-live".into(),
        client: "c-app".into(),
        rev: 3,
        op_id: first_op_id,
        ops_json: r#"[{"op":"splice","block_id":"b_01","at":16,"del":0,"ins":"!"}]"#.into(),
        ..attn_protocol::DocBlockOpsMessage::new()
    });
    world.settle();

    let sent_after = world.daemon.sent_of("doc_block_op");
    assert_eq!(sent_after.len(), 2, "queued second op must flush after ack");
    assert_eq!(sent_after[1]["base_rev"], json!(3));
    let second_ops: Value =
        serde_json::from_str(sent_after[1]["ops_json"].as_str().unwrap()).unwrap();
    assert_eq!(second_ops[0]["op"], json!("splice"));
    assert_eq!(second_ops[0]["at"], json!(17));
    assert_eq!(second_ops[0]["ins"], json!("?"));
    assert_eq!(input_value(&world, key), "Say: Hello world!?");
}

const THREE_BLOCKS: &str = r#"{"v":1,"blocks":[
  {"id":"b_01","t":"p","c":["First"]},
  {"id":"b_02","t":"quote","kids":[{"id":"b_03","t":"p","c":["Quoted"]}]},
  {"id":"b_04","t":"p","c":["Last"]}
]}
"#;

fn three_blocks() -> (Disk, World) {
    let disk = Disk::with(&[("menus.attndoc", THREE_BLOCKS)]);
    let world = start_with(&disk, Some(editor_tile("n", "menus.attndoc")));
    (disk, world)
}

fn in_menus_doc(part: &str) -> String {
    format!("notebook.tile.n.editor.{part}")
}

fn shows(world: &World, part: &str) -> bool {
    let key = in_menus_doc(part);
    world
        .runtime()
        .elements()
        .iter()
        .any(|e| e.key.as_deref() == Some(key.as_str()) && !e.exiting && e.opacity > 0.5)
}

fn block_tops(world: &World) -> Vec<f32> {
    ["b_01", "b_02", "b_03", "b_04"]
        .iter()
        .map(|id| element_center(world, &in_menus_doc(&format!("block.{id}"))).1)
        .collect()
}

fn point_at(world: &mut World, part: &str) {
    let at = element_center(world, &in_menus_doc(part));
    world.gesture(|d| d.move_to(at));
    world.advance(Duration::from_secs(1));
}

#[test]
fn a_blocks_gutter_shows_only_while_the_pointer_is_over_that_block_or_its_menu_is_open() {
    let (_disk, mut world) = three_blocks();
    let shown = |world: &World| -> Vec<&str> {
        ["b_01", "b_02", "b_03", "b_04"]
            .into_iter()
            .filter(|id| {
                let handle = shows(world, &format!("block.{id}.handle"));
                let quoted = *id == "b_03";
                assert!(quoted || handle == shows(world, &format!("block.{id}.add")));
                handle
            })
            .collect()
    };
    assert!(shown(&world).is_empty(), "no gutter shows at rest");

    point_at(&mut world, "block.b_01.input");
    assert_eq!(shown(&world), ["b_01"]);
    point_at(&mut world, "block.b_03.input");
    assert_eq!(
        shown(&world),
        ["b_02", "b_03"],
        "a block in a quote shows its handle beside the quote's gutter"
    );
    let [handle_x, handle_y, handle_w, handle_h] =
        element_rect(&world, &in_menus_doc("block.b_03.handle"));
    let [text_x, text_y, _, text_h] = element_rect(&world, &in_menus_doc("block.b_03.input"));
    let [outer_x, _, outer_w, _] = element_rect(&world, &in_menus_doc("block.b_02.handle"));
    assert!(outer_x + outer_w <= handle_x && handle_x + handle_w <= text_x);
    assert!(handle_y < text_y + text_h && text_y < handle_y + handle_h);
    let handle = element_center(&world, &in_menus_doc("block.b_03.handle"));
    world.gesture(|d| d.move_to(handle));
    world.advance(Duration::from_secs(1));
    assert_eq!(shown(&world), ["b_02", "b_03"], "on its way to the handle");
    world.gesture(|d| d.click(Target::key(in_menus_doc("block.b_03.handle"))));
    world.advance(Duration::from_secs(1));
    assert!(shows(&world, "block-menu.duplicate"));
    world.gesture(|d| d.press("escape"));
    world.advance(Duration::from_secs(1));

    world.gesture(|d| d.click(Target::key(in_menus_doc("block.b_04.handle"))));
    world.gesture(|d| d.move_to((2.0, 2.0)));
    world.advance(Duration::from_secs(1));
    assert_eq!(shown(&world), ["b_04"], "its open menu keeps the gutter");
    world.gesture(|d| d.press("escape"));
    world.advance(Duration::from_secs(1));
    assert!(!shows(&world, "block-menu.duplicate"));
    assert!(shown(&world).is_empty());
    assert!(world.runtime_is_at_rest());
}

#[test]
fn the_add_button_puts_an_empty_block_below_and_what_is_typed_there_picks_its_kind() {
    let (disk, mut world) = three_blocks();
    world.gesture(|d| d.click(Target::key(in_menus_doc("block.b_01.add"))));
    let tops = block_tops(&world);
    assert!(shows(&world, "slash-menu.p"), "the insert menu opens");
    world.gesture(|d| d.type_text("head"));
    assert!(shows(&world, "slash-menu.h1") && !shows(&world, "slash-menu.p"));
    assert_eq!(block_tops(&world), tops);
    world.gesture(|d| d.press("down"));
    world.gesture(|d| d.press("enter"));
    world.gesture(|d| d.type_text("Findings"));
    flush_autosave(&mut world);
    let saved = persisted_doc(&disk, "menus.attndoc");
    assert_eq!(saved["blocks"].as_array().unwrap().len(), 4);
    assert_eq!(saved["blocks"][1]["t"], "h2");
    assert_eq!(saved["blocks"][1]["c"], json!(["Findings"]));

    world.gesture(|d| d.click(Target::key(in_menus_doc("block.b_02.add"))));
    world.gesture(|d| d.type_text("Hello there"));
    assert!(
        !shows(&world, "slash-menu"),
        "words that name no block are the block's text"
    );
    flush_autosave(&mut world);
    let saved = persisted_doc(&disk, "menus.attndoc");
    assert_eq!(saved["blocks"][3]["c"], json!(["Hello there"]));

    world.gesture(|d| d.click(Target::key(in_menus_doc("block.b_03.input"))));
    world.gesture(|d| d.press("end"));
    world.gesture(|d| d.press("enter"));
    world.gesture(|d| d.type_text("Quoted too"));
    flush_autosave(&mut world);
    let quote = &persisted_doc(&disk, "menus.attndoc")["blocks"][2];
    assert_eq!(quote["kids"][1]["c"], json!(["Quoted too"]));

    world.gesture(|d| d.click(Target::key(in_menus_doc("block.b_04.add"))));
    world.gesture(|d| d.press("escape"));
    assert!(!shows(&world, "slash-menu"), "Escape closes the menu");
    world.gesture(|d| d.type_text("Kept typing"));
    flush_autosave(&mut world);
    let saved = persisted_doc(&disk, "menus.attndoc");
    assert_eq!(saved["blocks"][5]["c"], json!(["Kept typing"]));
}

#[test]
fn the_block_menus_float_over_the_document_and_a_press_picks_or_closes() {
    let (disk, mut world) = three_blocks();
    let tops = block_tops(&world);
    world.gesture(|d| d.click(Target::key(in_menus_doc("block.b_01.handle"))));
    assert!(shows(&world, "block-menu.turn.h2"));
    assert_eq!(block_tops(&world), tops, "the block menu moves no block");
    world.gesture(|d| d.click(Target::key(in_menus_doc("block-menu.turn.h2"))));
    assert!(!shows(&world, "block-menu.turn.h2"));
    flush_autosave(&mut world);
    let saved = persisted_doc(&disk, "menus.attndoc");
    assert_eq!(saved["blocks"][0]["t"], "h2");

    world.gesture(|d| d.click(Target::key(in_menus_doc("block.b_04.input"))));
    let tops = block_tops(&world);
    world.gesture(|d| d.press("mod+a"));
    assert!(shows(&world, "format-bar.b"));
    assert_eq!(block_tops(&world), tops, "the format bar moves no block");
    world.gesture(|d| d.click(Target::key(in_menus_doc("format-bar.b"))));
    flush_autosave(&mut world);
    let saved = persisted_doc(&disk, "menus.attndoc");
    assert_eq!(saved["blocks"][2]["c"], json!([["Last", [["b"]]]]));
    world.gesture(|d| d.type_text("/"));
    assert!(shows(&world, "slash-menu.h1"));
    assert_eq!(block_tops(&world), tops, "the insert menu moves no block");
    world.gesture(|d| d.click(Target::key(in_menus_doc("block.b_03.input"))));
    assert!(!shows(&world, "slash-menu"), "a press elsewhere closes it");

    world.gesture(|d| d.click(Target::key(in_menus_doc("block.b_04.input"))));
    world.gesture(|d| d.type_text("todo"));
    world.gesture(|d| d.click(Target::key(in_menus_doc("slash-menu.todo"))));
    world.gesture(|d| d.type_text("Ship it"));
    flush_autosave(&mut world);
    let saved = persisted_doc(&disk, "menus.attndoc");
    assert_eq!(saved["blocks"][2]["t"], "todo");
    assert_eq!(saved["blocks"][2]["c"], json!(["Ship it"]));
}

#[test]
fn only_a_moving_pointer_takes_the_insert_menus_choice_from_the_keyboard() {
    let (disk, mut world) = three_blocks();
    world.gesture(|d| d.click(Target::key(in_menus_doc("block.b_01.add"))));
    let at = element_center(&world, &in_menus_doc("slash-menu.h3"));
    world.gesture(|d| d.press("escape"));
    world.gesture(|d| d.move_to(at));
    world.gesture(|d| d.type_text("/"));
    world.advance(Duration::from_secs(1));
    world.gesture(|d| d.press("up"));
    world.advance(Duration::from_secs(1));
    world.gesture(|d| d.press("enter"));
    flush_autosave(&mut world);
    let saved = persisted_doc(&disk, "menus.attndoc");
    assert_eq!(saved["blocks"][1]["t"], "columns", "Up wraps to the last");

    world.gesture(|d| d.click(Target::key(in_menus_doc("block.b_04.add"))));
    point_at(&mut world, "slash-menu.h2");
    point_at(&mut world, "slash-menu.quote");
    world.gesture(|d| d.press("enter"));
    flush_autosave(&mut world);
    let saved = persisted_doc(&disk, "menus.attndoc");
    assert_eq!(saved["blocks"][4]["t"], "quote");
}

#[test]
fn a_blocks_format_bar_and_insert_menu_leave_with_it_when_it_scrolls_out_of_view() {
    let blocks: Vec<Value> = (0..60)
        .map(|i| json!({ "id": format!("b_{i}"), "t": "p", "c": [format!("Line {i}")] }))
        .collect();
    let doc = json!({ "v": 1, "blocks": blocks }).to_string();
    let disk = Disk::with(&[("menus.attndoc", &doc)]);
    let mut world = start_with(&disk, Some(editor_tile("n", "menus.attndoc")));
    let scroll = |world: &mut World, by: f32| {
        let [x, y, w, h] = world
            .screen()
            .bounds(Target::key("notebook.tile.n.scroll"))
            .expect("the document scrolls");
        world.gesture(|d| d.runtime.wheel(x + w - 20.0, y + h / 2.0, by));
        world.advance(Duration::from_secs(1));
    };
    world.gesture(|d| d.click(Target::key(in_menus_doc("block.b_1.input"))));
    world.gesture(|d| d.press("mod+a"));
    assert!(shows(&world, "format-bar.b"));
    scroll(&mut world, -900.0);
    assert!(!shows(&world, "format-bar.b"));
    scroll(&mut world, 900.0);
    assert!(shows(&world, "format-bar.b"));

    world.gesture(|d| d.type_text("/"));
    assert!(shows(&world, "slash-menu.p"));
    scroll(&mut world, -900.0);
    assert!(!shows(&world, "slash-menu"));
    scroll(&mut world, 900.0);
    assert!(shows(&world, "slash-menu.p"));
}

#[test]
fn the_block_menu_adds_a_block_after_a_list_or_code_that_ends_a_quote() {
    let doc = r#"{"v":1,"blocks":[
      {"id":"b_01","t":"quote","kids":[
        {"id":"b_02","t":"ul","kids":[{"id":"li_01","t":"li","c":["One"]}]}]},
      {"id":"b_03","t":"quote","kids":[{"id":"b_04","t":"code","c":["let x = 1;"]}]}
    ]}"#;
    let disk = Disk::with(&[("menus.attndoc", doc)]);
    let mut world = start_with(&disk, Some(editor_tile("n", "menus.attndoc")));
    for (quote, last) in [(0, "b_02"), (1, "b_04")] {
        let handle = in_menus_doc(&format!("block.{last}.handle"));
        world.gesture(|d| d.click(Target::key(handle)));
        world.gesture(|d| d.click(Target::key(in_menus_doc("block-menu.add"))));
        world.advance(Duration::from_secs(1));
        assert!(shows(&world, "slash-menu.p"), "the insert menu opens");
        world.gesture(|d| d.type_text("After"));
        flush_autosave(&mut world);
        let saved = persisted_doc(&disk, "menus.attndoc");
        let kids = saved["blocks"][quote]["kids"].as_array().unwrap();
        assert_eq!(kids.len(), 2);
        assert_eq!(kids[1]["c"], json!(["After"]));
    }
}

const DRAFT: &str = r#"{"v":1,"blocks":[
  {"id":"b_01","t":"p","c":["Hello"]}
]}
"#;

fn draft_tile() -> Value {
    row(vec![pane("a"), editor_tile("n", "draft.attndoc")])
}

/// Types " typed" in `draft.attndoc`, which the daemon would not open.
fn typed_in_a_document_the_daemon_refused() -> (Disk, World) {
    let disk = Disk::with(&[("draft.attndoc", DRAFT)]);
    let mut world = start_with(&disk, Some(draft_tile()));
    world.gesture(|d| {
        d.click(Target::key("notebook.tile.n.editor.block.b_01.input"));
        d.press("end");
        d.type_text(" typed");
    });
    (disk, world)
}

fn open_block_documents(world: &World, disk: &Disk) {
    let disk = disk.clone();
    world.daemon.on("doc_block_open", move |_| {
        json!({ "event": "doc_block_snapshot", "success": true, "doc": "bd", "client": "c",
            "path": "draft.attndoc", "rev": 0, "stamp": "s", "sidecar_json": "{}",
            "doc_json": disk.get("draft.attndoc").unwrap() })
    });
}

#[test]
fn a_block_document_that_comes_back_with_a_save_conflict_keeps_its_text_until_it_is_settled() {
    let (disk, mut world) = typed_in_a_document_the_daemon_refused();
    disk.put("draft.attndoc", &DRAFT.replace("Hello", "Changed"));
    arrange(&mut world, row(vec![pane("a")]), 2);
    open_block_documents(&world, &disk);

    arrange(&mut world, draft_tile(), 3);
    let input = "notebook.tile.n.editor.block.b_01.input";
    assert_eq!(input_value(&world, input), "Hello typed");

    world.gesture(|d| d.click(Target::key("notebook.tile.n.document.overwrite")));
    let saved = DRAFT.replace("Hello", "Hello typed");
    assert_eq!(disk.get("draft.attndoc").unwrap(), saved);
    assert_eq!(input_value(&world, input), "Hello typed");
    let screen = world.screen();
    let conflict = screen.find(Target::key("notebook.tile.n.document.conflict"));
    assert!(conflict.is_none());
    world.gesture(|d| d.type_text(" more"));
    assert_eq!(world.daemon.sent_of("doc_block_op").len(), 1);
}

#[test]
fn a_block_document_that_comes_back_after_a_failed_save_is_saved_with_its_text() {
    let (disk, mut world) = typed_in_a_document_the_daemon_refused();
    world.daemon.on(
        "fs_write",
        |_| json!({ "event": "fs_write_result", "success": false, "error": "the disk is away" }),
    );
    arrange(&mut world, row(vec![pane("a")]), 2);
    disk.serve(&world.daemon);
    open_block_documents(&world, &disk);

    arrange(&mut world, draft_tile(), 3);

    let input = "notebook.tile.n.editor.block.b_01.input";
    assert_eq!(input_value(&world, input), "Hello typed");
    let saved = DRAFT.replace("Hello", "Hello typed");
    assert_eq!(disk.get("draft.attndoc").unwrap(), saved);
    world.gesture(|d| {
        d.click(Target::key(input));
        d.press("end");
        d.type_text(" more");
    });
    assert_eq!(world.daemon.sent_of("doc_block_op").len(), 1);
}
