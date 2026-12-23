use attn_client::Facts;
use attn_protocol::{Bot, BotNewMessage, BotRemoveMessage, Session};
use attn_ui::blocks::{Actions, Apart, Card, Inline, Standing};
use attn_ui::colors::rgb;
use attn_ui::system::{
    self, Button, DotShape, DotSize, FieldState, GroupHead, IconSize, ListRow, Look, Radius, Size,
    Type, icon_button, line_box, rounded, words,
};
use attn_ui::{Dialog, Tokens};
use rune::{Color, El, Key, KeyEvent, TextEdit, Tx, col};
use rune_kit::TextInput;

use super::model::AgentState;
use crate::State;
use crate::requests::Answer;
use crate::setting;
use crate::shell::Layer;

pub(crate) const ENABLED: &str = "bots_enabled";
pub(crate) const ADD_BUTTON: &str = "sidebar.bots.add";
pub(crate) const NAME_FIELD: &str = "sidebar.bots.name";
pub(crate) const MAKE_BUTTON: &str = "sidebar.bots.make";
pub(crate) const CANCEL_BUTTON: &str = "sidebar.bots.cancel";
pub(crate) const REMOVE_CONFIRM: &str = "remove_bot.confirm";
pub(crate) const REMOVE_CANCEL: &str = "remove_bot.cancel";

const MARK_COLORS: [[u8; 3]; 6] = [
    [0x72, 0xa7, 0xf0],
    [0xe6, 0xa9, 0x5e],
    [0x7a, 0xc4, 0x8a],
    [0xc4, 0x85, 0xe6],
    [0xe6, 0x85, 0x85],
    [0x6e, 0xc6, 0xc6],
];

const MARK_INK_RGB: [u8; 3] = [0x0e, 0x0e, 0x10];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MarkSize {
    Small,
    Regular,
    Large,
}

pub(crate) fn enabled(facts: &Facts) -> bool {
    setting::on(&facts.settings, ENABLED)
        && setting::on(&facts.settings, "chat_agents_enabled")
        && setting::on(&facts.settings, crate::module::ENABLED)
}

pub(crate) fn runs_as_a_bot(facts: &Facts, session: &Session) -> bool {
    enabled(facts) && chat_of_a_bot(session)
}

pub(super) fn is_routine_chat(facts: &Facts, session: &Session) -> bool {
    enabled(facts) && session.routine.is_some()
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

pub(crate) fn mark_color(name: &str) -> Color {
    let mut h: u32 = 0;
    for byte in name.trim().to_ascii_lowercase().bytes() {
        h = (h.wrapping_mul(31).wrapping_add(u32::from(byte))) % 1_000_003;
    }
    rgb(MARK_COLORS[(h as usize) % MARK_COLORS.len()])
}

pub(crate) fn mark_initial(name: &str) -> String {
    name.trim()
        .chars()
        .next()
        .map(|c| c.to_uppercase().collect())
        .unwrap_or_else(|| "+".to_owned())
}

pub(crate) fn mark(name: &str, size: MarkSize, t: &Tokens) -> El {
    let (dim, radius, kind) = match size {
        MarkSize::Small => (18.0, Radius::Control, Type::Control),
        MarkSize::Regular => (26.0, Radius::Card, Type::Name),
        MarkSize::Large => (44.0, Radius::Panel, Type::PageTitle),
    };
    let empty = name.trim().is_empty();
    let fill = if empty {
        t.bg_elevated
    } else {
        mark_color(name)
    };
    let ink = if empty {
        t.text_muted
    } else {
        rgb(MARK_INK_RGB)
    };
    rounded(
        rune::el()
            .w(dim)
            .h(dim)
            .min_w(dim)
            .min_h(dim)
            .fill(fill)
            .center()
            .a11y_hidden()
            .child(words(mark_initial(name), kind, ink).single_line()),
        radius,
    )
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
pub(crate) struct Bots {
    pub(crate) make: Option<MakeBox>,
    pub(crate) pending_open: Option<String>,
    pub(crate) removing: Option<Removing>,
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

impl Bots {
    fn bump(&mut self) {
        self.revision += 1;
    }

    pub(crate) fn reads(&self) -> (u64, Option<MakeReads>) {
        (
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
    state.window.sidebar_hidden = false;
    crate::sidebar::bar_peek::dismiss(state);
    let bots = &mut state.window.bots;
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
    tx.focus(NAME_FIELD, false);
}

pub(crate) fn close_make(state: &mut State, tx: &mut Tx) {
    if state.window.bots.make.take().is_some() {
        state.window.bots.bump();
        tx.focus(ADD_BUTTON, true);
    }
}

pub(crate) fn submit_make(state: &mut State, tx: &mut Tx) {
    let Some(make) = state.window.bots.make.as_mut() else {
        return;
    };
    if make.submitting {
        return;
    }
    let name = make.draft.text.trim().to_owned();
    if name.is_empty() {
        make.error = Some("Enter a name.".into());
        state.window.bots.bump();
        tx.focus(NAME_FIELD, true);
        return;
    }
    make.error = None;
    make.submitting = true;
    state.window.bots.bump();
    let wanted = name.clone();
    state.ask(
        |request_id| BotNewMessage {
            name,
            request_id,
            ..BotNewMessage::new()
        },
        move |state: &mut State, answer: Answer, tx: &mut Tx| {
            match answer.parse::<attn_protocol::CommandOutcomeEvent>() {
                Some(said) if said.outcome == "ok" => {
                    state.window.bots.make = None;
                    state.window.bots.pending_open = Some(wanted.to_lowercase());
                    state.window.bots.bump();
                    open_pending(state, tx);
                }
                Some(said) => {
                    if let Some(make) = state.window.bots.make.as_mut() {
                        make.submitting = false;
                        make.error = Some(
                            said.reason
                                .filter(|r| !r.is_empty())
                                .unwrap_or_else(|| "Could not make the bot.".into()),
                        );
                        state.window.bots.bump();
                        tx.focus(NAME_FIELD, true);
                    }
                }
                None => {
                    let why = answer
                        .outcome()
                        .err()
                        .unwrap_or_else(|| "Could not make the bot.".into());
                    if let Some(make) = state.window.bots.make.as_mut() {
                        make.submitting = false;
                        make.error = Some(why);
                        state.window.bots.bump();
                        tx.focus(NAME_FIELD, true);
                    }
                }
            }
        },
        tx,
    );
}

pub(crate) fn expect_open(state: &mut State, name: &str, tx: &mut Tx) {
    state.window.bots.pending_open = Some(name.trim().to_lowercase());
    open_pending(state, tx);
}

fn open_pending(state: &mut State, tx: &mut Tx) {
    let Some(wanted) = state.window.bots.pending_open.as_deref() else {
        return;
    };
    let found = state
        .facts
        .bots
        .iter()
        .find(|b| b.name.to_lowercase() == wanted)
        .map(|b| b.session_id.clone());
    if let Some(session_id) = found {
        state.window.bots.pending_open = None;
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
        .filter(|d| &d.profile_id == profile)
        .find_map(pane_on)
}

pub(crate) fn open_page(state: &mut State, bot_ref: &str, tx: &mut Tx) -> Result<(), String> {
    let Some(bot) = resolve(&state.facts, bot_ref) else {
        return Err(format!("No bot {bot_ref} in this profile"));
    };
    let beside = chat_placement(&state.facts, &bot.session_id);
    let subject = serde_json::json!({ "bot": bot.id }).to_string();
    crate::module::show_tile_beside(state, "bots", "page", Some(&subject), beside, tx)
}

pub(crate) fn request_remove(state: &mut State, bot_ref: &str, _tx: &mut Tx) -> Result<(), String> {
    let Some(bot) = resolve(&state.facts, bot_ref).cloned() else {
        return Err(format!("No bot {bot_ref} in this profile"));
    };
    state.window.bots.removing = Some(Removing {
        bot_id: bot.id,
        name: bot.name,
        folder: bot.folder,
    });
    state.window.open_layer(Layer::RemoveBot);
    Ok(())
}

fn cancel_remove(state: &mut State, tx: &mut Tx) {
    state.window.bots.removing = None;
    crate::focus::close_layer(state, Layer::RemoveBot, tx);
}

fn confirm_remove(state: &mut State, tx: &mut Tx) {
    let Some(removing) = state.window.bots.removing.take() else {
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
                Some(said) if said.outcome == "ok" => {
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
        .filter(|d| d.profile_id == state.facts.profiles.selected)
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
    let Some(removing) = state.window.bots.removing.as_ref() else {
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
                            .on_press_tx(cancel_remove)
                            .build(t)
                            .key(REMOVE_CANCEL),
                    )
                    .autofocus(),
                )
                .push(
                    Button::new("Remove bot")
                        .look(Look::Danger)
                        .on_press_tx(confirm_remove)
                        .build(t)
                        .key(REMOVE_CONFIRM),
                ),
        )
        .build(t, &mut layer);
    layer
}

pub(crate) fn follow(state: &mut State, tx: &mut Tx) {
    open_pending(state, tx);
    if !enabled(&state.facts) && state.window.bots.make.take().is_some() {
        state.window.bots.bump();
    }
    if let Some(removing) = state.window.bots.removing.as_ref()
        && !state.facts.bots.iter().any(|b| b.id == removing.bot_id)
    {
        state.window.bots.removing = None;
        crate::focus::close_layer(state, Layer::RemoveBot, tx);
    }
}

pub(crate) fn section(state: &State, active_session: Option<&str>, t: &Tokens) -> Option<El> {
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
    .selected(state.window.bots.make.is_some())
    .on_press_tx(|state: &mut State, tx: &mut Tx| {
        if state.window.bots.make.is_some() {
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
            let selected = active_session == Some(bot.session_id.as_str());
            bot_row(bot, session, selected, index, &bot_ids, t)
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

fn make_card(make: &MakeBox, t: &Tokens) -> El {
    let field_state = if make.error.is_some() {
        FieldState::Failed
    } else {
        FieldState::Ready
    };
    let input = TextInput::new(&make.draft)
        .key(NAME_FIELD)
        .label("Bot name")
        .placeholder("Name")
        .on_edit(|state: &mut State| {
            &mut state
                .window
                .bots
                .make
                .as_mut()
                .expect("bot make box open")
                .draft
        })
        .on_change(|state: &mut State, _: &mut Tx| {
            if let Some(make) = state.window.bots.make.as_mut() {
                make.error = None;
            }
            state.window.bots.bump();
        })
        .on_submit(|state: &mut State, tx: &mut Tx| submit_make(state, tx))
        .on_key(|state: &mut State, ev: &KeyEvent, tx: &mut Tx| {
            if ev.key == Key::Escape {
                close_make(state, tx);
                true
            } else {
                false
            }
        });
    let field = El::from(line_box(input, field_state, t))
        .grow(1.0)
        .min_w(0.0);
    let make_btn = El::from(
        Button::new("Make")
            .look(Look::Primary)
            .size(Size::Compact)
            .disabled(make.submitting)
            .on_press_tx(submit_make)
            .build(t)
            .key(MAKE_BUTTON),
    );
    let cancel_btn = El::from(
        Button::new("Cancel")
            .look(Look::Plain)
            .size(Size::Compact)
            .disabled(make.submitting)
            .on_press_tx(close_make)
            .build(t)
            .key(CANCEL_BUTTON),
    );
    let mut card = Card::new("sidebar.bots.make.card")
        .standing(Standing::Lifted)
        .push(words("Name", Type::Small, t.text_secondary).single_line())
        .push(
            Inline::spaced(Apart::Normal)
                .w_full()
                .child(mark(&make.draft.text, MarkSize::Small, t))
                .child(field),
        );
    if let Some(err) = make.error.as_ref() {
        card = card.push(
            words(err.clone(), Type::Small, t.error)
                .wrap()
                .key("sidebar.bots.make.error")
                .role("alert"),
        );
    }
    card.push(
        Inline::spaced(Apart::Small)
            .child(make_btn)
            .child(cancel_btn),
    )
    .build(t)
}

fn bot_row(
    bot: &Bot,
    session: Option<&Session>,
    selected: bool,
    index: usize,
    bot_ids: &[String],
    t: &Tokens,
) -> El {
    let key = format!("sidebar.bot.{}", bot.id);
    let state = session
        .map(|s| AgentState::parse(&s.state))
        .unwrap_or(AgentState::Idle);
    let unread = session.is_some_and(|s| s.turn_owed == Some(true));
    let needs_attention = unread
        || matches!(
            state,
            AgentState::WaitingInput | AgentState::PendingApproval
        );
    let (name_type, name_ink) = if selected || needs_attention {
        (Type::Name, t.text_primary)
    } else if state == AgentState::Working {
        (Type::Body, t.text_primary)
    } else {
        (Type::Body, t.text_secondary)
    };
    let subtitle = bot
        .last_line
        .as_deref()
        .filter(|s| !s.is_empty())
        .or_else(|| bot.description.as_deref().filter(|s| !s.is_empty()));
    let sub_ink = if selected || needs_attention {
        t.text_secondary
    } else {
        t.text_tertiary
    };
    let dot_ink = state.ink(t);
    let dot = rune::el()
        .key(format!("{key}.state"))
        .role("img")
        .label(state.spoken())
        .a11y_value(state.wire())
        .child(system::dot(dot_ink, DotShape::Filled, DotSize::Small));
    let session_id = bot.session_id.clone();
    let session_key = bot.session_id.clone();
    let prev_key = (index > 0).then(|| format!("sidebar.bot.{}", bot_ids[index - 1]));
    let next_key =
        (index + 1 < bot_ids.len()).then(|| format!("sidebar.bot.{}", bot_ids[index + 1]));
    let mut item = ListRow::new(key, format!("Open {}", bot.name))
        .role("listitem")
        .lead(mark(&bot.name, MarkSize::Small, t))
        .title_el(
            words(bot.name.clone(), name_type, name_ink)
                .single_line()
                .truncate()
                .shrink(),
        )
        .aside(dot)
        .in_view(selected)
        .on_press_tx(move |state: &mut State, tx: &mut Tx| {
            super::open_agent(state, &session_id, tx);
        });
    if let Some(line) = subtitle {
        item = item.subtitle_el(
            words(line.to_owned(), Type::Small, sub_ink)
                .single_line()
                .truncate()
                .shrink(),
        );
    }
    let state_value = match (selected, unread) {
        (true, _) => format!("selected, {}", state.wire()),
        (false, true) => format!("unread, {}", state.wire()),
        (false, false) => state.wire().to_owned(),
    };
    item.build(t).a11y_value(state_value).on_key(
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
                    tx.focus(target.clone(), true);
                }
                true
            }
            Key::Down => {
                if let Some(target) = &next_key {
                    tx.focus(target.clone(), true);
                }
                true
            }
            _ => false,
        },
    )
}
