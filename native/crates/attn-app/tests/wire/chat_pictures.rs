use attn_protocol::{
    AttachmentPutResult, AttachmentResult, AttachmentResultMessage, TileRequestMessage,
};
use attn_testkit::tree::{below, pane, tile};
use attn_testkit::{Answer, Daemon, Request, Target, World, message};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use rune::{ClipboardContent, ClipboardImage, Key};
use serde_json::{Value, json};

use super::chat_tile::{
    SESSION, change, chat_session, emit, idle, press, press_chord, rows, start_as, start_with,
    talked, timeline,
};

const COMPOSER: &str = "tile.c.chat.composer";
const TRAY: &str = "tile.c.chat.attached";

pub(super) fn png(width: u32, height: u32) -> Vec<u8> {
    let pixels: Vec<u8> = (0..width * height)
        .flat_map(|i| [(i % 251) as u8, (i % 241) as u8, 90, 255])
        .collect();
    ClipboardImage::from_rgba(width, height, &pixels)
        .expect("a picture encodes")
        .png()
        .to_vec()
}

fn answered(request: &Request, result: AttachmentResult) -> Value {
    message(AttachmentResultMessage {
        request_id: request["request_id"].as_str().unwrap().into(),
        profile_id: "work".into(),
        success: true,
        result: Some(result),
        ..AttachmentResultMessage::new()
    })
}

pub(super) fn taken(request: &Request) -> Value {
    let chunk = STANDARD.decode(request["data_base64"].as_str().unwrap());
    let offset = request["offset"].as_i64().unwrap();
    answered(
        request,
        AttachmentResult {
            upload: Some(AttachmentPutResult {
                next_offset: offset + chunk.unwrap().len() as i64,
                attachment: None,
            }),
            ..AttachmentResult::default()
        },
    )
}

fn chat_on(daemon: Daemon) -> World {
    let mut world = start_as(daemon, chat_session(None));
    emit(&mut world, 1, true, timeline(rows(), idle()));
    world
}

fn paste(world: &mut World, png: &[u8]) -> String {
    let before = attached(world);
    let image = ClipboardImage::from_png(png.to_vec()).expect("a test picture is a PNG");
    world.gesture(|app| {
        app.runtime
            .paste_content(ClipboardContent::new("").with_image(image))
    });
    world.settle();
    let now = attached(world);
    now.into_iter()
        .find(|id| !before.contains(id))
        .expect("the pasted picture shows above the composer")
}

fn attached(world: &World) -> Vec<String> {
    let screen = world.screen();
    if !screen.find(Target::key(TRAY)).is_some() {
        return Vec::new();
    }
    screen
        .descendants(Target::key(TRAY))
        .iter()
        .filter_map(|node| {
            let id = node.key.as_deref()?.strip_prefix("tile.c.chat.picture.")?;
            (!id.contains('.')).then(|| id.to_owned())
        })
        .collect()
}

fn draws(world: &World, id: &str) -> bool {
    world
        .screen()
        .descendants(Target::key(format!("tile.c.chat.picture.{id}")))
        .iter()
        .any(|node| node.role == "image")
}

fn sends(world: &World) -> Vec<(String, Vec<String>)> {
    world
        .daemon
        .sent_of("chat_send")
        .iter()
        .map(|sent| {
            let pictures = sent.get("pictures").and_then(Value::as_array);
            let ids = pictures.into_iter().flatten();
            (
                sent["text"].as_str().unwrap().to_owned(),
                ids.map(|id| id.as_str().unwrap().to_owned()).collect(),
            )
        })
        .collect()
}

fn composed(world: &World) -> String {
    (world.screen().get(Target::key(COMPOSER)).value).unwrap_or_default()
}

fn picture(id: &str, width: u32, height: u32) -> Value {
    json!({"id": id, "media_type": "image/png", "width": width, "height": height})
}

#[test]
fn a_pasted_picture_goes_with_the_words_once_it_is_uploaded_and_a_removed_one_does_not() {
    let daemon = Daemon::scripted();
    daemon.answer_in_turn("chat_send", [Answer::Reply(talked())]);
    daemon.on("attachment_put", |_| Vec::<Value>::new());
    let mut world = chat_on(daemon);
    let shot = png(40, 30);

    let kept = paste(&mut world, &shot);
    let removed = paste(&mut world, &shot);
    assert!(draws(&world, &kept), "the pasted picture shows at once");
    world.gesture(|app| app.click(Target::key(format!("tile.c.chat.picture.{removed}.remove"))));
    world.settle();
    assert_eq!(attached(&world), std::slice::from_ref(&kept));

    let puts = world.daemon.sent_of("attachment_put");
    assert_eq!(puts[0]["owner"], json!({"kind": "chat", "id": SESSION}));
    assert_eq!(puts[0]["attachment_id"], kept.as_str());
    assert_eq!(
        STANDARD
            .decode(puts[0]["data_base64"].as_str().unwrap())
            .unwrap(),
        shot
    );

    world.gesture(|app| app.type_text("why is it red?"));
    world.settle();
    press(&mut world, Key::Enter);
    assert_eq!(composed(&world), "", "the words left the composer");
    assert!(attached(&world).is_empty(), "and the picture with them");
    assert!(sends(&world).is_empty(), "nothing goes before its picture");

    world.daemon.on("attachment_discard", |request| {
        answered(request, AttachmentResult::default())
    });
    for put in &puts {
        world.daemon.reply_to(put, taken(put));
    }
    world.settle();
    assert_eq!(
        sends(&world),
        [("[Picture 1] why is it red?".to_owned(), vec![kept.clone()])]
    );
    let discards = world.daemon.sent_of("attachment_discard");
    assert_eq!(discards.len(), 1);
    assert_eq!(discards[0]["attachment_id"], removed.as_str());

    let mut after = rows().as_array().cloned().unwrap();
    after.push(
        json!({"_tag": "user", "id": "u9", "entry": 9, "text": "[Picture 1] why is it red?",
                      "pictures": [picture(&kept, 40, 30)]}),
    );
    emit(&mut world, 1, true, timeline(Value::Array(after), idle()));
    assert!(draws(&world, &kept), "the sent message shows its picture");
    assert!(
        world.daemon.sent_of("file_open").is_empty(),
        "drawn from the bytes the app pasted"
    );
}

#[test]
fn a_picture_sits_in_the_text_where_it_was_pasted_and_the_message_names_it_there() {
    let daemon = Daemon::scripted();
    daemon.answer_in_turn("chat_send", [Answer::Reply(talked())]);
    daemon.on("attachment_put", taken);
    let mut world = chat_on(daemon);
    let write = |world: &mut World, text: &str| {
        world.gesture(|app| app.type_text(text));
        world.settle();
    };
    write(&mut world, "**compare ");
    let first = paste(&mut world, &png(40, 30));
    write(&mut world, "closely** with");
    let second = paste(&mut world, &png(30, 40));
    write(&mut world, "please");
    let said = "compare Picture 1 closely with Picture 2 please";
    let both = vec![first.clone(), second.clone()];
    assert_eq!(
        (composed(&world).as_str(), attached(&world)),
        (said, both.clone())
    );
    assert!(world.runtime_is_at_rest(), "a chip stops the app");

    press_chord(&mut world, "mod+a");
    press_chord(&mut world, "mod+x");
    assert_eq!((composed(&world).as_str(), attached(&world)), ("", vec![]));
    press_chord(&mut world, "mod+v");
    assert_eq!(
        (composed(&world).as_str(), attached(&world)),
        (said, both.clone()),
        "pictures cut with their words come back with them"
    );

    world.gesture(|app| app.click(Target::key(format!("tile.c.chat.picture.{first}.remove"))));
    world.settle();
    assert_eq!(
        (composed(&world).as_str(), attached(&world)),
        ("compare closely with Picture 2 please", vec![second])
    );
    press_chord(&mut world, "mod+z");
    assert_eq!(
        (composed(&world).as_str(), attached(&world)),
        (said, both.clone())
    );

    press(&mut world, Key::Enter);
    assert_eq!(
        sends(&world),
        [(
            "**compare [Picture 1] closely** with [Picture 2] please".to_owned(),
            both
        )]
    );
}

#[test]
fn stashed_words_leave_their_pictures_in_the_composer_and_come_back_beside_them() {
    let daemon = Daemon::scripted();
    daemon.on("attachment_put", taken);
    let mut world = chat_on(daemon);
    world.gesture(|app| app.type_text("look"));
    world.settle();
    let id = paste(&mut world, &png(40, 30));
    world.gesture(|app| app.type_text("here"));
    world.settle();
    press_chord(&mut world, "mod+s");
    assert_eq!(
        (composed(&world).as_str(), attached(&world)),
        ("Picture 1", vec![id.clone()])
    );
    press_chord(&mut world, "mod+s");
    assert_eq!(
        (composed(&world).as_str(), attached(&world)),
        ("Picture 1\n\nlook here", vec![id])
    );
}

#[test]
fn a_message_sent_before_the_app_started_shows_its_picture_read_once_from_the_home() {
    let daemon = Daemon::scripted();
    daemon.on_file_open(|_| Ok(png(600, 400)));
    let mut world = start_as(daemon, chat_session(None));
    let sent = json!([{"_tag": "user", "id": "u1", "entry": 1, "text": "", "pictures": [picture("p1", 600, 400)]}]);
    emit(&mut world, 1, true, timeline(sent, idle()));
    world.settle();

    assert!(
        draws(&world, "p1"),
        "the picture shows with no words beside it"
    );
    let reads: Vec<Value> = (world.daemon.sent_of("file_open").iter())
        .map(|r| r["address"].clone())
        .collect();
    assert_eq!(reads, [json!({"attachment": {"id": "p1"}})]);
    assert!(world.runtime_is_at_rest(), "a shown picture stops the app");
}

#[test]
fn an_agents_shot_of_a_chat_out_of_view_waits_for_its_pictures() {
    let daemon = Daemon::scripted();
    let magenta: Vec<u8> = [255, 0, 255, 255].repeat(120 * 80);
    let shot = ClipboardImage::from_rgba(120, 80, &magenta)
        .unwrap()
        .png()
        .to_vec();
    daemon.on_file_open(move |_| Ok(shot.clone()));
    let mut world = start_with(daemon, chat_session(None), |mut state| {
        let desktop = &mut state.desktops.as_mut().unwrap()[0];
        let mut stack = below(tile("m1", "machines"), pane("c"));
        stack["children"][0]["accordion"] = true.into();
        desktop.tree_json = stack.to_string();
        desktop.active_pane_id = "m1".into();
        state
    });
    world.open_desktop();
    world.daemon.emit(TileRequestMessage {
        action: "shot".into(),
        request_id: "chat".into(),
        desktop_id: "work/desktop_1".into(),
        tile_id: "c".into(),
        ..TileRequestMessage::new()
    });
    world.settle();
    let sent = json!([{"_tag": "user", "id": "u1", "entry": 1, "text": "", "pictures": [picture("p1", 120, 80)]}]);
    emit(&mut world, 1, true, timeline(sent, idle()));
    world.present();

    let answer = world.daemon.sent_of("tile_result").remove(0);
    let png = STANDARD
        .decode(answer["png"].as_str().unwrap_or_else(|| panic!("{answer}")))
        .unwrap();
    let pictured = image::load_from_memory(&png).unwrap().to_rgba8();
    assert!(
        pictured
            .pixels()
            .any(|p| p.0[0] > 100 && p.0[1] < 50 && p.0[2] > 100),
        "the chat's picture is missing"
    );
}

#[test]
fn a_picture_comes_back_to_the_composer_when_its_message_is_refused_or_a_stop_takes_it_back() {
    let daemon = Daemon::scripted();
    daemon.on("attachment_put", taken);
    daemon.answer_in_turn("chat_send", [Answer::Hold, Answer::Reply(talked())]);
    daemon.answer_in_turn("chat_stop", [Answer::Hold]);
    let mut world = chat_on(daemon);
    let id = paste(&mut world, &png(40, 30));
    world.gesture(|app| app.type_text("look"));
    world.settle();
    press(&mut world, Key::Enter);
    let request = world.daemon.sent_of("chat_send").remove(0);
    world.daemon.reply_to(
        &request,
        json!({"event": "chat_result", "success": false, "error": "studio is unreachable"}),
    );
    world.settle();
    assert_eq!(
        (composed(&world).as_str(), attached(&world)),
        ("Picture 1 look", vec![id.clone()])
    );

    press(&mut world, Key::Enter);
    assert!(attached(&world).is_empty());
    change(
        &mut world,
        2,
        json!([["s", ["state", "status"], "working"]]),
    );
    press(&mut world, Key::Escape);
    let stop = world.daemon.sent_of("chat_stop").remove(0);
    let ada = json!({"id": "ada", "name": "ada"});
    let mut after = rows().as_array().cloned().unwrap();
    after.push(json!({"_tag": "notice", "id": "e5", "entry": 5, "event": "interrupted", "author": ada,
                      "text": "ada interrupted", "requestId": stop["request_id"],
                      "withdrawn": [{"author": ada, "text": "", "pictures": [picture(&id, 40, 30)]}]}));
    emit(&mut world, 1, true, timeline(Value::Array(after), idle()));
    assert_eq!(
        (composed(&world).as_str(), attached(&world)),
        ("Picture 1", vec![id])
    );
}

#[test]
fn a_picture_that_cannot_be_uploaded_gives_its_words_back_and_says_why() {
    let daemon = Daemon::scripted();
    daemon.on("attachment_put", |_| Vec::<Value>::new());
    let mut world = chat_on(daemon);
    paste(&mut world, &png(40, 30));
    world.gesture(|app| app.type_text("look"));
    world.settle();
    press(&mut world, Key::Enter);
    let put = world.daemon.sent_of("attachment_put").remove(0);
    world.daemon.reply_to(
        &put,
        json!({"event": "attachment_result", "profile_id": "work", "success": false, "error": "the disk is full"}),
    );
    world.settle();
    assert_eq!(composed(&world), "look");
    assert!(attached(&world).is_empty());
    assert!(sends(&world).is_empty());
}

#[test]
fn a_stop_takes_back_a_message_that_still_waits_for_its_upload() {
    let daemon = Daemon::scripted();
    daemon.on("attachment_put", |_| Vec::<Value>::new());
    let mut world = chat_on(daemon);
    change(
        &mut world,
        2,
        json!([["s", ["state", "status"], "working"]]),
    );
    let id = paste(&mut world, &png(40, 30));
    world.gesture(|app| app.type_text("look"));
    world.settle();
    press(&mut world, Key::Enter);
    assert!(attached(&world).is_empty());

    press(&mut world, Key::Escape);
    assert_eq!(world.daemon.sent_of("chat_stop").len(), 1);
    let put = world.daemon.sent_of("attachment_put").remove(0);
    world.daemon.reply_to(&put, taken(&put));
    world.settle();
    assert_eq!(
        (composed(&world).as_str(), attached(&world)),
        ("Picture 1 look", vec![id])
    );
    assert!(sends(&world).is_empty());
}

#[test]
fn words_that_refuse_a_waiting_call_send_the_picture_beside_them_as_its_own_message() {
    let daemon = Daemon::scripted();
    daemon.on("attachment_put", taken);
    let mut world = start_as(daemon, chat_session(None));
    let working = json!({"status": "working", "since": 1});
    let asking = json!({"_tag": "call", "id": "c1", "entry": 2, "kind": "execute", "name": "Bash",
                        "status": "running", "subject": "make deploy", "approval": {"state": "waiting"}});
    let shown = json!([{"_tag": "user", "id": "u1", "entry": 1, "text": "Ship it"}, asking]);
    emit(&mut world, 1, true, timeline(shown, working));
    let id = paste(&mut world, &png(40, 30));
    world.gesture(|app| app.type_text("not like this"));
    world.settle();
    press(&mut world, Key::Enter);

    let refused = world.daemon.sent_of("chat_approve");
    assert_eq!(refused.len(), 1);
    assert_eq!(refused[0]["words"], "[Picture 1] not like this");
    assert_eq!(sends(&world), [(String::new(), vec![id])]);
}
