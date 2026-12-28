use attn_protocol::{ChatConnection, SetSettingMessage};
use attn_ui::blocks::{Inline, Setup};
use attn_ui::system::{Button, Look, Size, TextInput};
use rune::{ClipboardContent, El, Key, KeyEvent, TextEdit, Tx};

use super::{
    Column, FILTER, Mark, Open, Picker, Purpose, State, Tokens, picker, picker_mut, providers,
    sync_focus, with_open,
};
use crate::accounts::{self, Card, Harness};
use crate::requests::Failure;

const FIELD: &str = "settings.route-picker.key";
const PANE: &str = "settings.route-picker.connection";

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Page {
    #[default]
    Main,
    SignedIn,
    Key,
    SignOut,
    Remove,
}

#[derive(Default)]
pub(super) struct Pane {
    page: Page,
    key: TextEdit,
    submitted: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Action {
    Field,
    Back,
    SignIn,
    SignOut,
    ConfirmOut,
    Key,
    Save,
    Remove,
    ConfirmRemove,
    Cancel,
    Get,
    Usage,
}

impl Action {
    fn key(self) -> String {
        let part = match self {
            Self::Field => return FIELD.into(),
            Self::Back => "back",
            Self::SignIn => "sign-in",
            Self::SignOut => "sign-out",
            Self::ConfirmOut => "confirm-sign-out",
            Self::Key => "edit",
            Self::Save => "save",
            Self::Remove => "remove",
            Self::ConfirmRemove => "confirm-remove",
            Self::Cancel => "cancel",
            Self::Get => "get",
            Self::Usage => "usage",
        };
        format!("{PANE}.{part}")
    }
}

struct Content {
    title: String,
    said: String,
    actions: Vec<(Action, String)>,
}

impl Content {
    fn first(&self) -> String {
        self.actions
            .first()
            .map_or_else(|| FILTER.into(), |(a, _)| a.key())
    }
}

fn checking(state: &State, setting: &str) -> bool {
    state
        .requests
        .waits_for(|r| r["cmd"] == "set_setting" && r["key"] == setting)
}

pub(super) fn signing(state: &State, o: &Open) -> bool {
    o.connection.is_some_and(|c| !c.sign_in.is_empty())
        && matches!(
            state.window.accounts.card(&o.harness()),
            Some(Card::Starting | Card::Shell { .. } | Card::Checking)
        )
}

pub(super) fn shown(o: &Open, c: &ChatConnection) -> bool {
    o.column() == Column::Pane || c.state != "connected" || o.p.purpose == Purpose::Manage
}

pub(super) fn keys_in(state: &State, o: &Open, c: &ChatConnection) -> String {
    if signing(state, o) {
        let h = o.harness();
        if matches!(state.window.accounts.card(&h), Some(Card::Shell { .. })) {
            return h.shell().terminal_key();
        }
        return FILTER.into();
    }
    let controls = content(state, o, c);
    if controls.actions.iter().any(|(a, _)| a.key() == o.p.keys_in) {
        return o.p.keys_in.clone();
    }
    controls.first()
}

fn details(state: &State, c: &ChatConnection, place: &str) -> String {
    let mut lines = Vec::new();
    let paid = c
        .model_group
        .as_ref()
        .map_or_else(String::new, |m| format!(" Pays for {m}."));
    if c.can_sign_out == Some(true) {
        let who = c
            .account
            .as_ref()
            .map_or_else(String::new, |who| format!("{who}, "));
        lines.push(format!(
            "{}: {who}on {place}.{paid}",
            c.payer.as_deref().unwrap_or("Plan")
        ));
        if c.key_set == Some(true) {
            lines.push("API key: Set, and unused while the plan pays.".into());
        }
    } else if c.model_group.is_some() {
        lines.push(format!("API key: Set.{paid}"));
    } else {
        for p in c.payers.iter().flatten() {
            let limits = providers::limits(c, &p.serves, state.window.now_ms)
                .map(providers::used)
                .collect::<Vec<_>>()
                .join(", ");
            let detail = p.detail.as_deref().unwrap_or(&limits);
            lines.push(if detail.is_empty() {
                p.name.clone()
            } else {
                format!("{}: {detail}", p.name)
            });
        }
        if lines.is_empty() {
            lines.push(c.payer.clone().unwrap_or_else(|| "Connected".into()));
        }
    }
    lines.join("\n")
}

fn removal(state: &State, h: &Harness, c: &ChatConnection) -> String {
    let mut lines = Vec::new();
    let machines = crate::machine::Machines::of(&state.facts);
    let mut places = Vec::new();
    for host in std::iter::once("").chain(state.facts.outposts.iter().map(|p| p.id.as_str())) {
        let at = Harness {
            agent: h.agent.clone(),
            host: host.into(),
        };
        let local = providers::connections(state, &at)
            .iter()
            .find(|here| here.id == c.id);
        if local.is_some_and(|here| here.can_sign_out == Some(true)) {
            continue;
        }
        let place = machines.place((!host.is_empty()).then_some(host));
        places.push(place.clone());
        for session in state
            .facts
            .sessions
            .iter()
            .filter(|s| s.host.as_deref().unwrap_or_default() == host)
        {
            let Some(model) = state
                .facts
                .chats
                .get(&session.id)
                .and_then(|chat| chat.state())
                .and_then(|s| s.get("model"))
            else {
                continue;
            };
            if model["harness"] != h.agent {
                continue;
            }
            let Some(id) = model["model"].as_str() else {
                continue;
            };
            if uses(state, &at, c, id) {
                lines.push(format!("{} on {place}", session.label));
            }
        }
    }
    let mut text = Vec::new();
    if !places.is_empty() {
        text.push(format!(
            "The key stops working in attn on {}.",
            places.join(", ")
        ));
    }
    if !lines.is_empty() {
        text.push(format!("Chats that stop: {}.", lines.join(", ")));
    }
    let settings = &state.facts.settings;
    if settings.get("new_chat_harness") == Some(&h.agent)
        && let Some(id) = settings.get("new_chat_model")
        && uses(state, h, c, id)
    {
        text.push(format!("New chats start on {id}."));
    }
    text.push(format!("The key itself stays valid at {}.", c.name));
    text.join(" ")
}

fn uses(state: &State, h: &Harness, c: &ChatConnection, id: &str) -> bool {
    super::catalogs::at(state, &h.host, false, &h.agent, super::CHAT_KIND, true)
        .catalog
        .is_some_and(|list| {
            list.models
                .iter()
                .any(|m| m.id == id && c.serves.contains(&m.provider))
        })
}

fn content(state: &State, o: &Open, c: &ChatConnection) -> Content {
    let h = o.harness();
    let place = crate::setup::machine(&h, &state.facts);
    let name = &c.name;
    let sign = c.sign_in_name.as_deref().unwrap_or(name);
    let page = o.p.pane.page;
    let set = c.key_set == Some(true);
    let console = c.console.as_deref().unwrap_or(name);
    if page == Page::SignOut {
        let models = c.model_group.as_deref().unwrap_or("These models");
        let then = if set {
            format!(
                "Chats that use one go on with your {name} key, which costs money for each answer."
            )
        } else {
            "Chats that use one ask for a model first.".into()
        };
        return Content {
            title: format!("Sign out of {sign} on {place}?"),
            said: format!("{models} stop on your plan here. {then}"),
            actions: vec![
                (Action::Cancel, "Stay signed in".into()),
                (Action::ConfirmOut, "Sign out".into()),
            ],
        };
    }
    if page == Page::Remove {
        return Content {
            title: format!("Remove the {name} key?"),
            said: removal(state, &h, c),
            actions: vec![
                (Action::Cancel, "Keep it".into()),
                (Action::ConfirmRemove, "Remove key".into()),
            ],
        };
    }
    let mut actions = Vec::new();
    let mut said = match c.state.as_str() {
        "connected" => details(state, c, &place),
        "ended" => format!("The {sign} sign-in has ended on {place}"),
        "refused" => format!("{name} refused the key"),
        _ if !c.sign_in.is_empty() => format!("Not connected on {place}"),
        _ => "Not connected".into(),
    };
    let setting = c.key_setting.as_deref().unwrap_or_default();
    let check = state.window.accounts.checks.get(setting);
    let busy = checking(state, setting);
    let connected = c.state == "connected";
    let key = page == Page::Key || (!connected && (c.sign_in.is_empty() || c.state == "refused"));
    if key {
        if connected {
            said = if set {
                "API key: Set"
            } else {
                "Add an API key"
            }
            .into();
        }
        let label = if set {
            "Paste the new key".into()
        } else {
            format!("Paste an {name} API key")
        };
        actions.push((Action::Field, label));
        let save = if busy {
            format!("Asking {name}…")
        } else if matches!(check, Some(Err(_))) {
            "Ask again".into()
        } else if set {
            "Replace".into()
        } else {
            "Connect".into()
        };
        actions.push((Action::Save, save));
        if c.key_page.is_some() {
            actions.push((Action::Get, format!("Get a key in {console}")));
        }
        if page == Page::Key {
            actions.push((Action::Cancel, "Back".into()));
        }
        if set && !connected {
            actions.push((Action::Remove, "Remove key…".into()));
        }
    } else {
        if connected && o.p.purpose != Purpose::Manage {
            actions.push((Action::Back, "Back to the models".into()));
        }
        if !c.sign_in.is_empty() {
            if !connected || c.can_sign_out != Some(true) {
                actions.push((Action::SignIn, format!("Sign in with {sign}")));
            }
            if c.can_sign_out == Some(true) && (connected || set) {
                actions.push((
                    Action::SignOut,
                    if connected {
                        "Sign out…".into()
                    } else {
                        "Sign out and use the key…".into()
                    },
                ));
            }
        }
        if c.key_setting.is_some() && (connected || !set) {
            actions.push((
                Action::Key,
                if !connected {
                    "Use an API key"
                } else if set {
                    "Replace key"
                } else {
                    "Add an API key"
                }
                .into(),
            ));
        }
        if set {
            actions.push((Action::Remove, "Remove key…".into()));
        }
        if c.usage_page.is_some()
            && connected
            && (c.sign_in_name.is_none() || c.can_sign_out == Some(true))
        {
            actions.push((
                Action::Usage,
                if c.sign_in_name.is_some() {
                    format!("Manage usage in {sign}")
                } else {
                    format!("Open {console}")
                },
            ));
        }
    }
    if !c.sign_in.is_empty()
        && let Some(Card::Failed(why)) = state.window.accounts.card(&h)
    {
        said = why.into();
    }
    if !c.sign_in.is_empty()
        && let Some(why) = state.window.accounts.failure(&h)
    {
        said = why.into();
    }
    if let Some(Err(why)) = check {
        said = why.clone();
    }
    Content {
        title: name.clone(),
        said,
        actions,
    }
}

pub(super) fn draw(state: &State, o: &Open, c: &ChatConnection, t: &Tokens) -> El {
    let content = content(state, o, c);
    let mut setup = Setup::new(PANE, content.title, content.said);
    let group = c.state == "connected" && o.p.pane.page != Page::Key
        || matches!(o.p.pane.page, Page::SignOut | Page::Remove);
    let mut buttons = Inline::loose().justify_center();
    if !matches!(o.p.pane.page, Page::SignOut | Page::Remove) {
        setup = setup.mark(providers::mark(state, c));
    }
    let busy = c.key_setting.as_deref().is_some_and(|s| checking(state, s));
    for (i, (action, label)) in content.actions.into_iter().enumerate() {
        let key = action.key();
        if action == Action::Field {
            let input = TextInput::new(&o.p.pane.key)
                .key(key)
                .secure()
                .label(label.clone())
                .placeholder(label)
                .width(None)
                .on_edit(|state: &mut State| &mut picker_mut(state).unwrap().pane.key)
                .on_focus_change(|state: &mut State, focused, _| {
                    if focused && let Some(p) = picker_mut(state) {
                        p.column = Column::Pane;
                        p.keys_in = FIELD.into();
                    }
                })
                .on_change(changed)
                .on_key(on_key)
                .on_submit(|state: &mut State, tx: &mut Tx| run(state, Action::Save, tx))
                .build(attn_ui::kit(t));
            setup = setup.line(input);
            continue;
        }
        let look = match action {
            Action::Remove | Action::SignOut | Action::ConfirmOut | Action::ConfirmRemove => {
                Look::Danger
            }
            Action::Get | Action::Usage => Look::Quiet,
            Action::Save => Look::Primary,
            _ if i == 0 => Look::Primary,
            _ => Look::Plain,
        };
        let button = Button::new(label).look(look);
        let button = if action == Action::Back {
            button.keycap(super::connection_chord())
        } else if look == Look::Primary {
            button.keycap("↩")
        } else {
            button
        };
        let button = button
            .size(Size::Compact)
            .disabled(
                busy && matches!(
                    action,
                    Action::Save | Action::ConfirmRemove | Action::Remove
                ),
            )
            .on_press(move |state: &mut State, tx: &mut Tx| run(state, action, tx))
            .build(t);
        let button = El::from(button).key(key).on_key(on_key);
        if group {
            buttons = buttons.child(button);
        } else {
            setup = setup.line(button);
        }
    }
    if group {
        setup = setup.line(buttons);
    }
    setup.build(t).min_w(0.0).grow(1.0)
}

fn changed(state: &mut State, _: &mut Tx) {
    if let Some(p) = picker_mut(state) {
        p.pane.submitted = None;
    }
    leave(state);
}

pub(super) fn leave(state: &mut State) {
    if !state.window.accounts.checks.is_empty()
        && let Some(key) = with_open(state, |o| o.connection?.key_setting.clone()).flatten()
    {
        state.window.accounts.checks.remove(&key);
    }
}

pub(super) fn paste(state: &mut State, content: &ClipboardContent, tx: &mut Tx) -> bool {
    let reading = with_open(state, |o| {
        !o.rules.one_shot
            && o.rules.harnesses.iter().any(|h| {
                h.chat
                    && state
                        .window
                        .accounts
                        .first_read(&super::harness_at(o.rules, &h.id))
            })
    });
    if reading == Some(true) {
        state.window.notify(
            "attn is still reading your connections. Paste again in a moment.".into(),
            tx,
        );
        return true;
    }
    let text = content.text().trim();
    let hit = with_open(state, |o| {
        o.sources
            .iter()
            .filter(|r| !r.disabled)
            .flat_map(|r| {
                providers::for_source(state, o.rules, &r.source)
                    .iter()
                    .map(move |c| (r, c))
            })
            .flat_map(|(r, c)| {
                c.key_starts
                    .iter()
                    .flatten()
                    .map(move |prefix| (r, c, prefix))
            })
            .filter(|(_, _, prefix)| text.starts_with(prefix.as_str()))
            .max_by_key(|(_, _, prefix)| prefix.len())
            .map(|(r, c, _)| (r.source.clone(), c.id.clone(), r.setup))
    })
    .flatten();
    let Some((source, id, setup)) = hit else {
        return false;
    };
    super::provider(state, source, id, false, tx);
    if let Some(p) = picker_mut(state) {
        if setup.is_some() {
            p.column = Column::Setup;
        } else {
            p.column = Column::Pane;
            p.pane.page = Page::Key;
            p.pane.key = TextEdit::new(text);
        }
    }
    changed(state, tx);
    sync_focus(state, tx);
    true
}

fn page(state: &mut State, page: Page, tx: &mut Tx) {
    if let Some(p) = picker_mut(state) {
        p.column = Column::Pane;
        p.keys_in.clear();
        p.pane = Pane {
            page,
            ..Pane::default()
        };
    }
    sync_focus(state, tx);
}

fn back(state: &mut State, tx: &mut Tx) {
    let Some((connected, subpage)) = with_open(state, |o| {
        (
            o.connection.is_some_and(|c| c.state == "connected"),
            matches!(o.p.pane.page, Page::Key | Page::Remove | Page::SignOut),
        )
    }) else {
        return;
    };
    if subpage {
        page(state, Page::Main, tx);
        return;
    }
    if let Some(p) = picker_mut(state) {
        p.column = if connected && p.purpose != Purpose::Manage {
            Column::Models
        } else {
            Column::Providers
        };
        p.pane = Pane::default();
    }
    sync_focus(state, tx);
}

pub(super) fn toggle(state: &mut State, tx: &mut Tx) {
    if picker(state).is_some_and(|p| p.column == Column::Pane) {
        back(state, tx);
    } else {
        page(state, Page::Main, tx);
    }
}

fn on_key(state: &mut State, key: &KeyEvent, tx: &mut Tx) -> bool {
    if key.is_command('e') && !key.mods.shift && !key.mods.alt {
        toggle(state, tx);
        return true;
    }
    if key.key == Key::Escape {
        back(state, tx);
        return true;
    }
    if key.key == Key::Enter && key.mods == rune::Mods::default() && tx.focused() != Some(FIELD) {
        let action = with_open(state, |o| {
            content(state, o, o.connection?)
                .actions
                .into_iter()
                .find(|(a, _)| Some(a.key().as_str()) == tx.focused())
                .map(|(a, _)| a)
        })
        .flatten();
        if let Some(action) = action
            && !tx.key_repeat()
        {
            run(state, action, tx);
        }
        return true;
    }
    if key.key == Key::Tab {
        let focused = tx.focused().unwrap_or_default();
        let next = with_open(state, |o| {
            let controls = content(state, o, o.connection?).actions;
            let index = controls.iter().position(|(a, _)| a.key() == focused)?;
            let step = if key.mods.shift {
                controls.len() - 1
            } else {
                1
            };
            Some(controls[(index + step) % controls.len()].0.key())
        })
        .flatten();
        if let Some(next) = next {
            if let Some(p) = picker_mut(state) {
                p.keys_in = next.clone();
            }
            tx.focus(next, true);
            return true;
        }
    }
    if key.key == Key::Left && tx.focused() != Some(FIELD) {
        back(state, tx);
        return true;
    }
    false
}

fn run(state: &mut State, action: Action, tx: &mut Tx) {
    let Some((h, c)) = with_open(state, |o| Some((o.harness(), o.connection?.clone()))).flatten()
    else {
        return;
    };
    match action {
        Action::Field => {}
        Action::Cancel | Action::Back => back(state, tx),
        Action::Key => page(state, Page::Key, tx),
        Action::SignOut => page(state, Page::SignOut, tx),
        Action::Remove => page(state, Page::Remove, tx),
        Action::Save | Action::ConfirmRemove => {
            save(state, h, c, action == Action::ConfirmRemove, tx)
        }
        Action::SignIn => {
            page(state, Page::Main, tx);
            accounts::sign_in(state, h, tx);
        }
        Action::ConfirmOut => {
            page(state, Page::Main, tx);
            accounts::sign_out(state, h, tx);
        }
        Action::Get | Action::Usage => {
            let url = if action == Action::Get {
                c.key_page
            } else {
                c.usage_page
            };
            if let Some(url) = url
                && let Err(why) = tx.open_url(&url)
            {
                state.window.notify(why.to_string(), tx);
            }
        }
    }
}

fn save(state: &mut State, h: Harness, c: ChatConnection, remove: bool, tx: &mut Tx) {
    let Some(setting) = c.key_setting else { return };
    let Some(p) = picker(state) else { return };
    if checking(state, &setting) {
        return;
    }
    let value = if remove && p.pane.page == Page::Remove {
        String::new()
    } else {
        let key = p.pane.key.text.trim();
        if key.is_empty() {
            return;
        }
        key.to_owned()
    };
    state.window.accounts.checks.remove(&setting);
    let name = c.name;
    let id = state.next_request_id();
    if let Some(p) = picker_mut(state) {
        p.pane.submitted = Some(id.clone());
    }
    state.ask_as(
        id.clone(),
        &SetSettingMessage {
            key: setting.clone(),
            value,
            request_id: Some(id.clone()),
            ..SetSettingMessage::new()
        },
        move |state, answer, tx| {
            let here = picker_mut(state).is_some_and(|p| {
                if p.pane.submitted.as_ref() != Some(&id) {
                    return false;
                }
                p.pane.submitted = None;
                true
            });
            let result = match answer.settled() {
                Ok(reply) => {
                    if here && let Some(p) = picker_mut(state) {
                        p.pane = Pane::default();
                        if !remove {
                            connected(p);
                        }
                    }
                    accounts::reread(state, |other| other.agent == h.agent, tx);
                    if remove {
                        None
                    } else {
                        Some(Ok(reply.body["notice"].as_str().map_or_else(
                            || format!("{name} accepted the key."),
                            str::to_owned,
                        )))
                    }
                }
                Err(Failure::Refused(why)) => {
                    if here
                        && !remove
                        && let Some(p) = picker_mut(state)
                    {
                        p.keys_in = FIELD.into();
                        let key = &mut p.pane.key;
                        key.set_selection(0, key.text.len());
                        tx.focus(FIELD, true);
                    }
                    Some(Err(why))
                }
                Err(Failure::Lost(_)) => None,
            };
            if let Some(result) = result {
                state.window.accounts.checks.insert(setting, result);
            }
            sync_focus(state, tx);
        },
        tx,
    );
}

pub(crate) fn account_arriving(
    state: &mut State,
    h: &Harness,
    account: &attn_protocol::ChatProvider,
) {
    let Some(known) = account
        .connections
        .as_deref()
        .filter(|_| account.status != "unavailable")
    else {
        return;
    };
    let became_connected = with_open(state, |o| {
        let c = o.connection?;
        let new = known.iter().find(|here| here.id == c.id)?;
        Some(
            o.harness() == *h
                && o.column() == Column::Pane
                && !o.searching()
                && !signing(state, o)
                && c.state != "connected"
                && new.state == "connected",
        )
    })
    .flatten()
    .unwrap_or_default();
    if became_connected && let Some(p) = picker_mut(state) {
        if p.pane.key.text.is_empty() {
            p.pane = Pane::default();
            connected(p);
        } else {
            p.pane.page = Page::Key;
        }
    }
}

pub(crate) fn signed_in(state: &mut State, h: &Harness) {
    if with_open(state, |o| {
        o.harness() == *h
            && o.column() == Column::Pane
            && o.connection.is_some_and(|c| !c.sign_in.is_empty())
    })
    .unwrap_or_default()
        && let Some(p) = picker_mut(state)
    {
        p.pane = Pane {
            page: Page::SignedIn,
            ..Pane::default()
        };
        connected(p);
    }
}

pub(super) fn notice(state: &State, o: &Open) -> Option<String> {
    let c = o.connection?;
    if o.searching() || c.state != "connected" {
        return None;
    }
    if o.p.pane.page == Page::SignedIn && c.can_sign_out == Some(true) {
        let machine = crate::setup::machine(&o.harness(), &state.facts);
        let who = c
            .account
            .as_ref()
            .map_or_else(String::new, |a| format!(" as {a}"));
        return Some(format!(
            "Connected on {machine}{who}. Your {} pays.",
            c.payer.as_ref()?
        ));
    }
    state
        .window
        .accounts
        .checks
        .get(c.key_setting.as_ref()?)?
        .as_ref()
        .ok()
        .cloned()
}

fn connected(p: &mut Picker) {
    if p.purpose != Purpose::Manage {
        p.column = Column::Models;
        p.model = Some(Mark::Empty);
        p.effort = None;
        if p.purpose == Purpose::Send {
            p.purpose = Purpose::Choose;
        }
    }
}
