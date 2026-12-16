use attn_term::keys;
use rune::{
    Chord, ChordKey, ChordMod, ClipboardContent, Ime, Key, KeyEvent, KeyPlatform, Mods, Tx,
};

use crate::State;
use crate::action::Action;
use crate::dispatch::{Outcome, run};
use crate::keymap::{Focus, Keymap, Press};
use crate::shell::{LEADER_TIMEOUT, Leader};
use crate::terminal::{Decision, Heard, Target, TraceId, Typed};

/// A key the window hears: from Rune when nothing has focus, or after a focused control
/// passed it on. A focused text field has already offered it to `on_field_key` and taken
/// typing and its edit commands. A layer that captures navigation holds the app's shortcuts.
///
/// Escape first lets go of an armed crew row and a header popover, then goes on as any key.
/// The order: a pending sequence takes the next key; the terminal holding the keyboard keeps
/// what types text and the shell's own Ctrl keys on Linux; then the keymap, unless a text field
/// passed the key on; then the terminal; then nothing. A modal dialog keeps every bound key
/// from acting, and from the menu bar.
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

/// The terminal the window's keys type into: none while an element holds the keyboard.
pub(crate) fn keyboard_terminal(state: &State, tx: &Tx) -> Option<String> {
    match tx.focused() {
        None => crate::asks::panel::keys_terminal(state)
            .or_else(|| state.window.typing_terminal(&state.facts)),
        Some(crate::asks::panel::TERMINAL) => crate::asks::panel::keys_terminal(state),
        focused if crate::held_shell::focused(focused) => crate::held_shell::keys_terminal(state),
        Some(_) => None,
    }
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
    if !crate::shell::covered(state).asks {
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
    if modal(state) {
        return bound(state, ev, tx) || disarmed;
    }
    if escape && crate::chief::setup_shows(state) {
        crate::chief::dismiss(state, true, tx);
        return true;
    }
    let closed = escape && state.window.desk.header_pop.open.is_some();
    if closed {
        crate::desktop::header_pop::close(state);
    }
    route(state, ev, trace, tx) || disarmed || closed
}

/// A key while an embedded shell holds the keyboard: the model picker keeps the keys that move
/// in it while its setup draws the shell, the Settings chord hands it back to the shell's page,
/// the clipboard chords act, and every other key is the shell's, or nobody's while the shell
/// starts.
fn held_shell_key(state: &mut State, ev: &KeyEvent, trace: &TraceId, tx: &mut Tx) -> bool {
    if crate::settings::route::shell_key(state, ev, tx) {
        return true;
    }
    if let Press::Action(Action::UiOpenSettings) = state.keymap.press(ev, tx, Focus::default()) {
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

/// A key while the Asks panel's terminal holds the keyboard: the Asks chord hands it back to
/// the question, the panel's own chords and send act, and every other key is the shell's, or
/// nobody's while the shell starts or after the home refused it.
fn ask_terminal_key(
    state: &mut State,
    terminal: Option<String>,
    ev: &KeyEvent,
    trace: &TraceId,
    tx: &mut Tx,
) -> bool {
    let focus = Focus::default();
    match state.keymap.press(ev, tx, focus) {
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

fn route(state: &mut State, ev: &KeyEvent, trace: &TraceId, tx: &mut Tx) -> bool {
    if let Some(second) = follow_leader(&mut state.window.leader, &state.keymap, ev, tx) {
        if let Some(action) = second
            && !crate::browser::press_page_key(state, &action, tx)
            && !held(state, &action)
        {
            run_shortcut(state, action, tx);
        }
        return true;
    }
    let field = tx.in_text_field();
    if !field && crate::desktop::overview_key(state, ev, tx) {
        return true;
    }
    if !field && crate::desktop::arrange::key(state, ev, tx) {
        return true;
    }
    if !field && crate::markdown::annotating::on_key(state, ev, tx) {
        return true;
    }
    if !field && crate::review::on_key(state, ev, tx) {
        return true;
    }
    if !field && ev.key == Key::Escape && crate::markdown::reading_key(state, ev, tx) {
        return true;
    }
    if ev.key == Key::Escape
        && tx.focused().is_none()
        && crate::annotations::draft::escape(state, tx)
    {
        return true;
    }
    if let Key::Text(typed) = &ev.key
        && tx.focused().is_none()
        && !ev.mods.cmd
        && !ev.mods.ctrl
        && let Some(digit) = typed.chars().next().and_then(|c| c.to_digit(10))
        && typed.chars().count() == 1
        && crate::annotations::draft::digit(state, digit, tx)
    {
        return true;
    }
    if ev.key == Key::Escape && !field && crate::markdown::sending::escape(state) {
        return true;
    }
    if ev.key == Key::Escape && tx.focused().is_none() && crate::shell::escape_drawers(state, tx) {
        return true;
    }
    if !field && crate::launch_tile::on_key(state, ev, tx) {
        return true;
    }
    if !field && crate::chat::on_key(state, ev, tx) {
        return true;
    }
    if ev.key == Key::Escape && tx.focused().is_none() && crate::desktop::escape(state, tx) {
        return true;
    }
    if ev.key == Key::Escape && crate::garden::climb_tile(state, tx) {
        return true;
    }
    if field {
        return false;
    }
    let terminal = keyboard_terminal(state, tx);
    if let Some(id) = &terminal
        && let Some(chord) = clipboard_chord(ev)
        && clipboard(state, id, chord, tx)
    {
        return true;
    }
    if terminal.is_some() && (types_text(ev) || is_shell_ctrl_letter(ev)) {
        return send_to_terminal(state, terminal, ev, trace, tx);
    }
    let focus = Focus {
        field: false,
        terminal: terminal.is_some(),
        page: crate::browser::holds_keys(state),
    };
    match state.keymap.press(ev, tx, focus) {
        Press::Action(action) => {
            state.window.vim_prefix = None;
            crate::browser::press_page_key(state, &action, tx)
                || held(state, &action)
                || run_chord(state, action, tx)
                || send_to_terminal(state, terminal, ev, trace, tx)
        }
        Press::Unbound => {
            (ev.key != Key::Escape
                && (crate::view::on_key(state, ev, tx)
                    || crate::markdown::reading_key(state, ev, tx)))
                || send_to_terminal(state, terminal, ev, trace, tx)
        }
        Press::Leader { chord, sequences } => {
            state.window.vim_prefix = None;
            start_leader(&mut state.window.leader, chord, sequences, tx);
            true
        }
    }
}

/// Waits for the second key of the sequences `chord` leads.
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

/// The key after a leader still waiting in `pending`, which takes it: the action of the
/// sequence it completes, if any. Escape drops the leader; the leader again, or a held key,
/// keeps it waiting. `None` when no leader waits.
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

/// The terminal's clipboard keys: ⌘C, ⇧⌘C and ⌘V on macOS,
/// and Ctrl+Shift+C, Ctrl+Alt+C and Ctrl+Shift+V elsewhere, where plain Ctrl+C belongs to the
/// shell.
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

/// Copies the terminal's selection or selected block, or pastes into it: true when the key is
/// the terminal's, so it never reaches the program. Copy and paste are always the terminal's,
/// even with nothing to copy; ⇧⌘C copies the selection as Markdown, or else the selected
/// block's command, and is the program's when there is neither.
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

/// A key that types a character, which a binding never takes from the terminal it would type
/// into.
fn types_text(ev: &KeyEvent) -> bool {
    matches!(ev.key, Key::Text(_)) && !ev.mods.cmd && !ev.mods.ctrl
}

/// Plain Ctrl and a letter belong to the shell on Linux, whatever the keymap says.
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

/// What an input method composed for the terminal holding the keyboard: a dead key's accent,
/// a CJK conversion, the emoji picker, dictation.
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

/// A paste into the terminal holding the keyboard: text bracketed when its program asked, or
/// for an image the Ctrl-V byte, which tells an agent to read the image off the clipboard
/// itself.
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

/// A key pressed in a focused text field, before the field hears it: a chord bound to an action the
/// field does not keep runs it. A field never starts a sequence, and a modal dialog's field hears
/// every key first.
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
    if modal(state) {
        return false;
    }
    if crate::asks::is_open(state) && crate::asks::panel_key(state, ev, tx) {
        return true;
    }
    if crate::chat::on_field_key(state, ev, tx) {
        return true;
    }
    let focus = Focus {
        field: true,
        ..Focus::default()
    };
    match state.keymap.press(ev, tx, focus) {
        Press::Action(action) => held(state, &action) || run_chord(state, action, tx),
        Press::Leader { .. } | Press::Unbound => false,
    }
}

/// A modal dialog, or the snooze menu, which holds every shortcut under it.
fn modal(state: &State) -> bool {
    use crate::shell::Layer;
    state.window.snooze.is_some()
        || crate::garden::modal_open(state)
        || matches!(
            state.window.layer,
            Some(Layer::NewSession | Layer::CloseDesktop | Layer::SharedCodex)
        )
}

/// Whether the open layer holds the action's key, which then acts on nothing, not even the
/// menu bar.
fn held(state: &State, action: &Action) -> bool {
    let acts_in_layer =
        *action == Action::SessionDetails && crate::desktop::header_pop::is_in_sheet(state);
    !acts_in_layer && (state.window.layer).is_some_and(|layer| layer.holds(action))
}

fn bound(state: &State, ev: &KeyEvent, tx: &Tx) -> bool {
    let focus = Focus {
        field: tx.in_text_field(),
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

/// Whether the shortcut's action ran.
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
