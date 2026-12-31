use std::path::Path;
use std::time::Duration;

use attn_protocol::{
    ChatDraft, Desktop, Draft, InitialStateMessage, Profile, ProfileArrangementChangedMessage,
    ProfileID, Session, SessionsUpdatedMessage,
};
use attn_testkit::tree::{pane, row as split};
use attn_testkit::{Answer, Daemon, Target, World, message};
use serde_json::{Value, json};

use super::chat_pictures::{attached, composed, paste, png, sends, taken};
use super::chat_tile::{
    SESSION, arrange, assert_draft_caret_visible, chat_session, chat_state, draft_saves, emit,
    idle, rows, talked, timeline, with_chat,
};
use super::drafts::{Drafts, draft, pushed};
use super::dropped_files::{arrived, drop_on_chat, on_the_outpost, with_studio};

fn keeping(daemon: Daemon, held: &Drafts) -> Daemon {
    held.keep(&daemon);
    daemon.answer_in_turn("chat_send", [Answer::Reply(talked())]);
    daemon
}

fn launch(daemon: Daemon, held: &Drafts, data: &Path) -> World {
    launch_with(daemon, held, data, chat_session(None), |state| state)
}

fn launch_with(
    daemon: Daemon,
    held: &Drafts,
    data: &Path,
    session: Session,
    shape: impl FnOnce(InitialStateMessage) -> InitialStateMessage,
) -> World {
    let drafts = Some(held.all());
    let daemon = with_chat(keeping(daemon, held), session, |state| {
        shape(InitialStateMessage { drafts, ..state })
    });
    let mut world = World::start_with_data_dir(daemon, data.to_owned());
    world.resize((1400.0, 900.0));
    world.open_desktop();
    emit(&mut world, 1, true, timeline(rows(), idle()));
    world
}

fn write(world: &mut World, text: &str) {
    world.gesture(|app| app.type_text(text));
    world.settle();
}

fn written(generation: i64, text: &str) -> Draft {
    Draft {
        chat: Some(ChatDraft {
            text: text.into(),
            ..ChatDraft::default()
        }),
        ..draft("chat", SESSION, generation)
    }
}

fn copies(data: &Path) -> usize {
    std::fs::read_dir(data.join("drafts/work/chat")).map_or(0, |entries| entries.count())
}

#[test]
fn a_prompt_with_its_list_and_picture_comes_back_after_the_app_quits() {
    let (held, data) = (Drafts::default(), tempfile::tempdir().unwrap());
    let daemon = Daemon::scripted();
    daemon.on("attachment_put", taken);
    let mut world = launch(daemon, &held, data.path());
    write(&mut world, "- match this ");
    let shot = paste(&mut world, &png(40, 30));
    assert!(world.daemon.sent_of("draft_save").is_empty());
    draft_saves(&mut world);
    assert_eq!(world.daemon.sent_of("draft_save").len(), 1);
    world.advance(Duration::from_secs(2));
    assert_eq!(world.daemon.sent_of("draft_save").len(), 1);
    assert!(world.runtime_is_at_rest());
    let said = composed(&world);
    drop(world);
    assert_eq!(copies(data.path()), 0);

    let mut world = launch(Daemon::scripted(), &held, data.path());
    assert_eq!(composed(&world), said);
    assert_eq!(attached(&world), std::slice::from_ref(&shot));
    press_send(&mut world);
    assert_eq!(
        sends(&world),
        [("- match this [Picture 1]".to_owned(), vec![shot])]
    );
}

#[test]
fn a_long_draft_opens_at_its_caret_after_a_restart() {
    let (held, data) = (Drafts::default(), tempfile::tempdir().unwrap());
    let mut world = launch(Daemon::scripted(), &held, data.path());
    let draft = "Check this\n".repeat(20);
    world.clipboard.set_text(&draft);
    world.gesture(|app| app.press("mod+v"));
    draft_saves(&mut world);
    drop(world);

    let world = launch(Daemon::scripted(), &held, data.path());
    assert_eq!(composed(&world), draft);
    assert_draft_caret_visible(&world);
}

#[test]
fn a_divider_after_prose_survives_reopening_and_sends_without_turning_the_prose_into_a_heading() {
    let (held, data) = (Drafts::default(), tempfile::tempdir().unwrap());
    let mut world = launch(Daemon::scripted(), &held, data.path());
    write(&mut world, "Before");
    world.gesture(|app| app.press("shift+enter"));
    write(&mut world, "---");
    world.gesture(|app| app.press("shift+enter"));
    write(&mut world, "- after");
    assert_eq!(composed(&world), "Before\n\nafter");
    draft_saves(&mut world);
    let markdown = "Before\n\n---\n- after";
    let chat = held.get("chat", SESSION).unwrap().chat.unwrap();
    assert_eq!(chat.markdown.as_deref(), Some(markdown));
    drop(world);

    let mut world = launch(Daemon::scripted(), &held, data.path());
    press_send(&mut world);
    assert_eq!(sends(&world), [(markdown.to_owned(), vec![])]);
}

#[test]
fn a_formatted_prompt_the_daemon_never_got_comes_back_formatted() {
    let (held, data) = (Drafts::default(), tempfile::tempdir().unwrap());
    let mut world = launch(Daemon::scripted(), &held, data.path());
    write(&mut world, "- match this");
    let said = composed(&world);
    drop(world);
    assert!(held.all().is_empty());

    let mut world = launch(Daemon::scripted(), &held, data.path());
    assert_eq!(composed(&world), said);
    draft_saves(&mut world);
    let chat = held.get("chat", SESSION).unwrap().chat.unwrap();
    assert_eq!(
        chat.blocks.unwrap()[0].kind,
        attn_protocol::ChatDraftBlockKind::Bullet
    );
}

#[test]
fn a_picture_still_uploading_and_words_not_yet_saved_come_back_and_the_upload_starts_again() {
    let (held, data) = (Drafts::default(), tempfile::tempdir().unwrap());
    let daemon = Daemon::scripted();
    daemon.on("attachment_put", |_| Vec::<Value>::new());
    let mut world = launch(daemon, &held, data.path());
    paste(&mut world, &png(40, 30));
    write(&mut world, "is the one");
    drop(world);
    assert!(held.all().is_empty());

    let daemon = Daemon::scripted();
    daemon.on("attachment_put", taken);
    let mut world = launch(daemon, &held, data.path());
    let [shot] = attached(&world).try_into().expect("the picture is back");
    assert_eq!(composed(&world), "Picture 1 is the one");
    draft_saves(&mut world);
    assert_eq!(copies(data.path()), 0);
    press_send(&mut world);
    assert_eq!(
        sends(&world),
        [("[Picture 1] is the one".to_owned(), vec![shot])]
    );
}

#[test]
fn a_picture_whose_upload_the_connection_cut_goes_up_again_when_it_returns() {
    let (held, data) = (Drafts::default(), tempfile::tempdir().unwrap());
    let daemon = Daemon::scripted();
    daemon.on("attachment_put", |_| Vec::<Value>::new());
    let mut world = launch(daemon, &held, data.path());
    let shot = paste(&mut world, &png(40, 30));
    write(&mut world, "is the one");
    press_send(&mut world);
    go_offline(&mut world);
    assert!(sends(&world).is_empty());

    world.daemon.on("attachment_put", taken);
    let before = world.daemon.connections();
    world.daemon.refuse_connections(false);
    world.wait_for_reconnect(before);
    emit(&mut world, 1, true, timeline(rows(), idle()));
    let puts = world.daemon.sent_of("attachment_put");
    assert_eq!(puts.len(), 2);
    assert_eq!(puts[0]["data_base64"], puts[1]["data_base64"]);
    assert_eq!(
        sends(&world),
        [("[Picture 1] is the one".to_owned(), vec![shot])]
    );
    draft_saves(&mut world);
    assert_eq!(copies(data.path()), 0);
}

#[test]
fn a_message_that_waited_for_its_file_comes_back_and_the_file_is_brought_again() {
    let (held, data) = (Drafts::default(), tempfile::tempdir().unwrap());
    let launch = || {
        let daemon = Daemon::scripted();
        daemon.on("file_bring", |_| Vec::<Value>::new());
        launch_with(daemon, &held, data.path(), on_the_outpost(), with_studio)
    };
    let report = data.path().join("report.pdf");
    std::fs::write(&report, b"%PDF-1.7").unwrap();
    let mut world = launch();
    drop_on_chat(&mut world, std::slice::from_ref(&report));
    write(&mut world, "is this right?");
    press_send(&mut world);
    assert_eq!(composed(&world), "");
    drop(world);

    let mut world = launch();
    assert_eq!(composed(&world), "report.pdf is this right?");
    assert!(sends(&world).is_empty());
    let [bring] = world.daemon.sent_of("file_bring").try_into().unwrap();
    assert_eq!(bring["address"]["path"]["path"], report.to_str().unwrap());
    arrived(&mut world, &bring, "/cache/1/report.pdf");
    draft_saves(&mut world);
    assert_eq!(copies(data.path()), 0);
    press_send(&mut world);
    assert_eq!(sends(&world)[0].0, "`/cache/1/report.pdf` is this right?");
}

#[test]
fn a_sent_prompt_does_not_come_back_when_the_app_quits_right_after() {
    let (held, data) = (Drafts::default(), tempfile::tempdir().unwrap());
    let mut world = launch(Daemon::scripted(), &held, data.path());
    write(&mut world, "ship it");
    draft_saves(&mut world);
    press_send(&mut world);
    assert_eq!(sends(&world).len(), 1);
    drop(world);

    let world = launch(Daemon::scripted(), &held, data.path());
    assert_eq!(composed(&world), "");
}

#[test]
fn an_emptied_prompt_leaves_no_copy_on_this_machine_once_the_daemon_has_it() {
    let (held, data) = (Drafts::default(), tempfile::tempdir().unwrap());
    let mut world = launch(Daemon::scripted(), &held, data.path());
    write(&mut world, "ship it");
    draft_saves(&mut world);
    press_send(&mut world);
    draft_saves(&mut world);
    assert!(held.get("chat", SESSION).unwrap().chat.is_none());
    assert_eq!(copies(data.path()), 0);
}

#[test]
fn a_message_that_waited_for_the_daemon_returns_to_the_composer_and_is_not_sent() {
    let (held, data) = (Drafts::default(), tempfile::tempdir().unwrap());
    let mut world = launch(Daemon::scripted(), &held, data.path());
    go_offline(&mut world);
    write(&mut world, "run the tests");
    press_send(&mut world);
    write(&mut world, "then lint");
    drop(world);

    let mut world = launch(Daemon::scripted(), &held, data.path());
    assert_eq!(composed(&world), "run the tests\n\nthen lint");
    draft_saves(&mut world);
    assert!(sends(&world).is_empty());
    assert_eq!(copies(data.path()), 0);
}

#[test]
fn a_message_whose_answer_the_connection_cut_is_not_lost_with_the_app() {
    let (held, data) = (Drafts::default(), tempfile::tempdir().unwrap());
    let daemon = Daemon::scripted();
    let mut world = launch(daemon, &held, data.path());
    world.daemon.answer_in_turn("chat_send", [Answer::Hold]);
    write(&mut world, "run the tests");
    press_send(&mut world);
    assert_eq!(sends(&world).len(), 1);
    go_offline(&mut world);
    drop(world);

    let world = launch(Daemon::scripted(), &held, data.path());
    assert_eq!(composed(&world), "run the tests");
    assert!(sends(&world).is_empty());
}

#[test]
fn a_composer_goes_with_its_chat_to_a_window_of_its_own_and_back_while_its_picture_uploads() {
    let (held, data) = (Drafts::default(), tempfile::tempdir().unwrap());
    let daemon = Daemon::scripted();
    daemon.on("attachment_put", |_| Vec::<Value>::new());
    let mut world = launch(daemon, &held, data.path());
    let shot = paste(&mut world, &png(40, 30));
    write(&mut world, "is the one");

    let window = pop_out(&mut world);
    assert_eq!(composed_in(&world, &window), "Picture 1 is the one");
    world.tile_gesture(&window, |app| {
        app.click(Target::key("tile.c.chat.composer"));
        app.type_text(", right?");
    });
    let [.., put] = &world.daemon.sent_of("attachment_put")[..] else {
        panic!("no upload");
    };
    world.daemon.on("attachment_put", taken);
    world.daemon.emit(taken(put));
    world.settle();
    draft_saves(&mut world);
    assert_eq!(composed_in(&world, &window), "Picture 1 is the one, right?");
    let saved = held.get("chat", SESSION).unwrap().chat.unwrap();
    assert_eq!(saved.text, "Picture 1 is the one, right?");
    assert_eq!(copies(data.path()), 0);

    arrange(&mut world, split(vec![pane("a"), pane("c")]), 3);
    assert_eq!(composed(&world), "Picture 1 is the one, right?");
    assert_eq!(attached(&world), [shot]);
}

#[test]
fn a_picture_still_uploading_stays_when_a_reconnect_or_a_pop_out_meets_another_devices_words() {
    for popped in [false, true] {
        let (held, data) = (Drafts::default(), tempfile::tempdir().unwrap());
        let daemon = Daemon::scripted();
        daemon.on("attachment_put", |_| Vec::<Value>::new());
        let mut world = launch(daemon, &held, data.path());
        paste(&mut world, &png(40, 30));
        write(&mut world, "is the one");
        world.advance(Duration::from_secs(1));
        assert_eq!(world.daemon.sent_of("draft_save").len(), 1);

        let theirs = written(9, "from the phone");
        held.hold(theirs.clone());
        world.daemon.emit(pushed(theirs));
        world.settle();
        assert_eq!(composed(&world), "Picture 1 is the one");
        let both = "from the phone\n\nPicture 1 is the one";
        if popped {
            let window = pop_out(&mut world);
            assert_eq!(composed_in(&world, &window), both);
            arrange(&mut world, split(vec![pane("a"), pane("c")]), 3);
        } else {
            world.daemon.answer_hello_with(InitialStateMessage {
                drafts: Some(held.all()),
                ..chat_state(chat_session(None))
            });
            world.reconnect();
            emit(&mut world, 1, true, timeline(rows(), idle()));
        }
        assert_eq!(composed(&world), both);
        assert_eq!(attached(&world).len(), 1);

        let put = world.daemon.sent_of("attachment_put").pop().unwrap();
        world.daemon.emit(taken(&put));
        world.settle();
        draft_saves(&mut world);
        let saved = held.get("chat", SESSION).unwrap().chat.unwrap();
        assert_eq!(saved.text, both);
        assert_eq!(saved.pictures.unwrap().len(), 1);
        assert_eq!(copies(data.path()), 0);
    }
}

#[test]
fn a_saved_prompt_stays_as_it_is_when_its_chat_pops_out_and_comes_back() {
    let (held, data) = (Drafts::default(), tempfile::tempdir().unwrap());
    let mut world = launch(Daemon::scripted(), &held, data.path());
    write(&mut world, "half a thought");
    draft_saves(&mut world);

    let window = pop_out(&mut world);
    assert_eq!(composed_in(&world, &window), "half a thought");
    world.advance(Duration::from_secs(2));
    assert!(world.runtime_is_at_rest() && world.tile_windows_are_at_rest());
    arrange(&mut world, split(vec![pane("a"), pane("c")]), 3);
    assert_eq!(composed(&world), "half a thought");
    draft_saves(&mut world);
    world.advance(Duration::from_secs(2));
    assert_eq!(world.daemon.sent_of("draft_save").len(), 1);
    assert!(world.runtime_is_at_rest() && world.tile_windows_are_at_rest());
}

#[test]
fn words_written_offline_join_the_ones_another_device_saved_meanwhile() {
    let (held, data) = (
        Drafts::holding([written(1, "draft ")]),
        tempfile::tempdir().unwrap(),
    );
    let mut world = launch(Daemon::scripted(), &held, data.path());
    go_offline(&mut world);
    write(&mut world, "written on the train");
    drop(world);
    held.hold(written(2, "from the phone"));

    let mut world = launch(Daemon::scripted(), &held, data.path());
    let joined = "from the phone\n\ndraft written on the train";
    assert_eq!(composed(&world), joined);
    draft_saves(&mut world);
    let held = held.get("chat", SESSION).unwrap();
    assert_eq!(held.generation, 3);
    assert_eq!(held.chat.unwrap().text, joined);
}

#[test]
fn a_composer_follows_what_another_window_saves() {
    let (held, data) = (Drafts::default(), tempfile::tempdir().unwrap());
    let mut world = launch(Daemon::scripted(), &held, data.path());
    world.daemon.emit(pushed(written(4, "typed elsewhere")));
    world.settle();
    assert_eq!(composed(&world), "typed elsewhere");
    world.daemon.emit(pushed(Draft {
        chat: None,
        ..written(5, "")
    }));
    world.settle();
    assert_eq!(composed(&world), "");
    draft_saves(&mut world);
    assert!(world.daemon.sent_of("draft_save").is_empty());
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_phones_edit_of_a_formatted_prompt_keeps_its_format_picture_and_file() {
    let (held, data) = (Drafts::default(), tempfile::tempdir().unwrap());
    let daemon = Daemon::scripted();
    daemon.on("attachment_put", taken);
    let mut world = launch(daemon, &held, data.path());
    write(&mut world, "- match **this** ");
    let shot = paste(&mut world, &png(40, 30));
    draft_saves(&mut world);
    let kept = held.get("chat", SESSION).unwrap();
    let mut chat = kept.chat.clone().unwrap();
    assert_eq!(
        chat.markdown.as_deref(),
        Some("- match **this** [Picture 1]")
    );

    let file = "`/home/v/.cache/attn/files/4f/notes.txt`";
    chat = ChatDraft {
        markdown: Some(format!("- match **this** [Picture 1]\n- see {file}")),
        pictures: chat.pictures,
        ..ChatDraft::default()
    };
    world.daemon.emit(pushed(Draft {
        chat: Some(chat),
        generation: kept.generation + 1,
        ..kept
    }));
    world.settle();
    assert_eq!(attached(&world), std::slice::from_ref(&shot));
    draft_saves(&mut world);
    assert_eq!(world.daemon.sent_of("draft_save").len(), 1);
    press_send(&mut world);
    let said = format!("- match **this** [Picture 1]\n- see {file}");
    assert_eq!(sends(&world), [(said, vec![shot])]);
    draft_saves(&mut world);
    assert!(held.get("chat", SESSION).unwrap().chat.is_none());
}

pub(super) fn pop_out(world: &mut World) -> String {
    let mut chat = pane("c");
    chat["window"] = json!({"x": 60.0, "y": 60.0, "width": 900.0, "height": 700.0});
    arrange(world, split(vec![pane("a"), chat]), 2);
    world.tile_windows()[0].key.clone()
}

fn composed_in(world: &World, window: &str) -> String {
    let composer = world
        .tile_screen(window)
        .get(Target::key("tile.c.chat.composer"));
    composer.value.unwrap_or_default()
}

fn go_offline(world: &mut World) {
    world.daemon.refuse_connections(true);
    world.daemon.disconnect();
    world.settle();
}

fn press_send(world: &mut World) {
    world.gesture(|app| app.click(Target::key("tile.c.chat.send")));
    world.settle();
}

#[test]
fn a_message_in_flight_or_queued_survives_a_profile_switch() {
    let (held, data) = (Drafts::default(), tempfile::tempdir().unwrap());
    let base = chat_state(chat_session(None));
    let work_profile = base.profiles.as_ref().unwrap()[0].clone();
    let work_desktop = base.desktops.clone().unwrap();
    let side_profile = Profile {
        id: ProfileID::new("side"),
        name: "Side".into(),
        current_desktop_id: "side-d1".into(),
        revision: 1,
        ..Profile::default()
    };
    let daemon = Daemon::scripted();
    let mut world = launch_with(daemon, &held, data.path(), chat_session(None), |state| {
        InitialStateMessage {
            profiles: Some(vec![work_profile.clone(), side_profile.clone()]),
            ..state
        }
    });
    world.daemon.answer_in_turn(
        "chat_send",
        [
            Answer::Hold,
            Answer::Reply(talked()),
            Answer::Reply(talked()),
        ],
    );

    write(&mut world, "first before switch");
    press_send(&mut world);
    write(&mut world, "second queued");
    press_send(&mut world);
    let before = world.daemon.sent_of("chat_send");
    assert_eq!(before.len(), 1);
    let first_id = before[0]["request_id"].clone();

    world.daemon.emit(message(ProfileArrangementChangedMessage {
        profile: side_profile.clone(),
        desktops: vec![Desktop {
            id: "side-d1".into(),
            profile_id: ProfileID::new("side"),
            ..Desktop::default()
        }],
        ..ProfileArrangementChangedMessage::new()
    }));
    world.daemon.emit(message(SessionsUpdatedMessage {
        sessions: Some(Vec::new()),
        ..SessionsUpdatedMessage::new()
    }));
    world.settle();
    assert_eq!(
        world.daemon.sent_of("chat_send").len(),
        1,
        "must not send profile work's messages while profile side is selected"
    );

    world.daemon.emit(message(ProfileArrangementChangedMessage {
        profile: work_profile.clone(),
        desktops: work_desktop.clone(),
        ..ProfileArrangementChangedMessage::new()
    }));
    world.daemon.emit(message(SessionsUpdatedMessage {
        sessions: Some(vec![chat_session(None)]),
        ..SessionsUpdatedMessage::new()
    }));
    world.settle();

    let after = world.daemon.sent_of("chat_send");
    assert_eq!(
        after.len(),
        3,
        "first must resend under its request id and second must follow once back on profile work"
    );
    assert_eq!(after[1]["request_id"], first_id);
    assert_eq!(after[1]["text"], "first before switch");
    assert_eq!(after[2]["text"], "second queued");
    assert_ne!(after[2]["request_id"], first_id);

    world.daemon.answer_in_turn(
        "chat_send",
        [
            Answer::Hold,
            Answer::Reply(json!({
                "event": "chat_result",
                "success": false,
                "error": "session not found",
            })),
        ],
    );
    write(&mut world, "closed while away");
    press_send(&mut world);
    world.daemon.emit(message(ProfileArrangementChangedMessage {
        profile: side_profile,
        desktops: vec![Desktop {
            id: "side-d1".into(),
            profile_id: ProfileID::new("side"),
            ..Desktop::default()
        }],
        ..ProfileArrangementChangedMessage::new()
    }));
    world.daemon.emit(message(SessionsUpdatedMessage {
        sessions: Some(Vec::new()),
        ..SessionsUpdatedMessage::new()
    }));
    world.settle();
    assert_eq!(copies(data.path()), 1);

    world.daemon.emit(message(ProfileArrangementChangedMessage {
        profile: work_profile,
        desktops: work_desktop,
        ..ProfileArrangementChangedMessage::new()
    }));
    world.daemon.emit(message(SessionsUpdatedMessage {
        sessions: Some(Vec::new()),
        ..SessionsUpdatedMessage::new()
    }));
    world.settle();
    assert_eq!(
        world.daemon.sent_of("chat_send").len(),
        5,
        "returning to profile flushes the pending send so a closed session refuses and cleans up"
    );
    assert_eq!(copies(data.path()), 0);
}

#[test]
fn messages_sent_in_a_pop_out_survive_handover_from_the_main_window() {
    let (held, data) = (Drafts::default(), tempfile::tempdir().unwrap());
    let daemon = Daemon::scripted();
    let mut world = launch(daemon, &held, data.path());
    world.daemon.answer_in_turn(
        "chat_send",
        [Answer::Hold, Answer::Hold, Answer::Reply(talked())],
    );

    write(&mut world, "from main");
    press_send(&mut world);
    write(&mut world, "draft on main");
    assert_eq!(world.daemon.sent_of("chat_send").len(), 1);
    let main_req = world.daemon.sent_of("chat_send")[0]["request_id"]
        .as_str()
        .unwrap()
        .to_owned();

    let window = pop_out(&mut world);
    world.tile_gesture(&window, |app| {
        app.click(Target::key("tile.c.chat.composer"));
        app.type_text("first in pop-out");
    });
    world.tile_gesture(&window, |app| app.click(Target::key("tile.c.chat.send")));
    world.settle();
    world.tile_gesture(&window, |app| {
        app.click(Target::key("tile.c.chat.composer"));
        app.type_text("second in pop-out");
    });
    world.tile_gesture(&window, |app| app.click(Target::key("tile.c.chat.send")));
    world.settle();

    assert_eq!(world.daemon.sent_of("chat_send").len(), 2);
    let pop_req = world.daemon.sent_of("chat_send")[1]["request_id"]
        .as_str()
        .unwrap()
        .to_owned();

    let mut main_done = talked();
    main_done["request_id"] = json!(main_req);
    world.daemon.emit(main_done);
    world.settle();

    assert_eq!(composed_in(&world, &window), "draft on main");
    let pop_tray = |world: &World, item: usize| -> Vec<String> {
        world
            .tile_screen(&window)
            .descendants(Target::key(format!("tile.c.chat.queue_tray.{item}")))
            .iter()
            .filter_map(|node| node.name.clone().or(node.value.clone()))
            .collect()
    };
    assert_eq!(pop_tray(&world, 0), ["Sending", "first in pop-out"]);
    assert_eq!(pop_tray(&world, 1), ["Queued", "second in pop-out"]);

    let mut pop_done = talked();
    pop_done["request_id"] = json!(pop_req);
    world.daemon.emit(pop_done);
    world.settle();

    let sent = world.daemon.sent_of("chat_send");
    assert_eq!(
        sent.len(),
        3,
        "pop-out's queued second message must still send after main hands over its Talk"
    );
    assert_eq!(sent[2]["text"], "second in pop-out");
    assert!(
        world
            .tile_screen(&window)
            .find(Target::key("tile.c.chat.queue_tray"))
            .is_none()
    );

    arrange(&mut world, split(vec![pane("a"), pane("c")]), 3);
    world.daemon.answer_in_turn(
        "chat_send",
        [
            Answer::Hold,
            Answer::Hold,
            Answer::Reply(talked()),
            Answer::Reply(talked()),
        ],
    );
    write(&mut world, "; main before drop");
    press_send(&mut world);
    let r1 = world.daemon.sent_of("chat_send")[3]["request_id"].clone();

    let mut popped = pane("c");
    popped["window"] = json!({"x": 60.0, "y": 60.0, "width": 900.0, "height": 700.0});
    arrange(&mut world, split(vec![pane("a"), popped]), 4);
    let window = world.tile_windows()[0].key.clone();
    world.tile_gesture(&window, |app| {
        app.click(Target::key("tile.c.chat.composer"));
        app.type_text("pop before drop");
    });
    world.tile_gesture(&window, |app| app.click(Target::key("tile.c.chat.send")));
    world.settle();
    let r2 = world.daemon.sent_of("chat_send")[4]["request_id"].clone();

    world.daemon.disconnect();
    world.settle();
    world.advance(Duration::from_millis(1000));
    world.settle();

    let after = world.daemon.sent_of("chat_send");
    assert_eq!(after.len(), 7);
    assert_eq!(after[5]["text"], "draft on main; main before drop");
    assert_eq!(
        after[5]["request_id"], r1,
        "main's in-flight send keeps its original request_id across offline handover"
    );
    assert_eq!(after[6]["text"], "pop before drop");
    assert_eq!(
        after[6]["request_id"], r2,
        "pop-out's in-flight send keeps its original request_id across non-empty handover"
    );
}

#[test]
fn a_pop_out_send_retried_from_main_after_a_profile_switch_gets_its_reply_in_main() {
    let (held, data) = (Drafts::default(), tempfile::tempdir().unwrap());
    let base = chat_state(chat_session(None));
    let work_profile = base.profiles.as_ref().unwrap()[0].clone();
    let work_desktop = base.desktops.clone().unwrap();
    let side_profile = Profile {
        id: ProfileID::new("side"),
        name: "Side".into(),
        current_desktop_id: "side-d1".into(),
        revision: 1,
        ..Profile::default()
    };
    let daemon = Daemon::scripted();
    let mut world = launch_with(daemon, &held, data.path(), chat_session(None), |state| {
        InitialStateMessage {
            profiles: Some(vec![work_profile.clone(), side_profile.clone()]),
            ..state
        }
    });
    world.daemon.answer_in_turn(
        "chat_send",
        [
            Answer::Hold,
            Answer::Reply(talked()),
            Answer::Reply(talked()),
        ],
    );

    let window = pop_out(&mut world);
    world.tile_gesture(&window, |app| {
        app.click(Target::key("tile.c.chat.composer"));
        app.type_text("pop M1");
    });
    world.tile_gesture(&window, |app| app.click(Target::key("tile.c.chat.send")));
    world.settle();
    world.tile_gesture(&window, |app| {
        app.click(Target::key("tile.c.chat.composer"));
        app.type_text("pop M2");
    });
    world.tile_gesture(&window, |app| app.click(Target::key("tile.c.chat.send")));
    world.settle();

    let before = world.daemon.sent_of("chat_send");
    assert_eq!(before.len(), 1);
    let r1 = before[0]["request_id"].clone();

    world.daemon.emit(message(ProfileArrangementChangedMessage {
        profile: side_profile,
        desktops: vec![Desktop {
            id: "side-d1".into(),
            profile_id: ProfileID::new("side"),
            ..Desktop::default()
        }],
        ..ProfileArrangementChangedMessage::new()
    }));
    world.daemon.emit(message(SessionsUpdatedMessage {
        sessions: Some(Vec::new()),
        ..SessionsUpdatedMessage::new()
    }));
    world.settle();

    world.daemon.emit(message(ProfileArrangementChangedMessage {
        profile: work_profile,
        desktops: work_desktop,
        ..ProfileArrangementChangedMessage::new()
    }));
    world.daemon.emit(message(SessionsUpdatedMessage {
        sessions: Some(vec![chat_session(None)]),
        ..SessionsUpdatedMessage::new()
    }));
    world.settle();

    let after = world.daemon.sent_of("chat_send");
    assert_eq!(
        after.len(),
        3,
        "main must receive R1's reply and flush M2 instead of routing R1 back to the pop-out"
    );
    assert_eq!(after[1]["request_id"], r1);
    assert_eq!(after[1]["text"], "pop M1");
    assert_eq!(after[2]["text"], "pop M2");
    assert!(
        world
            .screen()
            .find(Target::key("tile.c.chat.queue_tray"))
            .is_none(),
        "both messages must leave main's queue tray once answered"
    );
}
