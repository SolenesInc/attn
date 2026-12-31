use attn_client::Facts;
use attn_protocol::{Ask, Bot, BotNewMessage, BotRemoveMessage, Session};
use attn_ui::blocks::{Actions, BotFace, BotRow, BotSigns, NameCard};
use attn_ui::system::{Button, GroupHead, IconSize, Look, Size, TextInput, icon_button};
use attn_ui::{Dialog, Tokens};
use rune::{El, Key, KeyEvent, TextEdit, Tx, col};

use super::model::AgentState;
use crate::State;
use crate::calendar;
use crate::requests::Answer;
use crate::setting;
use crate::shell::Layer;

pub(crate) const ENABLED: &str = "bots_enabled";
pub(crate) const ADD_BUTTON: &str = "sidebar.bots.add";
pub(crate) const NAME_FIELD: &str = "sidebar.bots.name";
const MAKE_CARD: &str = "sidebar.bots";
pub(crate) const REMOVE_CONFIRM: &str = "remove_bot.confirm";
pub(crate) const REMOVE_CANCEL: &str = "remove_bot.cancel";

pub(crate) fn enabled(facts: &Facts) -> bool {
    setting::on(&facts.settings, ENABLED)
        && setting::on(&facts.settings, "chat_agents_enabled")
        && setting::on(&facts.settings, crate::module::ENABLED)
}

pub(crate) fn is_worker(facts: &Facts, session: &Session) -> bool {
    enabled(facts) && session.worker_of.is_some()
}

pub(crate) fn runs_as_a_bot(facts: &Facts, session: &Session) -> bool {
    enabled(facts) && chat_of_a_bot(session) || is_worker(facts, session)
}

/// A session that no list of agents shows: the chat of a routine, or a bot's worker.
pub(crate) fn unlisted(facts: &Facts, session: &Session) -> bool {
    enabled(facts) && session.routine.is_some() || is_worker(facts, session)
}

/// The open asks of the bot, its routines and its workers that the user can see, oldest first.
pub(crate) fn asks_brought<'a>(facts: &'a Facts, bot: &Bot) -> Vec<&'a Ask> {
    let brought = |ask: &&Ask| {
        let asker = facts.sessions.iter().find(|s| s.id == ask.session_id);
        asker.is_some_and(|s| {
            s.worker_of.as_ref() == Some(&bot.id)
                || bot_running_in(facts, s).is_some_and(|b| b.id == bot.id)
        })
    };
    let mut asks: Vec<&Ask> = (facts.asks.iter())
        .filter(|ask| ask.reply.is_none())
        .filter(brought)
        .collect();
    asks.sort_by(|a, b| a.created_at.cmp(&b.created_at));
    asks
}

/// The chat of the bot that brought the open ask `ask`.
pub(crate) fn chat_that_brought<'a>(facts: &'a Facts, ask: &str) -> Option<&'a str> {
    if !enabled(facts) {
        return None;
    }
    let brings = |bot: &&Bot| asks_brought(facts, bot).iter().any(|a| a.id == ask);
    let bot = facts.bots.iter().find(brings)?;
    Some(bot.session_id.as_str())
}

/// When the time of a last line turns into its day: the end of today, while a bot wrote today.
pub(super) fn next_change(facts: &Facts, now_ms: i64) -> Option<i64> {
    let today = calendar::local_day(now_ms);
    let wrote_today = (facts.bots.iter())
        .filter_map(last_line_ms)
        .any(|at| calendar::local_day(at) == today);
    (enabled(facts) && wrote_today).then(|| calendar::local_instant(today + 1, 0))
}

fn last_line_ms(bot: &Bot) -> Option<i64> {
    calendar::ms_of_rfc3339(bot.last_line_at.as_deref()?)
}

/// How many workers and routines are running for the bot.
pub(crate) fn running_for(facts: &Facts, bot: &Bot) -> usize {
    let of_routine = |s: &Session| {
        s.routine.is_some() && bot_running_in(facts, s).is_some_and(|b| b.id == bot.id)
    };
    (facts.sessions.iter())
        .filter(|s| s.state == attn_protocol::SessionState::Working)
        .filter(|s| s.worker_of.as_ref() == Some(&bot.id) || of_routine(s))
        .count()
}

fn signs(facts: &Facts, bot: &Bot, session: Option<&Session>) -> BotSigns {
    BotSigns {
        state: session.map_or(AgentState::Idle, super::model::agent_state),
        running: running_for(facts, bot),
        asks: asks_brought(facts, bot).len(),
        unread: bot.unread.map_or(0, |count| count.max(0) as usize),
    }
}

pub(crate) fn face(facts: &Facts, session: &Session) -> Option<BotFace> {
    let bot = bot_for_session(facts, session)?;
    Some(BotFace {
        name: bot.name.clone(),
        signs: signs(facts, bot, Some(session)),
    })
}

/// The state that attn shows for the session. The chat of a bot that brought the user an ask waits.
pub(crate) fn shown_state(facts: &Facts, session: &Session) -> AgentState {
    let asks = bot_for_session(facts, session).map_or(0, |bot| asks_brought(facts, bot).len());
    super::model::agent_state(session).asking(asks)
}

pub(super) fn chat_of_a_bot(session: &Session) -> bool {
    session.bot.as_deref().is_some_and(|b| !b.is_empty()) || session.routine.is_some()
}

pub(crate) fn bot_for_session<'a>(facts: &'a Facts, session: &Session) -> Option<&'a Bot> {
    if !enabled(facts) {
        return None;
    }
    let bot_id = session.bot.as_deref().filter(|b| !b.is_empty())?;
    facts.bots.iter().find(|b| b.id == bot_id)
}

/// The bot whose agent runs in the chat `session`: its own chat, or one of its routines'.
fn bot_running_in<'a>(facts: &'a Facts, session: &Session) -> Option<&'a Bot> {
    let of_routine = || {
        let routine = session.routine.filter(|_| enabled(facts))?;
        let bot_id = facts.automations.get(&routine)?.bot.as_deref()?;
        facts.bots.iter().find(|b| b.id == bot_id)
    };
    bot_for_session(facts, session).or_else(of_routine)
}

pub(crate) fn resolve<'a>(facts: &'a Facts, name_or_id: &str) -> Option<&'a Bot> {
    let key = name_or_id.trim();
    if key.is_empty() {
        return None;
    }
    facts
        .bots
        .iter()
        .find(|b| b.id == key || b.name.eq_ignore_ascii_case(key))
}

pub(crate) struct MakeBox {
    pub(crate) draft: TextEdit,
    pub(crate) error: Option<String>,
    pub(crate) submitting: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct Removing {
    pub(crate) bot_id: String,
    pub(crate) name: String,
    pub(crate) folder: String,
}

#[derive(Default)]
pub(crate) struct ProfileState {
    pub(crate) make: Option<MakeBox>,
    pub(crate) pending_open: Option<String>,
    pub(crate) revision: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct MakeReads {
    text: String,
    focus: usize,
    anchor: usize,
    focused: bool,
    submitting: bool,
}

impl ProfileState {
    fn bump(&mut self) {
        self.revision += 1;
    }

    pub(crate) fn reads(
        &self,
        generation: crate::requests::ProfileGen,
    ) -> (crate::requests::ProfileGen, u64, Option<MakeReads>) {
        (
            generation,
            self.revision,
            self.make.as_ref().map(|m| MakeReads {
                text: m.draft.text.clone(),
                focus: m.draft.focus,
                anchor: m.draft.anchor,
                focused: m.draft.focused,
                submitting: m.submitting,
            }),
        )
    }
}

pub(crate) fn open_make(state: &mut State, tx: &mut Tx) {
    if !enabled(&state.facts) {
        state.window.notify(
            "Bots is off. Turn it on in Settings → Experimental → Bots (bots_enabled)".into(),
            tx,
        );
        return;
    }
    let in_main = |state: &mut State, tx: &mut Tx| {
        open_make(state, tx);
        crate::frame::raise_main();
    };
    if crate::desktop::to_main(state, Box::new(in_main)) {
        return;
    }
    state.window.sidebar_hidden = false;
    crate::sidebar::bar_peek::dismiss(state);
    let bots = &mut state.window.profile.bots;
    if bots.make.is_none() {
        let mut draft = TextEdit::default();
        draft.focused = true;
        bots.make = Some(MakeBox {
            draft,
            error: None,
            submitting: false,
        });
    } else if let Some(make) = bots.make.as_mut() {
        make.draft.focused = true;
        make.error = None;
    }
    bots.bump();
    tx.focus_and_reveal(NAME_FIELD, false);
}

pub(crate) fn close_make(state: &mut State, tx: &mut Tx) {
    if state.window.profile.bots.make.take().is_some() {
        state.window.profile.bots.bump();
        tx.focus_and_reveal(ADD_BUTTON, true);
    }
}

/// Makes a bot by `name` from the open name card, which shows that it is busy, then why the name was
/// refused, or closes on the bot it made. `done` hears whether the bot was made, or why not.
pub(crate) fn submit_make(
    state: &mut State,
    name: &str,
    done: impl FnOnce(Result<(), String>) + 'static,
    tx: &mut Tx,
) {
    let Some(make) = state
        .window
        .profile
        .bots
        .make
        .as_mut()
        .filter(|m| !m.submitting)
    else {
        return done(Err("attn is already making a bot.".into()));
    };
    let name = name.trim().to_owned();
    if name.is_empty() {
        let why = "Enter a name.".to_owned();
        make.error = Some(why.clone());
        state.window.profile.bots.bump();
        return done(Err(why));
    }
    make.error = None;
    make.submitting = true;
    state.window.profile.bots.bump();
    let wanted = name.to_lowercase();
    let profile_gen = state.current_profile_gen();
    state.ask(
        |request_id| BotNewMessage {
            name,
            request_id,
            ..BotNewMessage::new()
        },
        move |state: &mut State, answer: Answer, tx: &mut Tx| {
            let made =
                crate::module::commands::outcome_of(answer).map_err(|why| match why.is_empty() {
                    true => "Could not make the bot.".to_owned(),
                    false => why,
                });
            done(made.clone());
            if state.current_profile_gen() != profile_gen {
                return;
            }
            let bots = &mut state.window.profile.bots;
            match made {
                Ok(()) => {
                    bots.make = None;
                    bots.pending_open = Some(wanted);
                    bots.bump();
                    open_pending(state, tx);
                }
                Err(why) => {
                    if let Some(make) = bots.make.as_mut() {
                        make.submitting = false;
                        make.error = Some(why);
                        bots.bump();
                    }
                }
            }
        },
        tx,
    );
}

pub(crate) fn expect_open(state: &mut State, name: &str, tx: &mut Tx) {
    state.window.profile.bots.pending_open = Some(name.trim().to_lowercase());
    open_pending(state, tx);
}

fn open_pending(state: &mut State, tx: &mut Tx) {
    let Some(wanted) = state.window.profile.bots.pending_open.as_deref() else {
        return;
    };
    let found = state
        .facts
        .bots
        .iter()
        .find(|b| b.name.to_lowercase() == wanted)
        .map(|b| b.session_id.clone());
    if let Some(session_id) = found {
        state.window.profile.bots.pending_open = None;
        super::open_agent(state, &session_id, tx);
    }
}

fn chat_placement(facts: &Facts, session_id: &str) -> Option<(String, String)> {
    let profile = &facts.profiles.selected;
    let pane_on = |desktop: &attn_client::Desktop| {
        desktop
            .panes
            .iter()
            .find(|p| p.session_id == session_id)
            .map(|p| (desktop.id.clone(), p.pane_id.clone()))
    };
    if let Some(found) = facts.current_desktop().and_then(pane_on) {
        return Some(found);
    }
    facts
        .desktops
        .iter()
        .filter(|d| d.profile_id.as_str() == profile)
        .find_map(pane_on)
}

pub(crate) fn open_page(
    state: &mut State,
    bot_ref: &str,
    tab: Option<&str>,
    tx: &mut Tx,
) -> Result<(), String> {
    let Some(bot) = resolve(&state.facts, bot_ref) else {
        return Err(format!("No bot {bot_ref} in this profile"));
    };
    let beside = chat_placement(&state.facts, bot.session_id.as_str());
    let subject = serde_json::json!({ "bot": bot.id }).to_string();
    let tab = tab.map(crate::module::ScreenAction::without_args);
    crate::module::show_tile_beside(state, "bots", "page", Some(&subject), beside, tab, tx)
        .map(|_| ())
}

/// Opens the bot's details, on its workers while one of them is busy.
pub(crate) fn open_details(state: &mut State, bot_id: &str, tx: &mut Tx) -> Result<(), String> {
    let busy = state.facts.sessions.iter().any(|session| {
        session.worker_of.as_deref() == Some(bot_id)
            && matches!(
                session.state,
                attn_protocol::SessionState::Launching
                    | attn_protocol::SessionState::Working
                    | attn_protocol::SessionState::PendingApproval
            )
    });
    open_page(state, bot_id, busy.then_some("workers"), tx)
}

pub(crate) fn request_remove(state: &mut State, bot_ref: &str, _tx: &mut Tx) -> Result<(), String> {
    let Some(bot) = resolve(&state.facts, bot_ref).cloned() else {
        return Err(format!("No bot {bot_ref} in this profile"));
    };
    state.window.ephemeral.removing_bot = Some(Removing {
        bot_id: bot.id,
        name: bot.name,
        folder: bot.folder,
    });
    state.window.open_layer(Layer::RemoveBot);
    Ok(())
}

fn cancel_remove(state: &mut State, tx: &mut Tx) {
    state.window.ephemeral.removing_bot = None;
    crate::focus::close_layer(state, Layer::RemoveBot, tx);
}

fn confirm_remove(state: &mut State, tx: &mut Tx) {
    let Some(removing) = state.window.ephemeral.removing_bot.take() else {
        return;
    };
    crate::focus::close_layer(state, Layer::RemoveBot, tx);
    let bot_id = removing.bot_id.clone();
    state.ask(
        |request_id| BotRemoveMessage {
            bot: removing.bot_id,
            request_id,
            ..BotRemoveMessage::new()
        },
        move |state: &mut State, answer: Answer, tx: &mut Tx| {
            match answer.parse::<attn_protocol::CommandOutcomeEvent>() {
                Some(said) if said.outcome == attn_protocol::CommandOutcome::Ok => {
                    close_bot_page_tiles(state, &bot_id, tx);
                }
                Some(said) => {
                    state.window.notify(
                        said.reason
                            .filter(|r| !r.is_empty())
                            .unwrap_or_else(|| "Could not remove the bot.".into()),
                        tx,
                    );
                }
                None => {
                    if let Err(why) = answer.outcome() {
                        state.window.notify(why, tx);
                    }
                }
            }
        },
        tx,
    );
}

fn close_bot_page_tiles(state: &mut State, bot_id: &str, tx: &mut Tx) {
    let tiles: Vec<(String, String)> = state
        .facts
        .desktops
        .iter()
        .filter(|d| d.profile_id.as_str() == state.facts.profiles.selected)
        .flat_map(|d| {
            d.leaves().into_iter().filter_map(move |leaf| {
                let (kind, params) = leaf.tile()?;
                if kind != crate::module::KIND {
                    return None;
                }
                let parsed: serde_json::Value = serde_json::from_str(params).ok()?;
                if parsed.get("module").and_then(serde_json::Value::as_str) == Some("bots")
                    && parsed.get("screen").and_then(serde_json::Value::as_str) == Some("page")
                    && parsed
                        .get("subject")
                        .and_then(|s| s.get("bot"))
                        .and_then(serde_json::Value::as_str)
                        == Some(bot_id)
                {
                    Some((d.id.clone(), leaf.id.clone()))
                } else {
                    None
                }
            })
        })
        .collect();
    for (desktop, leaf) in tiles {
        crate::desktop::remove_tile(state, desktop, leaf, tx);
    }
}

pub(crate) fn remove_confirmation(state: &State, t: &Tokens) -> Vec<El> {
    let Some(removing) = state.window.ephemeral.removing_bot.as_ref() else {
        return Vec::new();
    };
    let mut layer = Vec::new();
    Dialog::new("remove_bot", format!("Remove {}?", removing.name))
        .lead(format!(
            "Removes {} and closes its chat. Its folder ({}) stays in your Notebook.",
            removing.name, removing.folder
        ))
        .on_close_tx(cancel_remove)
        .actions(
            Actions::new("remove_bot.actions")
                .then_end()
                .push(
                    El::from(
                        Button::new("Cancel")
                            .on_press(cancel_remove)
                            .build(t)
                            .key(REMOVE_CANCEL),
                    )
                    .autofocus(),
                )
                .push(
                    Button::new("Remove bot")
                        .look(Look::Danger)
                        .on_press(confirm_remove)
                        .build(t)
                        .key(REMOVE_CONFIRM),
                ),
        )
        .build(t, &mut layer);
    layer
}

pub(crate) fn follow(state: &mut State, tx: &mut Tx) {
    open_pending(state, tx);
    if !enabled(&state.facts) && state.window.profile.bots.make.take().is_some() {
        state.window.profile.bots.bump();
    }
    if let Some(removing) = state.window.ephemeral.removing_bot.as_ref()
        && !state.facts.bots.iter().any(|b| b.id == removing.bot_id)
    {
        state.window.ephemeral.removing_bot = None;
        crate::focus::close_layer(state, Layer::RemoveBot, tx);
    }
}

pub(crate) fn section(
    state: &State,
    active_session: Option<&attn_protocol::SessionID>,
    t: &Tokens,
) -> Option<El> {
    if !enabled(&state.facts) {
        return None;
    }
    let bots = &state.facts.bots;
    let mut add = icon_button(
        ADD_BUTTON,
        "Make a bot",
        attn_ui::glyph::PLUS,
        IconSize::Small,
    )
    .size(Size::Small)
    .selected(state.window.profile.bots.make.is_some())
    .on_press(|state: &mut State, tx: &mut Tx| {
        if state.window.profile.bots.make.is_some() {
            close_make(state, tx);
        } else {
            open_make(state, tx);
        }
    });
    if bots.is_empty() {
        add = add.ink(t.accent);
    }
    let add_button = add.build(t);
    let head = GroupHead::new("sidebar.rule.bots", "Bots")
        .heading()
        .section("Bots")
        .trailing(add_button.into())
        .build(t);
    let make_el = state
        .window
        .profile
        .bots
        .make
        .as_ref()
        .map(|make| make_card(make, t));
    let bot_ids: Vec<String> = bots.iter().map(|b| b.id.clone()).collect();
    let rows: Vec<El> = bots
        .iter()
        .enumerate()
        .map(|(index, bot)| {
            let session = state.facts.sessions.iter().find(|s| s.id == bot.session_id);
            let selected = active_session == Some(&bot.session_id);
            bot_row(state, bot, session, selected, index, &bot_ids, t)
        })
        .collect();
    Some(
        col()
            .key("sidebar.bots.section")
            .w_full()
            .child(head)
            .children(make_el)
            .children((!rows.is_empty()).then(|| {
                col()
                    .key("sidebar.bots.list")
                    .role("list")
                    .label("Bots")
                    .w_full()
                    .children(rows)
            })),
    )
}

fn submit_typed(state: &mut State, tx: &mut Tx) {
    let typed = state
        .window
        .profile
        .bots
        .make
        .as_ref()
        .map(|m| m.draft.text.clone());
    if let Some(name) = typed {
        submit_make(state, &name, |_| {}, tx);
    }
}

fn make_card(make: &MakeBox, t: &Tokens) -> El {
    let input = TextInput::new(&make.draft)
        .on_edit(|state: &mut State| {
            &mut state
                .window
                .profile
                .bots
                .make
                .as_mut()
                .expect("bot make box open")
                .draft
        })
        .on_change(|state: &mut State, _: &mut Tx| {
            if let Some(make) = state.window.profile.bots.make.as_mut() {
                make.error = None;
            }
            state.window.profile.bots.bump();
        });
    NameCard {
        key: MAKE_CARD,
        label: "Bot name",
        placeholder: "Name",
        action: "Make",
        error: make.error.as_deref(),
        busy: make.submitting,
    }
    .build(&make.draft.text, input, submit_typed, close_make, t)
}

fn bot_row(
    state: &State,
    bot: &Bot,
    session: Option<&Session>,
    selected: bool,
    index: usize,
    bot_ids: &[String],
    t: &Tokens,
) -> El {
    let said = bot.last_line.as_deref().filter(|line| !line.is_empty());
    let described = || bot.description.as_deref().filter(|line| !line.is_empty());
    let row = BotRow {
        key: format!("sidebar.bot.{}", bot.id),
        name: &bot.name,
        subtitle: said.or_else(described),
        time: said.and(last_line_ms(bot)).map(|at| {
            attn_ui::calendar::clock_or_date(at, state.window.now_ms, calendar::hour_cycle())
        }),
        signs: signs(&state.facts, bot, session),
        in_view: selected,
        at_cursor: false,
        in_list: false,
    };
    let session_id = bot.session_id.clone();
    let session_key = bot.session_id.clone();
    let prev_key = (index > 0).then(|| format!("sidebar.bot.{}", bot_ids[index - 1]));
    let next_key =
        (index + 1 < bot_ids.len()).then(|| format!("sidebar.bot.{}", bot_ids[index + 1]));
    row.build(t)
        .on_press(move |state: &mut State, tx: &mut Tx| {
            super::open_agent(state, &session_id, tx);
        })
        .on_key(
            move |state: &mut State, ev: &KeyEvent, tx: &mut Tx| match &ev.key {
                Key::Enter => {
                    super::open_agent(state, &session_key, tx);
                    true
                }
                Key::Text(s) if s == " " => {
                    super::open_agent(state, &session_key, tx);
                    true
                }
                Key::Up => {
                    if let Some(target) = &prev_key {
                        tx.focus_and_reveal(target.clone(), true);
                    }
                    true
                }
                Key::Down => {
                    if let Some(target) = &next_key {
                        tx.focus_and_reveal(target.clone(), true);
                    }
                    true
                }
                _ => false,
            },
        )
}
