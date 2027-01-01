use std::collections::{BTreeMap, BTreeSet};

use rune::{Chord, KeyEvent, KeyPlatform, Tx};
use serde_json::{Map, Value};

use crate::action::Action;
use crate::shell::{Layer, Palette};

/// The daemon setting that holds the user's rebinds and the dock.
pub const SETTING: &str = "keybindings_config";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Binding {
    Chord(Chord),
    Sequence { leader: Chord, then: Chord },
}

impl Binding {
    fn first(&self) -> Chord {
        match *self {
            Binding::Chord(chord) => chord,
            Binding::Sequence { leader, .. } => leader,
        }
    }

    pub(crate) fn collides(&self, other: &Binding, platform: KeyPlatform) -> bool {
        match (self, other) {
            (
                Binding::Sequence { leader: a, then: x },
                Binding::Sequence { leader: b, then: y },
            ) => a.same_keys(b, platform) && x.same_keys(y, platform),
            _ => self.first().same_keys(&other.first(), platform),
        }
    }
}

#[derive(Clone, Debug)]
struct Entry {
    action: Action,
    binding: Binding,
    kept: Kept,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kept {
    Not,
    ByPages,
    ByFieldsAndPages,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Focus {
    pub field: bool,
    pub terminal: bool,
    pub page: bool,
    pub browser_tile: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ScopedCommand {
    ChatContinue,
    ChatCalls,
    ChatBackground,
    ChatModel,
    ChatEffort,
    ChatPermissionMode,
    ChatStash,
    ChatDeleteStash,
    AsksSend,
    AsksNextTab,
    AsksPrevTab,
    AsksCloseTab,
    OverviewDismiss,
    OverviewSend,
    OverviewLand,
    ArrangeExit,
    ArrangeShorter,
    ArrangeTaller,
    ArrangeNarrower,
    ArrangeWider,
    ArrangeEqualize,
    ArrangeAccordion,
    ReviewBack,
    ReviewHelp,
    ReviewFill,
    ReviewSwitchSide,
    ReviewSearch,
    ReviewOpenEditor,
    ReviewEdit,
    ReviewUndo,
    ReviewNote,
    ReviewQuestion,
    ReviewExpand,
    MarkdownEdit,
    BrowserFindNext,
    BrowserFindPrevious,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CommandScope {
    Chat,
    ChatStashMenu,
    AsksPanel,
    Overview,
    Arrange,
    Review,
    MarkdownReading,
    BrowserFind,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SurfaceContext {
    #[default]
    None,
    Terminal,
    Browser,
    Chat,
    Review {
        overlay: bool,
    },
    MarkdownAnnotating,
    MarkdownReading,
    LaunchFailed,
    Module,
    Machines,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct KeyContext {
    pub layer: Option<Layer>,
    pub modal: bool,
    pub surface: SurfaceContext,
    pub field: bool,
    pub chat_composer: bool,
    pub terminal: bool,
    pub page: bool,
    pub browser_tile: bool,
    /// The browser tile with the keyboard has its find field open.
    pub browser_finding: bool,
    pub detail_sheet: bool,
}

impl KeyContext {
    pub fn focus(&self) -> Focus {
        Focus {
            field: self.field,
            terminal: self.terminal,
            page: self.page,
            browser_tile: self.browser_tile,
        }
    }

    pub fn layer_holds(&self, action: &Action) -> bool {
        let acts_in_layer = (*action == Action::SessionDetails && self.detail_sheet)
            || (self.page && page_key(action).is_some());
        !acts_in_layer && self.layer.is_some_and(|layer| layer_holds(layer, action))
    }

    fn priority_scopes(&self) -> [Option<CommandScope>; 3] {
        let layer = match self.layer {
            Some(Layer::Asks) => Some(CommandScope::AsksPanel),
            Some(Layer::Overview) if !self.field => Some(CommandScope::Overview),
            Some(Layer::Arrange) if !self.field => Some(CommandScope::Arrange),
            _ => None,
        };
        let chat = (self.chat_composer || (!self.field && self.surface == SurfaceContext::Chat))
            .then_some(CommandScope::Chat);
        let finding = self.browser_finding.then_some(CommandScope::BrowserFind);
        [layer, chat, finding]
    }

    fn surface_scopes(&self) -> [Option<CommandScope>; 2] {
        if self.field {
            return [None, None];
        }
        let surface = match self.surface {
            SurfaceContext::Review { overlay: false } => Some(CommandScope::Review),
            SurfaceContext::MarkdownReading => Some(CommandScope::MarkdownReading),
            _ => None,
        };
        [surface, None]
    }
}

pub(crate) fn layer_holds(layer: Layer, action: &Action) -> bool {
    let captures_navigation = matches!(
        layer,
        Layer::Palette(_)
            | Layer::ShortcutEditor
            | Layer::Overview
            | Layer::Ledger
            | Layer::ProfileSwitcher
            | Layer::WhatsNew
            | Layer::Notebook
            | Layer::Crew
            | Layer::Asks
    );
    let own = matches!(
        (layer, action),
        (
            Layer::Palette(Palette::Search),
            Action::SidebarAgentList
                | Action::SessionSettle
                | Action::SessionPriority
                | Action::SessionSnooze
        ) | (
            Layer::Palette(Palette::Files) | Layer::Notebook,
            Action::FileOpen
        ) | (
            Layer::Notebook,
            Action::NotebookToggleFiles
                | Action::NotebookNextReview
                | Action::NotebookComment
                | Action::NotebookChooseAgent
                | Action::NoteOpen
                | Action::NoteNew
                | Action::SessionNew
                | Action::SessionHistoryBack
                | Action::SessionHistoryForward
        ) | (Layer::Overview, Action::DesktopOverview)
            | (Layer::ProfileSwitcher, Action::ProfileSwitch)
            | (Layer::Asks, Action::DockAsks)
            | (Layer::Asks | Layer::Crew, Action::TerminalLabelIds)
    );
    let tiles = layer == Layer::Overview
        && action.category() == crate::action::Category::Panes
        && action.walks_toward().is_none();
    tiles || (captures_navigation && action.yields_to_overlays() && !own)
}

#[derive(Clone, Debug)]
struct ScopedEntry {
    scope: CommandScope,
    command: ScopedCommand,
    chord: Chord,
}

const SCOPED_BINDINGS: &[(CommandScope, ScopedCommand, &str, &str)] = &[
    (
        CommandScope::BrowserFind,
        ScopedCommand::BrowserFindNext,
        "mod+g",
        "mod+g",
    ),
    (
        CommandScope::BrowserFind,
        ScopedCommand::BrowserFindPrevious,
        "mod+shift+g",
        "mod+shift+g",
    ),
    (
        CommandScope::Chat,
        ScopedCommand::ChatStash,
        "mod+s",
        "mod+s",
    ),
    (
        CommandScope::Chat,
        ScopedCommand::ChatModel,
        "mod+shift+m",
        "mod+shift+m",
    ),
    (
        CommandScope::Chat,
        ScopedCommand::ChatEffort,
        "mod+alt+f",
        "mod+alt+f",
    ),
    (
        CommandScope::Chat,
        ScopedCommand::ChatPermissionMode,
        "mod+alt+y",
        "mod+alt+y",
    ),
    (
        CommandScope::Chat,
        ScopedCommand::ChatCalls,
        "mod+alt+c",
        "mod+alt+c",
    ),
    (
        CommandScope::Chat,
        ScopedCommand::ChatBackground,
        "mod+alt+shift+c",
        "mod+alt+shift+c",
    ),
    (
        CommandScope::Chat,
        ScopedCommand::ChatContinue,
        "mod+enter",
        "mod+enter",
    ),
    (
        CommandScope::ChatStashMenu,
        ScopedCommand::ChatStash,
        "mod+s",
        "mod+s",
    ),
    (
        CommandScope::ChatStashMenu,
        ScopedCommand::ChatDeleteStash,
        "mod+backspace",
        "mod+backspace",
    ),
    (
        CommandScope::AsksPanel,
        ScopedCommand::AsksSend,
        "mod+enter",
        "mod+enter",
    ),
    (
        CommandScope::AsksPanel,
        ScopedCommand::AsksSend,
        "ctrl+enter",
        "ctrl+enter",
    ),
    (
        CommandScope::AsksPanel,
        ScopedCommand::AsksNextTab,
        "mod+shift+]",
        "mod+shift+]",
    ),
    (
        CommandScope::AsksPanel,
        ScopedCommand::AsksPrevTab,
        "mod+shift+[",
        "mod+shift+[",
    ),
    (
        CommandScope::AsksPanel,
        ScopedCommand::AsksCloseTab,
        "mod+w",
        "mod+shift+w",
    ),
    (
        CommandScope::Overview,
        ScopedCommand::OverviewDismiss,
        "escape",
        "escape",
    ),
    (
        CommandScope::Overview,
        ScopedCommand::OverviewSend,
        "shift+enter",
        "shift+enter",
    ),
    (
        CommandScope::Overview,
        ScopedCommand::OverviewLand,
        "enter",
        "enter",
    ),
    (
        CommandScope::Arrange,
        ScopedCommand::ArrangeExit,
        "escape",
        "escape",
    ),
    (
        CommandScope::Arrange,
        ScopedCommand::ArrangeExit,
        "enter",
        "enter",
    ),
    (
        CommandScope::Arrange,
        ScopedCommand::ArrangeShorter,
        "shift+up",
        "shift+up",
    ),
    (
        CommandScope::Arrange,
        ScopedCommand::ArrangeTaller,
        "shift+down",
        "shift+down",
    ),
    (
        CommandScope::Arrange,
        ScopedCommand::ArrangeNarrower,
        "shift+left",
        "shift+left",
    ),
    (
        CommandScope::Arrange,
        ScopedCommand::ArrangeWider,
        "shift+right",
        "shift+right",
    ),
    (
        CommandScope::Arrange,
        ScopedCommand::ArrangeEqualize,
        "0",
        "0",
    ),
    (
        CommandScope::Arrange,
        ScopedCommand::ArrangeAccordion,
        "a",
        "a",
    ),
    (
        CommandScope::Arrange,
        ScopedCommand::ArrangeAccordion,
        "shift+a",
        "shift+a",
    ),
    (
        CommandScope::Review,
        ScopedCommand::ReviewBack,
        "ctrl+o",
        "ctrl+o",
    ),
    (CommandScope::Review, ScopedCommand::ReviewHelp, "?", "?"),
    (CommandScope::Review, ScopedCommand::ReviewFill, "z", "z"),
    (
        CommandScope::Review,
        ScopedCommand::ReviewSwitchSide,
        "b",
        "b",
    ),
    (CommandScope::Review, ScopedCommand::ReviewSearch, "/", "/"),
    (
        CommandScope::Review,
        ScopedCommand::ReviewOpenEditor,
        "o",
        "o",
    ),
    (CommandScope::Review, ScopedCommand::ReviewEdit, "i", "i"),
    (CommandScope::Review, ScopedCommand::ReviewUndo, "u", "u"),
    (CommandScope::Review, ScopedCommand::ReviewNote, "c", "c"),
    (
        CommandScope::Review,
        ScopedCommand::ReviewQuestion,
        "a",
        "a",
    ),
    (CommandScope::Review, ScopedCommand::ReviewExpand, "e", "e"),
    (
        CommandScope::MarkdownReading,
        ScopedCommand::MarkdownEdit,
        "i",
        "i",
    ),
];

pub fn scoped_label(command: ScopedCommand, platform: KeyPlatform) -> String {
    SCOPED_BINDINGS
        .iter()
        .find(|&&(_, cmd, _, _)| cmd == command)
        .and_then(|&(_, _, mac, linux)| {
            let spec = if platform == KeyPlatform::Mac {
                mac
            } else {
                linux
            };
            Chord::parse(spec).ok()
        })
        .map(|chord| chord.label_on(platform))
        .unwrap_or_default()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageKey {
    Reload,
    Back,
    Forward,
    Zoom(Zoom),
    DevTools,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Zoom {
    In,
    Out,
    ActualSize,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Press {
    Action(Action),
    Scoped(ScopedCommand),
    Held(Action),
    Leader {
        chord: Chord,
        sequences: Vec<(Action, Chord)>,
    },
    Unbound,
}

#[derive(Clone, Debug)]
pub struct Keymap {
    platform: KeyPlatform,
    entries: Vec<Entry>,
    scoped: Vec<ScopedEntry>,
    customized: BTreeSet<Action>,
    without_default: BTreeSet<Action>,
}

impl Default for Keymap {
    fn default() -> Self {
        Keymap::from_setting(None, attn_ui::platform())
    }
}

impl Keymap {
    pub fn from_setting(setting: Option<&str>, platform: KeyPlatform) -> Keymap {
        let overrides = setting
            .map(|raw| overrides(raw, platform))
            .unwrap_or_default();
        let defaults = defaults(platform);
        let mut entries = Vec::new();
        for action in Action::ALL {
            let entry = match overrides.get(action) {
                Some(Some(entry)) => entry.clone(),
                Some(None) => continue,
                None => {
                    let Some(&binding) = defaults.get(action) else {
                        continue;
                    };
                    let claimed = overrides.iter().any(|(other, claim)| {
                        other != action
                            && claim.as_ref().is_some_and(|claim| {
                                !(may_share_keys(action, other)
                                    && matches!(
                                        (binding, claim.binding),
                                        (Binding::Chord(_), Binding::Chord(_))
                                    ))
                                    && binding.collides(&claim.binding, platform)
                            })
                    });
                    if claimed {
                        continue;
                    }
                    Entry {
                        action: action.clone(),
                        binding,
                        kept: kept(action, binding, platform),
                    }
                }
            };
            entries.push(entry);
        }
        entries.sort_by_key(|entry| !NARROWER.contains(&entry.action));
        let scoped = SCOPED_BINDINGS
            .iter()
            .map(|&(scope, command, mac, linux)| {
                let spec = if platform == KeyPlatform::Mac {
                    mac
                } else {
                    linux
                };
                let chord =
                    Chord::parse(spec).unwrap_or_else(|why| panic!("scoped chord {spec:?}: {why}"));
                ScopedEntry {
                    scope,
                    command,
                    chord,
                }
            })
            .collect();
        Keymap {
            platform,
            entries,
            scoped,
            customized: overrides.into_keys().collect(),
            without_default: BTreeSet::new(),
        }
    }

    /// This keymap with `action` on no key but one that the person gave it.
    pub fn without_default(mut self, action: Action) -> Keymap {
        if !self.is_customized(&action) {
            self.entries.retain(|entry| entry.action != action);
        }
        self.without_default.insert(action);
        self
    }

    /// This keymap with each command in `offered` on the key that `stored` gives it. The key a person
    /// gave a command wins over attn's defaults, except the ones attn requires, and not over a
    /// shortcut the person set. A command that `stored` leaves out has its default key while nothing else
    /// has it.
    pub(crate) fn with_module_keys(
        mut self,
        stored: Option<&str>,
        offered: impl IntoIterator<Item = Action>,
    ) -> Keymap {
        let stored = match stored.map(serde_json::from_str::<Value>) {
            Some(Ok(Value::Object(stored))) => stored,
            _ => Map::new(),
        };
        let mut unset = Vec::new();
        for action in offered {
            let Some(name) = action.module_command() else {
                continue;
            };
            let default = self.default_binding(&action);
            let Some(value) = stored.get(&name) else {
                unset.extend(default.map(|binding| (action, binding)));
                continue;
            };
            if default.is_some() {
                self.customized.insert(action.clone());
            }
            let Some(binding) = parse_binding(value, self.platform) else {
                continue;
            };
            let holders = self.holders(&binding, &action);
            let gives_way = |held: &Action| {
                held.module_command().is_none() && !held.is_protected() && !self.is_customized(held)
            };
            if holders.iter().all(gives_way) {
                self.entries
                    .retain(|entry| !holders.contains(&entry.action));
                self.entries.push(Entry {
                    action,
                    binding,
                    kept: Kept::Not,
                });
            }
        }
        for (action, binding) in unset {
            if self.holders(&binding, &action).is_empty() {
                self.entries.push(Entry {
                    action,
                    binding,
                    kept: Kept::Not,
                });
            }
        }
        self
    }

    pub fn platform(&self) -> KeyPlatform {
        self.platform
    }

    pub fn is_customized(&self, action: &Action) -> bool {
        self.customized.contains(action)
    }

    pub fn default_binding(&self, action: &Action) -> Option<Binding> {
        if self.without_default.contains(action) {
            return None;
        }
        let spec = default_chord(action, self.platform)?;
        Chord::parse(spec).ok().map(Binding::Chord)
    }

    pub fn holders(&self, binding: &Binding, except: &Action) -> Vec<Action> {
        self.entries
            .iter()
            .filter(|entry| {
                entry.action != *except
                    && !(may_share_keys(except, &entry.action)
                        && matches!(
                            (binding, entry.binding),
                            (Binding::Chord(_), Binding::Chord(_))
                        ))
                    && binding.collides(&entry.binding, self.platform)
            })
            .map(|entry| entry.action.clone())
            .collect()
    }

    pub fn same_keys(&self, a: &Binding, b: &Binding) -> bool {
        match (a, b) {
            (Binding::Chord(a), Binding::Chord(b)) => a.same_keys(b, self.platform),
            (
                Binding::Sequence { leader: a, then: x },
                Binding::Sequence { leader: b, then: y },
            ) => a.same_keys(b, self.platform) && x.same_keys(y, self.platform),
            _ => false,
        }
    }

    pub fn claimed_from_pages(&self) -> impl Iterator<Item = Chord> + '_ {
        self.entries
            .iter()
            .filter(|entry| entry.kept == Kept::Not)
            .map(|entry| entry.binding.first())
    }

    pub(crate) fn scoped_chords(&self, scope: CommandScope) -> Vec<Chord> {
        (self.scoped.iter())
            .filter(|entry| entry.scope == scope)
            .map(|entry| entry.chord)
            .collect()
    }

    pub fn binding(&self, action: &Action) -> Option<Binding> {
        self.entries
            .iter()
            .find(|entry| entry.action == *action)
            .map(|entry| entry.binding)
    }

    pub fn kept_by_fields(&self, action: &Action) -> bool {
        self.entries
            .iter()
            .any(|entry| entry.action == *action && entry.kept == Kept::ByFieldsAndPages)
    }

    pub fn resolve(&self, ev: &KeyEvent, tx: &Tx, ctx: &KeyContext) -> Press {
        if ctx.modal {
            return match self.press(
                ev,
                tx,
                Focus {
                    field: ctx.field,
                    ..Focus::default()
                },
            ) {
                Press::Action(action) => Press::Held(action),
                Press::Leader { sequences, .. } => sequences
                    .into_iter()
                    .next()
                    .map_or(Press::Unbound, |(action, _)| Press::Held(action)),
                other => other,
            };
        }
        for scope in ctx.priority_scopes().into_iter().flatten() {
            if let Some(command) = self.scoped_command(scope, ev, tx) {
                return Press::Scoped(command);
            }
        }
        let resolved = self.resolve_action(ev, tx, ctx);
        if resolved != Press::Unbound {
            return resolved;
        }
        for scope in ctx.surface_scopes().into_iter().flatten() {
            if let Some(command) = self.scoped_command(scope, ev, tx) {
                return Press::Scoped(command);
            }
        }
        Press::Unbound
    }

    pub fn resolve_action(&self, ev: &KeyEvent, tx: &Tx, ctx: &KeyContext) -> Press {
        if ctx.modal {
            return Press::Unbound;
        }
        let matches = |chord: &Chord| chord.matches_tx_on(ev, tx, self.platform);
        for entry in &self.entries {
            let Binding::Chord(chord) = entry.binding else {
                continue;
            };
            if matches(&chord) && applies_ctx(entry, ctx) {
                return if ctx.layer_holds(&entry.action) {
                    Press::Held(entry.action.clone())
                } else {
                    Press::Action(entry.action.clone())
                };
            }
        }
        if ctx.field {
            return Press::Unbound;
        }
        let mut chord = None;
        let sequences: Vec<(Action, Chord)> = self
            .entries
            .iter()
            .filter_map(|entry| match entry.binding {
                Binding::Sequence { leader, then }
                    if matches(&leader) && applies_ctx(entry, ctx) =>
                {
                    chord.get_or_insert(leader);
                    Some((entry.action.clone(), then))
                }
                _ => None,
            })
            .collect();
        if let Some(chord) = chord {
            return Press::Leader { chord, sequences };
        }
        Press::Unbound
    }

    pub fn scoped_command(
        &self,
        scope: CommandScope,
        ev: &KeyEvent,
        tx: &Tx,
    ) -> Option<ScopedCommand> {
        self.scoped
            .iter()
            .find(|entry| entry.scope == scope && entry.chord.matches_tx_on(ev, tx, self.platform))
            .map(|entry| entry.command)
    }

    pub fn scoped_label(&self, command: ScopedCommand) -> String {
        scoped_label(command, self.platform)
    }

    pub fn press(&self, ev: &KeyEvent, tx: &Tx, focus: Focus) -> Press {
        let matches = |chord: &Chord| chord.matches_tx_on(ev, tx, self.platform);
        for entry in &self.entries {
            let Binding::Chord(chord) = entry.binding else {
                continue;
            };
            if matches(&chord) && applies(entry, focus) {
                return Press::Action(entry.action.clone());
            }
        }
        if focus.field {
            return Press::Unbound;
        }
        let mut chord = None;
        let sequences: Vec<(Action, Chord)> = self
            .entries
            .iter()
            .filter_map(|entry| match entry.binding {
                Binding::Sequence { leader, then } if matches(&leader) && applies(entry, focus) => {
                    chord.get_or_insert(leader);
                    Some((entry.action.clone(), then))
                }
                _ => None,
            })
            .collect();
        match chord {
            Some(chord) => Press::Leader { chord, sequences },
            None => Press::Unbound,
        }
    }

    pub fn then(&self, ev: &KeyEvent, tx: &Tx, sequences: &[(Action, Chord)]) -> Option<Action> {
        sequences
            .iter()
            .find(|(_, then)| then.matches_tx_on(ev, tx, self.platform))
            .map(|(action, _)| action.clone())
    }

    pub fn matches(&self, chord: &Chord, ev: &KeyEvent, tx: &Tx) -> bool {
        chord.matches_tx_on(ev, tx, self.platform)
    }

    pub fn keycaps(&self, binding: Binding) -> Vec<String> {
        match binding {
            Binding::Chord(chord) => chord.keycaps_on(self.platform),
            Binding::Sequence { leader, then } => {
                let mut caps = leader.keycaps_on(self.platform);
                caps.extend(then.keycaps_on(self.platform));
                caps
            }
        }
    }

    /// The key of a chord alone. A sequence has no one key that is held.
    pub fn key_label(&self, binding: Binding) -> Option<String> {
        match binding {
            Binding::Chord(chord) => Some(Chord::new(chord.key()).label_on(self.platform)),
            Binding::Sequence { .. } => None,
        }
    }

    pub fn label(&self, binding: Binding) -> String {
        match binding {
            Binding::Chord(chord) => chord.label_on(self.platform),
            Binding::Sequence { leader, then } => format!(
                "{} {}",
                leader.label_on(self.platform),
                then.label_on(self.platform)
            ),
        }
    }
}

/// Each shares its key with an action that works everywhere, and wins where it applies: close and
/// send-annotations while a terminal holds the keyboard, a new tab, reopening one and find while a
/// browser tile does.
const NARROWER: [Action; 5] = [
    Action::TerminalClose,
    Action::TerminalSendAnnotations,
    Action::BrowserNewTab,
    Action::BrowserReopenTab,
    Action::BrowserFind,
];

fn may_share_keys(a: &Action, b: &Action) -> bool {
    matches!(
        (a, b),
        (Action::SessionClose, Action::TerminalClose)
            | (Action::TerminalClose, Action::SessionClose)
            | (
                Action::MarkdownSendAnnotations,
                Action::TerminalSendAnnotations
            )
            | (
                Action::TerminalSendAnnotations,
                Action::MarkdownSendAnnotations
            )
            | (Action::BrowserNewTab, Action::SessionNewTerminal)
            | (Action::SessionNewTerminal, Action::BrowserNewTab)
            | (Action::BrowserReopenTab, Action::BoardOpen)
            | (Action::BoardOpen, Action::BrowserReopenTab)
            | (Action::BrowserFind, Action::TerminalFind)
            | (Action::TerminalFind, Action::BrowserFind)
    )
}

fn applies(entry: &Entry, focus: Focus) -> bool {
    let kept = match entry.kept {
        Kept::Not => false,
        Kept::ByPages => focus.page,
        Kept::ByFieldsAndPages => focus.page || focus.field,
    };
    if kept {
        return false;
    }
    match entry.action {
        Action::TerminalClose | Action::TerminalSendAnnotations => focus.terminal,
        Action::BrowserNewTab | Action::BrowserReopenTab | Action::BrowserFind => {
            focus.browser_tile
        }
        Action::SessionRefreshPrs => !focus.terminal,
        _ => true,
    }
}

fn applies_ctx(entry: &Entry, ctx: &KeyContext) -> bool {
    let machines_field_action = ctx.surface == SurfaceContext::Machines
        && !ctx.page
        && matches!(
            entry.action,
            Action::MachinesKill | Action::MachinesSort | Action::MachinesRoute
        );
    if machines_field_action {
        return true;
    }
    applies(entry, ctx.focus())
}

fn kept(action: &Action, binding: Binding, platform: KeyPlatform) -> Kept {
    if let Binding::Sequence { .. } = binding {
        return Kept::Not;
    }
    match action {
        Action::TerminalToggleZoom
        | Action::TerminalFind
        | Action::SessionPrev
        | Action::SessionNext
        | Action::SessionDetails
        | Action::MarkdownSendAnnotations
        | Action::TerminalSendAnnotations
        | Action::MachinesKill
        | Action::MachinesSort
        | Action::MachinesRoute => Kept::ByFieldsAndPages,
        Action::SessionToggleSidebar if platform == KeyPlatform::Mac => Kept::ByFieldsAndPages,
        Action::SessionToggleSidebar
        | Action::UiActionMenu
        | Action::TerminalSplitVertical
        | Action::TerminalLabelIds
        | Action::BrowserFind => Kept::ByPages,
        _ => Kept::Not,
    }
}

pub fn page_key(action: &Action) -> Option<PageKey> {
    match action {
        Action::SessionRefreshPrs => Some(PageKey::Reload),
        Action::SessionHistoryBack => Some(PageKey::Back),
        Action::SessionHistoryForward => Some(PageKey::Forward),
        Action::UiIncreaseFontSize => Some(PageKey::Zoom(Zoom::In)),
        Action::UiDecreaseFontSize => Some(PageKey::Zoom(Zoom::Out)),
        Action::UiResetFontSize => Some(PageKey::Zoom(Zoom::ActualSize)),
        Action::BrowserDevTools => Some(PageKey::DevTools),
        _ => None,
    }
}

pub(crate) fn default_chord(action: &Action, platform: KeyPlatform) -> Option<&'static str> {
    if let Some(name) = action.module_command() {
        let (_, mac, linux) = (MODULE_COMMANDS.iter()).find(|(command, ..)| *command == name)?;
        return Some(match platform {
            KeyPlatform::Mac => mac,
            _ => linux,
        });
    }
    table(platform)
        .iter()
        .find(|(a, _)| a == action)
        .map(|&(_, spec)| spec)
}

/// The commands of built-in modules that have a key by default, with it on macOS and on Linux.
const MODULE_COMMANDS: &[(&str, &str, &str)] = &[("draw/open", "mod+alt+b", "mod+shift+b")];

fn table(platform: KeyPlatform) -> &'static [(Action, &'static str)] {
    if platform == KeyPlatform::Mac {
        MAC
    } else {
        LINUX
    }
}

fn defaults(platform: KeyPlatform) -> BTreeMap<Action, Binding> {
    table(platform)
        .iter()
        .map(|(action, spec)| {
            let chord = Chord::parse(spec)
                .unwrap_or_else(|why| panic!("{} default {spec:?}: {why}", action.id()));
            (action.clone(), Binding::Chord(chord))
        })
        .collect()
}

fn overrides(raw: &str, platform: KeyPlatform) -> BTreeMap<Action, Option<Entry>> {
    let Ok(Value::Object(config)) = serde_json::from_str::<Value>(raw) else {
        return BTreeMap::new();
    };
    let Some(Value::Object(stored)) = config.get("overrides") else {
        return BTreeMap::new();
    };
    let mut out = BTreeMap::new();
    for (stored_id, value) in stored {
        let current = renamed(stored_id);
        let Some(action) = Action::from_id(&current) else {
            continue;
        };
        if current != *stored_id && stored.contains_key(&current) {
            continue;
        }
        if value.is_null() {
            out.insert(action, None);
        } else if let Some(binding) = parse_binding(value, platform)
            .filter(|b| action.takes_sequences() || matches!(b, Binding::Chord(_)))
        {
            out.insert(
                action.clone(),
                Some(Entry {
                    kept: kept(&action, binding, platform),
                    action,
                    binding,
                }),
            );
        }
    }
    out
}

fn renamed(id: &str) -> String {
    match id.strip_prefix("workspace.select") {
        Some(slot) => format!("desktop.select{slot}"),
        None => id.to_owned(),
    }
}

pub(crate) fn parse_binding(value: &Value, platform: KeyPlatform) -> Option<Binding> {
    if let (Some(leader), Some(then)) = (value.get("leader"), value.get("then")) {
        let leader = stored_chord(leader, platform)?;
        let then = stored_chord(then, platform)?;
        return Some(Binding::Sequence { leader, then });
    }
    stored_chord(value, platform).map(Binding::Chord)
}

fn stored_chord(value: &Value, platform: KeyPlatform) -> Option<Chord> {
    let key = value.get("key")?.as_str().filter(|key| !key.is_empty())?;
    let code = value.get("code").and_then(Value::as_str);
    let flag = |name: &str| value.get(name).and_then(Value::as_bool) == Some(true);
    let (meta, shift, ctrl, alt) = (flag("meta"), flag("shift"), flag("ctrl"), flag("alt"));
    let follows_physical_key = shift || (alt && platform == KeyPlatform::Mac);
    let key_name = match code.and_then(key_of_code) {
        Some(physical) if follows_physical_key => physical.to_owned(),
        physical => key_of_name(key).or(physical.map(str::to_owned))?,
    };
    let mut spec = Vec::new();
    if meta {
        spec.push("mod");
    } else if ctrl {
        spec.push("ctrl");
    }
    if alt {
        spec.push("alt");
    }
    if shift {
        spec.push("shift");
    }
    spec.push(&key_name);
    Chord::parse(&spec.join("+")).ok()
}

fn key_of_name(key: &str) -> Option<String> {
    let named = match key {
        "ArrowUp" => "up",
        "ArrowDown" => "down",
        "ArrowLeft" => "left",
        "ArrowRight" => "right",
        "Enter" => "enter",
        "Escape" => "escape",
        "Tab" => "tab",
        "Backspace" => "backspace",
        "Delete" => "delete",
        "Home" => "home",
        "End" => "end",
        "PageUp" => "pageup",
        "PageDown" => "pagedown",
        " " => "space",
        "+" => "plus",
        _ => {
            let mut chars = key.chars();
            return match (chars.next(), chars.next()) {
                (Some(c), None) if c.is_ascii_graphic() => Some(c.to_ascii_lowercase().into()),
                (Some('F'), Some(_)) => Chord::parse(&key.to_ascii_lowercase())
                    .ok()
                    .map(|_| key.to_ascii_lowercase()),
                _ => None,
            };
        }
    };
    Some(named.into())
}

fn key_of_code(code: &str) -> Option<&'static str> {
    if let Some(letter) = code.strip_prefix("Key") {
        return LETTERS
            .iter()
            .copied()
            .find(|l| l.eq_ignore_ascii_case(letter));
    }
    if let Some(digit) = code.strip_prefix("Digit") {
        return DIGITS.iter().copied().find(|d| *d == digit);
    }
    Some(match code {
        "Minus" => "-",
        "Equal" => "=",
        "BracketLeft" => "[",
        "BracketRight" => "]",
        "Backquote" => "`",
        "Comma" => ",",
        "Period" => ".",
        "Slash" => "/",
        "Backslash" => "\\",
        "Semicolon" => ";",
        "Quote" => "'",
        _ => return None,
    })
}

const LETTERS: [&str; 26] = [
    "a", "b", "c", "d", "e", "f", "g", "h", "i", "j", "k", "l", "m", "n", "o", "p", "q", "r", "s",
    "t", "u", "v", "w", "x", "y", "z",
];
const DIGITS: [&str; 10] = ["0", "1", "2", "3", "4", "5", "6", "7", "8", "9"];

const MAC: &[(Action, &str)] = &[
    (Action::AppQuit, "mod+q"),
    (Action::TerminalOpen, "mod+`"),
    (Action::TerminalSplitVertical, "mod+d"),
    (Action::TerminalSplitHorizontal, "mod+shift+d"),
    (Action::TerminalToggleZoom, "mod+shift+z"),
    (Action::TerminalToggleMaximize, "mod+shift+enter"),
    (Action::TerminalClose, "mod+w"),
    (Action::TerminalFocusLeft, "mod+alt+left"),
    (Action::TerminalFocusRight, "mod+alt+right"),
    (Action::TerminalFocusUp, "mod+alt+up"),
    (Action::TerminalFocusDown, "mod+alt+down"),
    (Action::ShelfFewerTiles, "mod+alt+-"),
    (Action::ShelfMoreTiles, "mod+alt+="),
    (Action::ShelfCarryLeft, "mod+alt+shift+left"),
    (Action::ShelfCarryRight, "mod+alt+shift+right"),
    (Action::ShelfSendToShelf, "mod+alt+shift+up"),
    (Action::ShelfEqualizeStack, "mod+alt+0"),
    (Action::ArrangeToggle, "mod+alt+m"),
    (Action::TilePopOut, "mod+shift+o"),
    (Action::SidebarWider, "mod+alt+]"),
    (Action::SidebarNarrower, "mod+alt+["),
    (Action::TerminalFind, "mod+f"),
    (Action::TerminalLabelIds, "mod+l"),
    (Action::SessionNew, "mod+n"),
    (Action::SessionNewTerminal, "mod+t"),
    (Action::SessionNewHorizontal, "mod+shift+n"),
    (Action::SessionClose, "mod+w"),
    (Action::SessionPrev, "mod+up"),
    (Action::SessionNext, "mod+down"),
    (Action::SessionHistoryBack, "mod+["),
    (Action::SessionHistoryForward, "mod+]"),
    (Action::SessionOrchestrator, "mod+shift+up"),
    (Action::SessionGoToDashboard, "mod+shift+h"),
    (Action::DesktopOverview, "mod+g"),
    (Action::ProfileSwitch, "mod+shift+u"),
    (Action::SessionJumpToWaiting, "mod+j"),
    (Action::SessionNextRun, "mod+shift+j"),
    (Action::SidebarAgentList, "mod+shift+a"),
    (Action::SessionSettle, "mod+shift+e"),
    (Action::SessionPriority, "mod+shift+i"),
    (Action::SessionSnooze, "mod+shift+s"),
    (Action::SessionDetails, "mod+i"),
    (Action::SessionCancelCountdown, "mod+."),
    (Action::SessionToggleSidebar, "mod+b"),
    (Action::SessionRefreshPrs, "mod+r"),
    (Action::DesktopSelect1, "mod+1"),
    (Action::DesktopSelect2, "mod+2"),
    (Action::DesktopSelect3, "mod+3"),
    (Action::DesktopSelect4, "mod+4"),
    (Action::DesktopSelect5, "mod+5"),
    (Action::DesktopSelect6, "mod+6"),
    (Action::DesktopSelect7, "mod+7"),
    (Action::DesktopSelect8, "mod+8"),
    (Action::DesktopSelect9, "mod+9"),
    (Action::DesktopSend1, "mod+alt+1"),
    (Action::DesktopSend2, "mod+alt+2"),
    (Action::DesktopSend3, "mod+alt+3"),
    (Action::DesktopSend4, "mod+alt+4"),
    (Action::DesktopSend5, "mod+alt+5"),
    (Action::DesktopSend6, "mod+alt+6"),
    (Action::DesktopSend7, "mod+alt+7"),
    (Action::DesktopSend8, "mod+alt+8"),
    (Action::DesktopSend9, "mod+alt+9"),
    (Action::DesktopSendStay1, "mod+alt+shift+1"),
    (Action::DesktopSendStay2, "mod+alt+shift+2"),
    (Action::DesktopSendStay3, "mod+alt+shift+3"),
    (Action::DesktopSendStay4, "mod+alt+shift+4"),
    (Action::DesktopSendStay5, "mod+alt+shift+5"),
    (Action::DesktopSendStay6, "mod+alt+shift+6"),
    (Action::DesktopSendStay7, "mod+alt+shift+7"),
    (Action::DesktopSendStay8, "mod+alt+shift+8"),
    (Action::DesktopSendStay9, "mod+alt+shift+9"),
    (Action::DockAsks, "mod+shift+r"),
    (Action::UiActionMenu, "mod+k"),
    (Action::UiCommandPalette, "mod+shift+k"),
    (Action::UiOpenSettings, "mod+,"),
    (Action::UiShowShortcuts, "mod+/"),
    (Action::UiIncreaseFontSize, "mod+="),
    (Action::UiDecreaseFontSize, "mod+-"),
    (Action::UiResetFontSize, "mod+0"),
    (Action::BrowserOpenTile, "mod+alt+p"),
    (Action::BrowserNewTab, "mod+t"),
    (Action::BrowserReopenTab, "mod+shift+t"),
    (Action::BrowserFind, "mod+f"),
    (Action::BrowserPreviousTab, "mod+shift+["),
    (Action::BrowserNextTab, "mod+shift+]"),
    (Action::BrowserTogglePin, "mod+alt+shift+p"),
    (Action::BrowserDevTools, "mod+alt+i"),
    (Action::NotebookOpenFullscreen, "mod+alt+shift+n"),
    (Action::NotebookToggleFiles, "mod+\\"),
    (Action::NotebookNextReview, "alt+n"),
    (Action::NotebookComment, "mod+alt+/"),
    (Action::NotebookChooseAgent, "mod+alt+t"),
    (Action::NoteOpen, "mod+alt+n"),
    (Action::FileOpen, "mod+p"),
    (Action::BoardOpen, "mod+shift+t"),
    (Action::SessionsOpen, "mod+shift+l"),
    (Action::MachinesOpen, "mod+shift+m"),
    (Action::MachinesKill, "mod+backspace"),
    (Action::MachinesSort, "alt+s"),
    (Action::MachinesRoute, "alt+r"),
    (Action::MarkdownSendAnnotations, "mod+enter"),
    (Action::TerminalSendAnnotations, "mod+enter"),
];

/// Plain Ctrl and a letter belong to the shell on Linux, so app actions take Ctrl+Shift, or
/// Ctrl+Alt where the macOS binding already has Shift.
const LINUX: &[(Action, &str)] = &[
    (Action::AppQuit, "mod+shift+q"),
    (Action::TerminalOpen, "mod+shift+`"),
    (Action::TerminalSplitVertical, "mod+shift+d"),
    (Action::TerminalSplitHorizontal, "mod+alt+d"),
    (Action::TerminalToggleZoom, "mod+alt+z"),
    (Action::TerminalToggleMaximize, "mod+alt+enter"),
    (Action::TerminalClose, "mod+shift+w"),
    (Action::TerminalFocusLeft, "mod+shift+left"),
    (Action::TerminalFocusRight, "mod+shift+right"),
    (Action::TerminalFocusUp, "mod+shift+up"),
    (Action::TerminalFocusDown, "mod+shift+down"),
    (Action::ShelfFewerTiles, "mod+alt+-"),
    (Action::ShelfMoreTiles, "mod+alt+="),
    (Action::ShelfCarryLeft, "mod+alt+shift+left"),
    (Action::ShelfCarryRight, "mod+alt+shift+right"),
    (Action::ShelfSendToShelf, "mod+alt+shift+up"),
    (Action::ShelfEqualizeStack, "mod+alt+0"),
    (Action::ArrangeToggle, "mod+alt+m"),
    (Action::TilePopOut, "mod+shift+o"),
    (Action::SidebarWider, "mod+alt+]"),
    (Action::SidebarNarrower, "mod+alt+["),
    (Action::TerminalFind, "mod+shift+f"),
    (Action::TerminalLabelIds, "mod+shift+l"),
    (Action::SessionNew, "mod+shift+n"),
    (Action::SessionNewTerminal, "mod+shift+t"),
    (Action::SessionNewHorizontal, "mod+alt+n"),
    (Action::SessionClose, "mod+shift+w"),
    (Action::SessionPrev, "mod+shift+pageup"),
    (Action::SessionNext, "mod+shift+pagedown"),
    (Action::SessionHistoryBack, "mod+shift+["),
    (Action::SessionHistoryForward, "mod+shift+]"),
    (Action::SessionOrchestrator, "mod+alt+o"),
    (Action::SessionGoToDashboard, "mod+alt+h"),
    (Action::DesktopOverview, "mod+shift+g"),
    (Action::ProfileSwitch, "mod+alt+u"),
    (Action::SessionJumpToWaiting, "mod+shift+j"),
    (Action::SessionNextRun, "mod+alt+j"),
    (Action::SidebarAgentList, "mod+alt+a"),
    (Action::SessionSettle, "mod+alt+e"),
    (Action::SessionPriority, "mod+alt+i"),
    (Action::SessionSnooze, "mod+alt+s"),
    (Action::SessionDetails, "mod+shift+i"),
    (Action::SessionCancelCountdown, "mod+shift+."),
    (Action::SessionToggleSidebar, "mod+alt+b"),
    (Action::SessionRefreshPrs, "mod+shift+r"),
    (Action::DesktopSelect1, "mod+shift+1"),
    (Action::DesktopSelect2, "mod+shift+2"),
    (Action::DesktopSelect3, "mod+shift+3"),
    (Action::DesktopSelect4, "mod+shift+4"),
    (Action::DesktopSelect5, "mod+shift+5"),
    (Action::DesktopSelect6, "mod+shift+6"),
    (Action::DesktopSelect7, "mod+shift+7"),
    (Action::DesktopSelect8, "mod+shift+8"),
    (Action::DesktopSelect9, "mod+shift+9"),
    (Action::DesktopSend1, "mod+alt+1"),
    (Action::DesktopSend2, "mod+alt+2"),
    (Action::DesktopSend3, "mod+alt+3"),
    (Action::DesktopSend4, "mod+alt+4"),
    (Action::DesktopSend5, "mod+alt+5"),
    (Action::DesktopSend6, "mod+alt+6"),
    (Action::DesktopSend7, "mod+alt+7"),
    (Action::DesktopSend8, "mod+alt+8"),
    (Action::DesktopSend9, "mod+alt+9"),
    (Action::DesktopSendStay1, "mod+alt+shift+1"),
    (Action::DesktopSendStay2, "mod+alt+shift+2"),
    (Action::DesktopSendStay3, "mod+alt+shift+3"),
    (Action::DesktopSendStay4, "mod+alt+shift+4"),
    (Action::DesktopSendStay5, "mod+alt+shift+5"),
    (Action::DesktopSendStay6, "mod+alt+shift+6"),
    (Action::DesktopSendStay7, "mod+alt+shift+7"),
    (Action::DesktopSendStay8, "mod+alt+shift+8"),
    (Action::DesktopSendStay9, "mod+alt+shift+9"),
    (Action::DockAsks, "mod+alt+r"),
    (Action::UiActionMenu, "mod+shift+k"),
    (Action::UiCommandPalette, "mod+alt+k"),
    (Action::UiOpenSettings, "mod+shift+,"),
    (Action::UiShowShortcuts, "mod+shift+/"),
    (Action::UiIncreaseFontSize, "mod+shift+="),
    (Action::UiDecreaseFontSize, "mod+shift+-"),
    (Action::UiResetFontSize, "mod+shift+0"),
    (Action::BrowserOpenTile, "mod+alt+p"),
    (Action::BrowserNewTab, "mod+shift+t"),
    (Action::BrowserReopenTab, "mod+alt+shift+b"),
    (Action::BrowserFind, "mod+shift+f"),
    (Action::BrowserPreviousTab, "mod+alt+pageup"),
    (Action::BrowserNextTab, "mod+alt+pagedown"),
    (Action::BrowserTogglePin, "mod+alt+shift+p"),
    (Action::BrowserDevTools, "mod+alt+shift+i"),
    (Action::NotebookOpenFullscreen, "mod+alt+shift+f"),
    (Action::NotebookToggleFiles, "mod+shift+\\"),
    (Action::NotebookNextReview, "mod+alt+."),
    (Action::NotebookComment, "mod+alt+/"),
    (Action::NotebookChooseAgent, "mod+alt+shift+t"),
    (Action::NoteOpen, "mod+alt+shift+n"),
    (Action::FileOpen, "mod+shift+p"),
    (Action::BoardOpen, "mod+alt+g"),
    (Action::SessionsOpen, "mod+alt+l"),
    (Action::MachinesOpen, "mod+alt+shift+m"),
    (Action::MachinesKill, "mod+shift+backspace"),
    (Action::MachinesSort, "mod+shift+s"),
    (Action::MachinesRoute, "mod+alt+shift+r"),
    (Action::MarkdownSendAnnotations, "mod+shift+enter"),
    (Action::TerminalSendAnnotations, "mod+shift+enter"),
];

#[cfg(test)]
mod tests {
    use super::*;

    fn event(spec: &str) -> KeyEvent {
        let chord = Chord::parse(spec).unwrap_or_else(|why| panic!("parse {spec}: {why}"));
        attn_automation::key_event(&chord, attn_ui::platform())
            .unwrap_or_else(|why| panic!("event {spec}: {why}"))
    }

    fn action_event(keymap: &Keymap, action: &Action) -> KeyEvent {
        match keymap.binding(action) {
            Some(Binding::Chord(chord)) => {
                attn_automation::key_event(&chord, attn_ui::platform()).unwrap()
            }
            other => panic!("{} has no single chord: {other:?}", action.id()),
        }
    }

    #[test]
    fn resolve_honors_full_key_context() {
        let env = rune::Env {
            system_dark: true,
            scale: 2.0,
        };
        let mut rt = crate::app().headless_runtime((800.0, 600.0), env);
        let keymap = Keymap::from_setting(None, attn_ui::platform());
        rt.update(|_, tx| {
            let modal_ctx = KeyContext {
                modal: true,
                layer: Some(Layer::Asks),
                ..KeyContext::default()
            };
            assert_eq!(
                keymap.resolve(&action_event(&keymap, &Action::SessionNew), tx, &modal_ctx),
                Press::Held(Action::SessionNew)
            );
            assert_ne!(
                keymap.resolve(&event("mod+enter"), tx, &modal_ctx),
                Press::Scoped(ScopedCommand::AsksSend)
            );

            let asks_ctx = KeyContext {
                layer: Some(Layer::Asks),
                field: true,
                ..KeyContext::default()
            };
            assert_eq!(
                keymap.resolve(&event("mod+enter"), tx, &asks_ctx),
                Press::Scoped(ScopedCommand::AsksSend)
            );
            assert_eq!(
                keymap.resolve(&event("ctrl+enter"), tx, &asks_ctx),
                Press::Scoped(ScopedCommand::AsksSend)
            );
            assert_eq!(
                keymap.resolve(&action_event(&keymap, &Action::DockAsks), tx, &asks_ctx),
                Press::Action(Action::DockAsks)
            );
            assert_eq!(
                keymap.resolve(&action_event(&keymap, &Action::SessionNew), tx, &asks_ctx),
                Press::Held(Action::SessionNew)
            );

            let asks_page_ctx = KeyContext {
                layer: Some(Layer::Asks),
                page: true,
                ..KeyContext::default()
            };
            assert_eq!(
                keymap.resolve(
                    &action_event(&keymap, &Action::SessionRefreshPrs),
                    tx,
                    &asks_page_ctx
                ),
                Press::Action(Action::SessionRefreshPrs)
            );

            let overview_ctx = KeyContext {
                layer: Some(Layer::Overview),
                ..KeyContext::default()
            };
            assert_eq!(
                keymap.resolve(&event("escape"), tx, &overview_ctx),
                Press::Scoped(ScopedCommand::OverviewDismiss)
            );
            assert_eq!(
                keymap.resolve(&event("enter"), tx, &overview_ctx),
                Press::Scoped(ScopedCommand::OverviewLand)
            );
            assert_eq!(
                keymap.resolve(&event("shift+enter"), tx, &overview_ctx),
                Press::Scoped(ScopedCommand::OverviewSend)
            );
            assert_eq!(
                keymap.resolve(
                    &action_event(&keymap, &Action::SessionDetails),
                    tx,
                    &KeyContext {
                        layer: Some(Layer::Overview),
                        detail_sheet: true,
                        ..KeyContext::default()
                    }
                ),
                Press::Action(Action::SessionDetails)
            );

            let arrange_ctx = KeyContext {
                layer: Some(Layer::Arrange),
                ..KeyContext::default()
            };
            assert_eq!(
                keymap.resolve(&event("a"), tx, &arrange_ctx),
                Press::Scoped(ScopedCommand::ArrangeAccordion)
            );
            assert_eq!(
                keymap.resolve(&event("shift+right"), tx, &arrange_ctx),
                Press::Scoped(ScopedCommand::ArrangeWider)
            );

            let chat_composer_ctx = KeyContext {
                field: true,
                chat_composer: true,
                ..KeyContext::default()
            };
            assert_eq!(
                keymap.resolve(&event("mod+enter"), tx, &chat_composer_ctx),
                Press::Scoped(ScopedCommand::ChatContinue)
            );
            assert_eq!(
                keymap.resolve(&event("mod+s"), tx, &chat_composer_ctx),
                Press::Scoped(ScopedCommand::ChatStash)
            );

            let review_ctx = KeyContext {
                surface: SurfaceContext::Review { overlay: false },
                ..KeyContext::default()
            };
            assert_eq!(
                keymap.resolve(&event("z"), tx, &review_ctx),
                Press::Scoped(ScopedCommand::ReviewFill)
            );
            assert_eq!(
                keymap.resolve(
                    &event("z"),
                    tx,
                    &KeyContext {
                        surface: SurfaceContext::Review { overlay: true },
                        ..KeyContext::default()
                    }
                ),
                Press::Unbound
            );
            assert_eq!(
                keymap.resolve(
                    &event("i"),
                    tx,
                    &KeyContext {
                        surface: SurfaceContext::MarkdownReading,
                        ..KeyContext::default()
                    }
                ),
                Press::Scoped(ScopedCommand::MarkdownEdit)
            );
            assert_eq!(
                keymap.resolve(
                    &action_event(&keymap, &Action::MachinesKill),
                    tx,
                    &KeyContext {
                        surface: SurfaceContext::Machines,
                        field: true,
                        ..KeyContext::default()
                    }
                ),
                Press::Action(Action::MachinesKill)
            );
        });
    }

    #[test]
    fn resolve_action_falls_back_past_priority_scope_for_chat_and_asks() {
        let env = rune::Env {
            system_dark: true,
            scale: 2.0,
        };
        let mut rt = crate::app().headless_runtime((800.0, 600.0), env);
        let clashing = format!(
            r#"{{"overrides":{{"{}":{{"key":"Enter","meta":true}},"{}":{{"key":"m","meta":true,"shift":true}}}}}}"#,
            Action::MarkdownSendAnnotations.id(),
            Action::MachinesOpen.id(),
        );
        let keymap = Keymap::from_setting(Some(&clashing), attn_ui::platform());
        rt.update(|_, tx| {
            let chat_ctx = KeyContext {
                surface: SurfaceContext::Chat,
                ..KeyContext::default()
            };
            let send_annotations = action_event(&keymap, &Action::MarkdownSendAnnotations);
            assert_eq!(
                keymap.resolve(&send_annotations, tx, &chat_ctx),
                Press::Scoped(ScopedCommand::ChatContinue)
            );
            assert_eq!(
                keymap.resolve_action(&send_annotations, tx, &chat_ctx),
                Press::Action(Action::MarkdownSendAnnotations)
            );
            let open_machines = action_event(&keymap, &Action::MachinesOpen);
            assert_eq!(
                keymap.resolve(&open_machines, tx, &chat_ctx),
                Press::Scoped(ScopedCommand::ChatModel)
            );
            assert_eq!(
                keymap.resolve_action(&open_machines, tx, &chat_ctx),
                Press::Action(Action::MachinesOpen)
            );

            let asks_field_ctx = KeyContext {
                layer: Some(Layer::Asks),
                field: true,
                ..KeyContext::default()
            };
            let close_session = action_event(&keymap, &Action::SessionClose);
            assert_eq!(
                keymap.resolve(&close_session, tx, &asks_field_ctx),
                Press::Scoped(ScopedCommand::AsksCloseTab)
            );
            assert_eq!(
                keymap.resolve_action(&close_session, tx, &asks_field_ctx),
                Press::Held(Action::SessionClose)
            );
        });
    }
}
