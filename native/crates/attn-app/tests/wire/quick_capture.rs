use std::sync::{Arc, Mutex};
use std::time::Duration;

use attn_app::Action;
use attn_app::quick_capture::DEFAULT_SHORTCUT;
use attn_protocol::{
    AttachmentResult, AttachmentResultMessage, CrewMember, DraftsUpdatedMessage,
    InitialStateMessage, Profile, ProfileArrangementChangedMessage, ProfileID, QuickCaptureDraft,
    QuickCaptureListResult, QuickCaptureReadMessage, QuickCaptureRecord, QuickCaptureResult,
    QuickCaptureResultMessage, QuickCaptureUnreadMessage, SettingsUpdatedMessage,
};
use attn_testkit::{Answer, Daemon, Request, Target, World, message, push};
use base64::Engine;
use rune::{ClipboardContent, ClipboardImage};
use serde_json::{Value, json};

use super::drafts::{Drafts, pushed};

const PROFILE: &str = "work";
const OTHER: &str = "home";

fn member(id: &str, name: &str, profile: &str, chief: bool) -> CrewMember {
    CrewMember {
        id: id.into(),
        name: name.into(),
        profile_id: ProfileID::new(profile),
        chief: chief.then_some(true),
        ..CrewMember::default()
    }
}

fn crew() -> Vec<CrewMember> {
    vec![
        member("fern", "Fern", PROFILE, false),
        member("ada", "Ada", PROFILE, true),
        member("otto", "Otto", OTHER, true),
    ]
}

fn state(selected: &str) -> InitialStateMessage {
    InitialStateMessage {
        selected_profile_id: Some(ProfileID::new(selected)),
        profiles: Some(vec![
            Profile {
                id: ProfileID::new(PROFILE),
                name: "Work".into(),
                ..Default::default()
            },
            Profile {
                id: ProfileID::new(OTHER),
                name: "Home".into(),
                ..Default::default()
            },
        ]),
        crew: Some(crew()),
        ..InitialStateMessage::new()
    }
}

/// The daemon's captures: what it kept, and each profile's draft with its files.
#[derive(Default)]
struct Captures {
    records: Vec<QuickCaptureRecord>,
    drafts: Drafts,
}

impl Captures {
    fn draft(&self, profile: &str) -> Option<QuickCaptureDraft> {
        self.drafts.get("quick_capture", profile)?.quick_capture
    }

    fn bytes(&self, file: &str) -> Vec<u8> {
        self.drafts.bytes(file).unwrap_or_default()
    }
}

type Kept = Arc<Mutex<Captures>>;

fn answer(result: QuickCaptureResult) -> Value {
    message(QuickCaptureResultMessage {
        profile_id: ProfileID::new(PROFILE),
        success: true,
        result: Some(result),
        ..QuickCaptureResultMessage::new()
    })
}

fn refusal(code: &str, error: &str) -> Value {
    message(QuickCaptureResultMessage {
        profile_id: ProfileID::new(PROFILE),
        success: false,
        error: Some(error.into()),
        error_code: Some(code.into()),
        ..QuickCaptureResultMessage::new()
    })
}

fn attachment_answer(result: AttachmentResult) -> Value {
    message(AttachmentResultMessage {
        profile_id: ProfileID::new(PROFILE),
        success: true,
        result: Some(result),
        ..AttachmentResultMessage::new()
    })
}

fn attachment_refusal(error: &str) -> Value {
    message(AttachmentResultMessage {
        profile_id: ProfileID::new(PROFILE),
        success: false,
        error: Some(error.into()),
        error_code: Some("internal".into()),
        ..AttachmentResultMessage::new()
    })
}

fn kept_send(kept: &Kept, request: &Request) -> Value {
    let mut kept = kept.lock().unwrap();
    let ids: Vec<String> = request["attachment_ids"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i.as_str().unwrap().to_owned())
        .collect();
    let (id, content) = (&request["capture_id"], &request["content"]);
    if (kept.records.iter()).any(|held| *id == held.id && *content != held.content) {
        return refusal("internal", "already saved with a different payload");
    }
    let attachments = (ids.iter())
        .map(|id| {
            kept.drafts
                .whole(id)
                .expect("a file sent before it arrived")
        })
        .collect();
    let record = QuickCaptureRecord {
        module: None,
        id: request["capture_id"].as_str().unwrap().into(),
        mailbox: serde_json::from_value(request["mailbox"].clone()).unwrap(),
        content: request["content"].as_str().unwrap().into(),
        created_at: format!("2026-11-12T09:{:02}:00Z", kept.records.len()),
        attachments,
        read_at: None,
    };
    kept.records.push(record.clone());
    answer(QuickCaptureResult {
        record: Some(record),
        ..QuickCaptureResult::default()
    })
}

fn kept_get(kept: &Kept, request: &Request) -> Value {
    let kept = kept.lock().unwrap();
    match kept.records.iter().find(|r| r.id == request["capture_id"]) {
        Some(record) => answer(QuickCaptureResult {
            record: Some(record.clone()),
            ..QuickCaptureResult::default()
        }),
        None => refusal("quick_capture_not_found", "quick capture not found"),
    }
}

/// Pages the captures newest first; a cursor is the index the page starts at.
fn kept_list(kept: &Kept, request: &Request) -> Value {
    let kept = kept.lock().unwrap();
    let limit = request["limit"].as_u64().unwrap() as usize;
    let start: usize = request["cursor"].as_str().map_or(0, |c| c.parse().unwrap());
    let newest: Vec<_> = kept.records.iter().rev().cloned().collect();
    let end = (start + limit).min(newest.len());
    answer(QuickCaptureResult {
        list: Some(QuickCaptureListResult {
            items: newest[start..end].to_vec(),
            next_cursor: (end < newest.len()).then(|| end.to_string()),
        }),
        ..QuickCaptureResult::default()
    })
}

fn kept_put(kept: &Kept, request: &Request) -> Vec<Value> {
    let (result, told) = kept.lock().unwrap().drafts.put(request);
    std::iter::once(result)
        .chain(told.into_iter().map(push))
        .collect()
}

fn kept_discard(kept: &Kept, request: &Request) -> Value {
    let file = request["attachment_id"].as_str().unwrap();
    kept.lock().unwrap().drafts.discard(file);
    attachment_answer(AttachmentResult {
        discarded: Some(true),
        ..AttachmentResult::default()
    })
}

/// A daemon whose profile has a chief, Ada, and a member, Fern, and that keeps captures.
fn home() -> (Daemon, Kept) {
    let kept = Kept::default();
    let daemon = Daemon::scripted().state(state(PROFILE));
    let k = kept.clone();
    daemon.on("quick_capture_send", move |r| kept_send(&k, r));
    let k = kept.clone();
    daemon.on("quick_capture_get", move |r| kept_get(&k, r));
    let k = kept.clone();
    daemon.on("quick_capture_list", move |r| kept_list(&k, r));
    let k = kept.clone();
    daemon.on("attachment_put", move |r| kept_put(&k, r));
    let k = kept.clone();
    daemon.on_file_open(move |at| {
        let id = at["attachment"]["id"].as_str().unwrap_or_default();
        (k.lock().unwrap().drafts.bytes(id)).ok_or_else(|| "no such file".to_owned())
    });
    let k = kept.clone();
    daemon.on("attachment_discard", move |r| kept_discard(&k, r));
    kept.lock().unwrap().drafts.keep(&daemon);
    (daemon, kept)
}

fn open(world: &mut World) {
    world.gesture(|d| {
        d.update(|state, tx| {
            attn_app::dispatch(state, Action::OpenQuickCapture, tx);
        });
    });
}

fn press(world: &mut World, chord: &str) {
    world.capture_gesture(|d| d.press(chord));
}

fn type_text(world: &mut World, text: &str) {
    world.capture_gesture(|d| d.type_text(text));
}

fn message_text(world: &World) -> String {
    world
        .capture_screen()
        .get(Target::key("capture.message"))
        .value
        .unwrap_or_default()
}

fn to(world: &World) -> String {
    world
        .capture_screen()
        .get(Target::key("capture.to"))
        .name
        .unwrap_or_default()
}

fn shows(world: &World, text: &str) -> bool {
    world.capture_screen().to_string().contains(text)
}

fn alert(world: &World) -> Option<String> {
    world
        .capture_screen()
        .find(Target::role("alert"))
        .and_then(|n| n.name)
}

fn folder(world: &World, profile: &str) -> std::path::PathBuf {
    let drafts = world.data_dir().join("drafts");
    drafts.join(profile).join("quick_capture").join(profile)
}

/// What this machine has of a draft that the daemon has not confirmed.
fn on_disk(world: &World, profile: &str) -> Option<Value> {
    let bytes = std::fs::read(folder(world, profile).join("draft.json")).ok()?;
    Some(serde_json::from_slice(&bytes).unwrap())
}

fn text_on_disk(world: &World, profile: &str) -> Option<String> {
    Some(
        on_disk(world, profile)?["draft"]["text"]
            .as_str()?
            .to_owned(),
    )
}

/// Whether the disk says a send has no answer yet.
fn unconfirmed(world: &World) -> bool {
    on_disk(world, PROFILE).is_some_and(|copy| copy.get("waiting").is_some())
}

fn rest(world: &mut World) {
    world.advance(Duration::from_secs(6));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn opens_over_the_app_with_the_message_field_and_escape_or_cmd_w_hides_it_keeping_the_draft() {
    let (daemon, _) = home();
    let mut world = World::start(daemon);
    assert!(!world.capture_shown());

    open(&mut world);
    assert!(world.capture_shown());
    type_text(&mut world, "Check the drive notes.");
    assert_eq!(message_text(&world), "Check the drive notes.");
    assert_eq!(to(&world), "Send to");
    assert!(shows(&world, "To: Ada"));

    press(&mut world, "escape");
    assert!(!world.capture_shown());
    assert_eq!(
        text_on_disk(&world, PROFILE).as_deref(),
        Some("Check the drive notes.")
    );

    open(&mut world);
    assert!(world.capture_shown());
    assert_eq!(message_text(&world), "Check the drive notes.");

    type_text(&mut world, " Half a thought");
    press(&mut world, "mod+w");
    assert!(!world.capture_shown());
    assert_eq!(
        text_on_disk(&world, PROFILE).as_deref(),
        Some("Check the drive notes. Half a thought")
    );
    open(&mut world);
    assert_eq!(
        message_text(&world),
        "Check the drive notes. Half a thought"
    );
    rest(&mut world);
}

#[test]
fn sends_once_to_the_member_picked_and_clears_only_after_the_daemon_kept_it() {
    let (daemon, kept) = home();
    let mut world = World::start(daemon);
    open(&mut world);
    type_text(&mut world, "Check the drive notes.");
    press(&mut world, "mod+2");
    assert!(shows(&world, "To: Fern"));

    press(&mut world, "enter");
    let sent = world.daemon.sent_of("quick_capture_send");
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["content"], "Check the drive notes.");
    assert_eq!(sent[0]["profile_id"], PROFILE);
    assert_eq!(
        sent[0]["mailbox"],
        json!({"kind": "crew_member", "member_id": "fern"})
    );
    assert_eq!(kept.lock().unwrap().records.len(), 1);
    assert!(!world.capture_shown(), "a send hides the panel");

    open(&mut world);
    assert_eq!(message_text(&world), "");
    assert!(
        shows(&world, "To: Ada"),
        "a send resets the mailbox to the chief"
    );
    assert!(shows(&world, "Saved for Fern"));
    rest(&mut world);
    assert!(kept.lock().unwrap().draft(PROFILE).is_none());
    assert!(!folder(&world, PROFILE).exists());
    send(&mut world, "Another one");
    let sent = world.daemon.sent_of("quick_capture_send");
    assert_ne!(sent[1]["capture_id"], sent[0]["capture_id"]);
}

#[test]
fn the_mailbox_list_opens_with_cmd_k_or_the_send_to_button_and_picks_with_the_arrows() {
    let (daemon, _) = home();
    let mut world = World::start(daemon);
    open(&mut world);
    let expanded = |world: &World| {
        world
            .capture_screen()
            .get(Target::key("capture.to"))
            .is("expanded")
    };
    assert!(!expanded(&world));
    press(&mut world, "mod+k");
    let options: Vec<_> = world
        .capture_screen()
        .all(Target::role("list-box-option"))
        .into_iter()
        .map(|o| o.name.unwrap_or_default())
        .collect();
    assert_eq!(
        options,
        ["Ada", "Fern"],
        "the chief first, then the profile's members"
    );
    press(&mut world, "down");
    assert_eq!(
        world
            .capture_screen()
            .active_option()
            .and_then(|o| o.name)
            .as_deref(),
        Some("Fern"),
        "the message field names the mailbox Enter picks"
    );
    press(&mut world, "enter");
    assert!(
        world
            .capture_screen()
            .find(Target::role("list-box"))
            .is_none()
    );
    assert!(shows(&world, "To: Fern"));

    world.capture_gesture(|d| d.click(Target::key("capture.to")));
    assert!(expanded(&world));
    press(&mut world, "escape");
    assert!(
        world.capture_shown(),
        "Escape closes the list before the panel"
    );
    assert!(
        world
            .capture_screen()
            .find(Target::role("list-box"))
            .is_none()
    );
    assert!(!expanded(&world));
    rest(&mut world);
}

#[test]
fn a_disconnected_send_stays_editable_without_marking_it_uncertain() {
    let (daemon, _) = home();
    let mut world = World::start(daemon);
    open(&mut world);
    type_text(&mut world, "offline");
    world.daemon.refuse_connections(true);
    world.daemon.disconnect();
    world.settle();
    press(&mut world, "enter");
    assert_eq!(
        alert(&world).as_deref(),
        Some("Quick Capture is not connected. Your draft is retained.")
    );
    assert!(world.daemon.sent_of("quick_capture_send").is_empty());
    type_text(&mut world, " still");
    assert_eq!(message_text(&world), "offline still");
    press(&mut world, "escape");
    assert_eq!(
        text_on_disk(&world, PROFILE).as_deref(),
        Some("offline still")
    );
    assert!(!unconfirmed(&world));
}

#[test]
fn every_word_is_on_disk_at_once_and_leaves_it_when_the_daemon_has_the_draft() {
    let (daemon, kept) = home();
    let mut world = World::start(daemon);
    open(&mut world);
    type_text(&mut world, "a");
    assert_eq!(text_on_disk(&world, PROFILE).as_deref(), Some("a"));
    type_text(&mut world, "b");
    assert_eq!(text_on_disk(&world, PROFILE).as_deref(), Some("ab"));
    assert!(kept.lock().unwrap().draft(PROFILE).is_none());

    rest(&mut world);
    assert_eq!(kept.lock().unwrap().draft(PROFILE).unwrap().text, "ab");
    assert!(!folder(&world, PROFILE).exists());
}

#[test]
fn words_the_disk_did_not_take_go_there_once_it_does() {
    let (daemon, _) = home();
    let mut world = World::start(daemon);
    let drafts = world.data_dir().join("drafts");
    std::fs::write(&drafts, b"in the way").unwrap();
    open(&mut world);
    world.daemon.refuse_connections(true);
    world.daemon.disconnect();
    world.settle();
    type_text(&mut world, "Written on a full disk");
    assert_eq!(text_on_disk(&world, PROFILE), None);

    std::fs::remove_file(&drafts).unwrap();
    press(&mut world, "escape");
    let kept = text_on_disk(&world, PROFILE);
    assert_eq!(kept.as_deref(), Some("Written on a full disk"));
}

#[test]
fn a_capture_written_offline_joins_the_one_another_device_saved_meanwhile() {
    let (daemon, kept) = home();
    let home = kept.lock().unwrap().drafts.clone();
    let mut world = World::start(daemon);
    let notes = world.data_dir().with_file_name("notes.txt");
    std::fs::write(&notes, b"notes").unwrap();
    open(&mut world);
    world.daemon.refuse_connections(true);
    world.daemon.disconnect();
    world.settle();
    type_text(&mut world, "Written on the train");
    drop_file(&mut world, &notes);

    let theirs = QuickCaptureDraft {
        capture_id: "7d1c3a4e-0000-4000-8000-00000000c0de".into(),
        text: "From the other Mac".into(),
        member_id: Some("fern".into()),
        attachments: Some(vec![IMAGE.into()]),
    };
    home.hold(attn_protocol::Draft {
        quick_capture: Some(theirs.clone()),
        files: Some(vec![attn_protocol::DraftFile {
            attachment: attn_protocol::Attachment {
                id: IMAGE.into(),
                name: "shot.png".into(),
                media_type: "image/png".into(),
                bytes: png().len() as i64,
            },
            ready: true,
        }]),
        ..super::drafts::draft("quick_capture", PROFILE, 4)
    });
    home.restore(IMAGE, png());
    world.daemon.answer_hello_with(InitialStateMessage {
        drafts: Some(home.all()),
        ..state(PROFILE)
    });
    world.daemon.refuse_connections(false);
    world.advance(Duration::from_secs(30));
    let both = "From the other Mac\nWritten on the train";
    assert_eq!(message_text(&world), both);
    assert!(shows(&world, "To: Fern"));
    assert!(shows_file(&world, "shot.png") && shows_file(&world, "notes.txt"));

    press(&mut world, "enter");
    let sent = &world.daemon.sent_of("quick_capture_send")[0];
    assert_eq!(sent["capture_id"], theirs.capture_id);
    assert_eq!(sent["content"], both);
    assert_eq!(sent["attachment_ids"].as_array().unwrap().len(), 2);
}

#[test]
fn a_draft_and_its_mailbox_survive_a_restart_before_and_after_the_daemon_has_them() {
    for pause in [Duration::ZERO, Duration::from_secs(1)] {
        let (daemon, _) = home();
        let mut world = World::start(daemon);
        open(&mut world);
        type_text(&mut world, "Draft for later");
        press(&mut world, "mod+2");
        world.advance(pause);

        world.restart_capture();
        open(&mut world);
        assert_eq!(message_text(&world), "Draft for later");
        assert!(shows(&world, "To: Fern"));
        rest(&mut world);
    }
}

#[test]
fn a_draft_with_files_written_without_a_connection_survives_a_restart_and_goes_up_after() {
    let (daemon, kept) = home();
    let mut world = World::start(daemon);
    let notes = world.data_dir().with_file_name("notes.txt");
    std::fs::write(&notes, b"notes").unwrap();
    open(&mut world);
    world.daemon.refuse_connections(true);
    world.daemon.disconnect();
    world.settle();
    type_text(&mut world, "Written on the train");
    paste_image(&mut world);
    drop_file(&mut world, &notes);

    world.restart_capture();
    open(&mut world);
    assert_eq!(message_text(&world), "Written on the train");
    assert!(shows_file(&world, "Pasted screenshot.png"));
    assert!(shows_file(&world, "notes.txt"));
    assert_eq!(alert(&world), None);
    assert!(world.daemon.sent_of("attachment_put").is_empty());

    world.daemon.refuse_connections(false);
    world.advance(Duration::from_secs(30));
    rest(&mut world);
    let draft = kept.lock().unwrap().draft(PROFILE).unwrap();
    assert_eq!(draft.text, "Written on the train");
    let files = draft.attachments.unwrap();
    assert_eq!(kept.lock().unwrap().bytes(&files[0]), png());
    assert_eq!(kept.lock().unwrap().bytes(&files[1]), b"notes");
    assert!(!folder(&world, PROFILE).exists());

    press(&mut world, "enter");
    let sent = &world.daemon.sent_of("quick_capture_send")[0];
    assert_eq!(sent["attachment_ids"], json!(files));
    rest(&mut world);
}

#[test]
fn another_windows_edit_shows_in_the_panel_and_its_picture_comes_from_the_home() {
    let (daemon, kept) = home();
    let mut world = World::start(daemon);
    open(&mut world);
    paste_image(&mut world);
    type_text(&mut world, "Mine");
    rest(&mut world);

    world.restart_capture();
    open(&mut world);
    assert!(
        world
            .capture_screen()
            .find(Target::role("image").name("Pasted screenshot.png"))
            .is_some()
    );
    let drafts = kept.lock().unwrap().drafts.clone();
    let mut draft = drafts.get("quick_capture", PROFILE).unwrap();
    draft.generation += 1;
    draft.quick_capture.as_mut().unwrap().text = "Written elsewhere".into();
    drafts.hold(draft.clone());
    world.daemon.emit(pushed(draft));
    world.settle();
    assert_eq!(message_text(&world), "Written elsewhere");
    assert!(shows_file(&world, "Pasted screenshot.png"));
    rest(&mut world);
}

#[test]
fn resolves_a_lost_acknowledgment_by_id_and_never_submits_a_duplicate() {
    let (daemon, kept) = home();
    let k = kept.clone();
    daemon.answer_in_turn("quick_capture_send", [Answer::Hold]);
    let mut world = World::start(daemon);
    open(&mut world);
    type_text(&mut world, "Sent once");
    press(&mut world, "enter");
    let held = world.daemon.sent_of("quick_capture_send");
    assert_eq!(held.len(), 1);
    assert!(shows(&world, "Saving…"));
    assert!(unconfirmed(&world));
    kept_send(&k, &held[0]);

    world.reconnect();
    assert_eq!(world.daemon.sent_of("quick_capture_get").len(), 1);
    assert_eq!(world.daemon.sent_of("quick_capture_send").len(), 1);
    assert_eq!(message_text(&world), "");
    assert!(shows(&world, "Saved for Ada"));
    rest(&mut world);
}

#[test]
fn words_written_offline_since_another_machine_sent_the_capture_stay_to_be_sent_on_their_own() {
    let (daemon, kept) = home();
    let mut world = World::start(daemon);
    open(&mut world);
    type_text(&mut world, "Shared");
    rest(&mut world);
    let home = kept.lock().unwrap().drafts.clone();
    let mut emptied = home.get("quick_capture", PROFILE).unwrap();
    let sent = emptied.quick_capture.take().unwrap();
    emptied.generation += 1;

    world.daemon.refuse_connections(true);
    world.daemon.disconnect();
    world.settle();
    type_text(&mut world, ", and more");
    kept.lock().unwrap().records.push(QuickCaptureRecord {
        id: sent.capture_id.clone(),
        content: sent.text,
        ..QuickCaptureRecord::default()
    });
    home.hold(emptied);
    world.daemon.answer_hello_with(InitialStateMessage {
        drafts: Some(home.all()),
        ..state(PROFILE)
    });
    world.daemon.refuse_connections(false);
    world.advance(Duration::from_secs(30));
    press(&mut world, "enter");
    assert_eq!(message_text(&world), "Shared, and more");
    assert!(alert(&world).is_some_and(|said| said.contains("sent from another machine")));

    press(&mut world, "enter");
    let kept = kept.lock().unwrap();
    let last = kept.records.last().unwrap();
    assert_eq!(last.content, "Shared, and more");
    assert_ne!(last.id, sent.capture_id);
}

#[test]
fn a_send_the_daemon_never_kept_is_the_persons_to_send_again() {
    let (daemon, _) = home();
    daemon.answer_in_turn("quick_capture_send", [Answer::Hold]);
    let mut world = World::start(daemon);
    open(&mut world);
    type_text(&mut world, "Lost");
    press(&mut world, "enter");
    world.reconnect();
    assert_eq!(
        alert(&world).as_deref(),
        Some("Not yet saved. You can edit or send this draft again.")
    );
    assert_eq!(message_text(&world), "Lost");
    assert!(!unconfirmed(&world));
    rest(&mut world);
}

#[test]
fn a_send_a_quit_cut_short_is_checked_at_the_next_launch_before_it_can_go_twice() {
    let (daemon, kept) = home();
    daemon.answer_in_turn("quick_capture_send", [Answer::Hold]);
    let mut world = World::start(daemon);
    send(&mut world, "Sent once");
    kept_send(&kept, &world.daemon.sent_of("quick_capture_send")[0]);

    world.restart_capture();
    open(&mut world);
    assert_eq!(message_text(&world), "");
    assert_eq!(world.daemon.sent_of("quick_capture_send").len(), 1);
    rest(&mut world);
    assert!(!folder(&world, PROFILE).exists());
}

/// A 4 by 3 pixel PNG.
fn png() -> Vec<u8> {
    const PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAQAAAADCAYAAAC09K7GAAAAEklEQVR4nGP4z8DwHxkzEBQAAGHtF+mRbBMEAAAAAElFTkSuQmCC";
    base64::engine::general_purpose::STANDARD
        .decode(PNG)
        .unwrap()
}

fn paste_image(world: &mut World) {
    let image = ClipboardImage::from_png(png()).unwrap();
    world.capture_gesture(|d| {
        d.runtime
            .paste_content(ClipboardContent::new("").with_image(image));
    });
}

fn drop_file(world: &mut World, path: &std::path::Path) {
    let path = path.to_owned();
    world.capture_gesture(|d| d.runtime.drop_files(vec![path], Some((200.0, 200.0))));
}

fn shows_file(world: &World, name: &str) -> bool {
    let file = Target::role("list-item").name(name);
    world.capture_screen().find(file).is_some()
}

#[test]
fn a_pasted_screenshot_is_on_disk_until_the_daemon_has_it_and_a_send_waits_for_it() {
    let (daemon, kept) = home();
    let holding = held_puts(&daemon, &kept);
    let mut world = World::start(daemon);
    open(&mut world);
    paste_image(&mut world);
    let put = world.daemon.sent_of("attachment_put")[0].clone();
    let id = put["attachment_id"].as_str().unwrap().to_owned();
    let bytes = folder(&world, PROFILE).join(format!("{id}.file"));
    assert_eq!(std::fs::read(&bytes).unwrap(), png());

    press(&mut world, "enter");
    assert!(shows(&world, "Saving…"));
    assert!(world.daemon.sent_of("quick_capture_send").is_empty());

    holding.store(false, std::sync::atomic::Ordering::Relaxed);
    answer_put(&mut world, &kept, &put);
    let sent = world.daemon.sent_of("quick_capture_send");
    assert_eq!(sent[0]["attachment_ids"], json!([id]));
    assert_eq!(sent[0]["content"], "");
    assert_eq!(world.daemon.sent_of("attachment_put").len(), 1);
    rest(&mut world);
    assert!(!bytes.exists(), "a kept send forgets the draft's files");
}

/// Answers an upload the script held.
fn answer_put(world: &mut World, kept: &Kept, put: &Request) {
    let (result, told) = kept.lock().unwrap().drafts.put(put);
    world.daemon.reply_to(put, result);
    told.into_iter().for_each(|told| world.daemon.emit(told));
    world.settle();
}

#[test]
fn reconciles_a_ready_file_after_a_restart_and_sends_without_uploading_it_again() {
    let (daemon, kept) = home();
    let mut world = World::start(daemon);
    open(&mut world);
    paste_image(&mut world);
    assert_eq!(world.daemon.sent_of("attachment_put").len(), 1);
    rest(&mut world);

    world.restart_capture();
    open(&mut world);
    assert!(
        world
            .capture_screen()
            .find(Target::role("list-item").name("Pasted screenshot.png"))
            .is_some()
    );
    press(&mut world, "enter");
    assert_eq!(
        world.daemon.sent_of("attachment_put").len(),
        1,
        "the daemon said it holds the file"
    );
    assert_eq!(kept.lock().unwrap().records[0].attachments.len(), 1);
    rest(&mut world);
}

#[test]
fn recent_draws_a_sent_picture_and_retries_one_the_home_could_not_open() {
    let (daemon, kept) = home();
    let mut world = World::start(daemon);
    open(&mut world);
    paste_image(&mut world);
    press(&mut world, "enter");
    let file = kept.lock().unwrap().records[0].attachments[0].id.clone();
    kept.lock().unwrap().drafts.discard(&file);
    let drawn = |world: &World| {
        world
            .capture_screen()
            .find(Target::role("image").name("Pasted screenshot.png"))
            .is_some()
    };

    open(&mut world);
    world.capture_gesture(|d| d.click(Target::role("button").name("Recent messages")));
    assert_eq!(alert(&world).as_deref(), Some("no such file"));
    assert!(!drawn(&world));

    kept.lock().unwrap().drafts.restore(&file, png());
    world.capture_gesture(|d| d.click(Target::role("button").name("Retry Pasted screenshot.png")));
    assert_eq!(alert(&world), None);
    assert!(drawn(&world));
    rest(&mut world);
}

fn send(world: &mut World, text: &str) {
    open(world);
    type_text(world, text);
    press(world, "enter");
}

#[test]
fn recent_shows_sent_and_read_history_and_follows_read_receipts() {
    let (daemon, _) = home();
    let mut world = World::start(daemon);
    send(&mut world, "first");
    send(&mut world, "second");
    let first = world.daemon.sent_of("quick_capture_send")[0]["capture_id"]
        .as_str()
        .unwrap()
        .to_owned();
    open(&mut world);
    world.capture_gesture(|d| d.click(Target::role("button").name("Recent messages")));
    let rows = world.capture_screen().all(Target::role("list-item"));
    let texts: Vec<_> = rows.iter().map(|r| r.name.clone().unwrap()).collect();
    assert_eq!(texts, ["to Ada", "to Ada"]);
    assert!(shows(&world, "first"));
    assert!(shows(&world, "second"));
    let status = |world: &World| {
        world
            .capture_screen()
            .get(Target::key(format!("capture.history.item.{first}")))
            .value
            .unwrap()
    };
    assert!(status(&world).starts_with("Sent "));

    world.daemon.emit(message(QuickCaptureReadMessage {
        profile_id: ProfileID::new(PROFILE),
        capture_id: first.clone(),
        read_at: "2026-11-12T09:30:00Z".into(),
        ..QuickCaptureReadMessage::new()
    }));
    world.settle();
    assert!(status(&world).starts_with("Read "));
    world.daemon.emit(message(QuickCaptureUnreadMessage {
        profile_id: ProfileID::new(PROFILE),
        capture_id: first.clone(),
        ..QuickCaptureUnreadMessage::new()
    }));
    world.settle();
    assert!(status(&world).starts_with("Sent "));

    press(&mut world, "escape");
    assert!(
        world.capture_shown(),
        "Escape leaves the history before the panel"
    );
    assert!(
        world
            .capture_screen()
            .find(Target::key("capture.history"))
            .is_none()
    );
    rest(&mut world);
}

#[test]
fn each_profile_keeps_its_own_draft_and_roster() {
    let (daemon, kept) = home();
    let mut world = World::start(daemon);
    open(&mut world);
    type_text(&mut world, "for work");
    switch_to(&mut world, &kept, OTHER);
    assert_eq!(message_text(&world), "");
    assert!(shows(&world, "To: Otto"));
    assert_eq!(text_on_disk(&world, PROFILE).as_deref(), Some("for work"));
    type_text(&mut world, "for home");
    rest(&mut world);
    assert_eq!(kept.lock().unwrap().draft(OTHER).unwrap().text, "for home");
    assert!(kept.lock().unwrap().draft(PROFILE).is_none());

    switch_to(&mut world, &kept, PROFILE);
    assert_eq!(message_text(&world), "for work");
    switch_to(&mut world, &kept, OTHER);
    assert_eq!(message_text(&world), "for home");
    rest(&mut world);
}

/// The home turns the app to another profile, and sends the drafts of that one.
fn switch_to(world: &mut World, kept: &Kept, id: &str) {
    let name = if id == PROFILE { "Work" } else { "Home" };
    world.daemon.emit(message(ProfileArrangementChangedMessage {
        profile: Profile {
            id: ProfileID::new(id),
            name: name.into(),
            ..Default::default()
        },
        ..ProfileArrangementChangedMessage::new()
    }));
    let mut drafts = kept.lock().unwrap().drafts.all();
    drafts.retain(|draft| draft.owner.id == id);
    world.daemon.emit(message(DraftsUpdatedMessage {
        profile_id: ProfileID::new(id),
        drafts,
        ..DraftsUpdatedMessage::new()
    }));
    world.settle();
}

#[test]
fn undo_in_one_profile_brings_back_nothing_written_in_another() {
    let (daemon, kept) = home();
    let mut world = World::start(daemon);
    open(&mut world);
    type_text(&mut world, "for work");
    press(&mut world, "mod+a");
    press(&mut world, "backspace");
    switch_to(&mut world, &kept, OTHER);
    press(&mut world, "mod+z");
    assert_eq!(message_text(&world), "");

    switch_to(&mut world, &kept, PROFILE);
    type_text(&mut world, "again");
    press(&mut world, "mod+z");
    assert_eq!(message_text(&world), "");
    rest(&mut world);
}

#[test]
fn a_late_acceptance_leaves_another_profiles_draft_and_settles_on_return() {
    let (daemon, kept) = home();
    daemon.answer_in_turn("quick_capture_send", [Answer::Hold]);
    let mut world = World::start(daemon);
    open(&mut world);
    type_text(&mut world, "A request");
    press(&mut world, "enter");
    let held = world.daemon.sent_of("quick_capture_send")[0].clone();

    switch_to(&mut world, &kept, OTHER);
    type_text(&mut world, "B draft");
    let accepted = kept_send(&kept, &held);
    world.daemon.reply_to(&held, accepted);
    world.settle();
    assert!(
        world.capture_shown(),
        "an answer for another profile hides nothing"
    );
    assert_eq!(message_text(&world), "B draft");
    assert_eq!(text_on_disk(&world, PROFILE).as_deref(), Some("A request"));
    assert!(unconfirmed(&world));

    switch_to(&mut world, &kept, PROFILE);
    let checked = world.daemon.sent_of("quick_capture_get");
    assert_eq!(checked.len(), 1);
    assert_eq!(checked[0]["capture_id"], held["capture_id"]);
    assert_eq!(checked[0]["profile_id"], PROFILE);
    assert_eq!(message_text(&world), "");
    assert_eq!(text_on_disk(&world, OTHER).as_deref(), Some("B draft"));
    assert_eq!(world.daemon.sent_of("quick_capture_send").len(), 1);
    assert!(world.capture_shown());
    rest(&mut world);
}

#[test]
fn a_file_uploading_when_the_profile_changes_stays_with_its_draft_and_finishes_on_return() {
    let (daemon, kept) = home();
    let holding = std::sync::atomic::AtomicBool::new(true);
    let k = kept.clone();
    daemon.on("attachment_put", move |r| {
        if holding.swap(false, std::sync::atomic::Ordering::Relaxed) {
            vec![]
        } else {
            kept_put(&k, r)
        }
    });
    let mut world = World::start(daemon);
    let dropped = world.data_dir().with_file_name("a.pdf");
    let bytes: Vec<u8> = (0..600_000u32).map(|i| i as u8).collect();
    std::fs::write(&dropped, &bytes).unwrap();
    open(&mut world);
    type_text(&mut world, "A retained draft");
    world.capture_gesture(|d| {
        d.runtime
            .drop_files(vec![dropped.clone()], Some((200.0, 200.0)))
    });
    let first = world.daemon.sent_of("attachment_put")[0].clone();
    assert_eq!(
        (first["profile_id"].as_str(), first["offset"].as_u64()),
        (Some(PROFILE), Some(0))
    );

    switch_to(&mut world, &kept, OTHER);
    assert_eq!(message_text(&world), "");
    assert!(
        world
            .capture_screen()
            .find(Target::role("list-item").name("a.pdf"))
            .is_none()
    );
    type_text(&mut world, "B retained draft");
    answer_put(&mut world, &kept, &first);
    assert_eq!(world.daemon.sent_of("attachment_put").len(), 1);
    assert_eq!(message_text(&world), "B retained draft");
    assert_eq!(
        text_on_disk(&world, PROFILE).as_deref(),
        Some("A retained draft")
    );

    switch_to(&mut world, &kept, PROFILE);
    assert_eq!(message_text(&world), "A retained draft");
    let puts = world.daemon.sent_of("attachment_put");
    let last = puts.last().unwrap();
    assert_eq!(
        (last["offset"].as_u64(), last["final"].as_bool()),
        (Some(524_288), Some(true)),
        "the upload goes on from what the daemon has"
    );
    let held = kept
        .lock()
        .unwrap()
        .bytes(first["attachment_id"].as_str().unwrap());
    assert!(held == bytes, "the daemon holds the file's bytes");
    assert!(world.daemon.sent_of("quick_capture_send").is_empty());
    rest(&mut world);
}

/// Leaves a draft on disk as an earlier run of the panel did, and relaunches the panel on it.
fn relaunch_with(world: &mut World, text: &str, files: &[(&str, &str, &[u8])]) -> String {
    let id = leave_draft(world, text, files);
    world.restart_capture();
    open(world);
    id
}

/// Leaves a draft on disk as an earlier run of the panel did.
fn leave_draft(world: &World, text: &str, files: &[(&str, &str, &[u8])]) -> String {
    let id = "7d1c3a4e-0000-4000-8000-00000000c0de".to_owned();
    let mut sources = serde_json::Map::new();
    for (file, name, bytes) in files {
        let from = world.data_dir().with_file_name(name);
        std::fs::write(&from, bytes).unwrap();
        sources.insert((*file).to_owned(), json!(from));
    }
    let ids: Vec<&str> = files.iter().map(|(file, _, _)| *file).collect();
    let copy = json!({
        "base": 0,
        "draft": {"capture_id": id, "text": text, "attachments": ids},
        "sources": sources,
    });
    let folder = folder(world, PROFILE);
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("draft.json"), copy.to_string()).unwrap();
    id
}

/// Leaves a draft as an earlier build kept it, and answers its id and folder.
fn leave_earlier_draft(world: &World, uncertain: bool) -> (String, std::path::PathBuf) {
    let earlier = world.data_dir().join("quick-capture-drafts").join(PROFILE);
    let files = earlier.join("capture-draft-files");
    std::fs::create_dir_all(&files).unwrap();
    std::fs::write(files.join(format!("{IMAGE}.file")), png()).unwrap();
    let id = "7d1c3a4e-0000-4000-8000-00000000c0de".to_owned();
    let stored = json!({
        "id": id,
        "text": "From the build before",
        "mailbox": "fern",
        "files": [{"id": IMAGE, "name": "shot.png"}],
        "uncertain": uncertain,
    });
    std::fs::write(earlier.join("quick-capture-draft.json"), stored.to_string()).unwrap();
    (id, earlier)
}

#[test]
fn a_draft_an_earlier_build_kept_is_brought_over_once_with_its_files() {
    let (daemon, kept) = home();
    let mut world = World::start(daemon);
    let (id, earlier) = leave_earlier_draft(&world, false);

    world.restart_capture();
    open(&mut world);
    assert_eq!(message_text(&world), "From the build before");
    assert!(shows(&world, "To: Fern"));
    assert!(shows_file(&world, "shot.png"));
    assert!(!earlier.exists());
    rest(&mut world);
    let draft = kept.lock().unwrap().draft(PROFILE).unwrap();
    assert_eq!(
        (draft.capture_id.as_str(), draft.member_id.as_deref()),
        (id.as_str(), Some("fern"))
    );
    assert_eq!(kept.lock().unwrap().bytes(IMAGE), png());
    assert!(!folder(&world, PROFILE).exists());
}

#[test]
fn a_send_an_earlier_build_left_unanswered_is_checked_and_does_not_go_twice() {
    let (daemon, kept) = home();
    let mut world = World::start(daemon);
    let (id, earlier) = leave_earlier_draft(&world, true);
    kept.lock().unwrap().records.push(QuickCaptureRecord {
        id,
        content: "From the build before".into(),
        attachments: vec![attn_protocol::Attachment {
            id: IMAGE.into(),
            ..Default::default()
        }],
        ..QuickCaptureRecord::default()
    });

    world.restart_capture();
    open(&mut world);
    assert_eq!(message_text(&world), "");
    assert!(!shows_file(&world, "shot.png"));
    assert!(!earlier.exists());
    assert!(world.daemon.sent_of("quick_capture_send").is_empty());
    rest(&mut world);
    assert!(!folder(&world, PROFILE).exists());
}

const IMAGE: &str = "a3e1f0c2-1111-4111-8111-0000000000aa";
const SECOND: &str = "a3e1f0c2-2222-4222-8222-0000000000bb";

fn held_puts(daemon: &Daemon, kept: &Kept) -> Arc<std::sync::atomic::AtomicBool> {
    let holding = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let (h, k) = (holding.clone(), kept.clone());
    daemon.on("attachment_put", move |r| {
        if h.load(std::sync::atomic::Ordering::Relaxed) {
            vec![]
        } else {
            kept_put(&k, r)
        }
    });
    holding
}

#[test]
fn pasted_text_goes_into_the_message_and_a_copied_web_image_attaches_leaving_the_message_alone() {
    let (daemon, kept) = home();
    let mut world = World::start(daemon);
    open(&mut world);
    type_text(&mut world, "Existing message");
    for (content, message) in [
        (
            ClipboardContent::new(" and more"),
            "Existing message and more",
        ),
        (
            ClipboardContent::new(" and more").with_html("<b> and more</b>"),
            "Existing message and more and more",
        ),
    ] {
        world.capture_gesture(|d| d.runtime.paste_content(content));
        assert_eq!(message_text(&world), message);
    }
    assert!(
        world
            .capture_screen()
            .find(Target::key("capture.files"))
            .is_none()
    );
    assert!(world.daemon.sent_of("attachment_put").is_empty());

    let image = ClipboardImage::from_png(png()).unwrap();
    world.capture_gesture(|d| {
        d.runtime.paste_content(
            ClipboardContent::new("https://example.invalid/copied.png")
                .with_html("<img src=\"https://example.invalid/copied.png\">")
                .with_image(image),
        );
    });
    assert_eq!(message_text(&world), "Existing message and more and more");
    let put = &world.daemon.sent_of("attachment_put")[0];
    assert_eq!(put["name"], "Pasted screenshot.png");
    assert_eq!(
        (kept.lock().unwrap()).bytes(put["attachment_id"].as_str().unwrap()),
        png()
    );
    rest(&mut world);
}

#[test]
fn a_pasted_pdf_attaches_and_sends_with_its_bytes() {
    let (daemon, kept) = home();
    let mut world = World::start(daemon);
    let pdf = world.data_dir().with_file_name("notes.pdf");
    std::fs::write(&pdf, b"%PDF-1.4\nQuick Capture PDF fixture\n%%EOF\n").unwrap();
    open(&mut world);
    world.capture_gesture(|d| {
        d.runtime
            .paste_content(ClipboardContent::new("").with_files([pdf.clone()]))
    });
    assert!(
        world
            .capture_screen()
            .find(Target::role("list-item").name("notes.pdf"))
            .is_some()
    );
    press(&mut world, "enter");
    let sent = &world.daemon.sent_of("quick_capture_send")[0];
    let id = sent["attachment_ids"][0].as_str().unwrap().to_owned();
    assert_eq!(
        kept.lock().unwrap().bytes(&id),
        std::fs::read(&pdf).unwrap()
    );
    rest(&mut world);
}

#[test]
fn enter_on_an_empty_draft_sends_nothing_and_while_composing_stays_with_the_input_method() {
    let (daemon, _) = home();
    let mut world = World::start(daemon);
    open(&mut world);
    press(&mut world, "enter");
    assert!(world.daemon.sent_of("quick_capture_send").is_empty());
    world.capture_gesture(|d| {
        d.runtime
            .ime(rune::Ime::Preedit("にほん".into(), None, Vec::new()))
    });
    press(&mut world, "enter");
    world.capture_gesture(|d| d.runtime.ime(rune::Ime::Commit("日本語".into())));
    press(&mut world, "shift+enter");
    assert_eq!(message_text(&world), "日本語\n");
    assert!(world.daemon.sent_of("quick_capture_send").is_empty());
    rest(&mut world);
}

#[test]
fn a_failed_upload_keeps_the_restored_image_and_sends_nothing() {
    let (daemon, kept) = home();
    daemon.on("attachment_put", |_| {
        attachment_refusal("Upload storage unavailable")
    });
    let mut world = World::start(daemon);
    let capture = relaunch_with(&mut world, "", &[(IMAGE, "screenshot.png", &png())]);
    press(&mut world, "enter");
    let put = &world.daemon.sent_of("attachment_put")[0];
    assert_eq!(
        (put["owner"]["kind"].as_str(), put["owner"]["id"].as_str()),
        (Some("quick_capture"), Some(capture.as_str()))
    );
    assert_eq!(put["final"], true);
    assert!(world.daemon.sent_of("quick_capture_send").is_empty());
    assert_eq!(
        alert(&world).as_deref(),
        Some("Cannot attach screenshot.png: Upload storage unavailable")
    );
    assert!(
        world
            .capture_screen()
            .find(Target::role("list-item").name("screenshot.png"))
            .is_some()
    );
    assert_eq!(
        world.daemon.sent_of("attachment_put").len(),
        2,
        "Enter sends the file up again"
    );
    rest(&mut world);
    let draft = kept.lock().unwrap().draft(PROFILE).unwrap();
    assert_eq!(draft.attachments, Some(vec![IMAGE.to_owned()]));

    let home = kept.lock().unwrap().drafts.clone();
    home.take_files(&world.daemon);
    world.restart_capture();
    open(&mut world);
    rest(&mut world);
    assert_eq!(kept.lock().unwrap().bytes(IMAGE), png());
    assert!(!folder(&world, PROFILE).exists());
}

#[test]
fn removing_a_file_mid_upload_discards_it_after_the_upload_answers() {
    let (daemon, kept) = home();
    let holding = held_puts(&daemon, &kept);
    let mut world = World::start(daemon);
    relaunch_with(&mut world, "", &[(IMAGE, "remove.png", &png())]);
    let upload = world.daemon.sent_of("attachment_put")[0].clone();
    world.capture_gesture(|d| d.click(Target::role("button").name("Remove remove.png")));
    assert!(world.daemon.sent_of("attachment_discard").is_empty());

    holding.store(false, std::sync::atomic::Ordering::Relaxed);
    answer_put(&mut world, &kept, &upload);
    let discarded = world.daemon.sent_of("attachment_discard");
    assert_eq!(discarded.len(), 1);
    assert_eq!(discarded[0]["attachment_id"].as_str(), Some(IMAGE));
    assert!(!kept.lock().unwrap().drafts.has(IMAGE));
    assert!(world.daemon.sent_of("quick_capture_send").is_empty());
    rest(&mut world);
}

#[test]
fn a_removed_file_does_not_go_with_a_send_while_the_daemon_still_forgets_it() {
    let (daemon, _) = home();
    daemon.answer_in_turn("attachment_discard", [Answer::Hold]);
    let mut world = World::start(daemon);
    let capture = relaunch_with(
        &mut world,
        "Send without this file",
        &[(IMAGE, "removed.png", &png())],
    );
    world.capture_gesture(|d| d.click(Target::role("button").name("Remove removed.png")));
    assert_eq!(world.daemon.sent_of("attachment_discard").len(), 1);
    press(&mut world, "enter");
    let sent = world.daemon.sent_of("quick_capture_send");
    assert_eq!(sent.len(), 1);
    assert_eq!(
        (sent[0]["capture_id"].as_str(), &sent[0]["attachment_ids"]),
        (Some(capture.as_str()), &json!([]))
    );
    rest(&mut world);
}

#[test]
fn edits_and_a_removal_made_while_another_file_uploads_are_kept() {
    let (daemon, kept) = home();
    let holding = held_puts(&daemon, &kept);
    let mut world = World::start(daemon);
    relaunch_with(
        &mut world,
        "Before upload",
        &[
            (IMAGE, "first.pdf", b"%PDF-1.4\n"),
            (SECOND, "second.pdf", b"%PDF-1.4\n"),
        ],
    );
    let puts = world.daemon.sent_of("attachment_put");
    type_text(&mut world, " edited while uploading");
    world.capture_gesture(|d| d.click(Target::role("button").name("Remove first.pdf")));
    holding.store(false, std::sync::atomic::Ordering::Relaxed);
    for put in &puts {
        answer_put(&mut world, &kept, put);
    }
    world.advance(Duration::from_secs(1));
    let draft = kept.lock().unwrap().draft(PROFILE).unwrap();
    assert_eq!(draft.text, "Before upload edited while uploading");
    assert_eq!(draft.attachments, Some(vec![SECOND.to_owned()]));
    assert_eq!(
        world.daemon.sent_of("attachment_discard")[0]["attachment_id"],
        IMAGE
    );
    rest(&mut world);
}

#[test]
fn a_disconnect_mid_upload_keeps_the_files_and_staging_resumes_on_reconnect() {
    let (daemon, kept) = home();
    let holding = held_puts(&daemon, &kept);
    let mut world = World::start(daemon);
    relaunch_with(
        &mut world,
        "",
        &[
            (IMAGE, "first.pdf", b"%PDF-1.4\n"),
            (SECOND, "second.pdf", b"%PDF-1.4\n"),
        ],
    );
    assert_eq!(world.daemon.sent_of("attachment_put").len(), 2);
    world.daemon.disconnect();
    world.settle();
    assert_eq!(alert(&world), None);
    assert!(shows_file(&world, "first.pdf"));

    holding.store(false, std::sync::atomic::Ordering::Relaxed);
    world.advance(Duration::from_secs(30));
    assert_eq!(world.daemon.connections(), 2);
    let puts = world.daemon.sent_of("attachment_put");
    assert_eq!(
        puts.len(),
        4,
        "each file uploads again on the new connection"
    );
    assert!([IMAGE, SECOND].map(|file| kept.lock().unwrap().drafts.has(file)) == [true, true]);
    rest(&mut world);
}

#[test]
fn a_restored_file_of_any_length_arrives_whole() {
    for length in [0, 524_288, 524_293] {
        let (daemon, kept) = home();
        let bytes: Vec<u8> = (0..length).map(|i| i as u8).collect();
        let mut world = World::start(daemon);
        relaunch_with(
            &mut world,
            "Binary attachment",
            &[(IMAGE, "retained.bin", &bytes)],
        );
        press(&mut world, "enter");
        let sent = world.daemon.sent_of("quick_capture_send");
        assert_eq!(sent[0]["attachment_ids"], json!([IMAGE]));
        let held = kept.lock().unwrap().bytes(IMAGE);
        assert!(held == bytes, "length {length}: {} arrived", held.len());
        rest(&mut world);
    }
}

#[test]
fn a_file_whose_last_chunk_arrived_as_the_daemon_stopped_is_finished_on_reconnect() {
    let (daemon, kept) = home();
    let mut world = World::start(daemon);
    let bytes: Vec<u8> = (0..524_293).map(|i| i as u8).collect();
    let path = world.data_dir().with_file_name("large.bin");
    std::fs::write(&path, &bytes).unwrap();
    open(&mut world);
    let holding = held_puts(&world.daemon, &kept);
    drop_file(&mut world, &path);
    let put = world.daemon.sent_of("attachment_put")[0].clone();
    let id = put["attachment_id"].as_str().unwrap().to_owned();
    let home = kept.lock().unwrap().drafts.clone();
    home.restore(&id, bytes.clone());
    world.daemon.disconnect();
    world.settle();

    holding.store(false, std::sync::atomic::Ordering::Relaxed);
    world.advance(Duration::from_secs(30));
    assert!(home.has(&id), "the home was told the file is whole");
    press(&mut world, "enter");
    assert_eq!(kept.lock().unwrap().records[0].attachments[0].id, id);
    assert!(home.bytes(&id).unwrap() == bytes);
    rest(&mut world);
}

/// What another device saved while a send from here had no answer.
fn save_elsewhere(world: &World, kept: &Kept, text: &str) {
    let home = kept.lock().unwrap().drafts.clone();
    let held = home.get("quick_capture", PROFILE);
    let mut theirs = held.unwrap_or_else(|| super::drafts::draft("quick_capture", PROFILE, 0));
    theirs.generation += 1;
    theirs.quick_capture = Some(QuickCaptureDraft {
        capture_id: "7d1c3a4e-0000-4000-8000-00000000c0de".into(),
        text: text.into(),
        ..QuickCaptureDraft::default()
    });
    home.hold(theirs.clone());
    world.daemon.emit(pushed(theirs));
    world.daemon.answer_hello_with(InitialStateMessage {
        drafts: Some(home.all()),
        ..state(PROFILE)
    });
}

#[test]
fn a_capture_another_device_wrote_while_a_send_had_no_answer_stays() {
    for (kept_it, relaunched, shown) in [
        (true, false, "From the other Mac"),
        (true, true, "From the other Mac"),
        (false, false, "From the other Mac\nSent from here"),
        (false, true, "From the other Mac\nSent from here"),
    ] {
        let (daemon, kept) = home();
        daemon.answer_in_turn("quick_capture_send", [Answer::Hold]);
        daemon.on("quick_capture_get", |_| Vec::<Value>::new());
        let mut world = World::start(daemon);
        open(&mut world);
        type_text(&mut world, "Sent from here");
        rest(&mut world);
        press(&mut world, "enter");
        if kept_it {
            kept_send(&kept, &world.daemon.sent_of("quick_capture_send")[0]);
        }
        save_elsewhere(&world, &kept, "From the other Mac");
        world.reconnect();
        if relaunched {
            world.restart_capture();
            open(&mut world);
        }
        rest(&mut world);
        assert_eq!(message_text(&world), "Sent from here");
        let asked = world.daemon.sent_of("quick_capture_get");
        let asked = asked.last().unwrap();
        world.daemon.reply_to(asked, kept_get(&kept, asked));
        world.settle();
        rest(&mut world);
        assert_eq!(message_text(&world), shown);
        let stored = kept.lock().unwrap().draft(PROFILE).unwrap();
        assert_eq!(stored.text, shown);
    }
}

#[test]
fn a_capture_another_device_wrote_just_before_a_send_was_kept_shows_after_it() {
    for saved_first in [true, false] {
        let (daemon, kept) = home();
        daemon.answer_in_turn("quick_capture_send", [Answer::Hold]);
        if !saved_first {
            daemon.on("draft_save", |_| Vec::<Value>::new());
        }
        let mut world = World::start(daemon);
        open(&mut world);
        type_text(&mut world, "Sent from here");
        world.advance(Duration::from_secs(1));
        press(&mut world, "enter");
        save_elsewhere(&world, &kept, "From the other Mac");
        world.settle();
        let home = kept.lock().unwrap().drafts.clone();
        home.keep(&world.daemon);
        if !saved_first {
            let save = &world.daemon.sent_of("draft_save")[0];
            world.daemon.reply_to(save, home.save(save).remove(0));
            world.settle();
        }
        let sent = &world.daemon.sent_of("quick_capture_send")[0];
        world.daemon.reply_to(sent, kept_send(&kept, sent));
        world.settle();
        rest(&mut world);
        assert_eq!(message_text(&world), "From the other Mac");
        let stored = kept.lock().unwrap().draft(PROFILE).unwrap();
        assert_eq!(stored.text, "From the other Mac");
    }
}

#[test]
fn a_read_receipt_that_lands_while_a_page_loads_still_shows() {
    let (daemon, _) = home();
    let mut world = World::start(daemon);
    send(&mut world, "first");
    let first = world.daemon.sent_of("quick_capture_send")[0]["capture_id"]
        .as_str()
        .unwrap()
        .to_owned();
    world
        .daemon
        .answer_in_turn("quick_capture_list", [Answer::Hold]);
    open(&mut world);
    world.capture_gesture(|d| d.click(Target::role("button").name("Recent messages")));
    let held = world
        .daemon
        .sent_of("quick_capture_list")
        .last()
        .unwrap()
        .clone();
    world.daemon.emit(message(QuickCaptureReadMessage {
        profile_id: ProfileID::new(PROFILE),
        capture_id: first.clone(),
        read_at: "2026-11-12T09:30:00Z".into(),
        ..QuickCaptureReadMessage::new()
    }));
    world.settle();
    let page = answer(QuickCaptureResult {
        list: Some(QuickCaptureListResult {
            items: vec![QuickCaptureRecord {
                module: None,
                id: first.clone(),
                mailbox: serde_json::from_value(json!({"kind": "crew_member", "member_id": "ada"}))
                    .unwrap(),
                content: "first".into(),
                created_at: "2026-11-12T09:00:00Z".into(),
                attachments: vec![],
                read_at: None,
            }],
            next_cursor: None,
        }),
        ..QuickCaptureResult::default()
    });
    world.daemon.reply_to(&held, page);
    world.settle();
    let status = world
        .capture_screen()
        .get(Target::key(format!("capture.history.item.{first}")))
        .value
        .unwrap();
    assert!(status.starts_with("Read "), "{status}");
    rest(&mut world);
}

#[test]
fn a_discarded_draft_stays_cleared_when_the_daemon_could_not_forget_its_files() {
    let (daemon, _) = home();
    daemon.on("attachment_discard", |_| {
        attachment_refusal("Storage offline")
    });
    let mut world = World::start(daemon);
    relaunch_with(&mut world, "Throw away", &[(IMAGE, "gone.png", &png())]);
    world.capture_gesture(|d| d.click(Target::role("button").name("Recent messages")));
    world.capture_gesture(|d| d.click(Target::role("button").name("Discard draft")));
    assert_eq!(world.daemon.sent_of("attachment_discard").len(), 1);
    world.restart_capture();
    open(&mut world);
    assert_eq!(message_text(&world), "");
    assert!(
        world
            .capture_screen()
            .find(Target::role("list-item").name("gone.png"))
            .is_none()
    );
    rest(&mut world);
}

/// The binding Rune's `spec` names, as the app stores it.
fn binding(spec: &str) -> String {
    attn_app::quick_capture::stored_shortcut(&spec.parse().unwrap())
}

/// A daemon that keeps the settings the app writes and tells every client, as the real one
/// does.
fn keeping_settings(daemon: &Daemon, settings: &[(&str, &str)]) {
    let kept: Arc<Mutex<std::collections::BTreeMap<String, String>>> = Arc::new(Mutex::new(
        settings
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect(),
    ));
    daemon.on("set_setting", move |r| {
        let mut kept = kept.lock().unwrap();
        kept.insert(
            r["key"].as_str().unwrap().into(),
            r["value"].as_str().unwrap().into(),
        );
        message(SettingsUpdatedMessage {
            request_id: r["request_id"].as_str().map(str::to_owned),
            changed_key: r["key"].as_str().map(str::to_owned),
            success: Some(true),
            settings: Some(kept.clone()),
            ..SettingsUpdatedMessage::new()
        })
    });
}

fn shortcut_writes(world: &World) -> Vec<String> {
    world
        .daemon
        .sent_of("set_setting")
        .iter()
        .filter(|r| r["key"] == "capture.shortcut")
        .map(|r| r["value"].as_str().unwrap().to_owned())
        .collect()
}

fn click(world: &mut World, key: &str) {
    world
        .automate("press", json!({"target": {"key": key}}))
        .unwrap_or_else(|why| panic!("press {key}: {why}"));
}

/// Records `binding`, written as the app stores it, in the editor's Quick Capture row.
fn record_capture(world: &mut World, binding: &str) {
    let shortcut: rune::Shortcut = binding.parse().unwrap();
    let (key, mods) = (shortcut.physical_key(), shortcut.modifiers());
    click(world, "shortcut-editor.capture.keys");
    world.gesture(|app| {
        for pressed in [true, false] {
            app.runtime.physical_input(rune::PhysicalInput::Key {
                key,
                mods,
                pressed,
                repeat: false,
                text: None,
                consumed_mods: rune::Mods::default(),
            });
        }
    });
}

#[test]
fn binds_the_daemons_shortcut_once_connected_and_follows_its_changes() {
    let (daemon, _) = home();
    let daemon = daemon.state(InitialStateMessage {
        settings: Some([("capture.shortcut".to_owned(), binding("ctrl+alt+q"))].into()),
        ..state(PROFILE)
    });
    let mut world = World::start(daemon);
    assert_eq!(world.capture_shortcut().as_deref(), Some("ctrl+alt+q"));

    world.daemon.emit(SettingsUpdatedMessage {
        settings: Some([("capture.shortcut".to_owned(), String::new())].into()),
        ..SettingsUpdatedMessage::new()
    });
    world.settle();
    assert_eq!(world.capture_shortcut(), None);
    assert_eq!(
        std::fs::read_to_string(world.data_dir().join("capture-shortcut.json")).unwrap(),
        "null"
    );
    rest(&mut world);
}

#[test]
fn a_relaunch_binds_the_cached_shortcut_while_the_daemon_has_none() {
    let (daemon, _) = home();
    let mut world = World::start(daemon);
    world.gesture(|d| {
        d.update(|state, tx| {
            attn_app::dispatch(state, Action::OpenShortcutEditor, tx);
        });
    });
    record_capture(&mut world, &binding("super+alt+j"));
    assert_eq!(shortcut_writes(&world), [binding("super+alt+j")]);

    world.restart_capture();
    assert_eq!(world.capture_shortcut().as_deref(), Some("alt+super+j"));
    rest(&mut world);
}

fn capture_state(world: &mut World, expect: Value) -> Result<Value, String> {
    world.capture_automate("state", json!({"of": "capture", "expect": expect}))
}

#[test]
fn the_panels_automation_reads_the_draft_waits_for_what_it_expects_and_dismisses_it() {
    let (daemon, _) = home();
    let mut world = World::start(daemon);
    open(&mut world);
    type_text(&mut world, "Check the drive notes.");
    paste_image(&mut world);

    let state = capture_state(
        &mut world,
        json!({"visible": true, "attachmentCount": 1, "settled": true, "mailbox": "ada"}),
    )
    .unwrap();
    assert_eq!(state["text"], "Check the drive notes.");
    assert_eq!(state["imageCount"], 1);
    assert_eq!(state["view"], "compose");
    assert_eq!(state["files"][0]["name"], "Pasted screenshot.png");

    let refused = capture_state(&mut world, json!({"mailbox": "fern"})).unwrap_err();
    assert!(refused.contains("still waits"), "{refused}");

    world
        .capture_automate("run", json!({"name": "dismiss"}))
        .unwrap();
    assert!(!world.capture_shown());
    capture_state(&mut world, json!({"visible": false})).unwrap();

    open(&mut world);
    press(&mut world, "enter");
    let sent = world.daemon.sent_of("quick_capture_send");
    assert_eq!(
        state["captureId"], sent[0]["capture_id"],
        "automation names the draft as Recent will list it once sent"
    );
    rest(&mut world);
}

#[test]
fn automation_binds_the_system_wide_shortcut_and_says_why_it_refuses_one() {
    let (daemon, _) = home();
    keeping_settings(&daemon, &[]);
    let mut world = World::start(daemon);

    world
        .automate(
            "run",
            json!({"name": format!("capture.shortcut={}", binding("ctrl+alt+b"))}),
        )
        .unwrap();
    assert_eq!(world.capture_shortcut().as_deref(), Some("ctrl+alt+b"));
    let slice = world
        .automate("state", json!({"of": "capture-shortcut"}))
        .unwrap();
    assert_eq!(slice["binding"], binding("ctrl+alt+b"));

    let refused = world
        .automate(
            "run",
            json!({"name": format!("capture.shortcut={}", binding("shift+a"))}),
        )
        .unwrap_err();
    assert!(
        refused.contains(
            "Use Command, Control or Option with another key for a system-wide shortcut."
        ),
        "{refused}"
    );
    assert_eq!(world.capture_shortcut().as_deref(), Some("ctrl+alt+b"));

    world
        .automate("run", json!({"name": "capture.shortcut="}))
        .unwrap();
    assert_eq!(world.capture_shortcut(), None);
    assert_eq!(shortcut_writes(&world).last().map(String::as_str), Some(""));
    rest(&mut world);
}

#[test]
fn a_choice_holds_while_a_change_carrying_the_earlier_setting_arrives_before_its_echo() {
    let (daemon, _) = home();
    let earlier = || [("capture.shortcut".to_owned(), binding("ctrl+alt+q"))].into();
    let daemon = daemon.state(InitialStateMessage {
        settings: Some(earlier()),
        ..state(PROFILE)
    });
    let mut world = World::start(daemon);
    world.gesture(|d| {
        d.update(|state, tx| {
            attn_app::dispatch(state, Action::OpenShortcutEditor, tx);
        });
    });
    record_capture(&mut world, &binding("ctrl+alt+b"));
    assert_eq!(world.capture_shortcut().as_deref(), Some("ctrl+alt+b"));

    let mut settings: std::collections::BTreeMap<String, String> = earlier();
    settings.insert("theme".into(), "dark".into());
    world.daemon.emit(SettingsUpdatedMessage {
        settings: Some(settings),
        ..SettingsUpdatedMessage::new()
    });
    world.settle();
    assert_eq!(world.capture_shortcut().as_deref(), Some("ctrl+alt+b"));
    rest(&mut world);
}

#[test]
fn hiding_gives_the_keyboard_back_only_while_the_panel_holds_it() {
    let (daemon, _) = home();
    let mut world = World::start(daemon);
    open(&mut world);
    world.capture_gesture(|d| d.runtime.window_focus(true));
    press(&mut world, "escape");
    assert_eq!(world.capture_handed_keys_back(), Some(true));

    open(&mut world);
    world.capture_gesture(|d| d.runtime.window_focus(true));
    world.capture_gesture(|d| d.runtime.window_focus(false));
    world
        .capture_automate("run", json!({"name": "dismiss"}))
        .unwrap();
    assert!(!world.capture_shown());
    assert_eq!(
        world.capture_handed_keys_back(),
        Some(false),
        "the window the person moved to keeps the keyboard"
    );
    rest(&mut world);
}

#[test]
fn a_restored_draft_uploads_and_sends_while_the_panels_app_starts_and_binds_its_shortcut_once_it_runs()
 {
    let (daemon, kept) = home();
    let daemon = daemon.state(InitialStateMessage {
        settings: Some([("capture.shortcut".to_owned(), binding("ctrl+alt+b"))].into()),
        ..state(PROFILE)
    });
    let mut world = World::start(daemon);
    let id = leave_draft(&world, "The scan", &[(IMAGE, "scan.png", &png())]);

    world.restart_capture_before_it_runs();
    assert_eq!(
        world.capture_shortcut(),
        None,
        "no shortcut binds before the panel's app runs"
    );
    assert!(!world.daemon.sent_of("attachment_put").is_empty());

    world.capture_runs();
    assert_eq!(world.capture_shortcut().as_deref(), Some("ctrl+alt+b"));
    open(&mut world);
    press(&mut world, "enter");
    let sent = world.daemon.sent_of("quick_capture_send");
    assert_eq!(sent.len(), 1, "{}", world.capture_screen());
    assert_eq!(sent[0]["capture_id"], id.as_str());
    assert_eq!(kept.lock().unwrap().bytes(IMAGE), png());
    rest(&mut world);
}

fn capture_focus(world: &World) -> Option<String> {
    world.capture_screen().focused().and_then(|n| n.key)
}

#[test]
fn a_keyboard_alone_reaches_every_control_of_the_panel_and_typing_stays_with_the_message() {
    let (daemon, _) = home();
    let mut world = World::start(daemon);
    send(&mut world, "first");
    open(&mut world);
    type_text(&mut world, "draft");

    let mut visited = Vec::new();
    for _ in 0..3 {
        press(&mut world, "tab");
        visited.extend(capture_focus(&world));
    }
    assert_eq!(
        visited,
        ["capture.send", "capture.recent", "capture.message"],
        "To stays out of the Tab order: its shortcut opens it"
    );
    assert_eq!(message_text(&world), "draft");

    press(&mut world, "shift+tab");
    press(&mut world, "space");
    assert!(shows(&world, "first"), "Space presses the focused Recent");
    assert_eq!(
        capture_focus(&world).as_deref(),
        Some("capture.history.back")
    );
    press(&mut world, "tab");
    assert_eq!(
        capture_focus(&world).as_deref(),
        Some("capture.history.discard")
    );
    press(&mut world, "space");
    assert_eq!(
        capture_focus(&world).as_deref(),
        Some("capture.history.back"),
        "the discarded draft's button gives focus back to the history"
    );
    press(&mut world, "escape");
    assert_eq!(capture_focus(&world).as_deref(), Some("capture.message"));

    type_text(&mut world, "second");
    press(&mut world, "shift+tab");
    assert_eq!(capture_focus(&world).as_deref(), Some("capture.recent"));
    press(&mut world, "enter");
    let sent = world.daemon.sent_of("quick_capture_send");
    assert_eq!(
        sent.last().unwrap()["content"],
        "second",
        "Return presses Send, the panel's default button"
    );
    rest(&mut world);
}

#[test]
fn the_open_mailbox_list_leaves_typing_with_the_draft_and_owns_return_wherever_the_focus_is() {
    let (daemon, _) = home();
    let mut world = World::start(daemon);
    open(&mut world);
    type_text(&mut world, "draft");
    press(&mut world, "mod+k");
    world.capture_gesture(|d| {
        d.runtime
            .accessibility_action("capture.mailboxes", rune::a11y::Action::Focus, None);
    });
    assert_eq!(capture_focus(&world).as_deref(), Some("capture.message"));

    press(&mut world, "escape");
    type_text(&mut world, " more");
    assert!(world.capture_shown());
    assert_eq!(message_text(&world), "draft more");

    press(&mut world, "shift+tab");
    assert_eq!(capture_focus(&world).as_deref(), Some("capture.recent"));
    press(&mut world, "mod+k");
    assert_eq!(
        capture_focus(&world).as_deref(),
        Some("capture.message"),
        "opening the list hands the keyboard to the message"
    );
    world.capture_gesture(|d| {
        assert!(
            d.runtime
                .accessibility_action("capture.recent", rune::a11y::Action::Focus, None)
        );
    });
    assert_eq!(capture_focus(&world).as_deref(), Some("capture.recent"));

    press(&mut world, "down");
    press(&mut world, "enter");
    assert!(
        world.daemon.sent_of("quick_capture_send").is_empty(),
        "the open list owns Return, not the panel's default button"
    );
    assert!(shows(&world, "To: Fern"));
    assert_eq!(message_text(&world), "draft more");

    press(&mut world, "enter");
    let sent = world.daemon.sent_of("quick_capture_send");
    assert_eq!(sent.len(), 1);
    assert_eq!(
        sent[0]["mailbox"],
        json!({"kind": "crew_member", "member_id": "fern"})
    );
    rest(&mut world);
}

#[test]
fn with_the_home_on_another_machine_binds_and_records_this_machines_shortcut() {
    let (daemon, _) = home();
    let daemon = daemon
        .state(InitialStateMessage {
            settings: Some([("capture.shortcut".to_owned(), binding("ctrl+alt+q"))].into()),
            ..state(PROFILE)
        })
        .relaying_to("mac", "oma");
    keeping_settings(&daemon, &[]);
    let machine = Daemon::of_this_machine(&daemon).state(InitialStateMessage {
        protocol_version: Some(attn_protocol::PROTOCOL_VERSION.into()),
        daemon_instance_id: Some("mac-daemon".into()),
        settings: Some([("capture.shortcut".to_owned(), binding("ctrl+alt+m"))].into()),
        ..InitialStateMessage::new()
    });
    keeping_settings(&machine, &[]);
    let mut world = World::start_relaying(daemon, machine, attn_testkit::VIEWPORT);
    assert_eq!(world.capture_shortcut().as_deref(), Some("ctrl+alt+m"));

    world.gesture(|d| {
        d.update(|state, tx| {
            attn_app::dispatch(state, Action::OpenShortcutEditor, tx);
        });
    });
    record_capture(&mut world, &binding("ctrl+alt+b"));

    assert_eq!(shortcut_writes(&world), Vec::<String>::new());
    let on_machine: Vec<_> = world
        .machine
        .as_ref()
        .unwrap()
        .sent_of("set_setting")
        .iter()
        .map(|r| (r["key"].clone(), r["value"].clone()))
        .collect();
    assert_eq!(
        on_machine,
        [(json!("capture.shortcut"), json!(binding("ctrl+alt+b")))]
    );
    assert_eq!(world.capture_shortcut().as_deref(), Some("ctrl+alt+b"));
    rest(&mut world);
}

#[test]
fn edits_and_turns_off_its_system_wide_shortcut_in_the_shortcut_editor() {
    let (daemon, _) = home();
    keeping_settings(&daemon, &[]);
    let mut world = World::start(daemon);
    assert_eq!(world.capture_shortcut(), None);
    world.gesture(|d| {
        d.update(|state, tx| {
            attn_app::dispatch(state, Action::OpenShortcutEditor, tx);
        });
    });
    assert!(
        capture_row(&world).contains("Active: Off"),
        "{}",
        world.screen()
    );

    record_capture(&mut world, &binding("shift+a"));
    assert!(
        world
            .screen()
            .to_string()
            .contains("Use Command, Control or Option with another key."),
        "{}",
        world.screen()
    );
    assert_eq!(shortcut_writes(&world), Vec::<String>::new());
    assert_eq!(world.capture_shortcut(), None);

    record_capture(&mut world, &binding("ctrl+alt+b"));
    assert_eq!(shortcut_writes(&world), [binding("ctrl+alt+b")]);
    assert_eq!(world.capture_shortcut().as_deref(), Some("ctrl+alt+b"));
    assert!(capture_row(&world).contains(&format!("Active: {}", binding("ctrl+alt+b"))));

    click(&mut world, "shortcut-editor.capture.off");
    assert_eq!(shortcut_writes(&world).last().map(String::as_str), Some(""));
    assert_eq!(world.capture_shortcut(), None);
    assert!(capture_row(&world).contains("Active: Off"));

    click(&mut world, "shortcut-editor.capture.reset");
    assert_eq!(
        shortcut_writes(&world).last().map(String::as_str),
        Some(DEFAULT_SHORTCUT)
    );
    assert!(world.capture_shortcut().is_some());
    assert!(capture_row(&world).contains(&format!("Active: {DEFAULT_SHORTCUT}")));
    rest(&mut world);
}

#[test]
fn recent_is_a_region_of_the_panel_that_opens_at_the_newest_and_moves_by_arrows_not_tab() {
    let (daemon, _) = home();
    let mut world = World::start(daemon);
    for n in 1..=12 {
        send(
            &mut world,
            &format!("message {n} with words enough to take a line of its own"),
        );
    }
    open(&mut world);
    press(&mut world, "shift+tab");
    press(&mut world, "space");
    let screen = world.capture_screen();
    let root = screen.get(Target::key("capture"));
    assert_eq!(
        (root.role.as_str(), root.name.as_deref()),
        ("dialog", Some("Quick Capture"))
    );
    let region = screen.get(Target::key("capture.history"));
    assert_eq!(
        (region.role.as_str(), region.name.as_deref()),
        ("region", Some("Recent messages"))
    );
    assert!(
        screen
            .descendants(Target::key("capture"))
            .iter()
            .any(|n| n.key.as_deref() == Some("capture.history")),
        "Recent sits inside the panel"
    );
    let items: Vec<_> = screen
        .all(Target::role("list-item"))
        .into_iter()
        .filter(|n| {
            n.key
                .as_deref()
                .is_some_and(|k| k.starts_with("capture.history.item."))
        })
        .collect();
    let newest_key = items
        .last()
        .and_then(|n| n.key.clone())
        .expect("a message shows");
    assert!(
        screen
            .descendants(Target::key(newest_key.clone()))
            .iter()
            .chain(items.last())
            .any(|n| {
                n.name
                    .as_deref()
                    .is_some_and(|name| name.contains("message 12"))
                    || n.value.as_deref().is_some_and(|v| v.contains("message 12"))
            })
            || shows(&world, "message 12 with"),
        "the newest message is the last shown"
    );
    assert!(
        items
            .iter()
            .all(|n| !n.is("expanded") && !n.is("collapsed")),
        "a message opens nothing: {items:?}"
    );
    let list = screen.bounds(Target::key("capture.history.list")).unwrap();
    let newest = screen.bounds(Target::key(newest_key.clone())).unwrap();
    assert!(
        newest[1] >= list[1] - 0.5 && newest[1] + newest[3] <= list[1] + list[3] + 0.5,
        "Recent opens at the newest message: {newest:?} in {list:?}"
    );

    assert_eq!(
        capture_focus(&world).as_deref(),
        Some("capture.history.back")
    );
    let mut stops = Vec::new();
    for _ in 0..3 {
        press(&mut world, "tab");
        stops.extend(capture_focus(&world));
    }
    assert!(
        stops
            .iter()
            .all(|k| !k.starts_with("capture.history.item.")),
        "the messages are no Tab stops: {stops:?}"
    );
    while capture_focus(&world).as_deref() != Some("capture.history.back") {
        press(&mut world, "tab");
    }
    press(&mut world, "down");
    let picked = world
        .capture_screen()
        .all(Target::role("list-item"))
        .into_iter()
        .filter(|n| n.is("selected"))
        .filter_map(|n| n.key)
        .collect::<Vec<_>>();
    assert!(
        picked.len() == 1 && picked[0].starts_with("capture.history.item."),
        "an arrow picks one message, shown selected: {picked:?}"
    );
    rest(&mut world);
}

#[test]
fn removing_a_file_from_the_keyboard_leaves_typing_with_the_message() {
    let (daemon, _) = home();
    let mut world = World::start(daemon);
    let dropped = world.data_dir().with_file_name("notes.txt");
    std::fs::write(&dropped, b"notes").unwrap();
    open(&mut world);
    type_text(&mut world, "hi");
    world.capture_gesture(|d| {
        d.runtime
            .drop_files(vec![dropped.clone()], Some((200.0, 200.0)))
    });
    let remove = world
        .capture_screen()
        .get(Target::role("button").name("Remove notes.txt"))
        .key
        .unwrap();
    while capture_focus(&world).as_deref() != Some(remove.as_str()) {
        press(&mut world, "tab");
    }
    press(&mut world, "space");
    assert!(
        world
            .capture_screen()
            .find(Target::role("list-item").name("notes.txt"))
            .is_none()
    );
    type_text(&mut world, " more");
    assert_eq!(message_text(&world), "hi more");
    rest(&mut world);
}

fn capture_row(world: &World) -> String {
    world
        .screen()
        .find(Target::key("shortcut-editor.capture"))
        .map(|_| world.screen().to_string())
        .unwrap_or_default()
}
