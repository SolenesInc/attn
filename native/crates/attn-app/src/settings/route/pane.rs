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
    submission: Submission,
}

#[derive(Default, PartialEq, Eq)]
enum Submission {
    #[default]
    Idle,
    Checking(String),
    AwaitingAccount,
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
            c.payer.as_deref().unwrap_or(&c.name)
        ));
        if c.key_set == Some(true) {
            lines.push("API key: Set, and unused while you are signed in.".into());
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
    }
    lines.join("\n")
}

fn removal(
    state: &State,
    h: &Harness,
    connections: &[ChatConnection],
    c: &ChatConnection,
) -> String {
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
        places.push(place);
    }
    let mut text = Vec::new();
    if !places.is_empty() {
        let places = match places.as_slice() {
            [a, b] => format!("{a} and {b}"),
            _ => places.join(", "),
        };
        text.push(format!(
            "The key stops working in attn on {places}. Chats on its models stop until you choose another model."
        ));
    }
    let settings = &state.facts.settings;
    if settings.get("new_chat_harness") == Some(&h.agent)
        && let Some(id) = settings.get("new_chat_model")
        && let Some(catalog) =
            super::catalogs::at(state, &h.host, false, &h.agent, super::CHAT_KIND, true).catalog
        && let Some(model) = catalog.models.iter().find(|m| &m.id == id)
        && providers::serving(connections, &model.provider)
            .is_some_and(|on| on.key_setting == c.key_setting)
    {
        text.push(format!(
            "New chats start on {}.",
            super::display_name(model)
        ));
    }
    text.push(format!(
        "The key itself stays valid at {}.",
        providers::on_the_key(connections, c)
    ));
    text.join(" ")
}

fn content(state: &State, o: &Open, c: &ChatConnection) -> Content {
    let h = o.harness();
    let place = crate::setup::machine(&h, &state.facts);
    let name = &c.name;
    let sign = c.sign_in_name.as_deref().unwrap_or(name);
    let page = o.p.pane.page;
    let set = c.key_set == Some(true);
    let keyed = providers::on_the_key(o.connections, c);
    let shared = keyed != *name;
    let console = c.console.as_deref().unwrap_or(name);
    if page == Page::SignOut {
        let models = c.model_group.as_deref().unwrap_or("These models");
        let then = if set {
            format!(
                "Chats that use one go on with {sign} (API), which costs money for each answer."
            )
        } else {
            "Chats that use one ask for a model first.".into()
        };
        return Content {
            title: format!("Sign out of {sign} on {place}?"),
            said: format!("{models} stop using your {sign} account here. {then}"),
            actions: vec![
                (Action::Cancel, "Stay signed in".into()),
                (Action::ConfirmOut, "Sign out".into()),
            ],
        };
    }
    if page == Page::Remove {
        return Content {
            title: match shared {
                true => format!("Remove the key for {keyed}?"),
                false => format!("Remove the {name} key?"),
            },
            said: removal(state, &h, o.connections, c),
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
        "unsubscribed" => format!("Your key has no {name} subscription"),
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
        } else if shared {
            format!("Paste the API key for {keyed}")
        } else {
            format!("Paste an {name} API key")
        };
        actions.push((Action::Field, label));
        let save = if busy {
            format!("Asking {name}…")
        } else if set {
            "Replace".into()
        } else {
            "Connect".into()
        };
        actions.push((Action::Save, save));
        if c.state == "unsubscribed" && c.usage_page.is_some() {
            actions.push((Action::Usage, format!("Subscribe in {console}")));
        } else if c.key_page.is_some() {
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
                .on_edit_opt(|state: &mut State| picker_mut(state).map(|p| &mut p.pane.key))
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
        p.pane.submission = Submission::Idle;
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
            .reduce(|best, next| match next.2.len() > best.2.len() {
                true => next,
                false => best,
            })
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

pub(super) fn open(state: &mut State, replace: bool, tx: &mut Tx) {
    page(state, if replace { Page::Key } else { Page::Main }, tx);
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
            tx.focus_and_reveal(next, true);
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
        p.pane.submission = Submission::Checking(id.clone());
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
            let mut here =
                picker_mut(state).filter(|p| p.pane.submission == Submission::Checking(id));
            if let Some(p) = &mut here {
                p.pane.submission = Submission::Idle;
            }
            let result = match answer.settled() {
                Ok(reply) => {
                    if let Some(p) = here {
                        if remove {
                            p.pane = Pane::default();
                        } else {
                            p.pane.key = TextEdit::default();
                            p.pane.submission = Submission::AwaitingAccount;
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
                    if !remove && let Some(p) = here {
                        p.keys_in = FIELD.into();
                        let key = &mut p.pane.key;
                        key.set_selection(0, key.text.len());
                        tx.focus_and_reveal(FIELD, true);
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
        .filter(|_| account.status != attn_protocol::ChatProviderStatus::Unavailable)
    else {
        return;
    };
    let show_models = with_open(state, |o| {
        if o.harness() != *h || o.column() != Column::Pane || o.searching() || signing(state, o) {
            return None;
        }
        let c = o.connection?;
        let answers_a_key = o.p.pane.submission == Submission::AwaitingAccount;
        let new = if answers_a_key {
            providers::connected_by_the_key(known, &c.id)?
        } else {
            known.iter().find(|here| here.id == c.id)?
        };
        let ready = new.state == "connected";
        let became_connected = c.state != "connected" && ready;
        (became_connected || answers_a_key)
            .then(|| (ready, (new.id != c.id).then(|| new.id.clone())))
    })
    .flatten();
    let (Some((show_models, other)), Some(p)) = (show_models, picker_mut(state)) else {
        return;
    };
    if !p.pane.key.text.is_empty()
        || (p.purpose == Purpose::Repair
            && p.keys_in == FIELD
            && p.pane.submission != Submission::AwaitingAccount)
    {
        p.pane.page = Page::Key;
        return;
    }
    p.pane = Pane::default();
    if show_models {
        if other.is_some() {
            p.provider = other;
        }
        connected(p);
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
    if o.searching() {
        return None;
    }
    if c.state == "connected" && o.p.pane.page == Page::SignedIn && c.can_sign_out == Some(true) {
        let machine = crate::setup::machine(&o.harness(), &state.facts);
        let who = c
            .account
            .as_ref()
            .map_or_else(String::new, |a| format!(" as {a}"));
        return Some(format!(
            "Connected on {machine}{who}. {} pays.",
            c.payer.as_ref()?
        ));
    }
    let accepted = state
        .window
        .accounts
        .checks
        .get(c.key_setting.as_ref()?)?
        .as_ref()
        .ok()?;
    match c.state.as_str() {
        "connected" => Some(accepted.clone()),
        "ended" if c.key_set == Some(true) => Some(format!("{accepted} Sign out to use it.")),
        _ if o.p.pane.submission == Submission::AwaitingAccount => Some(accepted.clone()),
        _ => None,
    }
}

fn connected(p: &mut Picker) {
    if p.purpose != Purpose::Manage {
        p.column = Column::Models;
        p.model = Some(Mark::Empty);
        p.effort = None;
        if !matches!(p.purpose, Purpose::Choose { .. }) {
            p.purpose = Purpose::Choose {
                waiting: matches!(p.purpose, Purpose::Send | Purpose::Repair),
            };
        }
    }
}
