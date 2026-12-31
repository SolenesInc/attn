use attn_protocol::{PairedSender, SenderUnpairMessage, SendersGetMessage};
use attn_ui::Tokens;
use attn_ui::blocks::{Block, Inline, Notice, SettingGroup, SettingItem, Status};
use attn_ui::system::{Button, Part, Said, Size, Type, quiet_tag, words};
use rune::Tx;

use super::autosave::Cause;
use super::controls;
use crate::sidebar::queue::epoch_ms;
use crate::{State, setting};

const EXTERNAL_MCP_KEY: &str = "external_mcp_enabled";

#[derive(Default)]
pub(crate) struct Senders {
    error: Option<String>,
}

fn shown(state: &State) -> bool {
    super::is_open(state) && state.window.settings.section == super::Section::Senders
}

fn read(state: &mut State) {
    let _ = state.daemon.send(&SendersGetMessage::new());
}

pub(super) fn arrive(state: &mut State) {
    if shown(state) {
        state.window.settings.senders.error = None;
        read(state);
    }
}

pub(super) fn profile_switched(state: &mut State) {
    state.window.settings.senders.error = None;
    if shown(state) {
        read(state);
    }
}

fn active_profile(state: &State) -> (Option<String>, Option<&str>) {
    let profiles = &state.facts.profiles;
    let id = (!profiles.selected.is_empty()).then(|| profiles.selected.clone());
    let name = id
        .as_deref()
        .and_then(|id| profiles.all.iter().find(|p| p.id.as_str() == id))
        .map(|p| p.name.as_str());
    (id, name)
}

fn revoke(state: &mut State, id: &str, tx: &mut Tx) {
    state.window.settings.senders.error = None;
    if state
        .requests
        .waits_for(|c| c["cmd"] == "sender_unpair" && c["sender"] == id && c["all"] != true)
    {
        return;
    }
    let sender = id.to_owned();
    let (profile_id, _) = active_profile(state);
    let cause = Cause::here(tx);
    state.ask(
        |request_id| SenderUnpairMessage {
            sender,
            profile_id: profile_id.map(attn_protocol::ProfileRef::new),
            request_id: Some(request_id),
            ..SenderUnpairMessage::new()
        },
        move |state, answer, tx| {
            state.window.settings.senders.error = answer.outcome().err();
            if state.window.settings.senders.error.is_some() {
                cause.show("settings.senders.error".into(), tx);
            } else {
                tx.instant();
            }
        },
        tx,
    );
}

fn revoke_all(state: &mut State, tx: &mut Tx) {
    state.window.settings.senders.error = None;
    if state
        .requests
        .waits_for(|c| c["cmd"] == "sender_unpair" && c["all"] == true)
    {
        return;
    }
    let (profile_id, _) = active_profile(state);
    let cause = Cause::here(tx);
    state.ask(
        |request_id| SenderUnpairMessage {
            sender: String::new(),
            all: Some(true),
            profile_id: profile_id.map(attn_protocol::ProfileRef::new),
            request_id: Some(request_id),
            ..SenderUnpairMessage::new()
        },
        move |state, answer, tx| {
            state.window.settings.senders.error = answer.outcome().err();
            if state.window.settings.senders.error.is_some() {
                cause.show("settings.senders.error".into(), tx);
            } else {
                tx.instant();
            }
        },
        tx,
    );
}

fn when(at: &str) -> String {
    epoch_ms(at).map_or_else(|| at.to_owned(), crate::calendar::date_time)
}

fn external_mcp(state: &State, t: &Tokens) -> Block {
    let feature = controls::feature(EXTERNAL_MCP_KEY);
    let mut group = SettingGroup::untitled("settings.block.mcp", feature.name)
        .row(controls::feature_row(state, EXTERNAL_MCP_KEY, t));
    if setting::on(&state.facts.settings, EXTERNAL_MCP_KEY) {
        group = match state.facts.mcp_url.as_ref().as_deref() {
            Some(url) => group.row(mcp_endpoint(url, t)),
            None if state.facts.senders.is_some() => group.row(SettingItem::empty(
                "settings.mcp.remote-note",
                "Connect local agents from the home machine.",
            )),
            None => group,
        };
    }
    group.build(t)
}

fn mcp_endpoint(url: &str, t: &Tokens) -> SettingItem {
    let copied = url.to_owned();
    let copy = Button::new("Copy")
        .size(Size::Compact)
        .on_press(move |state: &mut State, tx: &mut Tx| {
            tx.copy(copied.clone());
            state.window.notify("Copied MCP URL.".into(), tx);
        })
        .build(t)
        .key("settings.mcp.copy");
    let line = Inline::loose()
        .child(
            words(url.to_owned(), Type::Mono, t.text_primary)
                .key("settings.mcp.url")
                .selectable(true)
                .wrap_anywhere()
                .min_w(0.0)
                .shrink(),
        )
        .child(copy.into());
    SettingItem::new("settings.mcp.endpoint", "Endpoint", line)
}

fn paired_sender(sender: &PairedSender, t: &Tokens) -> SettingItem {
    let kind_label = match sender.kind {
        Some(attn_protocol::ClientKind::Mcp) => "MCP client",
        _ => "Paired sender",
    };
    let used = sender.last_used_at.as_deref().map_or_else(
        || "Never used".to_owned(),
        |at| format!("Last used {}", when(at)),
    );
    let copy = format!("Paired {} · {used}", when(&sender.created_at));
    let key = format!("settings.sender.{}", sender.id);
    let id = sender.id.clone();
    let title = Inline::tight()
        .child(
            words(sender.name.clone(), Type::Name, t.text_primary)
                .wrap_anywhere()
                .min_w(0.0)
                .shrink(),
        )
        .child(quiet_tag(format!("{key}.kind"), kind_label, t.bg_panel, t));
    SettingItem::item(key.clone(), sender.name.clone())
        .title_el(title)
        .subtitle_keyed(format!("{key}.copy"), copy, t)
        .actions([Button::new("Revoke")
            .size(Size::Compact)
            .on_press(move |state: &mut State, tx: &mut Tx| revoke(state, &id, tx))
            .build(t)
            .key(format!("{key}.remove"))
            .into()])
}

pub(super) fn page(state: &State, t: &Tokens) -> Vec<Block> {
    let mut blocks = vec![external_mcp(state, t)];
    let Some(senders) = state.facts.senders.as_ref() else {
        blocks.push(Status::new("settings.senders.loading", "Loading clients…", true).build(t));
        return blocks;
    };
    let (_, profile_name) = active_profile(state);
    let mut group = SettingGroup::new("settings.block.senders", "Clients")
        .description("Revoked clients are refused at once.");
    if let Some(name) = profile_name {
        group = group.aside(name.to_owned());
    }
    if !senders.is_empty() {
        let revoke_all_label = match profile_name {
            Some(name) => format!("Revoke all in {name}"),
            None => "Revoke all".to_owned(),
        };
        group = group.control(
            Button::new(revoke_all_label)
                .size(Size::Compact)
                .on_press(revoke_all)
                .build(t)
                .key("settings.senders.revoke-all"),
        );
    }
    group = if senders.is_empty() {
        let lead = match profile_name {
            Some(name) => format!("No clients paired with profile “{name}”. Pair one with "),
            None => "No paired clients. Pair one with ".to_owned(),
        };
        let empty = Said::parts([
            Part::Text(lead),
            Part::Code("attn send pair --name <name>".to_owned()),
            Part::Text(" or ".to_owned()),
            Part::Code("attn client pair --name <name>".to_owned()),
            Part::Text(".".to_owned()),
        ]);
        group.row(SettingItem::empty("settings.senders.empty", empty))
    } else {
        group
            .list_keyed("settings.senders.list", "Clients")
            .rows(senders.iter().map(|s| paired_sender(s, t)))
    };
    blocks.push(group.build(t));
    if let Some(error) = &state.window.settings.senders.error {
        blocks.push(Notice::error("settings.senders.error", error.clone()).build(t));
    }
    blocks
}
