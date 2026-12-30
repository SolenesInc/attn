#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]
//! The built-in Board, the module `draw`: its switch, and the drawings that a person and agents make on it.

use std::fs;
use std::path::Path;

use attn_protocol::{
    ChangeModuleDataMessage, ChangeModuleDataResultEvent, ModuleDataChangeResult, ModuleDataResult,
    ModuleListResult, ModuleSourceEvent,
};
use attn_testworld::{App, Client, World};
use serde_json::{Value, json};
use uuid::Uuid;

const BOARD: &str = "board_enabled";
const MODULES: &str = "modules_enabled";

fn has_board(cli: &Client) -> bool {
    let listed: ModuleListResult = cli.run("module ls", json!({}));
    listed.modules.iter().any(|module| module.name == "draw")
}

fn await_board(app: &App) -> ModuleSourceEvent {
    app.await_event("module_source", |shown: &ModuleSourceEvent| {
        shown.module == "draw"
    })
}

fn person_draws(app: &App, id: &str, item: &Value) {
    let request = ChangeModuleDataMessage {
        profile_id: app.selected_profile(),
        module: "draw".into(),
        path: ["items", "plan", id].map(str::to_owned).to_vec(),
        value: Some(item.clone()),
        request_id: Some(Uuid::new_v4().to_string()),
        ..ChangeModuleDataMessage::new()
    };
    let saved = app.request(
        &request,
        "change_module_data_result",
        |result: &ChangeModuleDataResultEvent| result.request_id == request.request_id,
    );
    assert!(saved.success, "{saved:?}");
}

fn agent_draws(cli: &Client, id: &str, item: &Value) {
    let args = json!({"module": "draw", "path": ["items", "plan", id], "value": item.to_string()});
    let put: ModuleDataChangeResult = cli.run("module data put", args);
    assert!(put.changed, "{id}");
}

fn drawings(cli: &Client) -> Value {
    let got: ModuleDataResult = cli.run(
        "module data get",
        json!({"module": "draw", "path": ["items"]}),
    );
    got.value.expect("the board holds items")
}

#[test]
fn the_board_is_off_in_a_new_home_and_needs_its_switch_and_modules() {
    let mut w = World::new(&[]);
    let (app, cli) = (w.app(), w.client());
    app.set(MODULES, "true");
    assert!(!has_board(&cli));
    let refusal = cli.refusal("module show", json!({"module": "draw"}));
    assert!(refusal.message.contains(BOARD), "{refusal:?}");

    app.set(BOARD, "true");
    assert_eq!(await_board(&app).built_in, Some(true));
    assert!(has_board(&cli));

    app.set(MODULES, "false");
    let refusal = cli.refusal("module show", json!({"module": "draw"}));
    assert!(refusal.message.contains(MODULES), "{refusal:?}");
}

#[test]
fn drawings_of_a_person_and_an_agent_outlive_a_restart_and_the_switch() {
    let mut w = World::new(&[]);
    let (app, cli) = (w.app(), w.client());
    app.set(MODULES, "true");
    app.set(BOARD, "true");
    await_board(&app);
    let api = json!({"type": "box", "x": 0, "y": 0, "w": 160, "h": 80, "text": "API", "z": 1});
    let orders = json!({"type": "database", "x": 0, "y": 200, "text": "Orders"});
    let pen = json!({"type": "pen", "x": 5, "y": 5, "points": [0, 0, 10.5, 5]});
    person_draws(&app, "box-1", &api);
    agent_draws(&cli, "orders", &orders);
    person_draws(&app, "pen-1", &pen);
    let all = json!({"plan": {"box-1": api, "orders": orders, "pen-1": pen}});
    assert_eq!(drawings(&cli), all);

    w.restart();
    let app = w.app();
    assert_eq!(drawings(&cli), all);
    app.set(BOARD, "false");
    assert!(!has_board(&cli));
    app.set(BOARD, "true");
    await_board(&app);
    assert_eq!(drawings(&cli), all);
}

/// What each file of the board's items holds, whatever its name.
fn item_files(folder: &Path) -> Vec<Value> {
    let files = fs::read_dir(folder.join("items")).expect("a folder for the pages");
    let mut held: Vec<Value> = files
        .map(|file| fs::read(file.unwrap().path()).unwrap())
        .map(|content| serde_json::from_slice(&content).unwrap())
        .collect();
    held.sort_by_key(Value::to_string);
    held
}

#[test]
fn a_board_from_before_pages_opens_and_each_page_is_then_saved_apart() {
    let mut w = World::new(&[]);
    let (app, cli) = (w.app(), w.client());
    app.set(MODULES, "true");
    app.set(BOARD, "true");
    await_board(&app);
    let saved = (w.data().join("modules")).join(app.selected_profile());
    let saved = saved.join(".data/draw");
    w.stop();
    let api = json!({"type": "box", "x": 0, "y": 0, "w": 160, "h": 80, "text": "API", "z": 1});
    let old = json!({"plan": {"box-1": api}, "costs": {"box-1": api}});
    fs::create_dir_all(&saved).unwrap();
    fs::write(saved.join("items.json"), format!("{old:#}\n")).unwrap();
    w.start();
    let app = w.app();
    assert_eq!(drawings(&cli), old);

    let pen = json!({"type": "pen", "x": 5, "y": 5, "points": [0, 0, 10.5, 5]});
    person_draws(&app, "pen-1", &pen);
    let plan = json!({"box-1": api, "pen-1": pen});
    let costs = json!({"box-1": api});
    assert_eq!(
        item_files(&saved),
        [json!({"costs": costs}), json!({"plan": plan})]
    );
    assert!(!saved.join("items.json").exists());

    w.restart();
    assert_eq!(drawings(&cli), json!({"plan": plan, "costs": costs}));
}

#[test]
fn a_deleted_board_leaves_no_page_behind_after_a_restart_and_deleting_it_twice_is_no_error() {
    let mut w = World::new(&[]);
    let (app, cli) = (w.app(), w.client());
    app.set(MODULES, "true");
    app.set(BOARD, "true");
    await_board(&app);
    let api = json!({"type": "box", "x": 0, "y": 0, "text": "API"});
    let put = |path: Value, value: &Value| {
        let args = json!({"module": "draw", "path": path, "value": value.to_string()});
        cli.run::<ModuleDataChangeResult>("module data put", args)
    };
    put(json!(["boards", "plan"]), &json!({"name": "Plan"}));
    put(json!(["pages", "plan", "plan/2"]), &json!({"place": 1}));
    for page in ["plan", "plan/2", "costs"] {
        put(json!(["items", page, "box-1"]), &api);
    }
    let paths = [
        json!(["boards", "plan"]),
        json!(["items", "plan"]),
        json!(["items", "plan/2"]),
        json!(["pages", "plan"]),
        json!(["last", "opened", "plan"]),
    ];
    let request = |path: &Value| ChangeModuleDataMessage {
        profile_id: app.selected_profile(),
        module: "draw".into(),
        path: serde_json::from_value(path.clone()).unwrap(),
        request_id: Some(Uuid::new_v4().to_string()),
        ..ChangeModuleDataMessage::new()
    };
    for path in paths.iter().chain(&paths) {
        let request = request(path);
        let removed = app.request(
            &request,
            "change_module_data_result",
            |result: &ChangeModuleDataResultEvent| result.request_id == request.request_id,
        );
        assert!(removed.success, "{removed:?}");
    }

    w.restart();
    assert_eq!(drawings(&cli), json!({"costs": {"box-1": api}}));
    let saved = (w.data().join("modules")).join(w.app().selected_profile());
    let held = item_files(&saved.join(".data/draw"));
    assert_eq!(held, [json!({"costs": {"box-1": api}})]);
}
