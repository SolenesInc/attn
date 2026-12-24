use std::path::Path;
use std::time::Duration;

use attn_protocol::{Ask, AskDraft, Attachment, Draft, DraftFile, DraftSaveResultMessage};
use attn_testkit::{Answer, Request, Target, World, message};
use base64::Engine;
use rune::{ClipboardContent, ClipboardImage};
use serde_json::Value;

use super::ask_terminals::{dock_back, in_the_part, popped_out_drawing, the_drawn_ask};
use super::asks::{
    add_note, api_working, ask, checked, daemon_with, field_text, open_sheet, question, start,
    update_asks, web_waiting,
};
use super::drafts::{Drafts, draft, pushed};
use super::queue::one_desktop;

const NOTE: &str = "asks.note.field";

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
    world.daemon.sent_of("draft_save")
}

/// An app started on the daemon's asks, in a window tall enough to show every field of the sheet.
fn launched(asks: Vec<Ask>) -> World {
    let mut world = start(asks, vec![api_working(), web_waiting()]);
    world.resize((1400.0, 1100.0));
    world
}

/// An app started on `home`, keeping its own copies under `data`.
fn launched_on(home: &Drafts, asks: Vec<Ask>, data: &Path) -> World {
    let mut state = one_desktop(vec![api_working(), web_waiting()]);
    state.drafts = Some(home.all());
    let daemon = daemon_with(state, asks, &[]);
    home.keep(&daemon);
    home.take_files(&daemon);
    let mut world = World::start_with_data_dir(daemon, data.to_owned());
    world.resize((1400.0, 1100.0));
    world
}

fn copies(data: &Path) -> usize {
    std::fs::read_dir(data.join("drafts/work/ask")).map_or(0, |entries| entries.count())
}

fn written(ask: &str, generation: i64, content: AskDraft) -> Draft {
    Draft {
        ask: Some(content),
        ..draft("ask", ask, generation)
    }
}

fn noted(generation: i64, note: &str) -> Draft {
    let content = AskDraft {
        note: Some(note.into()),
        ..AskDraft::default()
    };
    written("a-launch", generation, content)
}

fn paste_shot(world: &mut World) {
    world.gesture(|app| {
        app.runtime.paste_content(
            ClipboardContent::new("").with_image(ClipboardImage::from_png(png()).unwrap()),
        )
    });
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
    let (home, data) = (Drafts::default(), tempfile::tempdir().unwrap());
    let mut world = launched_on(&home, vec![with_screenshot()], data.path());
    open_sheet(&mut world);
    type_into(&mut world, "asks.q.q1.text.field", "Back by noon");
    world.gesture(|app| app.click(Target::key("asks.q.q2.choice.1")));
    world.gesture(|app| app.click(Target::key("asks.q.q2.condition")));
    world.gesture(|app| app.type_text("after the eu freeze"));
    world.gesture(|app| app.click(Target::key("asks.q.q3.choice.0")));
    type_into(&mut world, "asks.q.q3.other.field", "soak");
    add_note(&mut world);
    type_into(&mut world, NOTE, "Ask me before Friday");
    paste_shot(&mut world);
    world.gesture(|app| app.press("shift+tab"));
    paste_shot(&mut world);
    world.settle();
    assert!(
        saves(&world).is_empty(),
        "a save went out while writing went on"
    );

    world.advance(Duration::from_millis(400));
    assert_eq!(saves(&world).len(), 1, "one pause saves once");
    let draft = home.ask("a-launch").expect("the draft was saved");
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
    assert_eq!(copies(data.path()), 0);

    let mut world = launched_on(&home, vec![with_screenshot()], data.path());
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
        [("Pasted screenshot.png".to_owned(), "ready".to_owned())]
    );
    world.advance(Duration::from_secs(2));
    assert!(
        saves(&world).is_empty(),
        "a draft brought back was saved again unchanged"
    );
}

#[test]
fn clearing_a_note_brought_back_from_a_draft_keeps_it_open_with_the_keyboard_in_it() {
    let home = Drafts::holding([noted(1, "Ask me before Friday")]);
    let data = tempfile::tempdir().unwrap();
    let mut world = launched_on(&home, vec![launch()], data.path());
    open_sheet(&mut world);

    world.gesture(|app| app.click(Target::key(NOTE)));
    world.gesture(|app| app.press("mod+a"));
    world.gesture(|app| app.press("backspace"));
    world.gesture(|app| app.type_text("Ship next week."));

    assert_eq!(field_text(&world, NOTE), "Ship next week.");
}

#[test]
fn a_file_whose_upload_no_app_can_finish_comes_back_failed_and_holds_the_send() {
    let mut held = noted(4, "See the shot");
    held.ask.as_mut().unwrap().attachments = Some(vec!["f-half".into()]);
    held.files = Some(vec![DraftFile {
        attachment: Attachment {
            id: "f-half".into(),
            name: "half.png".into(),
            ..Attachment::default()
        },
        ready: false,
    }]);
    let (home, data) = (Drafts::holding([held]), tempfile::tempdir().unwrap());
    let mut world = launched_on(&home, vec![launch()], data.path());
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
    let kept = home.get("ask", "a-launch").unwrap();
    assert_eq!(
        kept.generation, 5,
        "the save goes past the generation brought back"
    );
    assert_eq!(kept.ask.unwrap().attachments, None);
}

#[test]
fn a_draft_the_daemon_did_not_take_says_not_saved_and_goes_again_on_an_edit_or_a_reconnect() {
    let mut world = launched(vec![launch()]);
    world.daemon.on("draft_save", |r| {
        message(DraftSaveResultMessage {
            request_id: r["request_id"].as_str().unwrap().into(),
            success: false,
            error: Some("disk full".into()),
            ..DraftSaveResultMessage::new()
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

    world.daemon.on("draft_save", |_| Vec::<Value>::new());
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

    let home = Drafts::default();
    home.keep(&world.daemon);
    world.reconnect();
    world.advance(Duration::from_millis(400));
    let draft = home.ask("a-launch").expect("the daemon took the save");
    assert_eq!(draft.note.as_deref(), Some("Ask me before Friday today"));
    assert_eq!(not_saved(&world), None);
}

#[test]
fn a_remote_draft_update_reconciles_into_a_clean_draft_without_clobbering_unsaved_edits() {
    let home = Drafts::holding([noted(1, "From desktop")]);
    let data = tempfile::tempdir().unwrap();
    let mut world = launched_on(&home, vec![launch()], data.path());
    open_sheet(&mut world);
    world.settle();
    assert_eq!(field_text(&world, NOTE), "From desktop");

    world.daemon.emit(pushed(noted(2, "Updated from phone")));
    world.settle();
    assert_eq!(
        field_text(&world, NOTE),
        "Updated from phone",
        "clean local draft should reconcile remote generation 2 update"
    );

    type_into(&mut world, NOTE, " + local");
    world
        .daemon
        .emit(pushed(noted(3, "Stale remote overwrite")));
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

fn taken(generation: i64) -> DraftSaveResultMessage {
    DraftSaveResultMessage {
        success: true,
        generation,
        ..DraftSaveResultMessage::new()
    }
}

fn answered(generation: i64, text: &str) -> Draft {
    let content = AskDraft {
        answers: vec![attn_protocol::AskAnswer {
            key: "q2".into(),
            text: Some(text.into()),
            ..attn_protocol::AskAnswer::default()
        }],
        ..AskDraft::default()
    };
    written(&the_drawn_ask().id, generation, content)
}

fn home_of(world: &World) -> Drafts {
    let home = Drafts::default();
    home.keep(&world.daemon);
    home.take_files(&world.daemon);
    home
}

fn saved_words(world: &World) -> Vec<String> {
    saves(world)
        .iter()
        .map(|r| {
            r["draft"]["ask"]["answers"][0]["text"]
                .as_str()
                .unwrap()
                .to_owned()
        })
        .collect()
}

#[test]
fn a_draft_typed_in_a_popped_out_window_is_the_one_the_panel_and_the_docked_tile_show() {
    let (mut world, window) = popped_out_drawing(the_drawn_ask(), vec![]);
    home_of(&world);

    type_in_window(&mut world, &window, "Back soon");
    world.advance(Duration::from_millis(400));
    assert_eq!(saved_words(&world), ["Back soon"]);

    open_sheet(&mut world);
    assert_eq!(field_text(&world, ANYTHING_ELSE), "Back soon");

    type_into(&mut world, ANYTHING_ELSE, ", by noon");
    world.advance(Duration::from_millis(400));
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
    home_of(&world);

    type_in_window(&mut world, &window, "Back soon");
    dock_back(&mut world);
    assert_eq!(saves(&world).len(), 0, "still within the pause");

    world.advance(Duration::from_millis(400));
    assert_eq!(saved_words(&world), ["Back soon"]);
}

#[test]
fn a_popped_out_window_shows_the_kept_draft_and_with_nothing_written_saves_nothing_and_rests() {
    let (mut world, window) = popped_out_drawing(the_drawn_ask(), vec![]);
    home_of(&world);
    world.daemon.emit(pushed(answered(1, "From the panel")));
    world.settle();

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
    world.daemon.answer_in_turn(
        "draft_save",
        [Answer::Hold, Answer::Reply(message(taken(2)))],
    );

    type_in_window(&mut world, &window, "Back soon");
    world.advance(Duration::from_millis(400));
    let [first] = <[Request; 1]>::try_from(saves(&world)).unwrap();
    type_in_window(&mut world, &window, ", by noon");
    let echoed = serde_json::from_value(first["draft"].clone()).unwrap();
    world.daemon.emit(pushed(echoed));
    world.settle();
    assert_eq!(
        written_in_window(&world, &window).as_deref(),
        Some("Back soon, by noon")
    );

    world.daemon.reply_to(&first, taken(1));
    world.settle();
    world.advance(Duration::from_millis(400));
    assert_eq!(saved_words(&world), ["Back soon", "Back soon, by noon"]);
}

#[test]
fn a_window_that_takes_another_windows_draft_keeps_its_focus_and_saves_nothing_back() {
    let (mut world, window) = popped_out_drawing(the_drawn_ask(), vec![]);
    home_of(&world);
    let field = in_the_part(ANYTHING_ELSE);
    world.tile_gesture(&window, |app| app.click(Target::key(field.clone())));

    open_sheet(&mut world);
    type_into(&mut world, ANYTHING_ELSE, "From the panel");
    world.advance(Duration::from_millis(400));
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
    assert_eq!(
        field_text(&world, ANYTHING_ELSE),
        "From the panel, and here"
    );
    assert_eq!(
        world.screen().focused().and_then(|n| n.key).as_deref(),
        Some(ANYTHING_ELSE)
    );
}

#[test]
fn a_picture_still_uploading_survives_the_other_windows_writing() {
    let (mut world, window) = popped_out_drawing(the_drawn_ask(), vec![]);
    let home = home_of(&world);
    world
        .daemon
        .answer_in_turn("attachment_put", [Answer::Hold]);
    open_sheet(&mut world);
    add_note(&mut world);
    paste_shot(&mut world);
    world.advance(Duration::from_millis(400));

    type_in_window(&mut world, &window, "Back soon");
    world.advance(Duration::from_millis(400));
    assert_eq!(field_text(&world, ANYTHING_ELSE), "Back soon");
    assert_eq!(
        tray(&world),
        [("Pasted screenshot.png".to_owned(), "uploading".to_owned())]
    );

    let [put] = <[Request; 1]>::try_from(world.daemon.sent_of("attachment_put")).unwrap();
    home.answer_put(&mut world, &put);
    assert_eq!(
        tray(&world),
        [("Pasted screenshot.png".to_owned(), "ready".to_owned())]
    );
    world.advance(Duration::from_secs(2));
    assert_eq!(saves(&world).len(), 2, "an upload's end wrote a draft");
}

#[test]
fn an_upload_ending_after_the_tile_was_docked_back_keeps_the_words_written_since() {
    let (mut world, window) = popped_out_drawing(the_drawn_ask(), vec![]);
    let home = home_of(&world);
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
    open_sheet(&mut world);
    type_into(&mut world, ANYTHING_ELSE, ", and newer ones");
    world.advance(Duration::from_millis(400));

    home.answer_put(&mut world, &put);
    world.advance(Duration::from_millis(400));

    assert_eq!(
        field_text(&world, ANYTHING_ELSE),
        "Old words, and newer ones"
    );
    let held = home.ask(&the_drawn_ask().id).unwrap();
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
    let home = home_of(&world);
    world
        .daemon
        .answer_in_turn("attachment_put", [Answer::Hold]);
    open_sheet(&mut world);
    add_note(&mut world);
    paste_shot(&mut world);
    world.advance(Duration::from_millis(400));

    type_in_window(&mut world, &window, "A paragraph from the other window");
    world.advance(Duration::from_millis(200));
    let [put] = <[Request; 1]>::try_from(world.daemon.sent_of("attachment_put")).unwrap();
    home.answer_put(&mut world, &put);
    world.advance(Duration::from_millis(200));
    world.advance(Duration::from_secs(1));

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
    let home = home_of(&world);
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
    open_sheet(&mut world);
    world.gesture(|app| app.press("mod+enter"));
    assert!(
        world.daemon.sent_of("ask_answer").is_empty(),
        "an answer went without the file its draft names"
    );

    home.answer_put(&mut world, &put);
    assert_eq!(
        tray(&world),
        [("Pasted screenshot.png".to_owned(), "ready".to_owned())]
    );
    world.advance(Duration::from_millis(400));
    assert_eq!(saves(&world).len(), 1, "the file's arrival wrote a draft");

    type_into(&mut world, ANYTHING_ELSE, ", and the log");
    world.advance(Duration::from_millis(400));
    assert_eq!(saves(&world).len(), 2);
    let held = home.ask(&the_drawn_ask().id).unwrap();
    assert_eq!(
        held.answers[0].text.as_deref(),
        Some("See the shot, and the log")
    );
    assert_eq!(held.attachments, Some(vec![file.to_owned()]));

    world.gesture(|app| app.press("mod+enter"));
    let [answer] = <[Request; 1]>::try_from(world.daemon.sent_of("ask_answer")).unwrap();
    assert_eq!(answer["attachments"], serde_json::json!([file]));
}

fn note_in(home: &Drafts) -> Option<String> {
    home.ask("a-launch")?.note
}

#[test]
fn an_answer_and_its_files_come_back_when_the_app_quits_before_the_daemon_has_them() {
    let (home, data) = (Drafts::default(), tempfile::tempdir().unwrap());
    let log = data.path().join("build.log");
    std::fs::write(&log, "ok").unwrap();
    let mut world = launched_on(&home, vec![launch()], data.path());
    world.daemon.on("attachment_put", |_| Vec::<Value>::new());
    open_sheet(&mut world);
    type_into(&mut world, "asks.q.q1.text.field", "Back by noon");
    add_note(&mut world);
    type_into(&mut world, NOTE, "See the shot");
    paste_shot(&mut world);
    world.gesture(|app| {
        app.runtime
            .paste_content(ClipboardContent::new("").with_files(vec![log.clone()]))
    });
    drop(world);
    assert!(home.all().is_empty());

    let mut world = launched_on(&home, vec![launch()], data.path());
    open_sheet(&mut world);
    assert_eq!(field_text(&world, "asks.q.q1.text.field"), "Back by noon");
    assert_eq!(field_text(&world, NOTE), "See the shot");
    let ready = |name: &str| (name.to_owned(), "ready".to_owned());
    assert_eq!(
        tray(&world),
        [ready("Pasted screenshot.png"), ready("build.log")]
    );
    world.advance(Duration::from_millis(400));
    assert_eq!(note_in(&home).as_deref(), Some("See the shot"));
    world.advance(Duration::from_millis(400));
    assert_eq!(copies(data.path()), 0);

    let sent: Vec<String> = (world.daemon.sent_of("attachment_put").iter())
        .map(|put| put["attachment_id"].as_str().unwrap().to_owned())
        .collect();
    world.gesture(|app| app.press("mod+enter"));
    let [answer] = <[Request; 1]>::try_from(world.daemon.sent_of("ask_answer")).unwrap();
    assert_eq!(answer["attachments"], serde_json::json!(sent));
}

#[test]
fn a_file_whose_upload_the_connection_cut_goes_up_again_and_the_waiting_answer_goes_with_it() {
    let (home, data) = (Drafts::default(), tempfile::tempdir().unwrap());
    let mut world = launched_on(&home, vec![launch()], data.path());
    world.daemon.on("attachment_put", |_| Vec::<Value>::new());
    open_sheet(&mut world);
    add_note(&mut world);
    type_into(&mut world, NOTE, "See the shot");
    paste_shot(&mut world);
    world.gesture(|app| app.press("mod+enter"));
    assert!(world.daemon.sent_of("ask_answer").is_empty());

    home.take_files(&world.daemon);
    world.reconnect();
    world.settle();
    let puts = world.daemon.sent_of("attachment_put");
    assert_eq!(puts.len(), 2);
    assert_eq!(puts[0]["data_base64"], puts[1]["data_base64"]);
    let [answer] = <[Request; 1]>::try_from(world.daemon.sent_of("ask_answer")).unwrap();
    assert_eq!(
        answer["attachments"],
        serde_json::json!([puts[1]["attachment_id"]])
    );
}

#[test]
fn an_answer_written_offline_joins_the_one_another_device_saved_meanwhile() {
    let home = Drafts::holding([noted(1, "Before Friday")]);
    let data = tempfile::tempdir().unwrap();
    let mut world = launched_on(&home, vec![launch()], data.path());
    open_sheet(&mut world);
    world.daemon.refuse_connections(true);
    world.daemon.disconnect();
    world.settle();
    type_into(&mut world, NOTE, ", and by noon");
    drop(world);
    let mut theirs = noted(2, "From the phone");
    theirs.ask.as_mut().unwrap().answers = vec![attn_protocol::AskAnswer {
        key: "q1".into(),
        text: Some("Back soon".into()),
        ..attn_protocol::AskAnswer::default()
    }];
    home.hold(theirs);

    let mut world = launched_on(&home, vec![launch()], data.path());
    open_sheet(&mut world);
    let joined = "From the phone\nBefore Friday, and by noon";
    assert_eq!(field_text(&world, NOTE), joined);
    assert_eq!(field_text(&world, "asks.q.q1.text.field"), "Back soon");
    world.advance(Duration::from_millis(400));
    assert_eq!(note_in(&home).as_deref(), Some(joined));
    assert_eq!(copies(data.path()), 0);
}

#[test]
fn an_ask_answered_elsewhere_leaves_no_copy_on_this_machine() {
    let (home, data) = (Drafts::default(), tempfile::tempdir().unwrap());
    let mut world = launched_on(&home, vec![launch()], data.path());
    open_sheet(&mut world);
    type_into(&mut world, "asks.q.q1.text.field", "Back by noon");
    assert_eq!(copies(data.path()), 1);

    update_asks(&mut world, vec![]);
    assert_eq!(copies(data.path()), 0);
    world.advance(Duration::from_secs(1));
    assert!(saves(&world).is_empty());
}
