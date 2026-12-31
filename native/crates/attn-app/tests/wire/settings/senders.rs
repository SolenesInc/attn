use std::sync::{Arc, Mutex};

use attn_protocol::{PairedSender, SenderUnpairResultMessage, SendersUpdatedMessage};
use attn_testkit::{Daemon, Target, World, message};
use serde_json::Value;

use super::{accepting, click, edged_as_error, named, open, rest, writes};

const ROW: &str = "settings.sender.sender-1";
const MCP_ROW: &str = "settings.sender.mcp-1";

fn deploy_bot(last_used: Option<&str>) -> PairedSender {
    PairedSender {
        id: "sender-1".into(),
        name: "deploy-bot".into(),
        kind: None,
        created_at: "2026-11-01T09:00:00Z".into(),
        last_used_at: last_used.map(str::to_owned),
    }
}

fn claude_mcp(last_used: Option<&str>) -> PairedSender {
    PairedSender {
        id: "mcp-1".into(),
        name: "claude-code".into(),
        kind: Some(attn_protocol::ClientKind::Mcp),
        created_at: "2026-11-01T09:00:00Z".into(),
        last_used_at: last_used.map(str::to_owned),
    }
}

fn listing(senders: Vec<PairedSender>, mcp_url: Option<String>) -> Value {
    message(SendersUpdatedMessage {
        senders,
        mcp_url,
        ..SendersUpdatedMessage::new()
    })
}

type Listed = Arc<Mutex<Vec<PairedSender>>>;

fn home(senders: Vec<PairedSender>) -> (Daemon, Listed) {
    home_with(&[], senders, None)
}

fn home_with(
    settings: &[(&str, &str)],
    senders: Vec<PairedSender>,
    mcp_url: Option<&str>,
) -> (Daemon, Listed) {
    let (daemon, _) = accepting(settings);
    let listed = Arc::new(Mutex::new(senders));
    let read = listed.clone();
    let url = mcp_url.map(str::to_owned);
    daemon.on("senders_get", move |_| {
        listing(read.lock().unwrap().clone(), url.clone())
    });
    (daemon, listed)
}

fn on_senders(world: &mut World) {
    open(world);
    click(world, "settings.nav.senders");
}

fn copy(world: &World) -> String {
    named(world, &format!("{ROW}.copy")).unwrap_or_default()
}

#[test]
fn lists_a_paired_sender_and_removes_it() {
    let (daemon, _) = home(vec![deploy_bot(Some("2026-11-02T10:00:00Z"))]);
    daemon.on("sender_unpair", |_| {
        vec![
            message(SenderUnpairResultMessage {
                success: true,
                ..SenderUnpairResultMessage::new()
            }),
            listing(vec![], None),
        ]
    });
    let mut world = World::start(daemon);
    on_senders(&mut world);
    assert_eq!(named(&world, ROW).as_deref(), Some("deploy-bot"));
    assert_eq!(
        named(&world, &format!("{ROW}.kind")).as_deref(),
        Some("Paired sender")
    );
    assert_eq!(
        named(&world, &format!("{ROW}.remove")).as_deref(),
        Some("Revoke")
    );
    assert!(copy(&world).starts_with("Paired "));
    assert!(copy(&world).contains(" · Last used "));
    assert!(
        world
            .screen()
            .find(Target::key("settings.senders.revoke-all"))
            .is_some()
    );

    click(&mut world, &format!("{ROW}.remove"));
    let removed: Vec<_> = world
        .daemon
        .sent_of("sender_unpair")
        .iter()
        .map(|r| {
            (
                r["sender"].as_str().unwrap().to_owned(),
                r["profile_id"].as_str().map(str::to_owned),
            )
        })
        .collect();
    assert_eq!(removed, [("sender-1".to_owned(), Some("work".to_owned()))]);
    assert!(world.screen().find(Target::key(ROW)).is_none());
    assert!(
        world
            .screen()
            .find(Target::key("settings.senders.revoke-all"))
            .is_none()
    );
    assert_eq!(
        named(&world, "settings.senders.empty").as_deref(),
        Some(
            "No clients paired with profile “Work”. Pair one with attn send pair --name <name> or attn client pair --name <name>."
        )
    );
    rest(&mut world);
}

#[test]
fn shows_why_removing_a_sender_failed_and_sends_one_removal_for_a_double_press() {
    let (daemon, _) = home(vec![deploy_bot(None)]);
    daemon.on("sender_unpair", |_| ());
    let mut world = World::start(daemon);
    on_senders(&mut world);
    assert!(copy(&world).ends_with(" · Never used"));

    click(&mut world, &format!("{ROW}.remove"));
    click(&mut world, &format!("{ROW}.remove"));
    let sent = world.daemon.sent_of("sender_unpair");
    assert_eq!(sent.len(), 1);
    world.daemon.reply_to(
        &sent[0],
        SenderUnpairResultMessage {
            success: false,
            error: Some(r#"no paired sender named "deploy-bot""#.into()),
            ..SenderUnpairResultMessage::new()
        },
    );
    world.settle();
    let error = world.screen().get(Target::key("settings.senders.error"));
    assert_eq!(error.role, "alert");
    assert_eq!(
        error.name.as_deref(),
        Some(r#"no paired sender named "deploy-bot""#)
    );
    assert!(edged_as_error(&world, "settings.senders.error"));
}

#[test]
fn turning_external_mcp_off_does_not_dim_paired_senders() {
    let (daemon, _) = home_with(
        &[("external_mcp_enabled", "false")],
        vec![deploy_bot(None)],
        None,
    );
    daemon.on("sender_unpair", |_| {
        vec![
            message(SenderUnpairResultMessage {
                success: true,
                ..SenderUnpairResultMessage::new()
            }),
            listing(vec![], None),
        ]
    });
    let mut world = World::start(daemon);
    on_senders(&mut world);

    assert!(
        world
            .screen()
            .find(Target::key("settings.nav-off.senders"))
            .is_none(),
        "Clients nav row must not show off badge when External MCP is off"
    );
    assert!(
        !world
            .screen()
            .get(Target::key("settings.feature.external_mcp_enabled"))
            .is("checked")
    );
    assert!(
        world
            .screen()
            .find(Target::key("settings.mcp.url"))
            .is_none()
    );
    assert!(
        world
            .screen()
            .find(Target::key("settings.mcp.remote-note"))
            .is_none()
    );
    click(&mut world, &format!("{ROW}.remove"));
    assert_eq!(world.daemon.sent_of("sender_unpair").len(), 1);
    rest(&mut world);
}

#[test]
fn shows_and_copies_mcp_url_when_enabled_or_shows_remote_note_when_absent() {
    let url = "http://127.0.0.1:9849/v1/mcp";
    let (daemon, _) = home_with(&[("external_mcp_enabled", "true")], vec![], Some(url));
    let mut world = World::start(daemon);
    on_senders(&mut world);

    assert_eq!(named(&world, "settings.mcp.url").as_deref(), Some(url));
    assert!(
        world
            .screen()
            .find(Target::key("settings.mcp.remote-note"))
            .is_none()
    );
    world.clipboard.set_text("");
    click(&mut world, "settings.mcp.copy");
    assert_eq!(
        world.clipboard.text().map(|t| t.to_string()).as_deref(),
        Some(url)
    );

    world.daemon.emit(SendersUpdatedMessage {
        senders: vec![],
        mcp_url: None,
        ..SendersUpdatedMessage::new()
    });
    world.settle();
    assert!(
        world
            .screen()
            .find(Target::key("settings.mcp.url"))
            .is_none()
    );
    assert_eq!(
        named(&world, "settings.mcp.remote-note").as_deref(),
        Some("Connect local agents from the home machine.")
    );
    rest(&mut world);
}

#[test]
fn lists_mcp_client_badge_and_revoke_all_sends_all_true_once_per_double_press() {
    let (daemon, _) = home_with(
        &[("external_mcp_enabled", "true")],
        vec![deploy_bot(None), claude_mcp(Some("2026-11-02T10:00:00Z"))],
        Some("http://127.0.0.1:9849/v1/mcp"),
    );
    daemon.on("sender_unpair", |_| ());
    let mut world = World::start(daemon);
    on_senders(&mut world);

    assert_eq!(
        named(&world, &format!("{ROW}.kind")).as_deref(),
        Some("Paired sender")
    );
    assert_eq!(
        named(&world, &format!("{MCP_ROW}.kind")).as_deref(),
        Some("MCP client")
    );
    assert_eq!(
        named(&world, "settings.senders.revoke-all").as_deref(),
        Some("Revoke all in Work")
    );

    click(&mut world, "settings.senders.revoke-all");
    click(&mut world, "settings.senders.revoke-all");
    let sent = world.daemon.sent_of("sender_unpair");
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["all"], true);
    assert_eq!(sent[0]["sender"], "");
    assert_eq!(sent[0]["profile_id"], "work");

    world.daemon.reply_to(
        &sent[0],
        SenderUnpairResultMessage {
            success: true,
            ..SenderUnpairResultMessage::new()
        },
    );
    world.daemon.emit(SendersUpdatedMessage {
        senders: vec![],
        mcp_url: Some("http://127.0.0.1:9849/v1/mcp".into()),
        ..SendersUpdatedMessage::new()
    });
    world.settle();
    assert!(
        world
            .screen()
            .find(Target::key("settings.senders.revoke-all"))
            .is_none()
    );
    click(&mut world, "settings.feature.external_mcp_enabled");
    assert_eq!(
        writes(&world),
        [("external_mcp_enabled".to_owned(), "false".to_owned())]
    );
    rest(&mut world);
}
