use std::collections::{BTreeMap, HashMap};

use attn_protocol::{GetSettingsMessage, SettingsReadResultMessage};
use attn_ui::Tokens;
use attn_ui::blocks::{Block, Notice, SettingGroup, SettingItem, Status};
use attn_ui::system::{Button, Look, Size};
use rune::{El, Tx};

use super::autosave::{self, Codec, PLAIN, TRIMMED};
use super::controls::{TextRow, segmented, setting_switch};
use super::route::{self, Route, RouteHarness, Rules, Target};
use crate::State;
use crate::accounts::{self, Card, Harness};
use crate::harness::catalog::{self, CHAT_KIND};
use crate::picker::{LAUNCHER_LISTS, Lists};
use crate::requests::Answer;

const HARNESS: &str = "new_chat_harness";
const MODEL: &str = "new_chat_model";
const EFFORT: &str = "new_chat_effort";
const YOUR_NAME: &str = "your_name";
const IDLE_COMPACTION: &str = "chat_idle_compaction";

#[derive(Default)]
pub(super) struct Chat {
    reads: HashMap<String, Read>,
}

enum Read {
    Reading,
    Answered,
    Refused { why: String, under: accounts::Reach },
}

pub(super) fn forget(state: &mut State) {
    state.window.settings.chat.reads.clear();
}

pub(crate) fn open(state: &State) -> bool {
    super::is_open(state) && state.window.settings.section == super::Section::Chat
}

fn chat_harnesses(state: &State) -> impl Iterator<Item = &attn_protocol::Harness> {
    (state.facts.harnesses.iter()).filter(|h| h.chat.as_ref().is_some_and(|a| a.offered))
}

fn executable_key(harness: &str) -> String {
    format!("{harness}_{CHAT_KIND}_executable")
}

pub(super) fn fields(state: &State) -> Vec<(String, Codec)> {
    [
        (HARNESS.to_owned(), TRIMMED),
        (MODEL.to_owned(), TRIMMED),
        (EFFORT.to_owned(), PLAIN),
        (YOUR_NAME.to_owned(), TRIMMED),
    ]
    .into_iter()
    .chain(chat_harnesses(state).map(|h| (executable_key(&h.id), PLAIN)))
    .collect()
}

pub(crate) fn target() -> Target {
    Target {
        id: "new-chat".to_owned(),
        read: read_route,
        write: write_route,
    }
}

fn read_route(state: &State, _: &str) -> Option<(Route, Rules)> {
    let drafts = &state.window.settings.autosave;
    let harnesses: Vec<RouteHarness> = chat_harnesses(state)
        .map(|h| RouteHarness::through(h, CHAT_KIND))
        .collect();
    Some((
        Route::new(
            drafts.draft(HARNESS),
            drafts.draft(MODEL),
            drafts.draft(EFFORT),
        ),
        Rules {
            harnesses,
            ..Rules::default()
        },
    ))
}

fn write_route(state: &mut State, _: &str, route: Route, tx: &mut Tx) {
    for (key, value) in [
        (HARNESS, &route.harness),
        (MODEL, &route.model),
        (EFFORT, &route.effort),
    ] {
        autosave::apply(state, key, value, tx);
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum StartOffer {
    Asked,
    Taken,
}

pub(crate) struct StartTaken {
    switch: String,
    before: Route,
}

pub(super) fn start_offer(state: &State, session: &str, model: &str) -> Option<StartOffer> {
    let switch = last_switch(state, session)?;
    let start_on = saved(state, MODEL);
    if start_on.is_empty() {
        return Some(StartOffer::Asked);
    }
    let taken = (state.window.desk.chats.talks.get(session))?
        .start_taken
        .as_ref()?;
    (taken.switch == switch && start_on == model).then_some(StartOffer::Taken)
}

fn saved<'a>(state: &'a State, key: &str) -> &'a str {
    state.facts.settings.get(key).map_or("", String::as_str)
}

fn last_switch<'a>(state: &'a State, session: &str) -> Option<&'a str> {
    let last = state.facts.chats.get(session)?.rows().next_back()?;
    (last.value()["event"] == "model").then(|| last.id())
}

pub(crate) fn start_on(state: &mut State, session: &str, tx: &mut Tx) {
    let target = crate::chat::model_target(session);
    let Some((route, _)) = (target.read)(state, &target.id) else {
        return;
    };
    let taken = last_switch(state, session).map(|switch| StartTaken {
        switch: switch.to_owned(),
        before: Route::new(
            saved(state, HARNESS),
            saved(state, MODEL),
            saved(state, EFFORT),
        ),
    });
    if let Some(talk) = state.window.desk.chats.talks.get_mut(session) {
        talk.start_taken = taken;
    }
    write_route(state, "", route, tx);
}

pub(crate) fn undo_start_on(state: &mut State, session: &str, tx: &mut Tx) {
    let talk = state.window.desk.chats.talks.get_mut(session);
    if let Some(taken) = talk.and_then(|talk| talk.start_taken.take()) {
        write_route(state, "", taken.before, tx);
    }
}

pub(super) fn payers_away(state: &State, agent: &str, model: &str, home: &str) -> String {
    let machines = crate::machine::Machines::of(&state.facts);
    let mut places = String::new();
    for host in outposts(state) {
        let at = Harness {
            host: host.into(),
            agent: agent.into(),
        };
        if let Some(route::providers::Availability::Answer(_, _, payer)) =
            route::providers::availability(state, &at, model)
            && payer.label != home
        {
            places.push_str(&format!(
                " · {} on {}",
                payer.label,
                machines.place(Some(host))
            ));
        }
    }
    places
}

fn outposts(state: &State) -> impl Iterator<Item = &str> {
    (state.facts.outposts.iter())
        .filter(|outpost| outpost.reach == attn_protocol::OutpostReach::Reachable)
        .map(|outpost| outpost.id.as_str())
}

fn harnesses(state: &State) -> Vec<Harness> {
    let machines = std::iter::once(String::new()).chain(outposts(state).map(str::to_owned));
    let chats: Vec<&str> = chat_harnesses(state).map(|h| h.id.as_str()).collect();
    machines
        .flat_map(|host| {
            chats.iter().map(move |agent| Harness {
                host: host.clone(),
                agent: (*agent).to_owned(),
            })
        })
        .collect()
}

pub(crate) fn discover_payer(state: &mut State, harness: &Harness, tx: &mut Tx) {
    let fields = &state.window.settings.autosave;
    if open(state)
        && !harness.host.is_empty()
        && fields.draft(HARNESS) == harness.agent
        && !fields.draft(MODEL).is_empty()
        && !route::providers::connections(state, harness).is_empty()
    {
        super::catalogs::discover_at(
            state,
            &harness.host,
            false,
            &harness.agent,
            CHAT_KIND,
            false,
            tx,
        );
    }
}

pub(super) fn follow(state: &mut State, tx: &mut Tx) {
    if !open(state) {
        return;
    }
    for harness in harnesses(state) {
        if state.window.accounts.listed(&harness).is_none() {
            accounts::list(state, harness, false, tx);
        } else {
            discover_payer(state, &harness, tx);
        }
    }
    if state.facts.connection != attn_client::Connection::Connected {
        return;
    }
    let facts = &state.facts;
    (state.window.settings.chat.reads).retain(|outpost, read| match read {
        Read::Refused { under, .. } => *under == accounts::reach(facts, outpost),
        Read::Reading | Read::Answered => true,
    });
    let unread: Vec<String> = outposts(state)
        .filter(|outpost| !state.window.settings.chat.reads.contains_key(*outpost))
        .map(str::to_owned)
        .collect();
    for outpost in unread {
        read_settings(state, outpost, tx);
    }
}

fn read_settings(state: &mut State, outpost: String, tx: &mut Tx) {
    let reads = &mut state.window.settings.chat.reads;
    reads.insert(outpost.clone(), Read::Reading);
    let machine = outpost.clone();
    let under = accounts::reach(&state.facts, &outpost);
    state.ask(
        |request_id| GetSettingsMessage {
            request_id: Some(request_id),
            machine: Some(machine),
            ..GetSettingsMessage::new()
        },
        move |state: &mut State, answer, _tx: &mut Tx| {
            let read = answer
                .parse::<SettingsReadResultMessage>()
                .filter(|read| read.success);
            let reads = &mut state.window.settings.chat.reads;
            if !matches!(reads.get(&outpost), Some(Read::Reading)) {
                return;
            }
            let Some(read) = read else {
                if matches!(answer, Answer::NotSent | Answer::Dropped) {
                    reads.remove(&outpost);
                } else {
                    let why = answer.outcome().err().unwrap_or_default();
                    reads.insert(outpost, Read::Refused { why, under });
                }
                super::invalidate(state);
                return;
            };
            let settings: BTreeMap<String, String> = (read.settings.into_iter())
                .flat_map(|list| list.entries)
                .filter_map(|entry| Some((entry.key, entry.value?)))
                .collect();
            let keys: Vec<String> = chat_harnesses(state)
                .map(|h| executable_key(&h.id))
                .collect();
            let fields = &mut state.window.settings.autosave;
            for key in keys {
                fields.ensure_on(&outpost, &key, &settings, PLAIN);
            }
            fields.sync_on(&outpost, &settings);
            state
                .window
                .settings
                .chat
                .reads
                .insert(outpost, Read::Answered);
            super::invalidate(state);
        },
        tx,
    );
}

fn answered(state: &State) -> Vec<Harness> {
    (harnesses(state).into_iter())
        .filter(|harness| state.window.accounts.listed(harness).is_some())
        .collect()
}

fn row_key(harness: &Harness) -> String {
    let host = if harness.host.is_empty() {
        "home"
    } else {
        harness.host.as_str()
    };
    format!("settings.chat.{host}.{}", harness.agent)
}

pub(super) fn providers_key(h: &Harness) -> String {
    format!("{}.providers", row_key(h))
}

fn draws_setup(state: &State, harness: &Harness) -> bool {
    !matches!(
        state.window.accounts.card(harness),
        None | Some(Card::SignedOut | Card::NotInstalled { .. })
    )
}

pub(crate) fn setups_shown(state: &State) -> Vec<(String, Harness)> {
    if !open(state) {
        return Vec::new();
    }
    (answered(state).into_iter())
        .filter(|harness| draws_setup(state, harness))
        .map(|harness| (format!("{}.cancel", row_key(&harness)), harness))
        .collect()
}

type Run = fn(&mut State, Harness, &mut Tx);

fn stop(state: &mut State, harness: Harness, tx: &mut Tx) {
    accounts::stop(state, &harness, tx);
}

/// How tall a harness's setup stands under its row (~17 visible terminal rows after chrome).
const SETUP_TALL: f32 = 440.0;

fn status(state: &State, harness: &Harness) -> (String, Vec<(String, Look, &'static str, Run)>) {
    let accounts = &state.window.accounts;
    let listed = accounts.listed(harness);
    let signing = if accounts.signing_out(harness) {
        "Signing out"
    } else {
        "Signing in"
    };
    let (said, mut actions): (String, Vec<(String, Look, &'static str, Run)>) =
        match (accounts.card(harness), listed.map(|p| &p.status)) {
            (Some(Card::Installing { .. } | Card::InstallFailed(_)), _) => {
                return ("Installing".to_owned(), Vec::new());
            }
            _ if accounts.updating(harness) => {
                return (
                    "Updating".to_owned(),
                    vec![(
                        "Cancel".to_owned(),
                        Look::Plain,
                        "cancel",
                        accounts::cancel_install as Run,
                    )],
                );
            }
            (Some(Card::Shell { .. } | Card::Starting), _) => {
                return (
                    signing.to_owned(),
                    vec![("Cancel".to_owned(), Look::Plain, "cancel", stop as Run)],
                );
            }
            _ if draws_setup(state, harness) => return (signing.to_owned(), Vec::new()),
            (_, Some(status))
                if *status != attn_protocol::ChatProviderStatus::NotInstalled
                    && !route::providers::connections(state, harness).is_empty() =>
            {
                let summary = if *status == attn_protocol::ChatProviderStatus::Unavailable {
                    listed
                        .and_then(|p| p.message.clone())
                        .unwrap_or_else(|| "Not available".to_owned())
                } else {
                    route::providers::connections(state, harness)
                        .iter()
                        .map(|c| {
                            let (status, _) = route::providers::status(c, state.window.now_ms);
                            format!("{}: {status}", c.name)
                        })
                        .collect::<Vec<_>>()
                        .join(" · ")
                };
                (
                    summary,
                    vec![(
                        "Providers".into(),
                        Look::Plain,
                        "providers",
                        route::manage as Run,
                    )],
                )
            }
            (_, Some(attn_protocol::ChatProviderStatus::Ready)) => (
                [
                    listed
                        .and_then(|p| p.account.as_deref())
                        .unwrap_or("Signed in"),
                    listed
                        .and_then(|p| p.message.as_deref())
                        .unwrap_or_default(),
                ]
                .into_iter()
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>()
                .join(". "),
                listed
                    .is_some_and(accounts::answers_without_its_sign_in)
                    .then(|| sign_in(Look::Plain))
                    .into_iter()
                    .collect(),
            ),
            (_, Some(attn_protocol::ChatProviderStatus::Unconfirmed)) => (
                "Does not say whether you are signed in".to_owned(),
                vec![sign_in(Look::Plain)],
            ),
            (_, Some(attn_protocol::ChatProviderStatus::SignedOut)) => (
                listed
                    .and_then(|p| p.message.clone())
                    .unwrap_or_else(|| "Not connected".to_owned()),
                vec![sign_in(Look::Primary)],
            ),
            (_, Some(attn_protocol::ChatProviderStatus::NotInstalled)) => {
                let download = (
                    listed
                        .and_then(|p| p.version.as_deref())
                        .map_or_else(|| "Download".to_owned(), |v| format!("Download {v}")),
                    Look::Primary,
                    "install",
                    accounts::install as Run,
                );
                if listed.and_then(|p| p.can_install) == Some(true) {
                    return ("Not installed".to_owned(), vec![download]);
                }
                return (
                    listed
                        .and_then(|p| p.message.clone())
                        .unwrap_or_else(|| "Not installed".to_owned()),
                    Vec::new(),
                );
            }
            _ => (
                listed
                    .and_then(|p| p.message.clone())
                    .unwrap_or_else(|| "Not available".to_owned()),
                Vec::new(),
            ),
        };
    let Some(listed) = listed else {
        return (said, actions);
    };
    if let Some(version) = &listed.update {
        actions.push((
            format!("Update to {version}"),
            Look::Plain,
            "update",
            accounts::install as Run,
        ));
    }
    if listed.can_remove == Some(true) {
        actions.push((
            "Remove".to_owned(),
            Look::Plain,
            "remove",
            accounts::remove as Run,
        ));
    }
    if listed.can_sign_out == Some(true) && listed.connections.is_none() {
        actions.push((
            "Sign out".to_owned(),
            Look::Plain,
            "sign_out",
            accounts::sign_out as Run,
        ));
    }
    let version = listed
        .version
        .as_deref()
        .filter(|_| listed.can_remove == Some(true) || listed.connections.is_some());
    let said = match version {
        Some(version) => format!("{said} · {version}"),
        None => said,
    };
    (
        accounts.failure(harness).map_or(said, str::to_owned),
        actions,
    )
}

fn sign_in(look: Look) -> (String, Look, &'static str, Run) {
    (
        "Connect".to_owned(),
        look,
        "sign_in",
        accounts::sign_in as Run,
    )
}

fn row(state: &State, harness: &Harness, scale: f32, t: &Tokens) -> SettingItem {
    let key = row_key(harness);
    let (said, actions) = status(state, harness);
    let shell_cancel = actions.len() == 1
        && matches!(
            state.window.accounts.card(harness),
            Some(Card::Shell { .. } | Card::Starting)
        );
    let buttons = actions.into_iter().map(|(label, look, name, run)| {
        let pressed = harness.clone();
        El::from(
            Button::new(label)
                .look(look)
                .size(Size::Compact)
                .on_press(move |state: &mut State, tx: &mut Tx| run(state, pressed.clone(), tx))
                .build(t),
        )
        .key(format!("{key}.{name}"))
    });
    let setup_key = format!("{key}.setup");
    let place = crate::setup::Place {
        key: &setup_key,
        draws_shell: route::setup_shown(state).is_none_or(|(_, shown)| shown != *harness),
        inset_shell: false,
        scale,
    };
    let setup = draws_setup(state, harness)
        .then(|| crate::setup::view(state, &place, harness, t).map(|setup| setup.h(SETUP_TALL)))
        .flatten();
    let keep_cancel_beside = shell_cancel && setup.is_some();
    let name = catalog::name(&state.facts.harnesses, &harness.agent);
    SettingItem::item(key.clone(), name)
        .subtitle_keyed(format!("{key}.status"), said, t)
        .actions(buttons)
        .keep_actions_beside(keep_cancel_beside)
        .under(setup)
}

const LISTS_SAID: &[(&str, &str)] = &[
    (Lists::ClisFirst.value(), "CLIs first"),
    (Lists::ChatsFirst.value(), "Chats first"),
    (Lists::Clis.value(), "CLIs only"),
    (Lists::Chats.value(), "Chats only"),
];

fn new_chats(state: &State, t: &Tokens) -> Block {
    SettingGroup::new("settings.chat.new", "New chats")
        .row(SettingItem::new(
            "settings.chat.launcher-lists",
            "Launcher starts",
            segmented(
                LAUNCHER_LISTS,
                "Launcher starts",
                LISTS_SAID,
                Lists::saved(&state.facts.settings).value(),
                t,
                |state, value, tx| autosave::apply(state, LAUNCHER_LISTS, value, tx),
            ),
        ))
        .row(SettingItem::new(
            "settings.chat.start-on",
            "Start on",
            route::row_chip(state, t, target(), "New chats start on"),
        ))
        .build(t)
}

fn compaction(state: &State, t: &Tokens) -> Block {
    let name = "Autocompact idle Claude chats";
    SettingGroup::new("settings.chat.compaction", "Compaction")
        .row(
            SettingItem::new(
                "settings.chat.idle-compaction",
                name,
                setting_switch(state, IDLE_COMPACTION, name, t),
            )
            .copy("Summarizes long chats while they sit quiet, so your next message costs less."),
        )
        .build(t)
}

fn you(state: &State, t: &Tokens) -> Block {
    SettingGroup::new("settings.chat.you", "You")
        .row(
            TextRow::new(YOUR_NAME, "Your name")
                .placeholder("Login name")
                .build(state, t),
        )
        .build(t)
}

fn machines(state: &State, scale: f32, t: &Tokens) -> Vec<Block> {
    let machines = crate::machine::Machines::of(&state.facts);
    let mut sections: Vec<(String, Vec<Harness>)> = Vec::new();
    for harness in answered(state) {
        match sections.last_mut() {
            Some((host, rows)) if *host == harness.host => rows.push(harness),
            _ => sections.push((harness.host.clone(), vec![harness])),
        }
    }
    (sections.into_iter())
        .map(|(host, rows)| {
            let host_key = if host.is_empty() {
                "home"
            } else {
                host.as_str()
            };
            let title = format!(
                "Agents on {}",
                machines.place(Some(host.as_str()).filter(|h| !h.is_empty()))
            );
            (rows.iter())
                .fold(
                    SettingGroup::new(format!("settings.chat.{host_key}"), title),
                    |group, harness| group.row(row(state, harness, scale, t)),
                )
                .build(t)
        })
        .collect()
}

fn advanced(state: &State, t: &Tokens) -> Vec<Block> {
    let machines = crate::machine::Machines::of(&state.facts);
    let programs = |group: SettingGroup, field: &dyn Fn(&str) -> String| {
        chat_harnesses(state)
            .fold(group, |group, h| {
                group.row(
                    TextRow::new(field(&executable_key(&h.id)), h.name.clone())
                        .placeholder("PATH or attn download")
                        .build(state, t),
                )
            })
            .build(t)
    };
    let home = programs(
        SettingGroup::new("settings.chat.advanced.home", "Advanced")
            .description(format!("Chat executables on {}.", machines.place(None))),
        &str::to_owned,
    );
    let outposts = outposts(state).map(|outpost| {
        let place = machines.place(Some(outpost));
        let group = SettingGroup::new(
            format!("settings.chat.advanced.{outpost}"),
            format!("Advanced on {place}"),
        );
        match state.window.settings.chat.reads.get(outpost) {
            Some(Read::Answered) => programs(
                group.description(format!("Chat executables on {place}.")),
                &|key| autosave::on_machine(outpost, key),
            ),
            Some(Read::Refused { why, .. }) => group
                .row(SettingItem::block(
                    format!("settings.chat.advanced.{outpost}.refused"),
                    Notice::warn(
                        format!("settings.chat.advanced.{outpost}.error"),
                        format!("Could not read executables on {place}: {why}"),
                    )
                    .build(t),
                ))
                .build(t),
            Some(Read::Reading) | None => group
                .row(SettingItem::block(
                    format!("settings.chat.advanced.{outpost}.reading"),
                    Status::new(
                        format!("settings.chat.advanced.{outpost}.loading"),
                        format!("Reading executables on {place}…"),
                        true,
                    )
                    .build(t),
                ))
                .build(t),
        }
    });
    std::iter::once(home).chain(outposts).collect()
}

pub(super) fn page(state: &State, scale: f32, t: &Tokens) -> Vec<Block> {
    [new_chats(state, t), compaction(state, t), you(state, t)]
        .into_iter()
        .chain(machines(state, scale, t))
        .chain(advanced(state, t))
        .collect()
}
