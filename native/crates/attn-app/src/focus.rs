use attn_client::TileKey;
use rune::Tx;

use crate::State;
use crate::browser::PageId;
use crate::held_shell::Owner as ShellOwner;
use crate::shell::{Holder, Layer, Window};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum FocusScope {
    Layer(Layer),
    Overlay(Overlay),
    HeldShell(ShellOwner),
    AsksTerminal,
    AsksView(TileKey),
    WebView(PageId),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Overlay {
    ChatStash,
    GardenBedForm,
    GardenBedPicker,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum FocusReturn {
    Modal,
    Control { key: String, ring: bool },
    Blur,
    None,
}

impl FocusReturn {
    pub(crate) fn from_tx(tx: &Tx) -> FocusReturn {
        match tx.focused() {
            Some(key) => FocusReturn::Control {
                key: key.to_owned(),
                ring: tx.focus_visible(),
            },
            None => FocusReturn::Blur,
        }
    }

    pub(crate) fn control_or_modal(tx: &Tx) -> FocusReturn {
        match tx.focused() {
            Some(key) => FocusReturn::Control {
                key: key.to_owned(),
                ring: false,
            },
            None => FocusReturn::Modal,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ActiveFocus {
    HeldShell(ShellOwner),
    AsksTerminal,
    AsksView(TileKey),
    WebView(PageId),
    Field,
    Control,
    Tile(Holder),
    None,
}

#[derive(Clone, Debug)]
struct Entry {
    scope: FocusScope,
    prior_layer: Option<Layer>,
    on_pop: FocusReturn,
}

#[derive(Default)]
struct ScriptedTile {
    holder: Option<TileKey>,
    blurred: Option<(u64, String)>,
    inside: bool,
    unfocused: bool,
    pending_focus: bool,
}

#[derive(Default)]
pub struct FocusStack {
    entries: Vec<Entry>,
    scripted: ScriptedTile,
}

impl FocusStack {
    pub(crate) fn open_layer(
        &mut self,
        current_layer: &mut Option<Layer>,
        layer: Layer,
        on_pop: FocusReturn,
    ) {
        let prior_layer = if let Some(at) = self
            .entries
            .iter()
            .rposition(|e| matches!(e.scope, FocusScope::Layer(_)))
        {
            let kept = self.entries[at].prior_layer;
            self.entries.truncate(at);
            kept
        } else {
            None
        };
        self.entries.push(Entry {
            scope: FocusScope::Layer(layer),
            prior_layer,
            on_pop,
        });
        *current_layer = Some(layer);
    }

    pub(crate) fn push_layer(
        &mut self,
        current_layer: &mut Option<Layer>,
        layer: Layer,
        on_pop: FocusReturn,
    ) {
        let prior_layer = *current_layer;
        self.entries.push(Entry {
            scope: FocusScope::Layer(layer),
            prior_layer,
            on_pop,
        });
        *current_layer = Some(layer);
    }

    pub(crate) fn pop_layer(
        &mut self,
        current_layer: &mut Option<Layer>,
        layer: Layer,
    ) -> Option<FocusReturn> {
        if *current_layer != Some(layer) {
            return None;
        }
        if let Some(at) = self
            .entries
            .iter()
            .rposition(|e| e.scope == FocusScope::Layer(layer))
        {
            let entry = self.entries[at].clone();
            self.entries.truncate(at);
            *current_layer = entry.prior_layer;
            return Some(entry.on_pop);
        }
        *current_layer = None;
        Some(FocusReturn::Modal)
    }

    pub(crate) fn set_layer_return(&mut self, layer: Layer, on_pop: FocusReturn) {
        if let Some(entry) = self
            .entries
            .iter_mut()
            .rev()
            .find(|e| e.scope == FocusScope::Layer(layer))
        {
            entry.on_pop = on_pop;
        }
    }

    pub(crate) fn push_overlay(&mut self, overlay: Overlay, on_pop: FocusReturn) {
        let scope = FocusScope::Overlay(overlay);
        self.entries.retain(|e| e.scope != scope);
        self.entries.push(Entry {
            scope,
            prior_layer: None,
            on_pop,
        });
    }

    pub(crate) fn pop_overlay(&mut self, overlay: Overlay) -> Option<FocusReturn> {
        let scope = FocusScope::Overlay(overlay);
        let at = self.entries.iter().rposition(|e| e.scope == scope)?;
        Some(self.entries.remove(at).on_pop)
    }

    pub(crate) fn leave_overlay(&mut self, overlay: Overlay) {
        let scope = FocusScope::Overlay(overlay);
        self.entries.retain(|e| e.scope != scope);
    }

    pub(crate) fn push_held_shell(&mut self, owner: ShellOwner, on_pop: FocusReturn) {
        let scope = FocusScope::HeldShell(owner);
        if self.entries.iter().any(|e| e.scope == scope) {
            return;
        }
        self.entries
            .retain(|e| !matches!(e.scope, FocusScope::HeldShell(_)));
        self.entries.push(Entry {
            scope,
            prior_layer: None,
            on_pop,
        });
    }

    pub(crate) fn pop_held_shell(&mut self) -> Option<(ShellOwner, FocusReturn)> {
        let at = self
            .entries
            .iter()
            .rposition(|e| matches!(e.scope, FocusScope::HeldShell(_)))?;
        let entry = self.entries.remove(at);
        match entry.scope {
            FocusScope::HeldShell(owner) => Some((owner, entry.on_pop)),
            _ => None,
        }
    }

    pub(crate) fn leave_held_shell(&mut self, owner: &ShellOwner) -> bool {
        let before = self.entries.len();
        self.entries
            .retain(|e| !matches!(&e.scope, FocusScope::HeldShell(o) if o == owner));
        self.entries.len() != before
    }

    pub(crate) fn held_shell(&self) -> Option<&ShellOwner> {
        self.entries.iter().rev().find_map(|e| match &e.scope {
            FocusScope::HeldShell(owner) => Some(owner),
            _ => None,
        })
    }

    pub(crate) fn push_asks_panel(&mut self, scope: FocusScope, on_pop: FocusReturn) {
        self.clear_asks_panel();
        self.entries.push(Entry {
            scope,
            prior_layer: None,
            on_pop,
        });
    }

    pub(crate) fn clear_asks_panel(&mut self) -> bool {
        let before = self.entries.len();
        self.entries.retain(|e| !is_asks_panel_scope(&e.scope));
        self.entries.len() != before
    }

    pub(crate) fn pop_asks_panel(&mut self) -> Option<FocusReturn> {
        let at = self
            .entries
            .iter()
            .rposition(|e| is_asks_panel_scope(&e.scope))?;
        Some(self.entries.remove(at).on_pop)
    }

    pub(crate) fn asks_terminal(&self) -> bool {
        self.entries
            .iter()
            .any(|e| e.scope == FocusScope::AsksTerminal)
    }

    pub(crate) fn asks_view(&self) -> Option<&TileKey> {
        self.entries.iter().rev().find_map(|e| match &e.scope {
            FocusScope::AsksView(place) => Some(place),
            _ => None,
        })
    }

    pub(crate) fn asks_webview(&self) -> bool {
        self.entries
            .iter()
            .any(|e| e.scope == FocusScope::WebView(PageId::Asks))
    }

    pub(crate) fn asks_webview_prior(&self) -> Option<&str> {
        self.entries.iter().rev().find_map(|e| {
            (e.scope == FocusScope::WebView(PageId::Asks))
                .then_some(&e.on_pop)
                .and_then(|ret| match ret {
                    FocusReturn::Control { key, .. } => Some(key.as_str()),
                    _ => None,
                })
        })
    }

    pub(crate) fn set_asks_webview_prior(&mut self, key: String) {
        if let Some(entry) = self
            .entries
            .iter_mut()
            .rev()
            .find(|e| e.scope == FocusScope::WebView(PageId::Asks))
        {
            entry.on_pop = FocusReturn::Control { key, ring: false };
        }
    }

    pub(crate) fn leave_asks_webview(&mut self) -> bool {
        let before = self.entries.len();
        self.entries
            .retain(|e| e.scope != FocusScope::WebView(PageId::Asks));
        self.entries.len() != before
    }

    pub(crate) fn scripted_inside(&self) -> Option<&str> {
        self.scripted
            .holder
            .as_ref()
            .filter(|_| self.scripted.inside)
            .map(|place| place.tile.as_str())
    }

    pub(crate) fn scripted_holder(&self) -> Option<&str> {
        self.scripted
            .holder
            .as_ref()
            .map(|place| place.tile.as_str())
    }

    pub(crate) fn set_scripted_inside(&mut self, place: TileKey) {
        self.scripted.holder = Some(place);
        self.scripted.inside = true;
        self.scripted.unfocused = false;
        self.scripted.pending_focus = false;
    }

    pub(crate) fn step_out_scripted(&mut self) -> bool {
        if self.scripted.holder.is_none() || !self.scripted.inside {
            return false;
        }
        self.scripted.inside = false;
        self.scripted.unfocused = false;
        self.scripted.pending_focus = false;
        true
    }

    pub(crate) fn keep_scripted_unfocused(&mut self) {
        self.scripted.unfocused = true;
        self.scripted.pending_focus = false;
    }

    pub(crate) fn enter_scripted(&mut self, tile: &str) -> bool {
        if self
            .scripted
            .holder
            .as_ref()
            .map(|place| place.tile.as_str())
            != Some(tile)
        {
            return false;
        }
        self.scripted.inside = true;
        self.scripted.unfocused = false;
        self.scripted.pending_focus = false;
        true
    }
}

fn is_asks_panel_scope(scope: &FocusScope) -> bool {
    matches!(
        scope,
        FocusScope::AsksTerminal | FocusScope::AsksView(_) | FocusScope::WebView(PageId::Asks)
    )
}

impl Window {
    pub(crate) fn open_layer(&mut self, layer: Layer) {
        self.open_layer_with(layer, FocusReturn::Modal);
    }

    pub(crate) fn open_layer_with(&mut self, layer: Layer, on_pop: FocusReturn) {
        self.focus.open_layer(&mut self.layer, layer, on_pop);
    }

    pub(crate) fn push_layer(&mut self, layer: Layer, on_pop: FocusReturn) {
        self.focus.push_layer(&mut self.layer, layer, on_pop);
    }

    pub(crate) fn leave_layer(&mut self, layer: Layer) -> bool {
        self.focus.pop_layer(&mut self.layer, layer).is_some()
    }

    pub(crate) fn push_overlay(&mut self, overlay: Overlay, on_pop: FocusReturn) {
        self.focus.push_overlay(overlay, on_pop);
    }

    pub(crate) fn pop_overlay(&mut self, overlay: Overlay, tx: &mut Tx) -> Option<FocusReturn> {
        let ret = self.focus.pop_overlay(overlay)?;
        self.apply_focus_return(ret.clone(), tx);
        Some(ret)
    }

    pub(crate) fn leave_overlay(&mut self, overlay: Overlay) {
        self.focus.leave_overlay(overlay);
    }

    pub(crate) fn apply_focus_return(&self, ret: FocusReturn, tx: &mut Tx) {
        match ret {
            FocusReturn::Control { key, ring } => tx.focus(key, ring),
            FocusReturn::Blur => {
                tx.blur();
                self.focus_inline_if_empty(tx);
            }
            FocusReturn::Modal => {
                self.focus_inline_if_empty(tx);
            }
            FocusReturn::None => {}
        }
    }

    pub(crate) fn focus_inline_if_empty(&self, tx: &mut Tx) {
        if self.view == crate::shell::View::Desktop
            && self.layer.is_none()
            && !self.drawer_has_keyboard(tx)
            && let Some(launcher) = self.launching.shown_inline()
        {
            tx.focus(launcher.field_key(), false);
        }
    }
}

pub(crate) fn active(state: &State, tx: &Tx) -> ActiveFocus {
    if let Some(owner) = state.window.focus.held_shell()
        && crate::held_shell::focused(tx.focused())
    {
        return ActiveFocus::HeldShell(owner.clone());
    }
    if !crate::visibility::covered(state, tx).asks {
        if state.window.focus.asks_terminal()
            && matches!(tx.focused(), Some(crate::asks::panel::TERMINAL) | None)
        {
            return ActiveFocus::AsksTerminal;
        }
        if let Some(place) = state.window.focus.asks_view() {
            return ActiveFocus::AsksView(place.clone());
        }
    }
    if let Some(page) = crate::browser::holding_keys(state)
        && tx.focused().is_none()
    {
        return ActiveFocus::WebView(page);
    }
    if tx.in_text_field() {
        return ActiveFocus::Field;
    }
    if tx.focused().is_some() {
        return ActiveFocus::Control;
    }
    if state.window.tiles_in_front()
        && let Some(holder) = &state.window.keyboard
    {
        return ActiveFocus::Tile(holder.clone());
    }
    ActiveFocus::None
}

pub(crate) fn close_layer(state: &mut State, layer: Layer, tx: &mut Tx) -> bool {
    let Some(on_pop) = state.window.focus.pop_layer(&mut state.window.layer, layer) else {
        return false;
    };
    state.window.apply_focus_return(on_pop, tx);
    if state.window.layer.is_none() {
        sync_tile_keyboard(state, tx);
        state.tick(tx);
    }
    true
}

pub(crate) fn toggle_layer(state: &mut State, layer: Layer, tx: &mut Tx) {
    if !close_layer(state, layer, tx) {
        state.window.open_layer(layer);
    }
}

pub(crate) fn sync_tile_keyboard(state: &mut State, tx: &mut Tx) {
    let target = crate::asks::panel::keys_view(state).or_else(|| crate::view::script_holder(state));
    let in_front = state.window.tiles_in_front() || state.window.focus.asks_view().is_some();
    let changed = state.window.focus.scripted.holder != target;
    let commit = rune::commit_generation();
    if changed {
        if let Some(left) = state.window.focus.scripted.holder.take() {
            let prefix = crate::view::script_key(&left.tile);
            if tx.focus_within(&prefix) {
                tx.blur();
                state.window.focus.scripted.blurred = Some((commit, left.tile.clone()));
            }
            state.views.scripts.release_keyboard_by_name(&left.tile);
        }
        state.window.focus.scripted.holder = target.clone();
        state.window.focus.scripted.inside = target.is_some();
        state.window.focus.scripted.unfocused = false;
        state.window.focus.scripted.pending_focus = target.is_some();
    }
    if !in_front {
        return;
    }
    let scripted = &mut state.window.focus.scripted;
    if !scripted.pending_focus || !scripted.inside || scripted.unfocused {
        return;
    }
    let Some(place) = scripted.holder.clone() else {
        return;
    };
    scripted.pending_focus = false;
    let blurred_this_commit = scripted
        .blurred
        .take_if(|(at, tile)| *at == commit && *tile == place.tile)
        .is_some();
    let key = crate::view::script_key(&place.tile);
    if blurred_this_commit || !tx.focus_within(&key) {
        tx.focus_when_shown(key, false);
    }
}

pub(crate) fn enter_tile_pressed(state: &mut State, leaf: &str, tx: &Tx) {
    if state
        .window
        .focus
        .scripted
        .holder
        .as_ref()
        .map(|place| place.tile.as_str())
        == Some(leaf)
        && tx.focus_within(&format!("tile.{leaf}"))
    {
        state.window.focus.scripted.inside = true;
        state.window.focus.scripted.unfocused = false;
        state.window.focus.scripted.pending_focus = false;
    }
}
