use std::sync::{Arc, Mutex};
use std::time::Duration;

use attn_protocol::{
    Ask, AskDraft, AskDraftFile, AskDraftSaveResultMessage, Attachment, AttachmentPutResult,
    AttachmentResult, AttachmentResultMessage,
};
use attn_testkit::{Request, Target, World, message};
use base64::Engine;
use rune::{ClipboardContent, ClipboardImage};
use serde_json::Value;

use super::asks::{
    add_note, api_working, ask, checked, field_text, open_sheet, question, start, web_waiting,
};

const NOTE: &str = "asks.note.field";

/// The draft the daemon holds, as the app last saved it.
type Kept = Arc<Mutex<Option<AskDraft>>>;

fn keeping(world: &World, kept: &Kept) {
    let kept = kept.clone();
    world.daemon.on("ask_draft_save", move |r| {
        let draft: AskDraft = serde_json::from_value(r["draft"].clone()).unwrap();
        let generation = draft.generation;
        *kept.lock().unwrap() = Some(draft);
        message(AskDraftSaveResultMessage {
            request_id: r["request_id"].as_str().unwrap().into(),
            ask_id: r["ask_id"].as_str().unwrap().into(),
            success: true,
            generation,
            ..AskDraftSaveResultMessage::new()
        })
    });
    world.daemon.on("attachment_put", |r: &Request| {
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(r["data_base64"].as_str().unwrap())
            .unwrap();
        message(AttachmentResultMessage {
            request_id: r["request_id"].as_str().unwrap().into(),
            profile_id: "work".into(),
            success: true,
            result: Some(AttachmentResult {
                upload: Some(AttachmentPutResult {
                    next_offset: r["offset"].as_i64().unwrap() + bytes.len() as i64,
                    attachment: None,
                }),
                ..AttachmentResult::default()
            }),
            ..AttachmentResultMessage::new()
        })
    });
}

fn launch() -> Ask {
    ask(
        "a-launch",
        "web",
        "Launch plan",
        10,
        vec![
            question("q1", "text", "What should the banner say?", &[]),
            question("q2", "one", "Which region first?", &["eu", "us"]),
            question("q3", "any", "Which checks?", &["smoke", "load"]),
        ],
    )
}

fn png() -> Vec<u8> {
    const PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAQAAAADCAYAAAC09K7GAAAAEklEQVR4nGP4z8DwHxkzEBQAAGHtF+mRbBMEAAAAAElFTkSuQmCC";
    base64::engine::general_purpose::STANDARD
        .decode(PNG)
        .unwrap()
}

fn tray(world: &World) -> Vec<(String, String)> {
    tray_in(world, "asks.files")
}

fn tray_in(world: &World, key: &str) -> Vec<(String, String)> {
    world
        .screen()
        .descendants(Target::key(key))
        .into_iter()
        .filter_map(|n| {
            let id = n.key.as_deref()?.strip_prefix("asks.file.")?;
            (!id.contains('.')).then(|| {
                (
                    n.name.clone().unwrap_or_default(),
                    n.value.clone().unwrap_or_default(),
                )
            })
        })
        .collect()
}

fn type_into(world: &mut World, key: &str, text: &str) {
    world.gesture(|app| app.click(Target::key(key)));
    world.gesture(|app| app.type_text(text));
}

fn saves(world: &World) -> Vec<Request> {
    world.daemon.sent_of("ask_draft_save")
}

/// An app started on the daemon's asks, in a window tall enough to show every field of the sheet.
fn launched(asks: Vec<Ask>) -> World {
    let mut world = start(asks, vec![api_working(), web_waiting()]);
    world.resize((1400.0, 1100.0));
    world
}

#[test]
fn a_half_written_answer_is_saved_once_writing_pauses_and_comes_back_after_a_relaunch() {
    let with_screenshot = || {
        let mut ask = launch();
        ask.parts.push(question(
            "q4",
            "file",
            "If it looks wrong, attach a screenshot",
            &[],
        ));
        ask
    };
    let mut world = launched(vec![with_screenshot()]);
    let kept = Kept::default();
    keeping(&world, &kept);
    open_sheet(&mut world);
    type_into(&mut world, "asks.q.q1.text.field", "Back by noon");
    world.gesture(|app| app.click(Target::key("asks.q.q2.choice.1")));
    world.gesture(|app| app.click(Target::key("asks.q.q2.condition")));
    world.gesture(|app| app.type_text("after the eu freeze"));
    world.gesture(|app| app.click(Target::key("asks.q.q3.choice.0")));
    type_into(&mut world, "asks.q.q3.other.field", "soak");
    add_note(&mut world);
    type_into(&mut world, NOTE, "Ask me before Friday");
    world.gesture(|app| {
        app.runtime.paste_content(
            ClipboardContent::new("").with_image(ClipboardImage::from_png(png()).unwrap()),
        )
    });
    world.gesture(|app| app.press("shift+tab"));
    world.gesture(|app| {
        app.runtime.paste_content(
            ClipboardContent::new("").with_image(ClipboardImage::from_png(png()).unwrap()),
        )
    });
    world.settle();
    assert!(
        saves(&world).is_empty(),
        "a save went out while writing went on"
    );

    world.advance(Duration::from_millis(400));
    assert_eq!(saves(&world).len(), 1, "one pause saves once");
    let draft = kept.lock().unwrap().clone().expect("the draft was saved");
    assert_eq!(draft.generation, 1);
    let answers = serde_json::to_value(&draft.answers).unwrap();
    let shot = answers[3]["attachments"][0]
        .as_str()
        .expect("q4 carries its file")
        .to_owned();
    assert_eq!(
        answers,
        serde_json::json!([
            {"key": "q1", "picked": [], "text": "Back by noon"},
            {"key": "q2", "picked": ["us"], "condition": "after the eu freeze"},
            {"key": "q3", "picked": ["smoke"], "other": "soak"},
            {"key": "q4", "picked": [], "attachments": [shot]},
        ])
    );
    assert_eq!(draft.note.as_deref(), Some("Ask me before Friday"));
    let [file]: [String; 1] = draft
        .attachments
        .clone()
        .unwrap()
        .try_into()
        .expect("the note holds one file");
    assert_ne!(file, shot, "the question's file went on the note");
    world.advance(Duration::from_secs(2));
    assert_eq!(saves(&world).len(), 1, "an unchanged draft was saved again");
    drop(world);

    let mut held = with_screenshot();
    held.draft = Some(draft);
    held.draft_files = Some(vec![
        AskDraftFile {
            attachment: Attachment {
                id: file,
                name: "Pasted screenshot.png".into(),
                media_type: "image/png".into(),
                bytes: png().len() as i64,
            },
            ready: true,
        },
        AskDraftFile {
            attachment: Attachment {
                id: shot,
                name: "Wrong banner.png".into(),
                media_type: "image/png".into(),
                bytes: png().len() as i64,
            },
            ready: true,
        },
    ]);
    let mut world = launched(vec![held]);
    open_sheet(&mut world);
    world.settle();
    assert_eq!(field_text(&world, "asks.q.q1.text.field"), "Back by noon");
    assert!(checked(&world, "asks.q.q2.choice.1"));
    assert_eq!(
        field_text(&world, "asks.q.q2.condition.field"),
        "after the eu freeze"
    );
    assert!(checked(&world, "asks.q.q3.choice.0"));
    assert_eq!(field_text(&world, "asks.q.q3.other.field"), "soak");
    assert_eq!(field_text(&world, NOTE), "Ask me before Friday");
    assert_eq!(
        tray(&world),
        [("Pasted screenshot.png".to_owned(), "ready".to_owned())]
    );
    assert_eq!(
        tray_in(&world, "asks.q.q4.files"),
        [("Wrong banner.png".to_owned(), "ready".to_owned())]
    );
    world.advance(Duration::from_secs(2));
    assert!(
        saves(&world).is_empty(),
        "a draft brought back was saved again unchanged"
    );
}

#[test]
fn clearing_a_note_brought_back_from_a_draft_keeps_it_open_with_the_keyboard_in_it() {
    let mut held = launch();
    held.draft = Some(AskDraft {
        note: Some("Ask me before Friday".into()),
        generation: 1,
        ..AskDraft::default()
    });
    let mut world = launched(vec![held]);
    open_sheet(&mut world);

    world.gesture(|app| app.click(Target::key(NOTE)));
    world.gesture(|app| app.press("mod+a"));
    world.gesture(|app| app.press("backspace"));
    world.gesture(|app| app.type_text("Ship next week."));

    assert_eq!(field_text(&world, NOTE), "Ship next week.");
}

#[test]
fn a_file_still_uploading_when_the_app_quit_comes_back_failed_and_holds_the_send() {
    let mut held = launch();
    held.draft = Some(AskDraft {
        generation: 4,
        answers: vec![],
        note: Some("See the shot".into()),
        attachments: Some(vec!["f-half".into()]),
    });
    held.draft_files = Some(vec![AskDraftFile {
        attachment: Attachment {
            id: "f-half".into(),
            name: "half.png".into(),
            ..Attachment::default()
        },
        ready: false,
    }]);
    let mut world = launched(vec![held]);
    let kept = Kept::default();
    keeping(&world, &kept);
    open_sheet(&mut world);
    world.settle();
    assert_eq!(tray(&world), [("half.png".to_owned(), "failed".to_owned())]);
    world.gesture(|app| app.press("mod+enter"));
    world.settle();
    assert!(
        world.daemon.sent_of("ask_answer").is_empty(),
        "an answer went with a file that never finished uploading"
    );

    world.gesture(|app| app.click(Target::key("asks.file.f-half.remove")));
    world.advance(Duration::from_millis(400));
    let draft = kept.lock().unwrap().clone().expect("the draft was saved");
    assert_eq!(
        draft.generation, 5,
        "the save goes past the generation brought back"
    );
    assert_eq!(draft.attachments, None);
}

#[test]
fn a_draft_the_daemon_did_not_take_says_not_saved_and_goes_again_on_an_edit_or_a_reconnect() {
    let mut world = launched(vec![launch()]);
    world.daemon.on("ask_draft_save", |r| {
        message(AskDraftSaveResultMessage {
            request_id: r["request_id"].as_str().unwrap().into(),
            ask_id: r["ask_id"].as_str().unwrap().into(),
            success: false,
            error: Some("disk full".into()),
            ..AskDraftSaveResultMessage::new()
        })
    });
    open_sheet(&mut world);
    add_note(&mut world);
    type_into(&mut world, NOTE, "Ask me before Friday");
    world.advance(Duration::from_millis(400));
    let not_saved = |world: &World| {
        world
            .screen()
            .find(Target::key("asks.draft-error"))
            .map(|e| e.name.clone())
    };
    assert_eq!(
        not_saved(&world),
        Some(Some("Your draft was not saved: disk full".into()))
    );
    assert_eq!(field_text(&world, NOTE), "Ask me before Friday");

    world.advance(Duration::from_secs(30));
    assert_eq!(
        saves(&world).len(),
        1,
        "a refused save went again with nothing new written"
    );

    world.daemon.on("ask_draft_save", |_| Vec::<Value>::new());
    type_into(&mut world, NOTE, " today");
    world.advance(Duration::from_millis(400));
    assert_eq!(saves(&world).len(), 2);
    assert_eq!(
        not_saved(&world),
        Some(Some("Your draft was not saved: disk full".into())),
        "the message went when a save was sent, before the daemon took it"
    );

    world.reconnect();
    world.advance(Duration::from_millis(400));
    assert_eq!(saves(&world).len(), 3, "the unanswered save went again");
    assert!(
        not_saved(&world).is_some(),
        "the message went when a save got no reply"
    );

    let kept = Kept::default();
    keeping(&world, &kept);
    world.reconnect();
    world.advance(Duration::from_millis(400));
    let draft = kept
        .lock()
        .unwrap()
        .clone()
        .expect("the daemon took the save");
    assert_eq!(draft.note.as_deref(), Some("Ask me before Friday today"));
    assert_eq!(not_saved(&world), None);
}

#[test]
fn a_remote_draft_update_reconciles_into_a_clean_draft_without_clobbering_unsaved_edits() {
    let mut initial = launch();
    initial.draft = Some(AskDraft {
        generation: 1,
        note: Some("From desktop".into()),
        ..AskDraft::default()
    });
    let mut world = launched(vec![initial.clone()]);
    open_sheet(&mut world);
    world.settle();
    assert_eq!(field_text(&world, NOTE), "From desktop");

    let mut from_phone = initial.clone();
    from_phone.draft = Some(AskDraft {
        generation: 2,
        note: Some("Updated from phone".into()),
        ..AskDraft::default()
    });
    world.daemon.emit(attn_protocol::AsksUpdatedMessage {
        profile_id: "work".into(),
        asks: vec![from_phone.clone()],
        ..attn_protocol::AsksUpdatedMessage::new()
    });
    world.settle();
    assert_eq!(
        field_text(&world, NOTE),
        "Updated from phone",
        "clean local draft should reconcile remote generation 2 update"
    );

    type_into(&mut world, NOTE, " + local");
    let mut concurrent = from_phone;
    concurrent.draft = Some(AskDraft {
        generation: 3,
        note: Some("Stale remote overwrite".into()),
        ..AskDraft::default()
    });
    world.daemon.emit(attn_protocol::AsksUpdatedMessage {
        profile_id: "work".into(),
        asks: vec![concurrent],
        ..attn_protocol::AsksUpdatedMessage::new()
    });
    world.settle();
    assert_eq!(
        field_text(&world, NOTE),
        "Updated from phone + local",
        "unsaved local edits must not be clobbered by a remote draft update"
    );
}
