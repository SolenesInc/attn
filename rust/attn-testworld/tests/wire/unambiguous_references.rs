use std::time::Duration;

use attn_protocol::{
    GardenSeedsLookupMessage, GardenSeedsLookupResultMessage, ProfileActionResultMessage,
    ProfileCreateMessage, ProfileID, ProfileSelectMessage, SeedPlantResult,
    SessionCloseResultMessage, SessionClosedMessage, SessionID, UnregisterMessage,
};
use attn_testworld::{App, CLAUDE, Client, Phone, World};
use serde::Serialize;
use serde_json::{Value, json};

const HERON: &str = "3f9a2c4e-8b1d-4c6e-9a7f-2d5e8c1b4a6f";
const HERONS_TWIN: &str = "3f9a2c4d-1111-4c6e-9a7f-2d5e8c1b4a6f";
const TWIN_IN_WORK: &str = "3f9a2c4f-2222-4c6e-9a7f-2d5e8c1b4a6f";
const ALONE_IN_WORK: &str = "a1b2c3d4-3333-4c6e-9a7f-2d5e8c1b4a6f";
const SHORT_OF_HERON_AND_TWINS: &str = "ag-7yd2rk";

#[test]
fn a_lookup_resolves_the_slug_of_one_seed_and_never_one_that_seeds_of_the_profile_share() {
    let mut w = World::with_cloud(&[]);
    let (app, cli) = (w.app(), w.client());
    let personal = app.selected_profile();
    let work = create_profile(&app, "Work");
    let older = plant(&cli, &personal, "Fix the total");
    w.advance(Duration::from_secs(1));
    let newer = plant(&cli, &personal, "Fix the total");
    let _: Value = cli.run_in_profile(
        &personal,
        "seed harvest",
        json!({"seed": newer, "reason": "Shipped"}),
    );
    let export = plant(&cli, &personal, "Old export");
    plant(&cli, &work, "Old export");
    plant(&cli, &work, "Work only");
    let slugs = ["fix-total", "old-export", "work-only", "no-such-seed"];

    let mixed = desktop_lookup(&app, "mixed", &[&older], &slugs);
    assert_eq!(
        sorted_ids(&mixed["seeds"]),
        sorted([&older, &newer, &export])
    );
    let only_export = json!([{"slug": "old-export", "seed_id": export}]);
    assert_eq!(mixed["resolved_slugs"], only_export);
    let shared = desktop_lookup(&app, "shared", &[], &["fix-total"]);
    assert_eq!(sorted_ids(&shared["seeds"]), sorted([&newer]));
    assert_eq!(shared["resolved_slugs"], json!([]));

    let phone = w.phone(&app);
    let mixed = seed_lookup(&phone, "mixed", &[&older], &slugs);
    assert_eq!(
        sorted_ids(&mixed["seeds"]),
        sorted([&older, &newer, &export])
    );
    assert_eq!(mixed["resolved_slugs"], only_export);
    let shared = seed_lookup(&phone, "shared", &[], &["fix-total"]);
    assert_eq!(sorted_ids(&shared["seeds"]), sorted([&newer]));
    assert_eq!(shared["resolved_slugs"], json!([]));

    let too_many = vec![older.as_str(); 201];
    let refused = seed_lookup(&phone, "too-many", &too_many, &[]);
    assert!(refused["error"].is_string(), "{refused}");
    assert!(refused.get("resolved_slugs").is_none(), "{refused}");

    plant(&cli, &personal, "Old export");
    let now_shared = seed_lookup(&phone, "now-shared", &[], &slugs);
    assert_eq!(now_shared["resolved_slugs"], json!([]));
    let now_shared = desktop_lookup(&app, "now-shared", &[], &slugs);
    assert_eq!(now_shared["resolved_slugs"], json!([]));
}

#[test]
fn a_phone_resolves_a_session_reference_to_one_open_session_of_its_profile_or_else_one_closed() {
    let mut w = World::with_cloud(&[CLAUDE]);
    let app = w.app();
    let personal = app.selected_profile();
    let work = create_profile(&app, "Work");
    open_session(&w, &app, HERON, &personal);
    select_profile(&app, &work);
    open_session(&w, &app, TWIN_IN_WORK, &work);
    open_session(&w, &app, ALONE_IN_WORK, &work);
    select_profile(&app, &personal);
    let phone = w.phone(&app);

    let label = format!("Label of {HERON}");
    let alone_in_work = "a1b2c3d4";
    let asked = [
        SHORT_OF_HERON_AND_TWINS,
        "3f9a2c4e",
        HERON,
        &label,
        alone_in_work,
        ALONE_IN_WORK,
        "ag-000000",
    ];
    let heron_alone = sessions_closed(&phone, "alone", &[HERON], &asked);
    assert_eq!(heron_alone["closed"], json!([]));
    assert_eq!(
        heron_alone["resolved"],
        json!([
            {"ref": SHORT_OF_HERON_AND_TWINS, "session_id": HERON},
            {"ref": "3f9a2c4e", "session_id": HERON},
            {"ref": HERON, "session_id": HERON},
        ])
    );

    open_session(&w, &app, HERONS_TWIN, &personal);
    let both_open = sessions_closed(&phone, "both-open", &[], &[SHORT_OF_HERON_AND_TWINS]);
    assert_eq!(both_open["resolved"], json!([]));

    close_session(&app, HERON);
    let one_open = sessions_closed(
        &phone,
        "one-open",
        &[HERON, HERONS_TWIN],
        &[SHORT_OF_HERON_AND_TWINS, HERON],
    );
    assert_eq!(one_open["closed"], json!([HERON]));
    assert_eq!(
        one_open["resolved"],
        json!([
            {"ref": SHORT_OF_HERON_AND_TWINS, "session_id": HERONS_TWIN},
            {"ref": HERON, "session_id": HERON},
        ])
    );

    close_session(&app, HERONS_TWIN);
    let both_closed = sessions_closed(
        &phone,
        "both-closed",
        &[],
        &[SHORT_OF_HERON_AND_TWINS, "3f9a2c4d"],
    );
    assert_eq!(
        both_closed["resolved"],
        json!([{"ref": "3f9a2c4d", "session_id": HERONS_TWIN}])
    );
}

#[test]
fn an_ask_about_a_seed_carries_its_id_to_the_phone_even_when_the_ask_is_too_large() {
    let mut w = World::with_cloud(&[CLAUDE]);
    let (app, cli) = (w.app(), w.client());
    app.set("asks_enabled", "true");
    let personal = app.selected_profile();
    open_session(&w, &app, HERON, &personal);
    let seed = plant(&cli, &personal, "Fix the total");
    let _: Value = cli.run_as(HERON, "seed tend", json!({"seed": seed}));
    let question = ":::question-text\nReady?\n:::\n";
    let base_dir = w.path(HERON);
    let ask = |subject: &str, words: &str, seed: &str| {
        let _: Value = cli.run_as(
            HERON,
            "ask",
            json!({
                "subject": subject,
                "markdown": format!("{words}\n\n{question}"),
                "base_dir": &base_dir,
                "seed": seed,
            }),
        );
    };
    ask("Ordinary", "Look.", &seed);
    ask("Too large", &"A \"quoted\" line.\n".repeat(3_600), &seed);
    ask("No seed", "Look.", "");

    let phone = w.phone(&app);
    let shown = |subject: &str| {
        let event = phone.await_event("ask", |event| event["ask"]["subject"] == subject);
        event["ask"].clone()
    };
    let ordinary = shown("Ordinary");
    assert_eq!(ordinary["seed_id"], seed);
    assert!(ordinary.get("too_large_bytes").is_none(), "{ordinary}");
    let too_large = shown("Too large");
    assert_eq!(too_large["seed_id"], seed);
    assert!(too_large["too_large_bytes"].is_number(), "{too_large}");
    let without = shown("No seed");
    assert!(without.get("seed_id").is_none(), "{without}");
}

fn open_session(w: &World, app: &App, id: &str, profile: &str) {
    w.spawn(app, CLAUDE, &w.path(id), |spawn| {
        spawn.id = SessionID::new(id);
        spawn.profile_id = ProfileID::new(profile);
        spawn.label = Some(format!("Label of {id}"));
    });
    w.launched(id);
}

fn close_session(app: &App, id: &str) {
    let close = UnregisterMessage {
        id: SessionID::new(id),
        ..UnregisterMessage::new()
    };
    let closed: SessionCloseResultMessage = app.request(
        &close,
        "session_close_result",
        |closed: &SessionCloseResultMessage| closed.session_id == close.id,
    );
    assert!(closed.accepted, "close {id}: {:?}", closed.error);
    app.await_event("session_closed", |closed: &SessionClosedMessage| {
        closed.session_ledger_entry.id == close.id
    });
}

fn create_profile(app: &App, name: &str) -> String {
    let create = ProfileCreateMessage {
        name: name.into(),
        request_id: format!("create-{name}"),
        ..ProfileCreateMessage::new()
    };
    acted(app, &create, &create.request_id)
        .profile
        .expect("the new profile")
        .id
        .into_inner()
}

fn select_profile(app: &App, profile: &str) {
    let select = ProfileSelectMessage {
        profile_id: ProfileID::new(profile),
        request_id: format!("select-{profile}"),
        ..ProfileSelectMessage::new()
    };
    acted(app, &select, &select.request_id);
}

fn acted(app: &App, command: &impl Serialize, request: &str) -> ProfileActionResultMessage {
    let told = app.request(
        command,
        "profile_action_result",
        |told: &ProfileActionResultMessage| told.request_id == request,
    );
    assert!(told.success, "{request}: {:?}", told.error);
    told
}

fn plant(cli: &Client, profile: &str, title: &str) -> String {
    let planted: SeedPlantResult =
        cli.run_in_profile(profile, "seed plant", json!({"title": title}));
    planted.id
}

fn desktop_lookup(app: &App, request: &str, ids: &[&str], slugs: &[&str]) -> Value {
    let lookup = GardenSeedsLookupMessage {
        request_id: request.into(),
        ids: ids.iter().map(ToString::to_string).collect(),
        slugs: Some(slugs.iter().map(ToString::to_string).collect()),
        ..GardenSeedsLookupMessage::new()
    };
    let found = app.request(
        &lookup,
        "garden_seeds_lookup_result",
        |found: &GardenSeedsLookupResultMessage| found.request_id == request,
    );
    serde_json::to_value(found).unwrap()
}

fn seed_lookup(phone: &Phone, request: &str, ids: &[&str], slugs: &[&str]) -> Value {
    phone.request(
        &json!({"cmd": "seed_lookup", "request_id": request, "ids": ids, "slugs": slugs}),
        "seed_lookup_result",
        request,
    )
}

fn sessions_closed(phone: &Phone, request: &str, ids: &[&str], refs: &[&str]) -> Value {
    phone.request(
        &json!({"cmd": "sessions_closed", "request_id": request, "ids": ids, "refs": refs}),
        "sessions_closed_result",
        request,
    )
}

fn sorted<const N: usize>(ids: [&String; N]) -> Vec<String> {
    let mut ids: Vec<String> = ids.into_iter().cloned().collect();
    ids.sort();
    ids
}

fn sorted_ids(seeds: &Value) -> Vec<String> {
    let seeds = seeds.as_array().unwrap().iter();
    let mut ids: Vec<String> = seeds
        .map(|seed| seed["id"].as_str().unwrap().into())
        .collect();
    ids.sort();
    ids
}
