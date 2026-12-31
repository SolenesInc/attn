//! The marks that the user puts on a plan on a phone, and the agent's answers to them.

use super::mcp::{mcp_endpoint, mcp_script_call};
use attn_protocol::SeedPlantResult;
use attn_testworld::{CLAUDE, Client, Phone, World};
use serde_json::{Value, json};

const PLAN: &str = "Members book boats on paper.\n\nThe list is copied on Mondays.\n";

fn read(phone: &Phone, plan: &Value, request: &str) -> Value {
    let get = json!({"cmd": "plan_get", "request_id": request, "plan": plan});
    phone.request(&get, "plan_read", request)
}

fn send(phone: &Phone, plan: &Value, request: &str, review: &Value) -> Value {
    let mut send = json!({
        "cmd": "plan_review_send", "request_id": request, "plan": plan, "text": PLAN, "settles": [],
    });
    let fields = send.as_object_mut().unwrap();
    fields.extend(review.as_object().unwrap().clone());
    phone.request(&send, "plan_review_send_result", request)
}

fn worker_with_plan(w: &World, cli: &Client) -> (String, String) {
    let _: Value = cli.run("crew create", json!({"name": "Keel", "agent": CLAUDE}));
    let started: Value = cli.run("crew start", json!({"member": "Keel"}));
    let keel = started["session_id"].as_str().unwrap().to_owned();
    w.launched(&keel).prompted();
    let sent = cli.delegate(&keel, CLAUDE, "terminal", &w.path("club"), "Take the boats");
    let planted = json!({"title": "Booking the club boats", "body": PLAN});
    let planted: SeedPlantResult = cli.run("seed plant", planted);
    let tend = json!({"seed": planted.id});
    let _: Value = cli.run_as(sent.session_id.as_str(), "seed tend", tend);
    (sent.session_id.into_inner(), planted.id)
}

#[test]
fn marks_reach_the_tender_once_and_its_answers_reach_the_phone() {
    let mut w = World::with_cloud(&[CLAUDE]);
    let (app, cli) = (w.app(), w.client());
    let (worker, seed) = worker_with_plan(&w, &cli);
    let run = w.launched(&worker);
    run.prompted();
    run.reply("Ready.");
    let phone = w.phone(&app);
    let plan = json!({"seed_id": seed});

    let before = read(&phone, &plan, "r1");
    assert_eq!(before["error"], Value::Null, "{before}");
    assert_eq!(before["text"].as_str().unwrap().trim(), PLAN.trim());
    assert_eq!(before["review"], Value::Null);

    let first = json!({"id": "review-1", "marks": [
        {"id": "m1", "kind": "change", "quote": "Members book boats on paper.", "line": 1, "text": "Say why"},
        {"id": "m2", "kind": "question", "quote": "The list is copied on Mondays.", "line": 3, "text": "By whom?"},
    ]});
    let sent = send(&phone, &plan, "r2", &first);
    assert_eq!(sent["error"], Value::Null, "{sent}");
    let told = run.prompted();
    for words in [
        "m1",
        "m2",
        "Say why",
        "By whom?",
        "Members book boats on paper.",
    ] {
        assert!(told.contains(words), "{words} is not in: {told}");
    }
    let again = send(&phone, &plan, "r3", &first);
    assert_eq!(again["error"], Value::Null, "{again}");

    phone.await_event("plan_review_changed", |told| told["plan"] == plan);
    let answer = json!({"mark": "m1", "text": "It says why now."});
    let _: Value = cli.run_as(&worker, "review reply", answer);
    phone.await_event("plan_review_changed", |told| told["plan"] == plan);
    let (address, key) = mcp_endpoint(&run);
    let script = r#"review_reply({mark: "m2", text: "Is it Ada?", needs_user: true})"#;
    mcp_script_call(&address, &key, "attn_record", script);
    let after = read(&phone, &plan, "r4");
    let review = &after["review"];
    assert_eq!(review["text"], PLAN);
    let marks = review["marks"].as_array().unwrap();
    assert_eq!(marks.len(), 2, "a review that is sent again adds no marks");
    assert_eq!(marks[0]["answer"], "It says why now.");
    assert_eq!(marks[0]["needs_user"], false);
    assert_eq!(marks[1]["answer"], "Is it Ada?");
    assert_eq!(marks[1]["needs_user"], true);

    let missing = json!({"mark": "m9", "text": "Done."});
    let refused = cli.refusal_as(&worker, "review reply", missing);
    assert_eq!(refused.code, "no_mark");

    run.reply("I answered both marks.");
    let next = json!({"id": "review-2", "marks": [{"id": "m3", "kind": "remove", "quote": "Members book boats on paper.", "line": 1, "text": ""}]});
    send(&phone, &plan, "r5", &next);
    let told = run.prompted();
    assert!(told.contains("m3") && !told.contains("m1"), "{told}");
    let typed = ["review", "reply", "m3", "-m", "It is gone."];
    let ran = w.attn_in_terminal(w.home(), &w.terminal(&worker), &typed);
    assert_eq!(ran.stdout, "answered m3, settled\n", "{}", ran.stderr);
    let late = send(&phone, &plan, "r6", &first);
    assert_eq!(late["error"], Value::Null, "{late}");
    let held = |request: &str| -> Vec<String> {
        let after = read(&phone, &plan, request);
        let marks = after["review"]["marks"].as_array().unwrap().iter();
        marks
            .map(|sent| sent["mark"]["id"].as_str().unwrap().to_owned())
            .collect()
    };
    let why = "what needs the user stays, and a late copy adds nothing";
    assert_eq!(held("r7"), ["m2", "m3"], "{why}");

    let reply = json!({"id": "review-3", "settles": ["m2"], "marks": [
        {"id": "m4", "kind": "change", "quote": "The list is copied on Mondays.", "line": 3, "text": "Yes, Ada"},
    ]});
    send(&phone, &plan, "r8", &reply);
    assert_eq!(
        held("r9"),
        ["m4"],
        "a reply takes the place of the question"
    );
}
