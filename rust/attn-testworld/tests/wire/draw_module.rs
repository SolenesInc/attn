//! The built-in Board, the module `draw`: its switch, and the drawings that a person and agents make on it.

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
