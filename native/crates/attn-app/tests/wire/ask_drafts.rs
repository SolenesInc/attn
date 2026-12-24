use std::sync::{Arc, Mutex};
use std::time::Duration;

use attn_protocol::{
    Ask, AskDraft, AskDraftFile, AskDraftSaveResultMessage, Attachment, AttachmentPutResult,
    AttachmentResult, AttachmentResultMessage,
};
use attn_testkit::{Answer, Request, Target, World, message};
use base64::Engine;
use rune::{ClipboardContent, ClipboardImage};
use serde_json::Value;

use super::ask_terminals::{dock_back, in_the_part, popped_out_drawing, the_drawn_ask};
use super::asks::{
    add_note, api_working, ask, checked, field_text, open_sheet, question, start, update_asks,
    web_waiting,
};

const NOTE: &str = "asks.note.field";

/// The draft the daemon holds, as the app last saved it.
type Kept = Arc<Mutex<Option<AskDraft>>>;

fn uploaded(put: &Request) -> AttachmentResultMessage {
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(put["data_base64"].as_str().unwrap())
        .unwrap();
    AttachmentResultMessage {
        request_id: put["request_id"].as_str().unwrap().into(),
        profile_id: "work".into(),
        success: true,
        result: Some(AttachmentResult {
            upload: Some(AttachmentPutResult {
                next_offset: put["offset"].as_i64().unwrap() + bytes.len() as i64,
                attachment: None,
            }),
            ..AttachmentResult::default()
        }),
        ..AttachmentResultMessage::new()
    }
}

fn keeping(world: &World, kept: &Kept) {
    keeping_drafts(world, kept);
    world
        .daemon
        .on("attachment_put", |r: &Request| message(uploaded(r)));
}

fn keeping_drafts(world: &World, kept: &Kept) {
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

const ANYTHING_ELSE: &str = "asks.q.q2.text.field";

fn type_in_window(world: &mut World, window: &str, text: &str) {
    let field = in_the_part(ANYTHING_ELSE);
    world.tile_gesture(window, |app| app.click(Target::key(field)));
    world.tile_gesture(window, |app| app.type_text(text));
}

fn written_in_window(world: &World, window: &str) -> Option<String> {
    let field = Target::key(in_the_part(ANYTHING_ELSE));
    world.tile_screen(window).get(field).value
}

/// The home publishes the drawn ask with the draft it now holds.
fn publish(world: &mut World, kept: &Kept) {
    publish_draft(world, kept.lock().unwrap().clone());
}

fn publish_draft(world: &mut World, draft: Option<AskDraft>) {
    let mut drawn = the_drawn_ask();
    drawn.draft = draft;
    update_asks(world, vec![drawn]);
}

fn taken(generation: i64) -> Answer {
    Answer::Reply(message(AskDraftSaveResultMessage {
        ask_id: the_drawn_ask().id,
        success: true,
        generation,
        ..AskDraftSaveResultMessage::new()
    }))
}

fn saved_words(world: &World) -> Vec<String> {
    saves(world)
        .iter()
        .map(|r| {
            r["draft"]["answers"][0]["text"]
                .as_str()
                .unwrap()
                .to_owned()
        })
        .collect()
}

#[test]
fn a_draft_typed_in_a_popped_out_window_is_the_one_the_panel_and_the_docked_tile_show() {
    let (mut world, window) = popped_out_drawing(the_drawn_ask(), vec![]);
    let kept = Kept::default();
    keeping(&world, &kept);

    type_in_window(&mut world, &window, "Back soon");
    world.advance(Duration::from_millis(400));
    assert_eq!(saved_words(&world), ["Back soon"]);

    publish(&mut world, &kept);
    open_sheet(&mut world);
    assert_eq!(field_text(&world, ANYTHING_ELSE), "Back soon");

    type_into(&mut world, ANYTHING_ELSE, ", by noon");
    world.advance(Duration::from_millis(400));
    publish(&mut world, &kept);
    assert_eq!(
        written_in_window(&world, &window).as_deref(),
        Some("Back soon, by noon")
    );

    dock_back(&mut world);
    open_sheet(&mut world);
    world.open_desktop();
    assert_eq!(
        field_text(&world, &in_the_part(ANYTHING_ELSE)),
        "Back soon, by noon"
    );
}

#[test]
fn a_popped_out_tile_docked_back_within_the_pause_still_saves_its_last_words() {
    let (mut world, window) = popped_out_drawing(the_drawn_ask(), vec![]);
    keeping(&world, &Kept::default());

    type_in_window(&mut world, &window, "Back soon");
    dock_back(&mut world);
    assert_eq!(saves(&world).len(), 0, "still within the pause");

    world.advance(Duration::from_millis(400));
    assert_eq!(saved_words(&world), ["Back soon"]);
}

#[test]
fn a_popped_out_window_shows_the_kept_draft_and_with_nothing_written_saves_nothing_and_rests() {
    let mut drawn = the_drawn_ask();
    drawn.draft = Some(AskDraft {
        generation: 1,
        answers: vec![attn_protocol::AskAnswer {
            key: "q2".into(),
            text: Some("From the panel".into()),
            ..attn_protocol::AskAnswer::default()
        }],
        ..AskDraft::default()
    });
    let (mut world, window) = popped_out_drawing(drawn, vec![]);
    keeping(&world, &Kept::default());

    assert_eq!(
        written_in_window(&world, &window).as_deref(),
        Some("From the panel")
    );
    world.advance(Duration::from_secs(1));
    assert_eq!(saves(&world).len(), 0);
    assert!(world.tile_windows_are_at_rest());
}

#[test]
fn a_snapshot_that_beats_the_saves_answer_leaves_the_words_typed_since() {
    let (mut world, window) = popped_out_drawing(the_drawn_ask(), vec![]);
    world
        .daemon
        .answer_in_turn("ask_draft_save", [Answer::Hold, taken(2)]);

    type_in_window(&mut world, &window, "Back soon");
    world.advance(Duration::from_millis(400));
    let [first] = <[Request; 1]>::try_from(saves(&world)).unwrap();
    type_in_window(&mut world, &window, ", by noon");
    publish_draft(
        &mut world,
        Some(serde_json::from_value(first["draft"].clone()).unwrap()),
    );
    assert_eq!(
        written_in_window(&world, &window).as_deref(),
        Some("Back soon, by noon")
    );

    world.daemon.reply_to(
        &first,
        AskDraftSaveResultMessage {
            request_id: first["request_id"].as_str().unwrap().into(),
            ask_id: the_drawn_ask().id,
            success: true,
            generation: 1,
            ..AskDraftSaveResultMessage::new()
        },
    );
    world.settle();
    world.advance(Duration::from_millis(400));
    assert_eq!(saved_words(&world), ["Back soon", "Back soon, by noon"]);
}

#[test]
fn a_window_that_takes_another_windows_draft_keeps_its_focus_and_saves_nothing_back() {
    let (mut world, window) = popped_out_drawing(the_drawn_ask(), vec![]);
    let kept = Kept::default();
    keeping(&world, &kept);
    let field = in_the_part(ANYTHING_ELSE);
    world.tile_gesture(&window, |app| app.click(Target::key(field.clone())));

    open_sheet(&mut world);
    type_into(&mut world, ANYTHING_ELSE, "From the panel");
    world.advance(Duration::from_millis(400));
    publish(&mut world, &kept);
    assert_eq!(
        written_in_window(&world, &window).as_deref(),
        Some("From the panel")
    );
    let focused = world.tile_screen(&window).focused().and_then(|n| n.key);
    assert!(
        focused.as_ref().is_some_and(|key| key.ends_with(&field)),
        "the keyboard left the field for {focused:?}"
    );
    world.advance(Duration::from_secs(2));
    assert_eq!(saved_words(&world), ["From the panel"]);

    world.tile_gesture(&window, |app| app.type_text(", and here"));
    world.advance(Duration::from_millis(400));
    publish(&mut world, &kept);
    assert_eq!(
        field_text(&world, ANYTHING_ELSE),
        "From the panel, and here"
    );
    assert_eq!(
        world.screen().focused().and_then(|n| n.key).as_deref(),
        Some(ANYTHING_ELSE)
    );
}

/// As [`publish`], naming the draft's files as the home does while each one uploads.
fn publish_with_files(world: &mut World, kept: &Kept, ready: bool) {
    let mut drawn = the_drawn_ask();
    drawn.draft = kept.lock().unwrap().clone();
    drawn.draft_files = drawn.draft.as_ref().map(|draft| {
        let answered = draft
            .answers
            .iter()
            .flat_map(|a| a.attachments.iter().flatten());
        let ids = draft.attachments.iter().flatten().chain(answered);
        let held = ids.map(|id| AskDraftFile {
            attachment: Attachment {
                id: id.clone(),
                name: "Pasted screenshot.png".into(),
                media_type: "image/png".into(),
                bytes: png().len() as i64,
            },
            ready,
        });
        held.collect()
    });
    update_asks(world, vec![drawn]);
}

#[test]
fn a_picture_still_uploading_survives_the_other_windows_writing() {
    let (mut world, window) = popped_out_drawing(the_drawn_ask(), vec![]);
    let kept = Kept::default();
    keeping_drafts(&world, &kept);
    world
        .daemon
        .answer_in_turn("attachment_put", [Answer::Hold]);
    open_sheet(&mut world);
    add_note(&mut world);
    world.gesture(|app| {
        app.runtime.paste_content(
            ClipboardContent::new("").with_image(ClipboardImage::from_png(png()).unwrap()),
        )
    });
    world.advance(Duration::from_millis(400));
    publish_with_files(&mut world, &kept, false);

    type_in_window(&mut world, &window, "Back soon");
    world.advance(Duration::from_millis(400));
    publish_with_files(&mut world, &kept, false);
    assert_eq!(field_text(&world, ANYTHING_ELSE), "Back soon");
    assert_eq!(
        tray(&world),
        [("Pasted screenshot.png".to_owned(), "uploading".to_owned())]
    );

    let [put] = <[Request; 1]>::try_from(world.daemon.sent_of("attachment_put")).unwrap();
    world.daemon.reply_to(&put, uploaded(&put));
    world.settle();
    assert_eq!(
        tray(&world),
        [("Pasted screenshot.png".to_owned(), "ready".to_owned())]
    );
    world.advance(Duration::from_secs(2));
    assert_eq!(saves(&world).len(), 2, "an upload's end wrote a draft");
}

/// Answers draft saves as the home does: a generation it already has is refused as stale.
fn keeping_the_newest(world: &World, kept: &Kept) {
    let kept = kept.clone();
    world.daemon.on("ask_draft_save", move |r| {
        let draft: AskDraft = serde_json::from_value(r["draft"].clone()).unwrap();
        let mut held = kept.lock().unwrap();
        let newest = held.as_ref().map_or(0, |held| held.generation);
        let stale = draft.generation <= newest;
        let generation = if stale { newest } else { draft.generation };
        if !stale {
            *held = Some(draft);
        }
        message(AskDraftSaveResultMessage {
            request_id: r["request_id"].as_str().unwrap().into(),
            ask_id: r["ask_id"].as_str().unwrap().into(),
            success: !stale,
            stale: stale.then_some(true),
            generation,
            ..AskDraftSaveResultMessage::new()
        })
    });
}

#[test]
fn an_upload_ending_after_the_tile_was_docked_back_keeps_the_words_written_since() {
    let (mut world, window) = popped_out_drawing(the_drawn_ask(), vec![]);
    let kept = Kept::default();
    keeping_the_newest(&world, &kept);
    world
        .daemon
        .answer_in_turn("attachment_put", [Answer::Hold]);
    type_in_window(&mut world, &window, "Old words");
    world.tile_gesture(&window, |app| {
        app.runtime.paste_content(
            ClipboardContent::new("").with_image(ClipboardImage::from_png(png()).unwrap()),
        )
    });
    world.advance(Duration::from_millis(400));
    let [put] = <[Request; 1]>::try_from(world.daemon.sent_of("attachment_put")).unwrap();

    dock_back(&mut world);
    publish_with_files(&mut world, &kept, false);
    open_sheet(&mut world);
    type_into(&mut world, ANYTHING_ELSE, ", and newer ones");
    world.advance(Duration::from_millis(400));
    publish_with_files(&mut world, &kept, false);

    world.daemon.reply_to(&put, uploaded(&put));
    world.settle();
    world.advance(Duration::from_millis(400));
    publish_with_files(&mut world, &kept, true);

    assert_eq!(
        field_text(&world, ANYTHING_ELSE),
        "Old words, and newer ones"
    );
    let held = kept.lock().unwrap().clone().unwrap();
    assert_eq!(
        held.answers[0].text.as_deref(),
        Some("Old words, and newer ones")
    );
    assert_eq!(
        serde_json::to_value(&held)
            .unwrap()
            .to_string()
            .matches(put["attachment_id"].as_str().unwrap())
            .count(),
        1,
        "the kept draft holds the picture: {held:?}"
    );
}

#[test]
fn an_upload_that_ends_as_the_other_window_saves_leaves_its_words() {
    let (mut world, window) = popped_out_drawing(the_drawn_ask(), vec![]);
    let kept = Kept::default();
    keeping_the_newest(&world, &kept);
    world
        .daemon
        .answer_in_turn("attachment_put", [Answer::Hold]);
    open_sheet(&mut world);
    add_note(&mut world);
    world.gesture(|app| {
        app.runtime.paste_content(
            ClipboardContent::new("").with_image(ClipboardImage::from_png(png()).unwrap()),
        )
    });
    world.advance(Duration::from_millis(400));
    publish_with_files(&mut world, &kept, false);

    type_in_window(&mut world, &window, "A paragraph from the other window");
    world.advance(Duration::from_millis(200));
    let [put] = <[Request; 1]>::try_from(world.daemon.sent_of("attachment_put")).unwrap();
    world.daemon.reply_to(&put, uploaded(&put));
    world.settle();
    world.advance(Duration::from_millis(200));
    publish_with_files(&mut world, &kept, true);
    world.advance(Duration::from_secs(1));
    publish_with_files(&mut world, &kept, true);

    assert_eq!(
        field_text(&world, ANYTHING_ELSE),
        "A paragraph from the other window"
    );
    assert_eq!(
        written_in_window(&world, &window).as_deref(),
        Some("A paragraph from the other window")
    );
}

#[test]
fn a_file_that_reaches_the_home_after_the_draft_that_names_it_stays_in_the_other_windows_draft() {
    let (mut world, window) = popped_out_drawing(the_drawn_ask(), vec![]);
    let kept = Kept::default();
    keeping_the_newest(&world, &kept);
    world
        .daemon
        .answer_in_turn("attachment_put", [Answer::Hold]);
    type_in_window(&mut world, &window, "See the shot");
    world.tile_gesture(&window, |app| {
        app.runtime.paste_content(
            ClipboardContent::new("").with_image(ClipboardImage::from_png(png()).unwrap()),
        )
    });
    world.advance(Duration::from_millis(400));
    let [put] = <[Request; 1]>::try_from(world.daemon.sent_of("attachment_put")).unwrap();
    let file = put["attachment_id"].as_str().unwrap();
    publish(&mut world, &kept);
    open_sheet(&mut world);
    world.gesture(|app| app.press("mod+enter"));
    assert!(
        world.daemon.sent_of("ask_answer").is_empty(),
        "an answer went without the file its draft names"
    );

    publish_with_files(&mut world, &kept, false);
    publish_with_files(&mut world, &kept, true);
    assert_eq!(
        tray(&world),
        [("Pasted screenshot.png".to_owned(), "ready".to_owned())]
    );
    world.advance(Duration::from_millis(400));
    assert_eq!(saves(&world).len(), 1, "the file's arrival wrote a draft");

    type_into(&mut world, ANYTHING_ELSE, ", and the log");
    world.advance(Duration::from_millis(400));
    let held = kept.lock().unwrap().clone().unwrap();
    assert_eq!(held.generation, 2);
    assert_eq!(
        held.answers[0].text.as_deref(),
        Some("See the shot, and the log")
    );
    assert_eq!(held.attachments, Some(vec![file.to_owned()]));

    world.gesture(|app| app.press("mod+enter"));
    let [answer] = <[Request; 1]>::try_from(world.daemon.sent_of("ask_answer")).unwrap();
    assert_eq!(answer["attachments"], serde_json::json!([file]));
}
