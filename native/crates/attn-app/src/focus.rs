use attn_client::TileKey;
use rune::{Key, KeyEvent, Tx};

use crate::State;
use crate::browser::PageId;
use crate::held_shell::Owner as ShellOwner;
use crate::shell::{Holder, Layer, Window};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ScriptedMode {
    PendingFocus { force: bool },
    AwaitingFocus,
    Active,
    SteppingIn,
    LostAt(u64),
    Unfocused,
    SteppedOut,
    BlurredAt(u64),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum FocusScope {
    Layer(Layer),
    Overlay(Overlay),
    HeldShell(ShellOwner),
    AsksTerminal,
    AsksScripted(TileKey),
    WebView(PageId),
    ScriptedTile { place: TileKey, mode: ScriptedMode },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Overlay {
    Callout,
    ChiefSetup,
    HeaderPop,
    HeaderPopInSheet,
    Snooze,
    HarnessMenu,
    SessionMenu,
    CrewMenu,
    Rename,
    ContextCap,
    SenderPairing,
    RoutePicker,
    GardenStateMenu,
    GardenCancelWait,
    GardenBedForm,
    GardenBedPicker,
    ChatStash,
    ChatHistory,
    ChatPermission,
    ChatSheet,
    PullRequestMerge,
    DeleteBoard,
    ModuleConfirm,
    NotebookRootPicker,
    AutomationForm,
    LaunchDesktop,
    ImagePreview,
    MachinesCard,
    DeskPeek,
    BarPeek,
}

impl Overlay {
    pub(crate) fn is_modal(self) -> bool {
        matches!(
            self,
            Overlay::Snooze
                | Overlay::GardenCancelWait
                | Overlay::GardenBedForm
                | Overlay::GardenBedPicker
                | Overlay::ModuleConfirm
                | Overlay::DeleteBoard
                | Overlay::ChatSheet
        )
    }

    /// Whether it is a menu or a popover that holds the keyboard, which an agent's card closes under.
    pub(crate) fn closes_card(self) -> bool {
        !matches!(
            self,
            Overlay::HeaderPop
                | Overlay::HeaderPopInSheet
                | Overlay::Callout
                | Overlay::ChiefSetup
                | Overlay::ChatHistory
                | Overlay::LaunchDesktop
                | Overlay::MachinesCard
                | Overlay::DeskPeek
                | Overlay::BarPeek
        )
    }

    pub(crate) fn covers_tiles(self) -> bool {
        !matches!(self, Overlay::HeaderPopInSheet)
    }

    pub(crate) fn covers_asks(self) -> bool {
        !matches!(self, Overlay::HeaderPopInSheet)
    }

    pub(crate) fn in_pop_out(self) -> bool {
        matches!(
            self,
            Overlay::Callout
                | Overlay::HeaderPop
                | Overlay::HeaderPopInSheet
                | Overlay::RoutePicker
                | Overlay::GardenStateMenu
                | Overlay::GardenBedForm
                | Overlay::GardenBedPicker
                | Overlay::ChatStash
                | Overlay::ChatHistory
                | Overlay::ChatPermission
                | Overlay::ChatSheet
                | Overlay::ImagePreview
                | Overlay::ModuleConfirm
                | Overlay::Snooze
                | Overlay::HarnessMenu
                | Overlay::Rename
                | Overlay::PullRequestMerge
                | Overlay::DeleteBoard
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum FocusReturn {
    Modal,
    Control { key: String, ring: bool },
    Blur,
    None,
}

/// Whether the element is as tall as all it holds, so that scrolling it into view moves what the
/// person was reading.
fn fills_past_its_view(key: &str) -> bool {
    key == crate::sidebar::queue_view::LIST || crate::notebook::is_editor(key)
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
    AsksScripted(TileKey),
    WebView(PageId),
    Field,
    Control,
    Tile(Holder),
    None,
}

#[derive(Clone, Debug)]
struct Entry {
    scope: FocusScope,
    on_pop: FocusReturn,
}

#[derive(Default)]
pub struct FocusStack {
    entries: Vec<Entry>,
    stops_at_ids_in: Option<TileKey>,
}

impl FocusStack {
    pub(crate) fn layer(&self) -> Option<Layer> {
        self.entries.iter().rev().find_map(|e| match e.scope {
            FocusScope::Layer(layer) => Some(layer),
            _ => None,
        })
    }

    #[cfg(test)]
    pub(crate) fn top_scope(&self) -> Option<&FocusScope> {
        self.entries.last().map(|e| &e.scope)
    }

    pub(crate) fn is_top_layer(&self, layer: Layer) -> bool {
        for entry in self.entries.iter().rev() {
            match entry.scope {
                FocusScope::Layer(found) => return found == layer,
                FocusScope::Overlay(overlay) if overlay.covers_asks() => return false,
                _ => {}
            }
        }
        false
    }

    pub(crate) fn open_layer(&mut self, layer: Layer, on_pop: FocusReturn) {
        if let Some(at) = self
            .entries
            .iter()
            .rposition(|e| matches!(e.scope, FocusScope::Layer(_)))
        {
            self.entries.truncate(at);
        }
        self.entries.push(Entry {
            scope: FocusScope::Layer(layer),
            on_pop,
        });
    }

    pub(crate) fn push_layer(&mut self, layer: Layer, on_pop: FocusReturn) {
        self.entries.push(Entry {
            scope: FocusScope::Layer(layer),
            on_pop,
        });
    }

    pub(crate) fn pop_layer(&mut self, layer: Layer) -> Option<FocusReturn> {
        if self.layer() != Some(layer) {
            return None;
        }
        let at = self
            .entries
            .iter()
            .rposition(|e| e.scope == FocusScope::Layer(layer))?;
        let on_pop = self.entries[at].on_pop.clone();
        self.entries.truncate(at);
        Some(on_pop)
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
        self.entries.push(Entry { scope, on_pop });
    }

    pub(crate) fn pop_overlay(&mut self, overlay: Overlay) -> Option<FocusReturn> {
        let scope = FocusScope::Overlay(overlay);
        let at = self.entries.iter().rposition(|e| e.scope == scope)?;
        Some(self.entries.remove(at).on_pop)
    }

    pub(crate) fn leave_overlay(&mut self, overlay: Overlay) -> bool {
        let scope = FocusScope::Overlay(overlay);
        let before = self.entries.len();
        self.entries.retain(|e| e.scope != scope);
        self.entries.len() != before
    }

    pub(crate) fn has_overlay(&self, overlay: Overlay) -> bool {
        self.entries
            .iter()
            .any(|e| e.scope == FocusScope::Overlay(overlay))
    }

    #[cfg(test)]
    pub(crate) fn top_overlay(&self) -> Option<Overlay> {
        self.entries.iter().rev().find_map(|e| match e.scope {
            FocusScope::Overlay(overlay) => Some(overlay),
            _ => None,
        })
    }

    pub(crate) fn has_modal_overlay(&self) -> bool {
        self.entries.iter().any(|e| match e.scope {
            FocusScope::Overlay(overlay) => overlay.is_modal(),
            _ => false,
        })
    }

    pub(crate) fn has_menu(&self) -> bool {
        self.entries.iter().any(|e| match e.scope {
            FocusScope::Overlay(overlay) => overlay.closes_card(),
            _ => false,
        })
    }

    pub(crate) fn has_covering_overlay(&self) -> bool {
        self.entries.iter().any(|e| match e.scope {
            FocusScope::Overlay(overlay) => overlay.covers_tiles(),
            _ => false,
        })
    }

    pub(crate) fn has_asks_covering_overlay(&self) -> bool {
        self.entries.iter().any(|e| match e.scope {
            FocusScope::Overlay(overlay) => overlay.covers_asks(),
            _ => false,
        })
    }

    pub(crate) fn has_pop_out_covering_overlay(&self) -> bool {
        self.entries.iter().any(|e| match e.scope {
            FocusScope::Overlay(overlay) => overlay.in_pop_out(),
            _ => false,
        })
    }

    pub(crate) fn push_webview(&mut self, page: PageId, on_pop: FocusReturn) {
        self.entries
            .retain(|e| !matches!(e.scope, FocusScope::WebView(_)));
        self.entries.push(Entry {
            scope: FocusScope::WebView(page),
            on_pop,
        });
    }

    pub(crate) fn leave_webview(&mut self, page: &PageId) -> bool {
        let before = self.entries.len();
        self.entries
            .retain(|e| !matches!(&e.scope, FocusScope::WebView(p) if p == page));
        self.entries.len() != before
    }

    pub(crate) fn clear_webview(&mut self) -> Option<PageId> {
        let at = self
            .entries
            .iter()
            .rposition(|e| matches!(e.scope, FocusScope::WebView(_)))?;
        match self.entries.remove(at).scope {
            FocusScope::WebView(page) => Some(page),
            _ => None,
        }
    }

    pub(crate) fn webview(&self) -> Option<&PageId> {
        self.entries.iter().rev().find_map(|e| match &e.scope {
            FocusScope::WebView(page) => Some(page),
            _ => None,
        })
    }

    pub(crate) fn push_held_shell(&mut self, owner: ShellOwner, on_pop: FocusReturn) {
        let scope = FocusScope::HeldShell(owner);
        if self.entries.iter().any(|e| e.scope == scope) {
            return;
        }
        self.entries
            .retain(|e| !matches!(e.scope, FocusScope::HeldShell(_)));
        self.entries.push(Entry { scope, on_pop });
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
        self.entries.push(Entry { scope, on_pop });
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

    pub(crate) fn asks_scripted(&self) -> Option<&TileKey> {
        self.entries.iter().rev().find_map(|e| match &e.scope {
            FocusScope::AsksScripted(place) => Some(place),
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

    fn scripted_entry(&self) -> Option<(&TileKey, ScriptedMode)> {
        self.entries.iter().rev().find_map(|e| match &e.scope {
            FocusScope::ScriptedTile { place, mode }
                if !matches!(mode, ScriptedMode::BlurredAt(_)) =>
            {
                Some((place, *mode))
            }
            _ => None,
        })
    }

    fn scripted_entry_mut(&mut self) -> Option<(&TileKey, &mut ScriptedMode)> {
        self.entries
            .iter_mut()
            .rev()
            .find_map(|e| match &mut e.scope {
                FocusScope::ScriptedTile { place, mode }
                    if !matches!(mode, ScriptedMode::BlurredAt(_)) =>
                {
                    Some((&*place, mode))
                }
                _ => None,
            })
    }

    pub(crate) fn scripted_inside(&self) -> Option<&str> {
        self.scripted_entry()
            .filter(|(_, mode)| !matches!(mode, ScriptedMode::SteppedOut))
            .map(|(place, _)| place.tile.as_str())
    }

    /// The tile with the screen where Tab stops at the ids in its words: the one whose parts the
    /// keyboard has been at since it got it. Nowhere else, so that moving to a screen finds its own
    /// first control.
    pub(crate) fn stops_at_ids_in(&self) -> Option<&TileKey> {
        self.stops_at_ids_in.as_ref()
    }

    pub(crate) fn scripted_holder(&self) -> Option<&str> {
        self.scripted_entry().map(|(place, _)| place.tile.as_str())
    }

    pub(crate) fn set_scripted_inside(&mut self, place: TileKey) {
        self.entries
            .retain(|e| !matches!(e.scope, FocusScope::ScriptedTile { .. }));
        self.entries.push(Entry {
            scope: FocusScope::ScriptedTile {
                place,
                mode: ScriptedMode::Active,
            },
            on_pop: FocusReturn::None,
        });
    }

    pub(crate) fn step_out_scripted(&mut self) -> bool {
        let Some((_, mode)) = self.scripted_entry_mut() else {
            return false;
        };
        if matches!(*mode, ScriptedMode::SteppedOut) {
            return false;
        }
        *mode = ScriptedMode::SteppedOut;
        true
    }

    pub(crate) fn keep_scripted_unfocused(&mut self) {
        if let Some((_, mode)) = self.scripted_entry_mut() {
            *mode = ScriptedMode::Unfocused;
        }
    }

    pub(crate) fn enter_scripted(&mut self, tile: &str) -> bool {
        let Some((place, mode)) = self.scripted_entry_mut() else {
            return false;
        };
        if place.tile != tile {
            return false;
        }
        *mode = ScriptedMode::Active;
        true
    }

    fn replace_scripted(&mut self, target: Option<TileKey>, blurred: Option<TileKey>, commit: u64) {
        let prior_blur = self
            .entries
            .iter()
            .rposition(|e| matches!(e.scope, FocusScope::ScriptedTile { .. }))
            .and_then(|at| match self.entries.remove(at).scope {
                FocusScope::ScriptedTile {
                    place,
                    mode: ScriptedMode::BlurredAt(at_commit),
                } => Some((place.tile, at_commit)),
                _ => None,
            });
        match target {
            Some(place) => {
                let force = blurred.as_ref().is_some_and(|b| b.tile == place.tile)
                    || prior_blur.is_some_and(|(tile, at)| at == commit && tile == place.tile);
                self.entries.push(Entry {
                    scope: FocusScope::ScriptedTile {
                        place,
                        mode: ScriptedMode::PendingFocus { force },
                    },
                    on_pop: FocusReturn::None,
                });
            }
            None => {
                if let Some(place) = blurred {
                    self.entries.push(Entry {
                        scope: FocusScope::ScriptedTile {
                            place,
                            mode: ScriptedMode::BlurredAt(commit),
                        },
                        on_pop: FocusReturn::None,
                    });
                }
            }
        }
    }

    fn take_scripted_pending(&mut self) -> Option<(TileKey, bool)> {
        let (place, mode) = self.scripted_entry_mut()?;
        let ScriptedMode::PendingFocus { force } = *mode else {
            return None;
        };
        *mode = ScriptedMode::AwaitingFocus;
        Some((place.clone(), force))
    }

    fn set_scripted_mode(&mut self, next: ScriptedMode) {
        if let Some((_, mode)) = self.scripted_entry_mut() {
            *mode = next;
        }
    }
}

fn is_asks_panel_scope(scope: &FocusScope) -> bool {
    matches!(
        scope,
        FocusScope::AsksTerminal | FocusScope::AsksScripted(_) | FocusScope::WebView(PageId::Asks)
    )
}

impl Window {
    pub fn layer(&self) -> Option<Layer> {
        self.ephemeral.focus.layer()
    }

    fn reconcile_layer_overlays(&mut self) {
        let layer = self.ephemeral.focus.layer();
        if layer.is_some() {
            crate::callouts::on_layer_opened(&mut self.callout, &mut self.ephemeral.focus);
            crate::chief::on_layer_opened(&mut self.chief, &mut self.ephemeral.focus);
            crate::sidebar::bar_peek::on_hidden(&mut self.bar_peek, &mut self.ephemeral.focus);
        }
        crate::settings::route::on_layer_changed(
            &mut self.settings,
            &mut self.ephemeral.focus,
            layer,
        );
        crate::launch_desktop::on_layer_changed(
            &mut self.launch_desktop,
            &mut self.ephemeral.focus,
            layer,
        );
    }

    pub(crate) fn open_layer(&mut self, layer: Layer) {
        self.open_layer_with(layer, FocusReturn::Modal);
    }

    pub(crate) fn open_layer_with(&mut self, layer: Layer, on_pop: FocusReturn) {
        self.ephemeral.focus.open_layer(layer, on_pop);
        self.reconcile_layer_overlays();
    }

    pub(crate) fn push_layer(&mut self, layer: Layer, on_pop: FocusReturn) {
        self.ephemeral.focus.push_layer(layer, on_pop);
        self.reconcile_layer_overlays();
    }

    pub(crate) fn leave_layer(&mut self, layer: Layer) -> bool {
        let left = self.ephemeral.focus.pop_layer(layer).is_some();
        if left {
            self.reconcile_layer_overlays();
        }
        left
    }

    pub(crate) fn push_overlay(&mut self, overlay: Overlay, on_pop: FocusReturn) {
        self.ephemeral.focus.push_overlay(overlay, on_pop);
    }

    pub(crate) fn open_overlay_focus(
        &mut self,
        overlay: Overlay,
        key: impl Into<String>,
        ring: bool,
        on_pop: FocusReturn,
        tx: &mut Tx,
    ) {
        self.ephemeral.focus.push_overlay(overlay, on_pop);
        tx.focus_and_reveal(key.into(), ring);
    }

    pub(crate) fn focus_overlay(
        &mut self,
        overlay: Overlay,
        key: impl Into<String>,
        ring: bool,
        tx: &mut Tx,
    ) {
        if self.ephemeral.focus.has_overlay(overlay) {
            tx.focus_and_reveal(key.into(), ring);
        }
    }

    pub(crate) fn focus_layer_target(
        &mut self,
        layer: Layer,
        key: impl Into<String>,
        ring: bool,
        tx: &mut Tx,
    ) -> bool {
        if !self.ephemeral.focus.is_top_layer(layer) {
            return false;
        }
        tx.focus_and_reveal(key.into(), ring);
        true
    }

    pub(crate) fn pop_overlay(&mut self, overlay: Overlay, tx: &mut Tx) -> Option<FocusReturn> {
        let ret = self.ephemeral.focus.pop_overlay(overlay)?;
        self.apply_focus_return(ret.clone(), tx);
        Some(ret)
    }

    pub(crate) fn leave_overlay(&mut self, overlay: Overlay) {
        self.ephemeral.focus.leave_overlay(overlay);
    }

    pub(crate) fn apply_focus_return(&self, ret: FocusReturn, tx: &mut Tx) {
        match ret {
            FocusReturn::Control { key, ring } if fills_past_its_view(&key) => tx.focus(key, ring),
            FocusReturn::Control { key, ring } => tx.focus_and_reveal(key, ring),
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
        if self.layer().is_none()
            && !self.drawer_has_keyboard(tx)
            && let Some(launcher) = self.launching.shown_inline()
        {
            tx.focus_and_reveal(launcher.field_key(), false);
        }
    }
}

pub(crate) fn active(state: &State, tx: &Tx) -> ActiveFocus {
    if let Some(owner) = state.window.ephemeral.focus.held_shell()
        && crate::held_shell::focused(tx.focused())
    {
        return ActiveFocus::HeldShell(owner.clone());
    }
    if !crate::visibility::covered(state, tx).asks {
        if state.window.ephemeral.focus.asks_terminal()
            && matches!(tx.focused(), Some(crate::asks::panel::TERMINAL) | None)
        {
            return ActiveFocus::AsksTerminal;
        }
        if let Some(place) = state.window.ephemeral.focus.asks_scripted() {
            return ActiveFocus::AsksScripted(place.clone());
        }
    }
    if let Some(page) = state.window.ephemeral.focus.webview()
        && tx.focused().is_none()
    {
        return ActiveFocus::WebView(page.clone());
    }
    if tx.text_focused() {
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
    let Some(on_pop) = state.window.ephemeral.focus.pop_layer(layer) else {
        return false;
    };
    state.window.reconcile_layer_overlays();
    state.window.apply_focus_return(on_pop, tx);
    if state.window.layer().is_none() {
        crate::callouts::on_layers_cleared(state, tx);
        sync_tile_keyboard(state, tx);
        state.tick(tx);
    }
    crate::browser::sync_focus(state, tx);
    crate::follow_terminals(state, tx);
    true
}

pub(crate) fn toggle_layer(state: &mut State, layer: Layer, tx: &mut Tx) {
    if !close_layer(state, layer, tx) {
        state.window.open_layer(layer);
        crate::browser::sync_focus(state, tx);
        crate::follow_terminals(state, tx);
    }
}

pub(crate) fn apply_pending_script_focus(state: &mut State, place: &TileKey, tx: &mut Tx) {
    let active_holder = state.window.ephemeral.focus.scripted_inside() == Some(place.tile.as_str());
    let in_front = state.window.tiles_in_front()
        || state
            .window
            .ephemeral
            .focus
            .asks_scripted()
            .is_some_and(|p| p == place);
    if active_holder && in_front && !state.window.ephemeral.focus.has_covering_overlay() {
        state.scripts.apply_pending_focus(place, tx);
    }
}

pub(crate) fn sync_tile_keyboard(state: &mut State, tx: &mut Tx) {
    let target = crate::scripts::with_keyboard(state);
    let in_front =
        state.window.tiles_in_front() || state.window.ephemeral.focus.asks_scripted().is_some();
    let commit = rune::commit_generation();
    let current = state
        .window
        .ephemeral
        .focus
        .scripted_entry()
        .map(|(place, _)| place.clone());
    if current != target {
        let mut blurred = None;
        if let Some(left) = current {
            let prefix = crate::scripts::key(&left.tile);
            if tx.focus_within(&prefix) {
                tx.blur();
                blurred = Some(left.clone());
            }
            state.scripts.release_keyboard_by_name(&left.tile);
        }
        state
            .window
            .ephemeral
            .focus
            .replace_scripted(target, blurred, commit);
    }
    let chief_setup_holds = (state.window.ephemeral.focus).has_overlay(Overlay::ChiefSetup);
    if !in_front || chief_setup_holds {
        crate::browser::sync_focus(state, tx);
        return;
    }
    if let Some((place, force)) = state.window.ephemeral.focus.take_scripted_pending() {
        let key = crate::scripts::key(&place.tile);
        if !state.scripts.apply_pending_focus(&place, tx) && (force || !tx.focus_within(&key)) {
            tx.focus_when_shown_and_reveal(key, false);
        }
    }
    crate::browser::sync_focus(state, tx);
}

/// Tab in a screen that has the keyboard at none of its parts, which may have only ids to stop at.
pub(crate) fn tab_to_ids(state: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let plain = !(ev.mods.cmd || ev.mods.ctrl || ev.mods.alt);
    if ev.key != Key::Tab || !plain || tx.focused().is_some() {
        return false;
    }
    let entry = state.window.ephemeral.focus.scripted_entry();
    let Some((place, ScriptedMode::AwaitingFocus | ScriptedMode::Unfocused)) = entry else {
        return false;
    };
    if !crate::markdown::ids::of_screen(state, place).are_shown() {
        return false;
    }
    let screen = crate::scripts::key(&place.tile);
    let focus = &mut state.window.ephemeral.focus;
    focus.set_scripted_mode(ScriptedMode::SteppingIn);
    match ev.mods.shift {
        true => tx.focus_previous_in(screen, true),
        false => tx.focus_next_in(screen, true),
    }
    true
}

pub(crate) fn return_tile_keyboard(state: &mut State, tx: &mut Tx) -> bool {
    let lost = return_lost_keyboard(state, tx);
    let focus = &mut state.window.ephemeral.focus;
    let inside = focus.scripted_entry().filter(|(place, mode)| {
        let stays = *mode == ScriptedMode::Active && focus.stops_at_ids_in() == Some(*place);
        stays
            || *mode == ScriptedMode::SteppingIn
            || tx.focus_within(&crate::scripts::key(&place.tile))
    });
    let stops = inside.map(|(place, _)| place.clone());
    let moved = focus.stops_at_ids_in != stops;
    focus.stops_at_ids_in = stops;
    lost || moved
}

fn return_lost_keyboard(state: &mut State, tx: &mut Tx) -> bool {
    let Some((place, mode)) = state.window.ephemeral.focus.scripted_entry() else {
        return false;
    };
    let commit = rune::commit_generation();
    let focused = tx.focused().is_some();
    let next = match mode {
        ScriptedMode::AwaitingFocus | ScriptedMode::SteppingIn | ScriptedMode::LostAt(_)
            if focused =>
        {
            ScriptedMode::Active
        }
        ScriptedMode::Active | ScriptedMode::LostAt(_)
            if !focused && !tile_keys_free(state, place, tx) =>
        {
            ScriptedMode::Active
        }
        ScriptedMode::Active if !focused => ScriptedMode::LostAt(commit),
        ScriptedMode::LostAt(lost) if lost != commit => {
            tx.focus_when_shown_and_reveal(crate::scripts::key(&place.tile), false);
            ScriptedMode::AwaitingFocus
        }
        _ => return false,
    };
    state.window.ephemeral.focus.set_scripted_mode(next);
    let lost = matches!(next, ScriptedMode::LostAt(_));
    if lost {
        tx.wake_after(std::time::Duration::ZERO);
    }
    lost
}

fn tile_keys_free(state: &State, place: &TileKey, tx: &Tx) -> bool {
    match active(state, tx) {
        ActiveFocus::Tile(_) => !crate::visibility::covered(state, tx).tiles,
        ActiveFocus::AsksScripted(shown) => shown == *place,
        _ => false,
    }
}

pub(crate) fn enter_tile_pressed(state: &mut State, leaf: &str, tx: &Tx) {
    if state.window.ephemeral.focus.scripted_holder() == Some(leaf)
        && tx.focus_within(&format!("tile.{leaf}"))
    {
        state.window.ephemeral.focus.enter_scripted(leaf);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn place(desktop: &str, tile: &str) -> TileKey {
        TileKey {
            desktop: desktop.into(),
            tile: tile.into(),
        }
    }

    #[test]
    fn focus_stack_derives_layer_and_restores_focus_return_on_pop() {
        let mut stack = FocusStack::default();
        assert_eq!(stack.layer(), None);
        assert_eq!(stack.top_scope(), None);

        let settings_return = FocusReturn::Control {
            key: "titlebar.settings".into(),
            ring: true,
        };
        stack.open_layer(Layer::Settings, settings_return.clone());
        assert_eq!(stack.layer(), Some(Layer::Settings));
        assert!(stack.is_top_layer(Layer::Settings));
        assert_eq!(stack.top_scope(), Some(&FocusScope::Layer(Layer::Settings)));

        let editor_return = FocusReturn::Control {
            key: "settings.shortcuts".into(),
            ring: false,
        };
        stack.push_layer(Layer::ShortcutEditor, editor_return.clone());
        assert_eq!(stack.layer(), Some(Layer::ShortcutEditor));
        assert!(stack.is_top_layer(Layer::ShortcutEditor));
        assert!(!stack.is_top_layer(Layer::Settings));

        assert_eq!(stack.pop_layer(Layer::Settings), None);
        assert_eq!(stack.pop_layer(Layer::ShortcutEditor), Some(editor_return));
        assert_eq!(stack.layer(), Some(Layer::Settings));
        assert!(stack.is_top_layer(Layer::Settings));

        assert_eq!(stack.pop_layer(Layer::Settings), Some(settings_return));
        assert_eq!(stack.layer(), None);
    }

    #[test]
    fn focus_stack_owns_overlays_webviews_and_scripted_tile_state() {
        let mut stack = FocusStack::default();
        stack.open_layer(Layer::Asks, FocusReturn::Blur);
        assert!(stack.is_top_layer(Layer::Asks));

        stack.push_overlay(
            Overlay::HeaderPopInSheet,
            FocusReturn::Control {
                key: "asks.body".into(),
                ring: false,
            },
        );
        assert_eq!(stack.top_overlay(), Some(Overlay::HeaderPopInSheet));
        assert!(stack.is_top_layer(Layer::Asks));
        assert!(!stack.has_covering_overlay());
        assert!(!stack.has_asks_covering_overlay());
        assert!(stack.has_pop_out_covering_overlay());
        assert!(!stack.has_modal_overlay());

        let snooze_return = FocusReturn::Control {
            key: "sidebar.agent.1".into(),
            ring: true,
        };
        stack.push_overlay(Overlay::Snooze, snooze_return.clone());
        assert_eq!(stack.top_overlay(), Some(Overlay::Snooze));
        assert!(stack.has_modal_overlay());
        assert!(stack.has_covering_overlay());
        assert!(stack.has_asks_covering_overlay());
        assert!(!stack.is_top_layer(Layer::Asks));
        assert_eq!(stack.pop_overlay(Overlay::Snooze), Some(snooze_return));
        assert!(!stack.has_modal_overlay());

        let tile_page = PageId::Tile(place("d1", "browser"));
        stack.push_webview(tile_page.clone(), FocusReturn::None);
        assert_eq!(stack.webview(), Some(&tile_page));
        assert_eq!(
            stack.top_scope(),
            Some(&FocusScope::WebView(tile_page.clone()))
        );
        assert!(stack.leave_webview(&tile_page));
        assert_eq!(stack.webview(), None);

        let first = place("d1", "m");
        let second = place("d2", "m");
        stack.replace_scripted(Some(first.clone()), None, 10);
        assert_eq!(stack.take_scripted_pending(), Some((first.clone(), false)));
        assert_eq!(stack.scripted_inside(), Some("m"));
        assert!(stack.step_out_scripted());
        assert_eq!(stack.scripted_inside(), None);
        assert_eq!(stack.scripted_holder(), Some("m"));
        assert!(stack.enter_scripted("m"));
        assert_eq!(stack.scripted_inside(), Some("m"));

        stack.replace_scripted(None, Some(first), 11);
        assert_eq!(stack.scripted_holder(), None);
        stack.replace_scripted(Some(second.clone()), None, 11);
        assert_eq!(stack.take_scripted_pending(), Some((second.clone(), true)));

        stack.replace_scripted(None, Some(second), 12);
        let third = place("d3", "m");
        stack.replace_scripted(Some(third.clone()), None, 13);
        assert_eq!(stack.take_scripted_pending(), Some((third, false)));
    }
}
