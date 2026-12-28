#![allow(clippy::disallowed_methods)]

use attn_protocol::{
    GardenSeedsChangedMessage, ProfileActionResultMessage, ProfileCreateMessage,
    ProfileSelectMessage, SeedDocument, SeedDocumentGetMessage, SeedDocumentGetResultMessage,
    SeedFileResult, SeedLinkResult, SeedNoteMessage, SeedNoteResult, SeedPlantResult,
};
use attn_testworld::{App, Client, World};
use serde::Serialize;
use serde_json::{Value, json};

#[test]
fn a_seed_s_document_names_each_link_as_seed_show_does_and_says_where_its_files_are() {
    let mut w = World::new(&[]);
    let (app, cli) = (w.app(), w.client());
    let gate = plant(&cli, json!({"title": "Mend the gate"}));
    let post = plant(
        &cli,
        json!({"title": "Buy a post", "discovered_from": gate}),
    );
    let paint = plant(&cli, json!({"title": "Paint it", "part_of": gate}));
    let link = json!({"a": post, "relation": "blocks", "b": gate});
    let _: SeedLinkResult = cli.run("seed link", link);
    let folder = w.write_folder("yard", &[("sketch.md", "A gate.\n")]);
    let sketch = folder.join("sketch.md");
    let attach = json!({"seed": gate, "path": sketch, "mode": "copy"});
    let _: SeedFileResult = cli.run("seed attach", attach);

    let document = document(&app, &gate, None);

    let mut links: Vec<_> = (document.relations.iter().flatten())
        .map(|relation| (&*relation.label, &*relation.seed_id))
        .collect();
    links.sort();
    let mut expected = [
        ("blocked-by", &*post),
        ("discovered", &*post),
        ("has-part", &*paint),
    ];
    expected.sort();
    assert_eq!(links, expected);
    let [file] = &document.files[..] else {
        panic!(
            "the seed's files are {:?}, want sketch.md alone",
            document.files
        );
    };
    let kept = std::path::Path::new(document.folder.as_deref().unwrap()).join(&file.filename);
    assert_eq!(std::fs::read_to_string(kept).unwrap(), "A gate.\n");
}

#[test]
fn a_seed_s_document_holds_as_many_of_the_newest_notes_as_its_reader_asks_for() {
    let mut w = World::new(&[]);
    let (app, cli) = (w.app(), w.client());
    let gate = plant(&cli, json!({"title": "Mend the gate"}));
    for text in ["The hinge is loose.", "The post is rotten."] {
        let note = json!({"seed": gate, "text": text});
        let _: SeedNoteResult = cli.run("seed note", note);
    }

    let all = document(&app, &gate, None);
    let newest = document(&app, &gate, Some(1));
    let none = document(&app, &gate, Some(0));

    assert_eq!(all.notes.len() as i64, all.notes_total);
    assert_eq!(newest.notes.len(), 1);
    assert_eq!(newest.notes[0].body, "The post is rotten.");
    assert!(none.notes.is_empty(), "{:?}", none.notes);
    assert_eq!(
        (newest.notes_total, none.notes_total),
        (all.notes_total, all.notes_total)
    );
}

#[test]
fn a_note_names_its_seed_to_the_apps_of_that_profile_alone() {
    let mut w = World::new(&[]);
    let (home, away, cli) = (w.app(), w.app(), w.client());
    let gate = plant(&cli, json!({"title": "Mend the gate"}));
    move_to_a_new_profile(&away);
    w.settle();
    away.take_events::<GardenSeedsChangedMessage>("garden_seeds_changed");

    home.send(&SeedNoteMessage {
        seed_id: gate.clone(),
        body: "The hinge is loose.".into(),
        request_id: Some("note".into()),
        ..SeedNoteMessage::new()
    });

    let names_it =
        |told: &GardenSeedsChangedMessage| told.touched.iter().flatten().any(|id| *id == gate);
    home.await_event("garden_seeds_changed", names_it);
    w.settle();
    let told: Vec<GardenSeedsChangedMessage> = away.take_events("garden_seeds_changed");
    assert!(!told.iter().any(names_it), "{told:?}");
}

#[test]
fn an_unknown_seed_and_one_of_another_profile_are_refused_with_nothing_of_them() {
    let mut w = World::new(&[]);
    let (app, cli) = (w.app(), w.client());
    let gate = plant(&cli, json!({"title": "Mend the gate"}));
    move_to_a_new_profile(&app);

    for id in [&*gate, "s-000000"] {
        let answer = ask(&app, id, None);
        assert!(!answer.success && answer.document.is_none(), "{answer:?}");
        let why = answer.error.unwrap_or_default();
        assert!(!why.is_empty() && !why.contains("Mend"), "{why}");
    }
}

fn move_to_a_new_profile(app: &App) {
    let create = ProfileCreateMessage {
        name: "Side".into(),
        request_id: "create".into(),
        ..ProfileCreateMessage::default()
    };
    let select = ProfileSelectMessage {
        profile_id: acted(app, &create, "create").profile.unwrap().id,
        request_id: "select".into(),
        ..ProfileSelectMessage::default()
    };
    acted(app, &select, "select");
}

fn acted(app: &App, command: &impl Serialize, request: &str) -> ProfileActionResultMessage {
    let result = |told: &ProfileActionResultMessage| told.request_id == request;
    let told = app.request(command, "profile_action_result", result);
    assert!(told.success, "{request}: {:?}", told.error);
    told
}

fn plant(cli: &Client, seed: Value) -> String {
    let planted: SeedPlantResult = cli.run("seed plant", seed);
    planted.id
}

fn document(app: &App, seed: &str, notes_limit: Option<i64>) -> SeedDocument {
    let answer = ask(app, seed, notes_limit);
    assert!(answer.success, "{:?}", answer.error);
    answer.document.unwrap()
}

fn ask(app: &App, seed: &str, notes_limit: Option<i64>) -> SeedDocumentGetResultMessage {
    let request_id = format!("{seed} {notes_limit:?}");
    let get = SeedDocumentGetMessage {
        seed_id: seed.into(),
        request_id: request_id.clone(),
        notes_limit,
        ..SeedDocumentGetMessage::new()
    };
    let answers = |answer: &SeedDocumentGetResultMessage| answer.request_id == request_id;
    app.request(&get, "seed_document_get_result", answers)
}
