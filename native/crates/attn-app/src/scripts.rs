use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use attn_client::TileKey;
use attn_protocol::ModuleScreenReportMessage;
use attn_tile::Data;
use rune::{Key, KeyEvent, Tx};
use serde_json::Value;

use crate::State;
use crate::desktop::TileWindow;

/// The host that runs the scripts of the screens this window draws.
pub(crate) struct Scripts(attn_tile::Scripts<State, TileKey>);

impl Default for Scripts {
    fn default() -> Scripts {
        let mut scripts = attn_tile::Scripts::default();
        scripts.keep_fields(|state: &mut State| state.scripts.fields_mut());
        scripts.keep_pastes(crate::module::pasted);
        scripts.draw_asks(attn_tile::AsksOf {
            draw: crate::asks::part,
            reads: crate::asks::reads,
        });
        scripts.draw_editors(crate::module::editor::EDITORS);
        scripts.draw_places(crate::module::placed);
        scripts.open_from_parts(crate::module::on_part);
        Scripts(scripts)
    }
}

impl std::ops::Deref for Scripts {
    type Target = attn_tile::Scripts<State, TileKey>;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl std::ops::DerefMut for Scripts {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

/// The largest pasted image attn takes, as PNG bytes.
pub(crate) const PASTE_LIMIT: usize = 20 * 1024 * 1024;

#[derive(Clone, Default)]
pub struct FrameCost(Arc<AtomicU64>);

impl FrameCost {
    pub fn record(&self, update_ms: f64) {
        self.0.store(update_ms.to_bits(), Ordering::Relaxed);
    }

    fn last_ms(&self) -> f64 {
        f64::from_bits(self.0.load(Ordering::Relaxed))
    }
}

/// Leaves the tile holding attn's keyboard: attn's keys work again, and Return goes back in.
pub(crate) fn leave_tile(state: &mut State, tx: &mut Tx) {
    step_out(state);
    tx.blur();
}

/// Keeps attn's keyboard in its tile with no part of the screen focused, as when a field lets go
/// with nothing around it to take the keys.
pub(crate) fn keep_unfocused(state: &mut State, tx: &mut Tx) {
    tx.blur();
    state.window.ephemeral.focus.keep_scripted_unfocused();
}

/// The tile whose screen has attn's keyboard inside it.
pub(crate) fn inside(state: &State) -> Option<&str> {
    state.window.ephemeral.focus.scripted_inside()
}

pub(crate) fn key(tile: &str) -> String {
    format!("tile.{tile}.script")
}

pub(crate) fn holder(state: &State) -> Option<TileKey> {
    let tile = crate::module::held(state)?;
    let desktop = state.window.keyboard.as_ref()?.desktop.clone();
    Some(TileKey { desktop, tile })
}

pub(crate) fn with_keyboard(state: &State) -> Option<TileKey> {
    crate::asks::panel::keys_script(state).or_else(|| holder(state))
}

pub(crate) fn step_out(state: &mut State) -> bool {
    if let Some(tile) = state
        .window
        .ephemeral
        .focus
        .scripted_holder()
        .map(str::to_owned)
    {
        state.scripts.release_keyboard_by_name(&tile);
    }
    state.window.ephemeral.focus.step_out_scripted()
}

pub(crate) fn enter(state: &mut State, tile: &str, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if ev.key != Key::Enter || !state.window.ephemeral.focus.enter_scripted(tile) {
        return false;
    }
    tx.focus_and_reveal(key(tile), true);
    true
}

pub(crate) fn enter_held(state: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if tx.focused().is_some() || ev.mods.cmd || ev.mods.ctrl || ev.mods.alt {
        return false;
    }
    holder(state).is_some_and(|place| enter(state, &place.tile, ev, tx))
}

pub(crate) fn follow(
    state: &mut State,
    now: f64,
    vis: &crate::visibility::SurfaceVisibility,
    tx: &mut Tx,
) -> bool {
    let called = state.scripts.take_called();
    let ran = !called.is_empty();
    let ran_attns = called.iter().any(crate::module::runs_attns);
    for called in called {
        crate::module::carry_out(state, called, tx);
    }
    let asked = crate::dialog::follow(state, tx);
    let fed = crate::module::feed(state, vis, ran_attns);
    if fed && ran_attns {
        tx.animated();
    }
    let shown = crate::module::shown(state, vis);
    let update_ms = state.frame_cost.last_ms();
    let unseen = crate::module::unseen(state, vis, &shown);
    let seen = shown.difference(&unseen).cloned().collect();
    state.scripts.draw_unseen(unseen);
    let follow = (state.scripts).follow(&shown, now, update_ms, tx);
    crate::module::ask_seeds(state, &seen, tx);
    crate::module::ask_whole_seeds(state, &seen, tx);
    if !follow.called.is_empty() {
        tx.wake_after(std::time::Duration::ZERO);
    }
    for called in follow.called {
        crate::module::carry_out(state, called, tx);
    }
    let filled = crate::module::fill::follow(state, tx);
    crate::module::hand_awaited_action(state, tx);
    crate::markdown::images::follow_modules(state, &shown, tx);
    if crate::module::asks_drawn_moved(state) {
        crate::chat::follow(state, tx);
    }
    report(state);
    let changed = asked || fed || follow.changed || ran || filled;
    if changed && state.window.desk.header_pop.open.is_some() {
        tx.wake_after(std::time::Duration::ZERO);
    }
    changed
}

fn report(state: &mut State) {
    let window = state.window.tile.as_ref().map(TileWindow::key);
    for report in state.scripts.reports() {
        if crate::dialog::is_shipped(&report.tile) {
            continue;
        }
        let running = crate::module::running_at(state, &report.tile);
        if running.is_none() && report.runs {
            continue;
        }
        let (module, screen, version) = running
            .map(|(screen, version)| (screen.module, screen.name, version))
            .unwrap_or_default();
        let (place, runs) = (report.tile.clone(), report.runs);
        let send = || {
            let _ = state.daemon.send(&ModuleScreenReportMessage {
                desktop_id: report.tile.desktop,
                tile_id: report.tile.tile,
                module,
                screen,
                version,
                runs: report.runs,
                problem: report.problem,
                line: report.line.map(i64::from),
                warnings: (!report.warnings.is_empty()).then_some(report.warnings),
                ..ModuleScreenReportMessage::new()
            });
        };
        state.shared.report_tile(&place, window, runs, send);
    }
}

pub(crate) fn reconnected(state: &mut State) {
    state.scripts.report_again();
    crate::module::reconnected(state);
}

pub(crate) fn value_of(data: &Data) -> Value {
    match data {
        Data::Nil => Value::Null,
        Data::Bool(b) => Value::Bool(*b),
        Data::Integer(i) => Value::from(*i),
        Data::Number(n) => serde_json::Number::from_f64(*n).map_or(Value::Null, Value::Number),
        Data::String(s) => Value::String(s.clone()),
        Data::List(items) => Value::Array(items.iter().map(value_of).collect()),
        Data::Map(fields) => Value::Object(
            fields
                .iter()
                .map(|(k, v)| (k.clone(), value_of(v)))
                .collect(),
        ),
    }
}

pub(crate) fn data_of(value: &Value) -> Data {
    match value {
        Value::Null => Data::Nil,
        Value::Bool(b) => Data::Bool(*b),
        Value::Number(n) => match n.as_i64() {
            Some(i) => Data::Integer(i),
            None => Data::Number(n.as_f64().unwrap_or_default()),
        },
        Value::String(s) => Data::String(s.clone()),
        Value::Array(items) => Data::List(items.iter().map(data_of).collect()),
        Value::Object(fields) => Data::Map(
            fields
                .iter()
                .map(|(k, v)| (k.clone(), data_of(v)))
                .collect::<BTreeMap<_, _>>(),
        ),
    }
}
