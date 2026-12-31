//! The built-in Board, the module `draw`, as the home gives it to a phone.

use std::collections::BTreeMap;

use attn_protocol::ModuleDataChangeResult;
use attn_testworld::{Client, Phone, World};
use serde_json::{Value, json};
use uuid::Uuid;

const BOARD: &str = "board_enabled";
const MODULES: &str = "modules_enabled";

fn agent_draws(cli: &Client, path: &[&str], x: i64) {
    let item = json!({"type": "box", "x": x, "y": 0, "w": 10, "h": 10});
    let put = json!({"module": "draw", "path": path, "value": item.to_string()});
    let put: ModuleDataChangeResult = cli.run("module data put", put);
    assert!(put.changed, "the put of {path:?} changed nothing");
}

fn watch(phone: &Phone, pages: &[&str]) {
    let wants: Vec<_> = pages.iter().map(|page| ["items", page]).collect();
    phone.send(&json!({"cmd": "card_watch", "module": "draw", "wants": wants}));
}

/// What one message changes of the pages: each item's x, and none for a page that is withheld.
fn next_items(phone: &Phone) -> BTreeMap<String, Option<i64>> {
    let told = phone.await_event("module_changed", |told| {
        let of_pages = |change: &Value| change["path"][1] == "items";
        told["module"] == "draw"
            && told["changes"]
                .as_array()
                .is_some_and(|c| c.iter().any(of_pages))
    });
    let mut items = BTreeMap::new();
    for change in told["changes"].as_array().unwrap() {
        match change["path"].as_array().unwrap().as_slice() {
            [_, name, page] if name == "items" && change["withheld"] == true => {
                items.insert(page.as_str().unwrap().to_owned(), None);
            }
            [_, name, page] if name == "items" => {
                for (id, item) in change["value"].as_object().into_iter().flatten() {
                    let id = format!("{}/{id}", page.as_str().unwrap());
                    items.insert(id, item["x"].as_i64());
                }
            }
            [_, name, page, id] if name == "items" => {
                let id = format!("{}/{}", page.as_str().unwrap(), id.as_str().unwrap());
                items.insert(id, change["value"]["x"].as_i64());
            }
            _ => {}
        }
    }
    items
}

fn items(all: &[(&str, Option<i64>)]) -> BTreeMap<String, Option<i64>> {
    all.iter().map(|(id, x)| ((*id).to_owned(), *x)).collect()
}

#[test]
fn a_phone_gets_a_page_of_the_board_once_it_reads_it_and_an_older_phone_gets_all() {
    let mut w = World::with_cloud(&[]);
    let (app, cli) = (w.app(), w.client());
    app.set(MODULES, "true");
    app.set(BOARD, "true");
    agent_draws(&cli, &["items", "p1", "a"], 1);
    agent_draws(&cli, &["items", "p2", "b"], 2);
    let phone = w.phone(&app);

    watch(&phone, &["p1"]);
    let first = next_items(&phone);
    assert_eq!(first, items(&[("p1/a", Some(1)), ("p2", None)]));

    agent_draws(&cli, &["items", "p2", "c"], 3);
    agent_draws(&cli, &["items", "p1", "d"], 4);
    assert_eq!(next_items(&phone), items(&[("p1/d", Some(4))]));

    watch(&phone, &["p1", "p2", "new"]);
    let turned = next_items(&phone);
    assert_eq!(turned.get("p2/b"), Some(&Some(2)), "{turned:?}");
    assert_eq!(turned.get("p2/c"), Some(&Some(3)), "{turned:?}");

    agent_draws(&cli, &["items", "new", "e"], 5);
    assert_eq!(next_items(&phone), items(&[("new/e", Some(5))]));

    let old = w.phone_of_api(&app, 55);
    watch(&old, &[]);
    let every = [
        ("p1/a", 1),
        ("p1/d", 4),
        ("p2/b", 2),
        ("p2/c", 3),
        ("new/e", 5),
    ];
    let every = every.map(|(id, x)| (id, Some(x)));
    assert_eq!(next_items(&old), items(&every));
}

#[test]
fn a_phone_is_offered_the_board_only_while_it_is_on() {
    let mut w = World::with_cloud(&[]);
    let app = w.app();
    app.set(MODULES, "true");
    let phone = w.phone(&app);
    let first = phone.await_event("sessions", |_| true);
    assert_ne!(first["board"], true);

    app.set(BOARD, "true");
    phone.await_event("sessions", |told| told["board"] == true);
    app.set(BOARD, "false");
    phone.await_event("sessions", |told| told["board"] != true);
}

fn shares(phone: &Phone, agent: &str, module: &str) -> Value {
    let request = Uuid::new_v4().to_string();
    let send = json!({
        "cmd": "share_send",
        "request_id": request,
        "share_id": Uuid::new_v4().to_string(),
        "session_id": agent,
        "text": "What is on this page?",
        "file_ids": [],
        "module": module,
    });
    phone.request(&send, "share_send_result", &request)
}

#[test]
fn a_message_from_the_board_of_a_phone_names_the_board_and_one_from_a_module_that_is_off_is_refused()
 {
    let mut w = World::with_cloud(&["claude"]);
    let app = w.trusted_app();
    app.set(MODULES, "true");
    app.set(BOARD, "true");
    let agent = w.spawn(&app, "claude", &w.path("plans"), |_| {});
    let run = w.launched(&agent);
    app.await_session(&agent, |session| {
        session.state == attn_protocol::SessionState::Idle
    });
    let phone = w.phone(&app);

    let refused = shares(&phone, &agent, "no-such-module");
    assert!(refused["error"].is_string(), "{refused}");

    let sent = shares(&phone, &agent, "draw");
    assert!(sent["error"].is_null(), "{sent}");
    let prompt = run.prompted();
    let named = "Message from the user, sent from the module Board.";
    assert!(prompt.starts_with(named), "{prompt}");
    assert!(prompt.contains("What is on this page?"), "{prompt}");
}
