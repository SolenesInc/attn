use std::path::PathBuf;

use attn_app::Action;
use attn_protocol::{
    Desktop, DesktopPane, FileBringProgressMessage, FileBringResultMessage, InitialStateMessage,
    Profile, ProfileArrangementChangedMessage, ProfileID, Session, SessionRegisteredMessage,
};
use attn_testkit::tree::{pane, row as split};
use attn_testkit::{Answer, Daemon, Request, Target, World};
use rune::{ClipboardContent, ClipboardImage, Key};
use serde_json::{Value, json};

use super::chat_pictures::{png, taken};
use super::chat_tile::{
    SESSION, arrange, chat_session, draft_saves, emit, idle, press, press_chord, rows, start_as,
    start_with, talked, timeline,
};
use super::keys::press as press_action;
use super::remote_shell::{self, connected};

const COMPOSER: &str = "tile.c.chat.composer";
const OUTPOST: &str = "studio-id";

fn held_brings(daemon: &Daemon) {
    daemon.on("file_bring", |_| Vec::<Value>::new());
}

pub(super) fn on_the_outpost() -> Session {
    Session {
        host: Some(OUTPOST.into()),
        ..chat_session(None)
    }
}

pub(super) fn with_studio(state: InitialStateMessage) -> InitialStateMessage {
    InitialStateMessage {
        outposts: Some(vec![connected()]),
        ..state
    }
}

/// A chat whose agent runs on the outpost studio, with every bring held for the test to answer.
fn remote_chat(daemon: Daemon) -> World {
    held_brings(&daemon);
    let mut world = start_with(daemon, on_the_outpost(), with_studio);
    world.open_desktop();
    emit(&mut world, 1, true, timeline(rows(), idle()));
    world
}

fn file(world: &World, name: &str) -> PathBuf {
    let path = world.data_dir().with_file_name(name);
    std::fs::write(&path, b"%PDF-1.7").unwrap();
    path
}

fn drop_on(world: &mut World, key: &str, paths: &[PathBuf]) {
    let [x, y, w, h] = world.rect(key);
    let middle = ((x + w / 2.0) as f32, (y + h / 2.0) as f32);
    world.gesture(|app| app.runtime.drop_files(paths.to_vec(), Some(middle)));
    world.settle();
}

pub(super) fn drop_on_chat(world: &mut World, paths: &[PathBuf]) {
    drop_on(world, "tile.c.chat.body", paths);
}

fn write(world: &mut World, text: &str) {
    world.gesture(|app| app.type_text(text));
    world.settle();
}

fn composed(world: &World) -> String {
    (world.screen().get(Target::key(COMPOSER)).value).unwrap_or_default()
}

fn tray(world: &World, item: usize) -> Vec<String> {
    (world.screen())
        .descendants(Target::key(format!("tile.c.chat.queue_tray.{item}")))
        .iter()
        .filter_map(|node| node.name.clone().or(node.value.clone()))
        .collect()
}

fn sends(world: &World) -> Vec<String> {
    (world.daemon.sent_of("chat_send").iter())
        .map(|sent| sent["text"].as_str().unwrap().to_owned())
        .collect()
}

fn progressed(world: &mut World, bring: &Request, bytes: i64, total: i64) {
    world.daemon.reply_to(
        bring,
        FileBringProgressMessage {
            bytes,
            total,
            ..FileBringProgressMessage::new()
        },
    );
    world.settle();
}

pub(super) fn arrived(world: &mut World, bring: &Request, path: &str) {
    world.daemon.reply_to(
        bring,
        FileBringResultMessage {
            success: true,
            path: Some(path.into()),
            ..FileBringResultMessage::new()
        },
    );
    world.settle();
}

fn failed(world: &mut World, bring: &Request, error: &str) {
    world.daemon.reply_to(
        bring,
        FileBringResultMessage {
            error: Some(error.into()),
            ..FileBringResultMessage::new()
        },
    );
    world.settle();
}

fn typed(world: &World) -> Vec<(String, String)> {
    (world.daemon.sent_of("pty_input").iter())
        .filter(|sent| sent["source"] == "user")
        .map(|sent| {
            let said = |field: &str| sent[field].as_str().unwrap().to_owned();
            (said("id"), said("data"))
        })
        .collect()
}

#[test]
fn a_file_dropped_on_a_chat_is_brought_to_its_agent_and_the_message_waits_to_name_its_path_there() {
    let daemon = Daemon::scripted();
    daemon.answer_in_turn("chat_send", [talked(), talked()].map(Answer::Reply));
    let mut world = remote_chat(daemon);
    let report = file(&world, "report.pdf");

    drop_on_chat(&mut world, std::slice::from_ref(&report));
    write(&mut world, "is this right?");
    assert_eq!(composed(&world), "report.pdf is this right?");
    let bring = world.daemon.sent_of("file_bring").remove(0);
    assert_eq!(bring["host"], OUTPOST);
    assert_eq!(bring["address"], json!({"path": {"path": report}}));

    progressed(&mut world, &bring, 3, 8);
    let screen = world.screen().to_string();
    assert!(screen.contains("37%"), "{screen}");
    press(&mut world, Key::Enter);
    assert_eq!(composed(&world), "", "the message left the composer");
    assert!(sends(&world).is_empty(), "and waits for its file");
    assert_eq!(
        tray(&world, 0),
        ["Sending", "report.pdf is this right? · 37%", "Take back"]
    );
    write(&mut world, "and the summary?");
    press(&mut world, Key::Enter);
    assert_eq!(tray(&world, 1), ["Queued", "and the summary?"]);

    arrived(&mut world, &bring, "/cache/1/report.pdf");
    let told = ["`/cache/1/report.pdf` is this right?", "and the summary?"];
    assert_eq!(sends(&world), told);
    let row = Target::key("tile.c.chat.queue_tray.0");
    assert!(world.screen().find(row).is_none());
    draft_saves(&mut world);
    assert!(world.runtime_is_at_rest());
}

/// A path in the file cache of the agent's machine, as a message names a dropped file.
fn in_the_cache(name: &str) -> String {
    let version = "0f".repeat(32);
    format!("/home/me/.attn/file-cache/files/work/{version}/{name}")
}

fn sent(world: &mut World, text: &str, state: Value) {
    let said = json!([{"_tag": "user", "id": "u1", "entry": 1, "text": text}]);
    emit(world, 1, true, timeline(said, state));
}

#[test]
fn a_sent_message_names_its_dropped_file_and_a_press_opens_it_from_the_agents_machine() {
    let mut world = remote_chat(Daemon::scripted());
    world.daemon.on_file_open(|_| Ok(b"%PDF-1.7".to_vec()));
    let path = in_the_cache("my [final] report.pdf");
    sent(&mut world, &format!("is `{path}` right?"), idle());

    let screen = world.screen();
    let said: Vec<_> = (screen.descendants(Target::key("tile.c.chat.rows")).iter())
        .filter_map(|node| node.name.clone())
        .collect();
    assert!(
        said.iter().any(|s| s == "is my [final] report.pdf right?"),
        "{said:?}"
    );
    assert!(!said.iter().any(|s| s.contains("file-cache")), "{said:?}");
    let link = Target::role("link").name("my [final] report.pdf");
    let [x, y, w, h] = world.screen().bounds(link.clone()).unwrap();
    world.gesture(|app| app.move_to((x + w / 2.0, y + h / 2.0)));
    world.advance(std::time::Duration::from_secs(2));
    let help = Target::role("tooltip").name("my [final] report.pdf on studio");
    assert!(world.screen().find(help).is_some(), "{}", world.screen());
    world.gesture(|app| app.click(link));
    world.settle();
    assert_eq!(
        world.daemon.sent_of("file_open")[0]["address"],
        json!({"path": {"path": path, "host": OUTPOST}})
    );
}

#[test]
fn a_dropped_file_waits_and_is_recalled_by_its_name_and_goes_again_by_its_path() {
    let daemon = Daemon::scripted();
    daemon.answer_in_turn("chat_send", [talked(), talked()].map(Answer::Reply));
    let mut world = remote_chat(daemon);
    let words = format!("is `{}` right?", in_the_cache("report.pdf"));
    let queued = json!([{"input": "i1", "text": words, "steer": false}]);
    let working = json!({"status": "working", "since": 1, "inbox": queued});
    sent(&mut world, &words, working);
    assert_eq!(tray(&world, 0), ["Queued", "is report.pdf right?"]);

    world.gesture(|app| app.click(Target::key(COMPOSER)));
    press_chord(&mut world, "ctrl+r");
    write(&mut world, "report");
    let screen = world.screen();
    let popover = screen.descendants(Target::key("tile.c.chat.history.popover"));
    let said: Vec<_> = (popover.iter())
        .filter_map(|node| node.name.clone())
        .collect();
    assert!(said.iter().any(|s| s == "is report.pdf right?"), "{said:?}");
    assert!(!said.iter().any(|s| s.contains("file-cache")), "{said:?}");
    press(&mut world, Key::Enter);
    assert_eq!(composed(&world), "is report.pdf right?");
    press(&mut world, Key::Enter);
    assert_eq!(sends(&world), [words.as_str()]);

    press(&mut world, Key::Up);
    assert_eq!(composed(&world), "is report.pdf right?");
    press(&mut world, Key::Enter);
    assert_eq!(sends(&world), [words.as_str(), words.as_str()]);
}

#[test]
fn a_message_that_waits_for_its_file_comes_back_to_the_composer_with_it() {
    let daemon = Daemon::scripted();
    daemon.answer_in_turn("chat_send", [Answer::Reply(talked())]);
    let mut world = remote_chat(daemon);
    let report = file(&world, "report.pdf");
    drop_on_chat(&mut world, &[report]);
    write(&mut world, "is this right?");
    press(&mut world, Key::Enter);

    world.gesture(|app| app.click(Target::role("button").name("Take back")));
    world.settle();
    assert_eq!(composed(&world), "report.pdf is this right?");
    let bring = world.daemon.sent_of("file_bring").remove(0);
    arrived(&mut world, &bring, "/cache/1/report.pdf");
    assert!(sends(&world).is_empty(), "it was taken back");
    press(&mut world, Key::Enter);
    assert_eq!(sends(&world), ["`/cache/1/report.pdf` is this right?"]);
}

#[test]
fn a_file_that_cannot_be_brought_gives_the_waiting_message_back_and_says_why() {
    let mut world = remote_chat(Daemon::scripted());
    let report = file(&world, "report.pdf");
    drop_on_chat(&mut world, &[report]);
    write(&mut world, "is this right?");
    press(&mut world, Key::Enter);

    let bring = world.daemon.sent_of("file_bring").remove(0);
    failed(&mut world, &bring, "studio has no room left");

    assert_eq!(composed(&world), "is this right?");
    assert!(sends(&world).is_empty());
    assert_eq!(
        world
            .screen()
            .find(Target::key("tile.c.chat.refused.says"))
            .and_then(|n| n.name),
        Some("Could not attach report.pdf".to_owned()),
        "{}",
        world.screen()
    );
    world.gesture(|app| app.click(Target::key("tile.c.chat.refused.details")));
    world.settle();
    assert_eq!(
        world
            .screen()
            .find(Target::key("tile.c.chat.refused.error"))
            .and_then(|n| n.name),
        Some("studio has no room left".to_owned()),
        "{}",
        world.screen()
    );
}

#[test]
fn a_dropped_file_removed_before_sending_does_not_hold_the_message_or_go_with_it() {
    let daemon = Daemon::scripted();
    daemon.answer_in_turn("chat_send", [Answer::Reply(talked())]);
    let mut world = remote_chat(daemon);
    let report = file(&world, "report.pdf");
    drop_on_chat(&mut world, &[report]);
    write(&mut world, "never mind the report");
    world.gesture(|app| app.click(Target::role("button").name("Remove report.pdf")));
    world.settle();
    press(&mut world, Key::Enter);
    assert_eq!(sends(&world), ["never mind the report"]);

    let bring = world.daemon.sent_of("file_bring").remove(0);
    arrived(&mut world, &bring, "/cache/1/report.pdf");
    assert_eq!(sends(&world).len(), 1);
    assert_eq!(composed(&world), "");
}

#[test]
fn a_file_for_an_agent_on_the_apps_own_machine_goes_by_its_own_path() {
    let daemon = Daemon::scripted();
    daemon.answer_in_turn("chat_send", [Answer::Reply(talked())]);
    let mut world = start_as(daemon, chat_session(None));
    emit(&mut world, 1, true, timeline(rows(), idle()));
    let report = file(&world, "the report.pdf");
    let files = ClipboardContent::new("the report.pdf").with_files([report.clone()]);
    world.gesture(|app| app.click(Target::key(COMPOSER)));
    world.gesture(|app| app.runtime.paste_content(files));
    world.settle();
    press(&mut world, Key::Enter);

    assert_eq!(sends(&world), [format!("`{}`", report.display())]);
    assert!(world.daemon.sent_of("file_bring").is_empty());
}

#[test]
fn a_file_still_on_its_way_does_not_refuse_the_call_that_waits_for_an_answer() {
    let daemon = Daemon::scripted();
    held_brings(&daemon);
    let mut world = start_with(daemon, on_the_outpost(), with_studio);
    world.open_desktop();
    let asking = json!({"_tag": "call", "id": "c1", "entry": 2, "kind": "execute", "name": "Bash",
                        "status": "running", "subject": "make deploy", "approval": {"state": "waiting"}});
    let working = json!({"status": "working", "since": 1});
    emit(&mut world, 1, true, timeline(json!([asking]), working));
    let report = file(&world, "report.pdf");
    drop_on_chat(&mut world, &[report]);
    write(&mut world, "do this instead");
    press(&mut world, Key::Enter);
    assert!(world.daemon.sent_of("chat_approve").is_empty());
    assert_eq!(composed(&world), "report.pdf do this instead");

    let bring = world.daemon.sent_of("file_bring").remove(0);
    arrived(&mut world, &bring, "/cache/1/report.pdf");
    press(&mut world, Key::Enter);
    let refused = world.daemon.sent_of("chat_approve");
    assert_eq!(refused.len(), 1);
    assert_eq!(refused[0]["words"], "`/cache/1/report.pdf` do this instead");
}

#[test]
fn a_file_dropped_on_a_chat_in_its_own_window_arrives_in_that_window() {
    let daemon = Daemon::scripted();
    daemon.answer_in_turn("chat_send", [Answer::Reply(talked())]);
    let mut world = remote_chat(daemon);
    let mut popped = pane("c");
    popped["window"] = json!({"x": 60.0, "y": 60.0, "width": 900.0, "height": 700.0});
    arrange(&mut world, split(vec![pane("a"), popped]), 2);
    let window = world.tile_windows()[0].key.clone();
    let report = file(&world, "report.pdf");
    let middle = Some((450.0, 350.0));
    world.tile_gesture(&window, |app| app.runtime.drop_files(vec![report], middle));
    world.settle();
    let bring = world.daemon.sent_of("file_bring").remove(0);
    progressed(&mut world, &bring, 4, 8);
    let screen = world.tile_screen(&window).to_string();
    assert!(screen.contains("50%"), "{screen}");
    arrived(&mut world, &bring, "/cache/1/report.pdf");
    world.tile_gesture(&window, |app| app.press("enter"));
    world.settle();
    assert_eq!(sends(&world), ["`/cache/1/report.pdf`"]);
}

const OTHER: &str = "sess-other";
const OTHER_COMPOSER: &str = "tile.a.chat.composer";

/// The chat `c` on the right of the active tile `a`, which runs `other`.
fn beside_an_active(other: DesktopPane, agent: &str) -> World {
    let daemon = Daemon::scripted();
    daemon.on("attachment_put", taken);
    let mut world = start_as(daemon, chat_session(None));
    world.gesture(|app| app.resize((1800.0, 900.0)));
    world.daemon.emit(SessionRegisteredMessage {
        session: Session {
            id: attn_protocol::SessionID::new(OTHER),
            agent: agent.into(),
            ..chat_session(None)
        },
        ..SessionRegisteredMessage::new()
    });
    let chat = DesktopPane {
        desktop_id: "work/desktop_1".into(),
        pane_id: "c".into(),
        session_id: attn_protocol::SessionID::new(SESSION),
        kind: attn_protocol::LayoutPaneKind::Chat,
        ..DesktopPane::default()
    };
    world.daemon.emit(ProfileArrangementChangedMessage {
        profile: Profile {
            id: ProfileID::new("work"),
            name: "Work".into(),
            current_desktop_id: "work/desktop_1".into(),
            ..Profile::default()
        },
        desktops: vec![Desktop {
            id: "work/desktop_1".into(),
            profile_id: ProfileID::new("work"),
            name: "Desktop 1".into(),
            shortcut_slot: Some(1),
            order_key: "1".into(),
            tree_json: split(vec![pane("a"), pane("c")]).to_string(),
            active_pane_id: "a".into(),
            panes: vec![other, chat],
            revision: 2,
            ..Desktop::default()
        }],
        ..ProfileArrangementChangedMessage::new()
    });
    world.settle();
    emit(&mut world, 1, true, timeline(rows(), idle()));
    world
}

fn beside_an_active_chat() -> World {
    let other = DesktopPane {
        desktop_id: "work/desktop_1".into(),
        pane_id: "a".into(),
        session_id: attn_protocol::SessionID::new(OTHER),
        kind: attn_protocol::LayoutPaneKind::Chat,
        ..DesktopPane::default()
    };
    let mut world = beside_an_active(other, "opencode");
    let courier = format!("wire-client/{OTHER}");
    world
        .daemon
        .deliver(&courier, 1, true, &timeline(rows(), idle()));
    world.settle();
    world.gesture(|app| app.click(Target::key(OTHER_COMPOSER)));
    world.settle();
    world
}

fn beside_an_active_terminal() -> World {
    let other = DesktopPane {
        desktop_id: "work/desktop_1".into(),
        pane_id: "a".into(),
        runtime_id: attn_protocol::TerminalID::new("r1"),
        session_id: attn_protocol::SessionID::new(OTHER),
        kind: attn_protocol::LayoutPaneKind::Agent,
        ..DesktopPane::default()
    };
    let mut world = beside_an_active(other, "shell");
    world.gesture(|app| app.click(Target::key("terminal.r1")));
    world.settle();
    world
}

fn paste_a_picture_and_a_copied_file(world: &mut World) {
    let image = ClipboardImage::from_png(png(40, 30)).unwrap();
    let copied = ClipboardContent::new("").with_image(image);
    world.gesture(|app| app.runtime.paste_content(copied));
    world.settle();
    let notes = file(world, "notes.pdf");
    let copied = ClipboardContent::new("notes.pdf").with_files([notes]);
    world.gesture(|app| app.runtime.paste_content(copied));
    world.settle();
}

fn assert_the_chat_holds_the_pasted(world: &World) {
    let puts = world.daemon.sent_of("attachment_put");
    let owners: Vec<_> = puts.iter().map(|put| put["owner"].clone()).collect();
    assert_eq!(owners, [json!({"kind": "chat", "id": SESSION})]);
    let held = composed(world);
    assert!(held.contains("notes.pdf"), "{held:?}");
    let screen = world.screen().to_string();
    assert!(screen.contains("Remove notes.pdf"), "{screen}");
}

fn drop_then_paste(world: &mut World) {
    let report = file(world, "report.pdf");
    drop_on_chat(world, &[report]);
    paste_a_picture_and_a_copied_file(world);

    assert_the_chat_holds_the_pasted(world);
    let held = composed(world);
    assert!(held.contains("report.pdf"), "{held:?}");
    let shown = world.daemon.sent_of("desktop_show_leaf");
    let leaves: Vec<_> = shown.iter().map(|sent| sent["leaf_id"].clone()).collect();
    assert_eq!(leaves, [json!("c")]);
}

#[test]
fn a_drop_on_a_chat_beside_an_active_chat_activates_it_and_the_next_pastes_go_to_it() {
    let mut world = beside_an_active_chat();
    drop_then_paste(&mut world);
    let other = world.screen().get(Target::key(OTHER_COMPOSER)).value;
    assert_eq!(other.unwrap_or_default(), "");
}

#[test]
fn a_drop_on_a_chat_beside_an_active_terminal_activates_it_and_the_next_pastes_go_to_it() {
    let mut world = beside_an_active_terminal();
    drop_then_paste(&mut world);
    assert!(typed(&world).is_empty());
}

#[test]
fn a_paste_into_a_focused_composer_goes_to_its_chat_while_another_chat_is_active() {
    let mut world = beside_an_active_chat();
    world.gesture(|app| {
        let focus = rune::rune_a11y::Action::Focus;
        assert!(app.runtime.accessibility_action(COMPOSER, focus, None));
    });
    world.settle();
    paste_a_picture_and_a_copied_file(&mut world);

    assert_the_chat_holds_the_pasted(&world);
    let other = world.screen().get(Target::key(OTHER_COMPOSER)).value;
    assert_eq!(other.unwrap_or_default(), "");
    assert!(world.daemon.sent_of("desktop_show_leaf").is_empty());
}

#[test]
fn files_dropped_on_a_terminal_are_brought_to_its_machine_and_their_paths_typed_with_no_enter() {
    let mut world = remote_shell::start(vec![connected()]);
    held_brings(&world.daemon);
    world.open_desktop();
    let paths = [file(&world, "report.pdf"), file(&world, "it's new.pdf")];
    drop_on(&mut world, "terminal.r1", &paths);

    let brings = world.daemon.sent_of("file_bring");
    assert!(brings.iter().all(|bring| bring["host"] == OUTPOST));
    progressed(&mut world, &brings[0], 2, 8);
    arrived(&mut world, &brings[1], "/cache/2/it's new.pdf");
    assert!(typed(&world).is_empty(), "the paths go together, in order");
    arrived(&mut world, &brings[0], "/cache/1/report.pdf");

    let words = "/cache/1/report.pdf '/cache/2/it'\\''s new.pdf' ";
    assert_eq!(typed(&world), [("r1".to_owned(), words.to_owned())]);
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_file_that_cannot_be_brought_to_a_terminal_types_nothing_and_says_why() {
    let mut world = remote_shell::start(vec![connected()]);
    held_brings(&world.daemon);
    world.open_desktop();
    let paths = [file(&world, "report.pdf")];
    drop_on(&mut world, "terminal.r1", &paths);
    let bring = world.daemon.sent_of("file_bring").remove(0);
    failed(&mut world, &bring, "studio has no room left");

    assert!(typed(&world).is_empty());
    let screen = world.screen().to_string();
    assert!(
        screen.contains("Could not bring report.pdf to the terminal: studio has no room left"),
        "{screen}"
    );
}

#[test]
fn a_file_that_arrives_while_its_terminal_is_hidden_is_typed_when_the_terminal_shows_again() {
    let mut world = remote_shell::start(vec![connected()]);
    held_brings(&world.daemon);
    world.open_desktop();
    let paths = [file(&world, "report.pdf")];
    drop_on(&mut world, "terminal.r1", &paths);
    press_action(&mut world, &Action::DesktopSelect2);
    world.settle();
    let bring = world.daemon.sent_of("file_bring").remove(0);
    arrived(&mut world, &bring, "/cache/1/report.pdf");
    assert!(typed(&world).is_empty());

    press_action(&mut world, &Action::DesktopSelect1);
    world.settle();
    assert_eq!(
        typed(&world),
        [("r1".to_owned(), "/cache/1/report.pdf ".to_owned())]
    );
}

#[test]
fn a_picture_pasted_into_a_terminal_on_another_machine_is_brought_there_and_its_path_typed() {
    let mut world = remote_shell::start(vec![connected()]);
    held_brings(&world.daemon);
    world.daemon.on("attachment_put", taken);
    world.open_desktop();
    let image = ClipboardImage::from_png(png(40, 30)).unwrap();
    let copied = ClipboardContent::new("").with_image(image);
    world.gesture(|app| app.runtime.paste_content(copied));
    world.settle();

    let put = world.daemon.sent_of("attachment_put").remove(0);
    assert_eq!(put["owner"], json!({"kind": "terminal", "id": "remote"}));
    let bring = world.daemon.sent_of("file_bring").remove(0);
    let stored = put["attachment_id"].clone();
    assert_eq!(bring["host"], OUTPOST);
    assert_eq!(bring["address"], json!({"attachment": {"id": stored}}));
    assert!(typed(&world).is_empty());

    arrived(&mut world, &bring, "/cache/1/pasted-screenshot.png");
    let words = "/cache/1/pasted-screenshot.png ";
    assert_eq!(typed(&world), [("r1".to_owned(), words.to_owned())]);
    let discarded = world.daemon.sent_of("attachment_discard").remove(0);
    assert_eq!(discarded["attachment_id"], stored);
}

#[test]
fn a_file_whose_name_breaks_a_line_is_not_typed_into_a_terminal() {
    let mut world = remote_shell::start(vec![connected()]);
    world.open_desktop();
    press_action(&mut world, &Action::DesktopSelect2);
    world.settle();
    let paths = [file(&world, "report\nrm -rf x.pdf")];
    drop_on(&mut world, "terminal.r2", &paths);

    assert!(typed(&world).is_empty());
    let screen = world.screen().to_string();
    assert!(screen.contains("a line break"), "{screen}");
}
