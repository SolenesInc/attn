use attn_term::keys;
use rune::{
    Chord, ChordKey, ChordMod, ClipboardContent, Ime, Key, KeyEvent, KeyPlatform, Mods, Tx,
};

use crate::State;
use crate::action::Action;
use crate::dispatch::{Outcome, run};
use crate::focus::ActiveFocus;
use crate::keymap::{CommandScope, Focus, KeyContext, Keymap, Press, SurfaceContext};
use crate::shell::{LEADER_TIMEOUT, Layer, Leader};
use crate::terminal::{Decision, Heard, Target, TraceId, Typed};

pub(crate) fn on_key(state: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let terminal = keyboard_terminal(state, tx);
    let target = Target::of(tx.focused(), tx.in_text_field(), terminal.is_some());
    let now = tx.clock();
    let trace = state.terminals.trace.lock().unwrap().window_heard(
        Heard::Key(ev, tx.key_repeat()),
        target,
        tx.in_text_field(),
        now,
    );
    let taken = heard_key(state, ev, &trace, tx);
    let mut trace_log = state.terminals.trace.lock().unwrap();
    trace_log.settle(&trace, terminal.as_deref(), taken, now);
    trace_log.write_due(&state.facts, now);
    taken
}

pub(crate) fn keyboard_terminal(state: &State, tx: &Tx) -> Option<String> {
    match crate::focus::active(state, tx) {
        ActiveFocus::HeldShell(_) => crate::held_shell::keys_terminal(state),
        ActiveFocus::AsksTerminal => crate::asks::panel::keys_terminal(state),
        ActiveFocus::Tile(_) => state.window.typing_terminal(&state.facts),
        ActiveFocus::AsksView(_)
        | ActiveFocus::WebView(_)
        | ActiveFocus::Field
        | ActiveFocus::Control
        | ActiveFocus::None => None,
    }
}

fn key_context(state: &State, tx: &Tx, field: bool) -> KeyContext {
    let terminal = !field && keyboard_terminal(state, tx).is_some();
    let page = !field && crate::browser::holds_keys(state);
    let surface = if field {
        SurfaceContext::None
    } else {
        surface_context(state, terminal, page)
    };
    let chat_composer = field && crate::chat::composer_focused(state, tx);
    KeyContext {
        layer: state.window.layer,
        modal: modal(state),
        surface,
        field,
        chat_composer,
        terminal,
        page,
        browser_tile: crate::browser::tile_with_keys(state, tx).is_some(),
        detail_sheet: crate::desktop::header_pop::is_in_sheet(state),
    }
}

fn surface_context(state: &State, terminal: bool, page: bool) -> SurfaceContext {
    if crate::markdown::annotating::is_open(state) {
        return SurfaceContext::MarkdownAnnotating;
    }
    if let Some(overlay) = crate::review::surface_mode(state) {
        return SurfaceContext::Review { overlay };
    }
    if crate::launch_tile::is_held_failure(state) {
        return SurfaceContext::LaunchFailed;
    }
    if crate::chat::is_held(state) {
        return SurfaceContext::Chat;
    }
    if terminal {
        return SurfaceContext::Terminal;
    }
    if page {
        return SurfaceContext::Browser;
    }
    if crate::view::script_holder(state).is_some() {
        return SurfaceContext::Module;
    }
    if crate::view::is_held(state) {
        return SurfaceContext::View;
    }
    if crate::markdown::keys::is_held(state) {
        return SurfaceContext::MarkdownReading;
    }
    SurfaceContext::None
}

fn heard_key(state: &mut State, ev: &KeyEvent, trace: &TraceId, tx: &mut Tx) -> bool {
    if matches!(ev.key, Key::Modifier { .. }) {
        return false;
    }
    if crate::profile_switcher::cancel_from_tile(state, ev) {
        return true;
    }
    if matches!(
        state.facts.connection,
        attn_client::Connection::HomeUnreachable(_)
    ) && !crate::connection::shows_desk(&state.facts)
    {
        let retry = ev.mods == Mods::default()
            && match &ev.key {
                Key::Enter => true,
                Key::Text(text) => text.eq_ignore_ascii_case("r"),
                _ => false,
            };
        if retry {
            crate::connection::retry_home(state);
        }
        return retry;
    }
    if crate::hints::on_key(state, ev, tx) {
        return true;
    }
    if crate::held_shell::focused(tx.focused()) && crate::held_shell::holds(state) {
        return held_shell_key(state, ev, trace, tx);
    }
    if !crate::visibility::covered(state, tx).asks {
        let terminal = crate::asks::panel::keys_terminal(state);
        match (tx.focused(), &terminal) {
            (Some(crate::asks::panel::TERMINAL), _) | (None, Some(_)) => {
                return ask_terminal_key(state, terminal, ev, trace, tx);
            }
            (Some(_), Some(_)) if crate::asks::panel::let_keys_go(state) => {
                crate::follow_terminals(state, tx);
            }
            _ => {}
        }
    }
    let escape = ev.key == Key::Escape;
    let disarmed = escape && crate::sidebar::crew::disarm(state);
    let ctx = key_context(state, tx, tx.in_text_field());
    if ctx.modal {
        return bound(state, ev, &ctx, tx) || disarmed;
    }
    if escape && crate::chief::setup_shows(state) {
        crate::chief::dismiss(state, true, tx);
        return true;
    }
    let closed = escape && state.window.desk.header_pop.open.is_some();
    if closed {
        crate::desktop::header_pop::close(state);
    }
    route(state, ev, &ctx, trace, tx) || disarmed || closed
}

fn held_shell_key(state: &mut State, ev: &KeyEvent, trace: &TraceId, tx: &mut Tx) -> bool {
    if crate::settings::route::shell_key(state, ev, tx) {
        return true;
    }
    if let Press::Action(Action::UiOpenSettings) =
        state.keymap.resolve(ev, tx, &KeyContext::default())
    {
        return crate::held_shell::hand_back(state, tx);
    }
    let terminal = crate::held_shell::keys_terminal(state);
    if let Some(id) = &terminal
        && let Some(chord) = clipboard_chord(ev)
        && clipboard(state, id, chord, tx)
    {
        return true;
    }
    terminal.is_none() || send_to_terminal(state, terminal, ev, trace, tx)
}

fn ask_terminal_key(
    state: &mut State,
    terminal: Option<String>,
    ev: &KeyEvent,
    trace: &TraceId,
    tx: &mut Tx,
) -> bool {
    match state.keymap.resolve(ev, tx, &KeyContext::default()) {
        Press::Action(Action::DockAsks) => return crate::asks::panel::hand_back(state, tx),
        Press::Action(Action::TerminalLabelIds) if crate::hints::start(state, tx) => return true,
        _ => {}
    }
    if let Some(id) = &terminal
        && let Some(chord) = clipboard_chord(ev)
        && clipboard(state, id, chord, tx)
    {
        return true;
    }
    crate::asks::panel_key(state, ev, tx)
        || terminal.is_none()
        || send_to_terminal(state, terminal, ev, trace, tx)
}

fn route(state: &mut State, ev: &KeyEvent, ctx: &KeyContext, trace: &TraceId, tx: &mut Tx) -> bool {
    if let Some(second) = follow_leader(&mut state.window.leader, &state.keymap, ev, tx) {
        if let Some(action) = second
            && !crate::browser::press_page_key(state, &action, tx)
            && !ctx.layer_holds(&action)
        {
            run_shortcut(state, action, tx);
        }
        return true;
    }
    if !ctx.field && route_layer(state, ev, ctx, tx) {
        return true;
    }
    if ev.key == Key::Escape && route_escape(state, ev, ctx, tx) {
        return true;
    }
    if ctx.field {
        return false;
    }
    if route_surface_overlay(state, ev, ctx, tx) {
        return true;
    }
    if tx.focused().is_none()
        && !ev.mods.cmd
        && !ev.mods.ctrl
        && let Key::Text(typed) = &ev.key
        && typed.chars().count() == 1
        && let Some(digit) = typed.chars().next().and_then(|c| c.to_digit(10))
        && crate::annotations::draft::digit(state, digit, tx)
    {
        return true;
    }
    let terminal = ctx.terminal.then(|| keyboard_terminal(state, tx)).flatten();
    if let Some(id) = &terminal
        && let Some(chord) = clipboard_chord(ev)
        && clipboard(state, id, chord, tx)
    {
        return true;
    }
    if terminal.is_some() && (types_text(ev) || is_shell_ctrl_letter(ev)) {
        return send_to_terminal(state, terminal, ev, trace, tx);
    }
    if ctx.surface == SurfaceContext::Chat
        && tx.focused().is_none()
        && let Some(command) = state.keymap.scoped_command(CommandScope::Chat, ev, tx)
        && crate::chat::run_scoped(state, command, tx)
    {
        return true;
    }
    if let Some(page) = crate::browser::holding_keys(state)
        && crate::artifact::comments::send_key(state, &page, ev, tx)
    {
        return true;
    }
    match state.keymap.resolve(ev, tx, ctx) {
        Press::Action(action) => {
            state.window.vim_prefix = None;
            crate::artifact::tile::key(state, &action, tx)
                || crate::browser::press_page_key(state, &action, tx)
                || ctx.layer_holds(&action)
                || run_chord(state, action, tx)
                || send_to_terminal(state, terminal, ev, trace, tx)
        }
        Press::Unbound => {
            (ev.key != Key::Escape && route_surface_unbound(state, ev, ctx, tx))
                || send_to_terminal(state, terminal, ev, trace, tx)
        }
        Press::Leader { chord, sequences } => {
            state.window.vim_prefix = None;
            start_leader(&mut state.window.leader, chord, sequences, tx);
            true
        }
    }
}

fn route_layer(state: &mut State, ev: &KeyEvent, ctx: &KeyContext, tx: &mut Tx) -> bool {
    match ctx.layer {
        Some(Layer::Overview) => crate::desktop::overview_key(state, ev, tx),
        Some(Layer::Arrange) => crate::desktop::arrange::key(state, ev, tx),
        _ => false,
    }
}

fn route_surface_overlay(state: &mut State, ev: &KeyEvent, ctx: &KeyContext, tx: &mut Tx) -> bool {
    match ctx.surface {
        SurfaceContext::MarkdownAnnotating => crate::markdown::annotating::on_key(state, ev, tx),
        SurfaceContext::Review { overlay: true } => crate::review::on_key(state, ev, tx),
        _ => false,
    }
}

fn route_escape(state: &mut State, ev: &KeyEvent, ctx: &KeyContext, tx: &mut Tx) -> bool {
    if !ctx.field {
        if ctx.surface == SurfaceContext::MarkdownAnnotating
            && crate::markdown::annotating::on_key(state, ev, tx)
        {
            return true;
        }
        if matches!(ctx.surface, SurfaceContext::Review { .. })
            && crate::review::on_key(state, ev, tx)
        {
            return true;
        }
        if crate::markdown::reading_key(state, ev, tx) {
            return true;
        }
        if tx.focused().is_none() && crate::annotations::draft::escape(state, tx) {
            return true;
        }
        if crate::markdown::sending::escape(state) {
            return true;
        }
        if tx.focused().is_none() && crate::shell::escape_drawers(state, tx) {
            return true;
        }
        if ctx.surface == SurfaceContext::LaunchFailed && crate::launch_tile::on_key(state, ev, tx)
        {
            return true;
        }
        if ctx.surface == SurfaceContext::Chat && crate::chat::on_key(state, ev, tx) {
            return true;
        }
        if tx.focused().is_none() && crate::desktop::escape(state, tx) {
            return true;
        }
        if tx.focused().is_none() && crate::module::escape_unfocused(state, ev, tx) {
            return true;
        }
    }
    crate::garden::plan_editor::escape_tile(state, tx) || crate::garden::climb_tile(state, tx)
}

fn route_surface_unbound(state: &mut State, ev: &KeyEvent, ctx: &KeyContext, tx: &mut Tx) -> bool {
    match ctx.surface {
        SurfaceContext::Review { overlay: false } if crate::review::on_key(state, ev, tx) => {
            return true;
        }
        SurfaceContext::LaunchFailed if crate::launch_tile::on_key(state, ev, tx) => return true,
        SurfaceContext::Chat if crate::chat::on_key(state, ev, tx) => return true,
        _ => {}
    }
    crate::view::on_key(state, ev, tx)
        || (tx.focused().is_none() && crate::module::start_unfocused(state, ev, tx))
        || crate::markdown::reading_key(state, ev, tx)
}

pub(crate) fn start_leader(
    pending: &mut Option<Leader>,
    chord: Chord,
    sequences: Vec<(Action, Chord)>,
    tx: &mut Tx,
) {
    let until = tx.clock() + LEADER_TIMEOUT;
    *pending = Some(Leader {
        chord,
        sequences,
        until,
    });
    tx.wake_at(until);
}

pub(crate) fn follow_leader(
    pending: &mut Option<Leader>,
    keymap: &Keymap,
    ev: &KeyEvent,
    tx: &mut Tx,
) -> Option<Option<Action>> {
    let leader = pending.take().filter(|l| tx.clock() < l.until)?;
    if ev.key == Key::Escape {
        return Some(None);
    }
    let action = keymap.then(ev, tx, &leader.sequences);
    if action.is_none() && (tx.key_repeat() || keymap.matches(&leader.chord, ev, tx)) {
        start_leader(pending, leader.chord, leader.sequences, tx);
    }
    Some(action)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Clipboard {
    Copy,
    CopyCommand,
    Paste,
}

fn clipboard_chord(ev: &KeyEvent) -> Option<Clipboard> {
    let Key::Command(letter) = ev.key else {
        return None;
    };
    let letter = letter.to_ascii_lowercase();
    if !matches!(letter, 'c' | 'v') {
        return None;
    }
    let m = ev.mods;
    let mac = KeyPlatform::current() == KeyPlatform::Mac;
    if mac {
        return match (letter, m.cmd, m.shift) {
            ('v', true, false) => Some(Clipboard::Paste),
            ('c', true, false) => Some(Clipboard::Copy),
            ('c', true, true) => Some(Clipboard::CopyCommand),
            _ => None,
        };
    }
    if !m.ctrl {
        return None;
    }
    match (letter, m.shift, m.alt) {
        ('v', true, false) => Some(Clipboard::Paste),
        ('c', true, false) => Some(Clipboard::Copy),
        ('c', false, true) => Some(Clipboard::CopyCommand),
        _ => None,
    }
}

fn clipboard(state: &mut State, id: &str, chord: Clipboard, tx: &mut Tx) -> bool {
    match chord {
        Clipboard::Copy => {
            if let Some(text) = state.terminals.copy_text(id) {
                tx.copy(text);
            }
            true
        }
        Clipboard::CopyCommand => {
            let text = state.terminals.copy_markdown(id).or_else(|| {
                let block = state.terminals.block_id(id)?;
                state
                    .terminals
                    .block_text(id, block, crate::terminal::Part::Command)
            });
            text.map(|text| tx.copy(text)).is_some()
        }
        Clipboard::Paste => {
            tx.read_clipboard(on_paste);
            true
        }
    }
}

fn types_text(ev: &KeyEvent) -> bool {
    matches!(ev.key, Key::Text(_)) && !ev.mods.cmd && !ev.mods.ctrl
}

fn is_shell_ctrl_letter(ev: &KeyEvent) -> bool {
    KeyPlatform::current() != KeyPlatform::Mac
        && ev.mods.ctrl
        && !ev.mods.alt
        && !ev.mods.shift
        && matches!(ev.key, Key::Command(c) if c.is_ascii_alphabetic())
}

fn send_to_terminal(
    state: &mut State,
    terminal: Option<String>,
    ev: &KeyEvent,
    trace: &TraceId,
    tx: &mut Tx,
) -> bool {
    let Some(id) = terminal else {
        return false;
    };
    let platform = KeyPlatform::current();
    let bytes = match keys::press(ev, tx.physical_key(), tx.key_repeat(), platform) {
        None => return false,
        Some(keys::Press::Bytes(bytes)) => bytes.to_vec(),
        Some(keys::Press::Encode(key)) => match state.terminals.encode_key(&id, &key) {
            Some(bytes) => bytes,
            None => return false,
        },
    };
    if bytes.is_empty() {
        let now = tx.clock();
        state
            .terminals
            .trace
            .lock()
            .unwrap()
            .decide(trace, &id, Decision::Empty, now);
        return true;
    }
    type_into(state, &id, &bytes, trace, tx)
}

fn type_into(
    state: &mut State,
    terminal: &str,
    bytes: &[u8],
    trace: &TraceId,
    tx: &mut Tx,
) -> bool {
    match crate::terminal::type_into(state, terminal, bytes, trace, tx) {
        Typed::Taken => state.window.desk.refusals.sent(terminal),
        Typed::Refused => crate::desktop::refusal::flash(state, terminal, tx),
        Typed::Nowhere => return false,
    }
    true
}

pub(crate) fn covers(now: Mods, held: Mods) -> bool {
    let kept = |held: bool, now: bool| !held || now;
    kept(held.shift, now.shift)
        && kept(held.cmd, now.cmd)
        && kept(held.alt, now.alt)
        && kept(held.ctrl, now.ctrl)
        && kept(held.logo, now.logo)
}

pub(crate) fn chord_of(mods: Mods, key: ChordKey) -> Chord {
    [
        (mods.cmd, ChordMod::Primary),
        (mods.ctrl, ChordMod::Ctrl),
        (mods.alt, ChordMod::Alt),
        (mods.shift, ChordMod::Shift),
        (mods.logo, ChordMod::Super),
    ]
    .into_iter()
    .filter(|(down, _)| *down)
    .fold(Chord::new(key), |chord, (_, m)| chord.with(m))
}

pub(crate) fn on_modifiers(state: &mut State, mods: Mods, tx: &mut Tx) {
    let unlabelled = crate::hints::on_modifiers(state, mods);
    let landed = crate::desktop::overview_modifiers(state, mods, tx)
        || crate::profile_switcher::on_modifiers(state, mods, tx);
    let pointed = state
        .terminals
        .accelerator(crate::terminal::accelerator(mods));
    let tinted = crate::notebook::review::on_modifiers(state, mods);
    if !unlabelled && !landed && !pointed && !tinted {
        tx.live_only();
    }
}

pub(crate) fn on_ime(state: &mut State, ime: &Ime, tx: &mut Tx) -> bool {
    let taken = composed(state, ime, tx);
    let now = tx.clock();
    state
        .terminals
        .trace
        .lock()
        .unwrap()
        .write_due(&state.facts, now);
    taken
}

fn composed(state: &mut State, ime: &Ime, tx: &mut Tx) -> bool {
    let composing = match ime {
        Ime::Preedit(text, _, _) if !text.is_empty() => Some(text),
        _ => None,
    };
    if composing.is_none() {
        state.terminals.end_composition();
    }
    if state.window.hints.on() {
        return true;
    }
    if crate::notebook::ime(state, ime, tx) {
        return true;
    }
    if let Ime::Commit(text) = ime
        && !text.is_empty()
        && crate::view::type_into_script(state, text, false, tx)
    {
        return true;
    }
    let Some(id) = keyboard_terminal(state, tx) else {
        return false;
    };
    let now = tx.clock();
    match ime {
        Ime::Preedit(..) => {
            if let Some(text) = composing {
                if state.terminals.preedit(&id).is_none() {
                    let mut trace_log = state.terminals.trace.lock().unwrap();
                    let trace = trace_log.window_heard(
                        Heard::CompositionStart,
                        Target::Terminal,
                        false,
                        now,
                    );
                    trace_log.decide(&trace, &id, Decision::Started, now);
                }
                state.terminals.compose(&id, text);
            }
            true
        }
        Ime::Commit(text) if !text.is_empty() => {
            let trace = state.terminals.trace.lock().unwrap().window_heard(
                Heard::CompositionEnd,
                Target::Terminal,
                false,
                now,
            );
            type_into(state, &id, text.as_bytes(), &trace, tx)
        }
        Ime::Commit(_) | Ime::Select(_) | Ime::Enabled | Ime::Disabled => false,
    }
}

pub(crate) fn on_paste(state: &mut State, content: &ClipboardContent, tx: &mut Tx) {
    if state.window.hints.on() {
        return;
    }
    if !content.text().is_empty() && crate::notebook::paste(state, content.text(), tx) {
        return;
    }
    if !content.text().is_empty() && crate::chat::paste(state, content.text(), tx) {
        return;
    }
    if !content.text().is_empty() && crate::view::type_into_script(state, content.text(), true, tx)
    {
        return;
    }
    if crate::chat::paste_picture(state, content, tx) {
        return;
    }
    if content.text().is_empty()
        && let Some(image) = content.image()
        && crate::view::paste_into_script(state, image, tx)
    {
        return;
    }
    let Some(id) = keyboard_terminal(state, tx) else {
        return;
    };
    let now = tx.clock();
    let trace = state.terminals.trace.lock().unwrap().window_heard(
        Heard::Paste,
        Target::Terminal,
        false,
        now,
    );
    let bytes = if content.image().is_some() {
        Some(b"\x16".to_vec())
    } else if content.text().is_empty() {
        None
    } else {
        state.terminals.encode_paste(&id, content.text())
    };
    match bytes {
        Some(bytes) => {
            type_into(state, &id, &bytes, &trace, tx);
        }
        None => state
            .terminals
            .trace
            .lock()
            .unwrap()
            .decide(&trace, &id, Decision::Empty, now),
    }
    state
        .terminals
        .trace
        .lock()
        .unwrap()
        .write_due(&state.facts, now);
}

pub(crate) fn on_field_key(state: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let target = Target::of(tx.focused(), true, false);
    let now = tx.clock();
    state
        .terminals
        .trace
        .lock()
        .unwrap()
        .field_heard(Heard::Key(ev, tx.key_repeat()), target, now);
    if crate::hints::on_key(state, ev, tx) || crate::desktop::overview_held_key(state, ev, tx) {
        return true;
    }
    let ctx = key_context(state, tx, true);
    if ctx.modal {
        return false;
    }
    if ctx.layer == Some(Layer::Asks) && crate::asks::panel_key(state, ev, tx) {
        return true;
    }
    if ctx.chat_composer
        && let Some(command) = state.keymap.scoped_command(CommandScope::Chat, ev, tx)
        && crate::chat::run_scoped(state, command, tx)
    {
        return true;
    }
    match state.keymap.resolve(ev, tx, &ctx) {
        Press::Action(action) => ctx.layer_holds(&action) || run_chord(state, action, tx),
        Press::Leader { .. } | Press::Unbound => false,
    }
}

fn modal(state: &State) -> bool {
    state.window.snooze.is_some()
        || crate::garden::modal_open(state)
        || crate::module::is_confirming(state)
        || matches!(
            state.window.layer,
            Some(Layer::NewSession | Layer::CloseDesktop | Layer::RemoveBot | Layer::SharedCodex)
        )
}

fn bound(state: &State, ev: &KeyEvent, ctx: &KeyContext, tx: &Tx) -> bool {
    let focus = Focus {
        field: ctx.field,
        ..Focus::default()
    };
    state.keymap.press(ev, tx, focus) != Press::Unbound
}

fn run_chord(state: &mut State, action: Action, tx: &mut Tx) -> bool {
    let Some(toward) = action
        .walks_toward()
        .filter(|_| state.window.tile.is_none())
    else {
        return run_shortcut(state, action, tx);
    };
    crate::desktop::overview_chord(state, toward, tx);
    record_shortcut(state, &action);
    true
}

fn run_shortcut(state: &mut State, action: Action, tx: &mut Tx) -> bool {
    let ran = run(state, action.clone(), tx) == Outcome::Ran;
    if ran {
        record_shortcut(state, &action);
    }
    ran
}

fn record_shortcut(state: &State, action: &Action) {
    crate::app_actions::record(state, "shortcut", &[("id", action.id().into())]);
}
