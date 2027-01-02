use std::time::Duration;

use attn_protocol::{ChatInstallMessage, ChatInstallPhase, ChatInstallResultMessage};
use attn_testworld::{App, AttnxReleases, World, pinned_attnx, released_attnx};

use crate::attnx_server::told;
use crate::connections::{OPEN_AI, enable_attnx, idle_attnx_chat};

fn installs(app: &App, request_id: &str) -> Option<String> {
    let install = ChatInstallMessage {
        agent: "attnx".into(),
        request_id: request_id.into(),
        ..ChatInstallMessage::new()
    };
    let is_answer = |m: &ChatInstallResultMessage| m.request_id == request_id;
    let ended = app.request(&install, "chat_install_result", is_answer);
    let ended = ended.install.expect("an install");
    match ended.phase {
        ChatInstallPhase::Succeeded => None,
        _ => Some(ended.message.unwrap_or_default()),
    }
}

fn six_hours_on(w: &World) {
    w.advance(Duration::from_hours(6));
}

fn with_released_attnx(w: &mut World, releases: &AttnxReleases) -> App {
    releases.publish("0.1.13", 1, &released_attnx());
    let app = enable_attnx(w);
    assert_eq!(installs(&app, "first"), None);
    app.set(OPEN_AI, "sk-attnx");
    app
}

#[test]
fn a_chat_of_the_released_attnx_goes_on_with_its_history_once_attn_takes_one_with_a_server() {
    let (mut w, releases) = World::with_attnx_releases();
    let app = with_released_attnx(&mut w, &releases);
    let chat = idle_attnx_chat(&w, &app);
    let chat = told(&app, &chat, "name the tables", "Fine.");

    releases.publish("0.2.0", 2, &pinned_attnx());
    six_hours_on(&w);
    let refused = Some("attnx 0.2.0 needs another version of attn");
    assert_eq!(installs(&app, "too early").as_deref(), refused);
    let chat = told(&app, &chat, "while the server is off", "Fine.");
    assert_eq!(w.attnx_servers(), []);

    app.set("attnx_server_enabled", "true");
    let chat = told(&app, &chat, "while attnx has none", "Fine.");
    assert_eq!(w.attnx_servers(), []);

    six_hours_on(&w);
    told(&app, &chat, "and on the server", "Fine.");
    assert_eq!(w.attnx_servers().len(), 1);
    let asked = w
        .model()
        .await_asked("and on the server", 1)
        .body
        .to_string();
    for earlier in [
        "name the tables",
        "while the server is off",
        "while attnx has none",
    ] {
        assert!(asked.contains(earlier), "{earlier}: {asked}");
    }
}

#[test]
fn a_chat_goes_on_from_attns_copy_on_the_newer_attnx_once_the_server_is_turned_off_again() {
    let (mut w, releases) = World::with_attnx_releases();
    let app = with_released_attnx(&mut w, &releases);
    app.set("attnx_server_enabled", "true");
    releases.publish("0.2.0", 2, &pinned_attnx());
    six_hours_on(&w);
    let chat = idle_attnx_chat(&w, &app);
    let chat = told(&app, &chat, "name the tables", "Fine.");
    assert_eq!(w.attnx_servers().len(), 1);

    app.set("attnx_server_enabled", "false");
    let refused = Some("attnx 0.2.0 needs another version of attn");
    assert_eq!(installs(&app, "off again").as_deref(), refused);
    told(&app, &chat, "without a server", "Fine.");
    let asked = w.model().await_asked("without a server", 1);
    assert!(
        asked.body.to_string().contains("name the tables"),
        "{asked:?}"
    );
}

#[test]
fn a_chat_goes_back_to_the_release_before_when_the_one_with_a_server_is_withdrawn() {
    let (mut w, releases) = World::with_attnx_releases();
    let app = with_released_attnx(&mut w, &releases);
    app.set("attnx_server_enabled", "true");
    releases.publish("0.2.0", 2, &pinned_attnx());
    six_hours_on(&w);
    let chat = idle_attnx_chat(&w, &app);
    let chat = told(&app, &chat, "name the tables", "Fine.");
    assert_eq!(w.attnx_servers().len(), 1);

    releases.publish("0.1.13", 1, &released_attnx());
    six_hours_on(&w);
    told(&app, &chat, "on the release before", "Fine.");
    let asked = w.model().await_asked("on the release before", 1);
    assert!(
        asked.body.to_string().contains("name the tables"),
        "{asked:?}"
    );
}
