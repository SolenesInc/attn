use attn_client::Desktop;
use attn_client::{Connection, Facts, Refusal};
use attn_ui::blocks::{Columns, DialogSize, Foot, Inline, at_foot};
use attn_ui::system::{Size, Type, words};
use attn_ui::{Dialog, Frame, Tokens};
use rune::{Chord, Cx, El, Tx, col, row};
use rune_kit::{Button, ButtonVariant};

use crate::action::Action;
use crate::{State, connection};

/// A sequence's second key must follow its leader within this long.
pub(crate) const LEADER_TIMEOUT: f64 = 0.6;
/// How long a notice stays.
const NOTICE_SECONDS: f64 = 6.0;
/// How long the notice offering Reopen after the supervisor closed an agent stays.
pub(crate) const REOPEN_NOTICE_SECONDS: f64 = 10.0;
pub(crate) const TITLE_BAR_HEIGHT: f32 = attn_ui::blocks::WindowBar::HEIGHT;
/// The title bar's tools, which the notifications panel hangs under, starting past the traffic
/// lights.
pub(crate) const TITLE_BAR_LEFT: &str = "titlebar.left";
/// Where the close button sits, in points from the window's top left: its 14 point frame
/// centred in the title bar.
pub(crate) const TRAFFIC_LIGHTS: (f32, f32) = (14.0, 13.0);
/// The window points between the window's own controls and the title bar's nearest control: past
/// macOS's traffic lights' 74 point edge, the first control starts at 86 at every text size.
const TITLE_BAR_GAP_PAST_CONTROLS: f32 = 12.0;

#[derive(Clone, Default)]
pub(crate) struct Away {
    pub(crate) current: String,
    pub(crate) active: std::collections::BTreeMap<String, String>,
}

#[derive(Default)]
pub struct WindowEphemeral {
    pub(crate) focus: crate::focus::FocusStack,
    pub notice: Option<Notice>,
    pub(crate) leader: Option<Leader>,
    pub(crate) vim_prefix: Option<crate::vim::Pending>,
    pub(crate) hints: crate::hints::Hints,
    pub(crate) words: crate::markdown::ids::Pointed,
    pub(crate) terminal_vis: Option<crate::visibility::TerminalVisibilityKey>,
    pub(crate) pane_vis: Option<crate::visibility::PaneVisibilityKey>,
    pub(crate) acting_override: Option<Holder>,
    pub(crate) merging: Option<crate::home::pull_requests::Merging>,
    pub(crate) snooze: Option<crate::sidebar::snooze::Menu>,
    pub(crate) harness_menu: Option<crate::harness_menu::Open>,
    pub(crate) rename: Option<crate::sidebar::rename::Rename>,
    pub(crate) deleting_board: Option<crate::notebook::boards::Deleting>,
    pub(crate) removing_bot: Option<crate::sidebar::bots::Removing>,
}

#[derive(Default)]
pub(crate) struct ProfileScope {
    pub(crate) id: String,
    pub(crate) generation: crate::requests::ProfileGen,
    pub(crate) garden: crate::garden::ProfileState,
    pub(crate) automations: crate::automations::ProfileState,
    pub(crate) notifications: crate::notifications::ProfileState,
    pub(crate) worktrees: crate::ledger::worktrees::ProfileState,
    pub(crate) machines: crate::machines::ProfileState,
    pub(crate) bots: crate::sidebar::bots::ProfileState,
}

impl ProfileScope {
    pub(crate) fn new(id: &str, generation: crate::requests::ProfileGen) -> Box<Self> {
        let mut scope = Box::<Self>::default();
        scope.id = id.to_owned();
        scope.generation = generation;
        scope
    }
}

#[derive(Default)]
pub struct Window {
    pub(crate) profile: Box<ProfileScope>,
    pub view: View,
    pub(crate) told_closes: u64,
    pub(crate) copied: crate::references::Copied,
    pub sidebar_hidden: bool,
    pub drawers: Vec<Drawer>,
    pub ephemeral: WindowEphemeral,
    pub overview: Option<crate::desktop::Overview>,
    pub(crate) main_size: (f32, f32),
    pub(crate) callout: Option<crate::callouts::Callout>,
    pub(crate) whats_new: crate::whats_new::Tour,
    pub(crate) diagnostic_report: Option<crate::diagnostic_report::Draft>,
    pub keyboard: Option<Holder>,
    /// The module screen that fills the window.
    pub(crate) filled: Option<attn_client::TileKey>,
    /// A control of this window has focus, so no tile reads as holding it.
    pub(crate) control_focused: bool,
    pub(crate) desk: crate::desktop::Desk,
    /// The profile whose drafts on this machine were handed back.
    pub(crate) draft_copies_read: String,
    pub(crate) tile_requests: crate::tile_agent::Requests,
    pub(crate) search: crate::palette::Search,
    pub agent_list_open: bool,
    pub(crate) automations_finished_open: bool,
    pub(crate) agent_filter: rune::TextEdit,
    pub(crate) queue_cursor: Option<crate::sidebar::QueueLine>,
    pub now_ms: i64,
    pub(crate) queue_turns: Vec<crate::sidebar::queue::Turn>,
    pub(crate) automation_turns: Vec<crate::sidebar::queue::Turn>,
    /// The agents whose turn is ending by a press the person did not see, or by the retry of a failed
    /// launch: the window stays on them.
    pub(crate) turns_ended_unseen: Vec<attn_protocol::SessionID>,
    pub follow_next_turn: bool,
    pub(crate) away: Option<Away>,
    pub(crate) shows_asked: u64,
    pub home_snoozed_open: bool,
    pub(crate) countdowns:
        std::collections::HashMap<attn_protocol::SessionID, attn_ui::blocks::Countdown>,
    pub(crate) bar_peek: crate::sidebar::bar_peek::Hover,
    pub(crate) queue_bar_room: std::cell::RefCell<crate::sidebar::crowding::Room>,
    pub(crate) launching: crate::picker::Launching,
    pub(crate) closing_desktop: Option<crate::desktop::Closing>,
    pub(crate) links: Vec<crate::deep_link::Link>,
    pub(crate) width: crate::sidebar::width::Width,
    pub(crate) reorder: Option<crate::sidebar::reorder::Reorder>,
    pub(crate) session_menu: Option<crate::sidebar::session_menu::Menu>,
    pub(crate) context_menu: Option<rune::PopupMenuRequest>,
    pub(crate) context_cap: Option<crate::context_cap::ContextCap>,
    pub(crate) sender_pairing: crate::sender_pairing::SenderPairing,
    pub(crate) tile: Option<crate::desktop::TileWindow>,
    pub(crate) garden: crate::garden::Garden,
    pub(crate) asks: crate::asks::Asks,
    pub(crate) artifacts: crate::artifact::Artifacts,
    pub(crate) pull_requests: crate::home::pull_requests::PullRequests,
    pub(crate) automations: crate::automations::Automations,
    pub(crate) ledger: crate::ledger::Ledger,
    pub(crate) machines: crate::machines::Machines,
    pub(crate) update_run: crate::update_run::Banner,
    pub(crate) warnings: crate::warnings::Warnings,
    pub(crate) outpost_updates: crate::outpost_updates::Banner,
    pub(crate) shared_codex: crate::harness::codex::SharedCodex,
    pub(crate) settings: crate::settings::Dialog,
    pub(crate) shells: crate::held_shell::Shells,
    pub(crate) accounts: crate::accounts::Accounts,
    pub(crate) crew: crate::crew::Panel,
    pub(crate) crew_rows: crate::sidebar::crew::Rows,
    pub(crate) chief: crate::chief::Chief,
    pub(crate) launch_desktop: crate::launch_desktop::Picker,
    pub(crate) shortcut_editor: crate::shortcut_editor::Editor,
    pub(crate) profile_switcher: crate::profile_switcher::Switcher,
    pub(crate) migration_details_copied: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum View {
    #[default]
    Home,
    Desktop,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Drawer {
    Automations,
    Garden,
}

impl Drawer {
    pub(crate) fn width(self, window: f32) -> f32 {
        let (min, share, max) = match self {
            Drawer::Automations => (420.0, 0.42, 640.0),
            Drawer::Garden => (380.0, 0.34, 560.0),
        };
        (window * share).clamp(min, max)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Layer {
    Palette(Palette),
    NewSession,
    Settings,
    Shortcuts,
    ShortcutEditor,
    Overview,
    Arrange,
    Ledger,
    Notifications,
    ProfileSwitcher,
    CloseDesktop,
    RemoveBot,
    WhatsNew,
    DiagnosticReport,
    Notebook,
    Crew,
    Asks,
    SharedCodex,
    BannerDetails(Band, u64),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Band {
    HomeMove,
    UpdateRun,
    OutpostUpdates,
    Connection,
    SharedCodex,
    Warnings,
}

pub(crate) fn opens_details(band: Band) -> impl Fn(&mut State, &mut Tx) + 'static {
    move |state: &mut State, _: &mut Tx| {
        if let Some(message) = message(state, band) {
            state.window.open_layer(Layer::BannerDetails(band, message));
        }
    }
}

pub(crate) fn close_details(state: &mut State, tx: &mut Tx) {
    if let Some(layer @ Layer::BannerDetails(..)) = state.window.layer() {
        crate::focus::close_layer(state, layer, tx);
    }
}

fn message(state: &State, band: Band) -> Option<u64> {
    use std::hash::{Hash, Hasher};
    let identity = match band {
        Band::HomeMove => crate::settings::machines::identity(state),
        Band::UpdateRun => crate::update_run::identity(state),
        Band::OutpostUpdates => crate::outpost_updates::identity(state),
        Band::SharedCodex => crate::harness::codex::identity(state),
        Band::Warnings => crate::warnings::identity(state),
        Band::Connection => crate::connection::identity(state),
    }?;
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    identity.hash(&mut hasher);
    Some(hasher.finish())
}

pub(crate) fn banner_details_shown(state: &State, band: Band, shown: u64) -> bool {
    message(state, band) == Some(shown)
}

pub(crate) fn follow_details(state: &mut State) -> bool {
    let Some(layer @ Layer::BannerDetails(band, shown)) = state.window.layer() else {
        return false;
    };
    let moved_on = message(state, band) != Some(shown);
    if moved_on {
        state.window.leave_layer(layer);
    }
    moved_on
}

fn banner_details(state: &State, band: Band, shown: u64, t: &Tokens, layers: &mut Vec<El>) {
    if message(state, band) != Some(shown) {
        return;
    }
    let banner = match band {
        Band::HomeMove => crate::settings::machines::said(state),
        Band::UpdateRun => crate::update_run::said(state),
        Band::OutpostUpdates => crate::outpost_updates::said(state),
        Band::SharedCodex => crate::harness::codex::said(state),
        Band::Warnings => crate::warnings::said(state),
        Band::Connection => crate::connection::said(state),
    };
    if let Some(banner) = banner {
        banner.build_details(
            t,
            |state: &mut State, tx: &mut Tx| close_details(state, tx),
            layers,
        );
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Palette {
    Search,
    Files,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Holder {
    pub desktop: String,
    pub pane: String,
}

#[derive(Clone, Debug)]
pub struct Notice {
    pub text: String,
    profile: Option<String>,
    until: f64,
    seconds: f64,
    held: bool,
    went_well: bool,
    offer: Option<Offer>,
}

impl Notice {
    pub(crate) fn is_for_other_profile(&self, profile: &str) -> bool {
        self.profile.as_deref().is_some_and(|p| p != profile)
    }
}

#[derive(Clone, Debug)]
struct Offer {
    label: &'static str,
    action: Action,
    done: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct Leader {
    pub(crate) chord: Chord,
    pub(crate) sequences: Vec<(Action, Chord)>,
    pub(crate) until: f64,
}

pub(crate) fn escape_drawers(state: &mut State, tx: &mut Tx) -> bool {
    if crate::garden::mode(state) == crate::garden::Mode::Full {
        crate::garden::close(state, tx);
        return true;
    }
    match state.window.newest_drawer() {
        Some(Drawer::Garden) => crate::garden::close(state, tx),
        Some(Drawer::Automations) => crate::automations::close(state, tx),
        None => return false,
    }
    true
}

impl Window {
    pub(crate) fn reset_ephemeral(&mut self) {
        self.ephemeral = WindowEphemeral::default();
        self.copied.clear();
        self.desk.reset_ephemeral();
        self.settings.route_picker = None;
        self.profile.garden.clear_overlays();
        self.artifacts.clear_ephemeral();
        self.machines = Default::default();
        self.profile.machines = Default::default();
        self.profile_switcher = Default::default();
    }

    pub(crate) fn leave_profile_overlays(&mut self) {
        self.leave_overlay(crate::focus::Overlay::GardenBedForm);
        self.leave_overlay(crate::focus::Overlay::GardenBedPicker);
        self.leave_overlay(crate::focus::Overlay::GardenStateMenu);
        self.leave_overlay(crate::focus::Overlay::GardenCancelWait);
        self.leave_overlay(crate::focus::Overlay::MachinesCard);
        self.leave_overlay(crate::focus::Overlay::Callout);
    }

    pub(crate) fn go_home(&mut self) {
        self.close_overview();
        self.view = View::Home;
        self.leave_for_home(false);
    }

    pub(crate) fn go_home_following(&mut self) {
        self.view = View::Home;
        self.leave_for_home(true);
    }

    pub(crate) fn leave_for_home(&mut self, following: bool) {
        crate::desktop::arrange::end(self);
        self.desk.header_pop = Default::default();
        self.ephemeral
            .focus
            .leave_overlay(crate::focus::Overlay::HeaderPop);
        self.ephemeral
            .focus
            .leave_overlay(crate::focus::Overlay::HeaderPopInSheet);
        self.follow_next_turn = following;
        self.desk.awaited = None;
    }

    pub(crate) fn close_overview(&mut self) -> bool {
        let open = self.leave_layer(Layer::Overview);
        if open {
            self.overview = None;
        }
        open
    }

    pub(crate) fn show_desktop(&mut self, tx: &mut Tx) {
        if self.close_overview() {
            tx.blur();
        }
        if self.view != View::Desktop {
            tx.instant();
        }
        self.view = View::Desktop;
    }

    pub(crate) fn tiles_in_front(&self) -> bool {
        self.tile.is_some() || (self.view == View::Desktop && self.layer().is_none())
    }

    pub(crate) fn typing_terminal(&self, facts: &Facts) -> Option<String> {
        let pane = self
            .tiles_in_front()
            .then(|| self.agent_with_keyboard(facts))??;
        crate::desktop::kept_terminal(facts, pane).map(str::to_owned)
    }

    pub(crate) fn acting<'f>(&self, facts: &'f Facts) -> Option<(&'f Desktop, String)> {
        if let Some(tile) = &self.tile {
            let desktop = facts.desktops.iter().find(|d| d.id == tile.desktop)?;
            return Some((desktop, tile.leaf.clone()));
        }
        if let Some(tile) = self.acting_for() {
            let desktop = facts.desktops.iter().find(|d| d.id == tile.desktop)?;
            return Some((desktop, tile.pane.clone()));
        }
        let desktop = facts.current_desktop()?;
        let leaf = self.desk.acting_leaf(desktop);
        (!leaf.is_empty()).then_some((desktop, leaf))
    }

    pub(crate) fn on_screen(&self, facts: &Facts) -> Option<attn_protocol::SessionID> {
        if self.view != View::Desktop && self.acting_for().is_none() {
            return None;
        }
        let (desktop, leaf) = self.acting(facts)?;
        desktop
            .panes
            .iter()
            .find(|p| p.pane_id == leaf)
            .filter(|p| !p.session_id.is_empty())
            .map(|p| attn_protocol::SessionID::new(&p.session_id))
    }

    pub(crate) fn acting_override(&self) -> Option<&Holder> {
        self.ephemeral.acting_override.as_ref()
    }

    pub(crate) fn acting_for(&self) -> Option<&Holder> {
        let palette = (self.layer() == Some(Layer::Palette(Palette::Search)))
            .then_some(self.search.tile.as_ref())
            .flatten();
        self.ephemeral.acting_override.as_ref().or(palette)
    }

    pub(crate) fn shows(&self, drawer: Drawer) -> bool {
        self.drawers.contains(&drawer)
    }

    pub(crate) fn drawer_has_keyboard(&self, tx: &Tx) -> bool {
        self.drawers.iter().any(|drawer| match drawer {
            Drawer::Garden => crate::garden::has_keyboard(tx),
            Drawer::Automations => tx.focus_within(crate::automations::DRAWER),
        })
    }

    pub(crate) fn newest_drawer(&self) -> Option<Drawer> {
        self.drawers.last().copied()
    }

    pub(crate) fn open_drawer(&mut self, drawer: Drawer) {
        if !self.shows(drawer) {
            self.drawers.push(drawer);
        }
    }

    pub(crate) fn close_drawer(&mut self, drawer: Drawer) {
        self.drawers.retain(|d| *d != drawer);
    }

    pub(crate) fn notify(&mut self, text: String, tx: &mut Tx) {
        self.show_notice(text, None, None, NOTICE_SECONDS, tx);
    }

    pub(crate) fn end_notice(&mut self, saying: &str) {
        let shown = self.ephemeral.notice.as_ref();
        if shown.is_some_and(|notice| notice.text.starts_with(saying)) {
            self.ephemeral.notice = None;
        }
    }

    /// A notice about `profile`, cleared when the window moves to another profile.
    pub(crate) fn notify_for_profile(&mut self, profile: String, text: String, tx: &mut Tx) {
        self.show_notice(text, Some(profile), None, NOTICE_SECONDS, tx);
    }

    /// A notice about `profile` that says how something the person started there ended.
    pub(crate) fn notify_ended(
        &mut self,
        profile: String,
        text: String,
        went_well: bool,
        tx: &mut Tx,
    ) {
        self.notify_for_profile(profile, text, tx);
        if let Some(notice) = &mut self.ephemeral.notice {
            notice.went_well = went_well;
        }
    }

    pub(crate) fn notify_offering(
        &mut self,
        text: String,
        label: &'static str,
        action: Action,
        tx: &mut Tx,
    ) {
        self.notify_offering_for(text, label, action, NOTICE_SECONDS, tx);
    }

    pub(crate) fn notify_offering_for(
        &mut self,
        text: String,
        label: &'static str,
        action: Action,
        seconds: f64,
        tx: &mut Tx,
    ) {
        let offer = Offer {
            label,
            action,
            done: false,
        };
        self.show_notice(text, None, Some(offer), seconds, tx);
    }

    fn show_notice(
        &mut self,
        text: String,
        profile: Option<String>,
        offer: Option<Offer>,
        seconds: f64,
        tx: &mut Tx,
    ) {
        let until = tx.clock() + seconds;
        self.ephemeral.notice = Some(Notice {
            text,
            profile,
            until,
            seconds,
            held: false,
            went_well: false,
            offer,
        });
        tx.wake_at(until);
    }

    pub(crate) fn follow(&mut self, facts: &Facts) {
        if self
            .ephemeral
            .notice
            .as_ref()
            .is_some_and(|n| n.is_for_other_profile(&facts.profiles.selected))
        {
            self.ephemeral.notice = None;
        }
        let was = self.desk.shown_desktop().map(str::to_owned);
        self.desk.follow(facts);
        if self.tile.is_some() {
            return;
        }
        let Some(desktop) = facts.current_desktop() else {
            self.keyboard = None;
            return;
        };
        if let Some(session) = self.desk.split.clone()
            && let Some((on, pane)) = facts.desktops.iter().find_map(|d| {
                let pane = d.panes.iter().find(|p| p.session_id == session)?;
                Some((d.id.clone(), pane.pane_id.clone()))
            })
        {
            self.desk.split = None;
            if on == desktop.id {
                self.desk.pick(&on, &pane);
                self.keyboard = Some(Holder { desktop: on, pane });
                return;
            }
        }
        let holds = |desktop: &attn_client::Desktop, pane: &str| {
            desktop.panes.iter().any(|p| p.pane_id == pane)
                || desktop
                    .leaves()
                    .iter()
                    .any(|leaf| leaf.id == pane && leaf.tile().is_some())
        };
        let kept = self.keyboard.as_ref().is_some_and(|holder| {
            let on = if holder.desktop == desktop.id {
                Some(desktop)
            } else if was.as_deref() == Some(desktop.id.as_str()) {
                facts.desktops.iter().find(|d| d.id == holder.desktop)
            } else {
                None
            };
            on.is_some_and(|d| holds(d, &holder.pane))
        });
        if kept {
            return;
        }
        self.keyboard = holds(desktop, &desktop.active_pane_id).then(|| Holder {
            desktop: desktop.id.clone(),
            pane: desktop.active_pane_id.clone(),
        });
    }

    pub(crate) fn keyboard_ahead(&self, facts: &Facts) -> bool {
        self.tile.is_none()
            && self
                .keyboard
                .as_ref()
                .is_some_and(|h| facts.current_desktop().is_some_and(|d| d.id != h.desktop))
    }

    pub(crate) fn ahead_terminal(&self, facts: &Facts) -> Option<String> {
        self.keyboard_ahead(facts)
            .then(|| self.keyboard_terminal(facts))
            .flatten()
    }

    pub(crate) fn keyboard_terminal(&self, facts: &Facts) -> Option<String> {
        crate::desktop::started_terminal(facts, self.agent_with_keyboard(facts)?).map(str::to_owned)
    }

    /// The pane with the keyboard while it shows its agent, and not one of the agent's asks.
    fn agent_with_keyboard<'f>(&self, facts: &'f Facts) -> Option<&'f attn_client::Pane> {
        (self.keyboard_pane(facts)).filter(|pane| !self.asks.stands_over(&pane.session_id))
    }

    pub(crate) fn keyboard_pane<'f>(&self, facts: &'f Facts) -> Option<&'f attn_client::Pane> {
        let holder = self.keyboard.as_ref()?;
        let desktop = facts.desktops.iter().find(|d| d.id == holder.desktop)?;
        desktop.panes.iter().find(|p| p.pane_id == holder.pane)
    }
}

pub(crate) fn expire(state: &mut State, _: f64, tx: &mut Tx) -> bool {
    let switched = crate::desktop::expire(state, tx);
    let copied = state.window.copied.expire(tx);
    let now = tx.clock();
    let window = &mut state.window;
    let notice = window
        .ephemeral
        .notice
        .take_if(|n| !n.held && now >= n.until)
        .is_some();
    let leader = window
        .ephemeral
        .leader
        .take_if(|l| now >= l.until)
        .is_some();
    let vim = window
        .ephemeral
        .vim_prefix
        .take_if(|p| now >= p.until)
        .is_some();
    let label = window
        .desk
        .width_label
        .take_if(|l| now >= l.until)
        .is_some();
    let sidebar_label = window
        .width
        .label_until
        .take_if(|until| now >= *until)
        .is_some();
    if leader {
        crate::browser::sync_focus(state, tx);
    }
    switched || copied || notice || leader || vim || label || sidebar_label
}

pub(crate) fn view(state: &State, cx: &mut Cx<State>) -> El {
    cx.controls_preserve_focus_on_press();
    cx.labelled_buttons_keep_text();
    cx.no_focus_rescue();
    crate::told_whether_read_aloud(state, cx);
    let t = crate::colors(&state.facts.settings, cx.system_dark()).ui;
    (state.scripts).draw_in(&crate::color_scheme(&state.facts.settings));
    (state.scripts).show_card(crate::desktop::header_pop::Marked::of(state).on_module_rows());
    cx.caption_color(t.text_secondary);
    cx.zoom(crate::settings::text_scale(&state.facts.settings));
    let connection = &state.facts.connection;
    let desk = connection::shows_desk(&state.facts);
    let body = match connection {
        Connection::Connected | Connection::Reconnecting { .. } => {
            shell(state, &t, (cx.env().scale, cx.is_reduced_motion()))
        }
        Connection::HomeUnreachable(_) if desk => {
            shell(state, &t, (cx.env().scale, cx.is_reduced_motion()))
        }
        Connection::Connecting => centered(&t, connection::connecting(&t)),
        Connection::Refused(Refusal::MigrationFailed(marker)) => {
            centered(&t, crate::migration_failure::screen(state, marker, &t))
        }
        Connection::Refused(refusal) => centered(&t, connection::refused(&t, refusal)),
        Connection::HomeUnreachable(away) => centered(
            &t,
            connection::home_unreachable(
                &t,
                away,
                crate::update_run::current(state),
                state
                    .window
                    .ephemeral
                    .notice
                    .as_ref()
                    .map(|n| n.text.as_str()),
                crate::settings::machines::undoable_move(state),
                crate::settings::machines::rollback_failure(state),
            ),
        ),
    };
    let banner = connection::banner(state, &t, cx);
    let bands = desk;
    let warnings = bands
        .then(|| crate::warnings::banner(state, &t, cx))
        .flatten();
    let update_run = bands
        .then(|| crate::update_run::banner(state, &t, cx))
        .flatten();
    let home_move = bands
        .then(|| crate::settings::machines::banner(state, &t, cx))
        .flatten();
    let outpost_updates = bands
        .then(|| crate::outpost_updates::banner(state, &t, cx))
        .flatten();
    let shared_codex = bands
        .then(|| crate::harness::codex::banner(state, &t, cx))
        .flatten();
    let root = col()
        .key("window")
        .w_full()
        .h_full()
        .fill(t.bg_app)
        .on_window_focus(window_focused)
        .on_focus_within_change(|state: &mut State, focused, tx: &mut Tx| {
            state.window.control_focused = focused;
            crate::browser::sync_focus(state, tx);
        })
        .on_paste_content(crate::keys::on_paste)
        .child(title_bar(state, cx, &t))
        .children(
            [
                banner,
                home_move,
                warnings,
                outpost_updates,
                update_run,
                shared_codex,
            ]
            .into_iter()
            .flatten(),
        )
        .children(
            bands
                .then(|| crate::desktop::header_pop::words_anchor(state))
                .flatten(),
        )
        .child(body.min_h(WORK_AREA_FLOOR));
    if !bands {
        return root;
    }
    crate::markdown::with_image_preview(root, layers(state, cx, &t), state, cx, &t)
        .children(
            crate::hints::words_layers(state, &t)
                .into_iter()
                .map(|layer| layer.modal_exempt(true)),
        )
        .children(crate::sidebar::snooze::view(state, cx, &t))
        .children(crate::markdown::annotating::layers(state, cx, &t))
        .children(crate::markdown::sending::layers(state, cx, &t))
        .children(crate::notebook::refine_menus(state, &t))
        .children(
            crate::callouts::layers(state, cx, &t)
                .into_iter()
                .map(|layer| layer.modal_exempt(true)),
        )
        .children(crate::references::copied_layers(
            state,
            cx.is_reduced_motion(),
            &t,
        ))
        .children(crate::context_menu::layers(state, &t))
}

/// The least height the bands leave the work under them: a tile's header, 41, and four
/// terminal rows of 21 at 14 points, an agent's composer box and the line above it. The bands
/// never reach it closed: their worst real case at the smallest window leaves 237.
const WORK_AREA_FLOOR: f32 = 125.0;

fn title_bar(state: &State, cx: &Cx<State>, t: &Tokens) -> El {
    crate::sidebar::crowding::settle(state, cx);
    let controls = cx.chrome_insets();
    let gap = TITLE_BAR_GAP_PAST_CONTROLS / crate::settings::text_scale(&state.facts.settings);
    let past_controls = |taken: f32| (taken > 0.0).then_some(taken + gap);
    let edges = [controls.leading, controls.trailing].map(past_controls);
    let trailing = edges[1].unwrap_or(attn_ui::blocks::WindowBar::inset());
    loop {
        let (bar, middle) = title_bar_now(state, edges, t);
        if !crate::sidebar::crowding::built(state, cx, middle, trailing) {
            return bar;
        }
    }
}

/// The title bar with what it gives up now, between the `leading` and `trailing` edges that the
/// window's own controls leave it.
fn title_bar_now(
    state: &State,
    [leading, trailing]: [Option<f32>; 2],
    t: &Tokens,
) -> (El, crate::sidebar::crowding::Middle) {
    let connected = connection::shows_desktops(&state.facts.connection);
    let start = leading.unwrap_or(attn_ui::blocks::WindowBar::inset());
    let beside_sidebar =
        !state.window.sidebar_hidden && !crate::desktop::shows_an_agent_alone(state);
    let left = attn_ui::blocks::Inline::joined()
        .key(TITLE_BAR_LEFT)
        .min_w(if beside_sidebar {
            (crate::sidebar::width::of(state) - start).max(0.0)
        } else {
            0.0
        })
        .children(
            connected
                .then(|| crate::title_bar::title_tools(state, t))
                .into_iter()
                .flatten(),
        );
    let (middle, own_middle) = if connected {
        match crate::module::title_middle(state, t) {
            Some(middle) => (middle, crate::sidebar::crowding::Middle::default()),
            None => crate::sidebar::title_middle(state, crate::module::shelf(state, t), t),
        }
    } else {
        (row(), crate::sidebar::crowding::Middle::default())
    };
    let middle = row()
        .key(crate::sidebar::crowding::MIDDLE)
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .items_center()
        .child(middle)
        .child(crate::sidebar::crowding::settling(state));
    let right = attn_ui::blocks::Inline::joined()
        .key(crate::sidebar::crowding::RIGHT)
        .children(
            connected
                .then(|| crate::title_bar::title_panels(state, t))
                .into_iter()
                .flatten(),
        )
        .children(connected.then(|| attn_ui::blocks::WindowBar::rule(t)))
        .children(instance_marker(state, t))
        .children(connected.then(|| crate::profile_switcher::pill(state, t)));
    let parts = [left, middle, right];
    let covered = connected && crate::visibility::title_bar_covered(state);
    let bar = if crate::desktop::shows_islands(state) {
        attn_ui::blocks::WindowBar::unruled(leading, trailing, t)
    } else {
        attn_ui::blocks::WindowBar::across(leading, trailing, t)
    };
    let bar = bar
        .key(crate::sidebar::crowding::BAR)
        .role("banner")
        .label("Title bar")
        .window_drag()
        .on_layout_tx(|state: &mut State, [_, _, w, _], tx: &mut Tx| {
            if state.window.desk.window_w == Some(w) {
                tx.live_only();
                return;
            }
            state.window.desk.window_w = Some(w);
        })
        .children(parts.into_iter().map(|part| {
            if covered {
                part.layer_opacity(COVERED_OPACITY)
            } else {
                part
            }
        }));
    (bar, own_middle)
}

const COVERED_OPACITY: f32 = 0.45;

fn instance_marker(state: &State, t: &Tokens) -> Option<El> {
    let name = state.instance.as_str();
    (name != "default" && !name.is_empty()).then(|| {
        attn_ui::system::words(name.to_owned(), attn_ui::system::Type::Mono, t.warning)
            .key("titlebar.instance")
            .role("note")
            .label(name.to_owned())
            .description(format!("Instance: {name}"))
            .single_line()
            .truncate()
            .max_w(INSTANCE_MARKER_MAX_W)
    })
}

/// The widest an instance's name stands before it truncates: about thirteen characters of
/// `Mono`, so a long name never pushes the title bar's tools aside.
const INSTANCE_MARKER_MAX_W: f32 = 96.0;

pub(crate) fn title_bar_slot(key: &str, control: El) -> El {
    col()
        .key(key)
        .h(TITLE_BAR_HEIGHT)
        .justify_center()
        .child(control)
}

pub(crate) fn under_title_bar(key: &str, panel: El, t: &Tokens) -> El {
    attn_ui::blocks::Surface::under_bar(panel, t).key(key).pin(
        Some(0.0),
        Some(TITLE_BAR_HEIGHT),
        Some(0.0),
        Some(0.0),
    )
}

fn centered(t: &Tokens, content: El) -> El {
    col()
        .w_full()
        .grow(1.0)
        .center()
        .fill(t.bg_app)
        .child(content)
}

fn shell(state: &State, t: &Tokens, (scale, reduced): (f32, bool)) -> El {
    row()
        .key("regions")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .on_layout_tx(|state: &mut State, [_, _, w, _], tx: &mut Tx| {
            if state.window.width.window == w {
                tx.live_only();
                return;
            }
            state.window.width.window = w;
            state.notebook.window_w = w;
            state.notebook.revision += 1;
        })
        .children(crate::module::sidebar(state, t).or_else(|| crate::sidebar::view(state, t)))
        .children(main_area(state, t, (scale, reduced)))
}

fn main_area(state: &State, t: &Tokens, (scale, reduced): (f32, bool)) -> Vec<El> {
    if crate::crew::is_open(state) {
        return vec![crate::crew::page(state, t)];
    }
    let shown = match state.window.view {
        View::Home => row()
            .key("home.area")
            .grow(1.0)
            .min_w(0.0)
            .h_full()
            .child(crate::home::view(state, t)),
        View::Desktop => crate::desktop::area(state, t, scale, reduced),
    };
    let main = shown
        .on_layout_tx(|state: &mut State, [_, _, w, h], tx: &mut Tx| {
            if state.window.main_size == (w, h) {
                tx.live_only();
                return;
            }
            state.window.main_size = (w, h);
        })
        .children(crate::desktop::overview(state, t));
    std::iter::once(main).chain(dock(state, t)).collect()
}

fn dock(state: &State, t: &Tokens) -> Vec<El> {
    let mut right = 0.0;
    docked(state)
        .map(|(drawer, width)| {
            let content = match drawer {
                Drawer::Garden => crate::garden::panel(state, t),
                Drawer::Automations => crate::automations::drawer(state, t),
            };
            let at = right;
            right += width;
            drawn_as_dock_panel(content, t)
                .pin(None, Some(0.0), Some(at), Some(0.0))
                .w(width)
        })
        .collect()
}

fn docked(state: &State) -> impl Iterator<Item = (Drawer, f32)> + '_ {
    let window = &state.window;
    window
        .drawers
        .iter()
        .copied()
        .filter(|&d| {
            !(d == Drawer::Garden && crate::garden::mode(state) == crate::garden::Mode::Full)
        })
        .map(|d| (d, d.width(window.width.window)))
}

pub(crate) fn dock_width(state: &State) -> f32 {
    docked(state).map(|(_, width)| width).sum()
}

fn drawn_as_dock_panel(content: El, t: &Tokens) -> El {
    content
        .fill(t.bg_panel)
        .gradient(t.highlight.alpha(0.03), t.highlight.alpha(0.01))
        .border_sides([0.0, 0.0, 0.0, 1.0], t.border)
        .box_shadow(rune::Shadow {
            x: -24.0,
            blur: 60.0,
            color: t.shadow.alpha(0.4),
            ..rune::Shadow::default()
        })
}

impl Window {
    pub(crate) fn hold_keyboard(&mut self, desktop: &str, pane: &str) {
        self.keyboard = Some(Holder {
            desktop: desktop.into(),
            pane: pane.into(),
        });
        self.queue_cursor = None;
    }
}

pub(crate) fn with_acting_tile<R>(
    state: &mut State,
    holder: Holder,
    f: impl FnOnce(&mut State) -> R,
) -> R {
    let previous = state.window.ephemeral.acting_override.replace(holder);
    let result = f(state);
    state.window.ephemeral.acting_override = previous;
    result
}

pub(crate) fn chrome_overlays(state: &State, t: &Tokens) -> Vec<El> {
    let window = &state.window;
    let mut layers = Vec::new();
    if let Some(leader) = &window.ephemeral.leader {
        layers.push(floating_status(
            "leader",
            format!(
                "{} then…",
                state.keymap.label(crate::Binding::Chord(leader.chord))
            ),
            t,
        ));
    }
    if let Some(notice) = &window.ephemeral.notice {
        let foot = match crate::asks::tile::on_screen(state) {
            Some(_) => Foot::Centre,
            None => Foot::End,
        };
        layers.push(match &notice.offer {
            None => told(notice, foot, t),
            Some(offer) => offering(notice, offer, foot, t),
        });
    }
    layers
}

fn layers(state: &State, cx: &Cx<State>, t: &Tokens) -> Vec<El> {
    let mut layers = over_tiles(state, cx, t);
    layers
        .extend(crate::desktop::arrange::hint_bar(state, t).map(|layer| layer.modal_exempt(true)));
    layers.extend(chrome_overlays(state, t));
    layers
}

fn over_tiles(state: &State, cx: &Cx<State>, t: &Tokens) -> Vec<El> {
    let scale = cx.env().scale;
    let window = &state.window;
    let mut layers: Vec<El> = crate::garden::frame_layer(state, t).into_iter().collect();
    let filling = crate::module::fill::layer(state, cx, t);
    let (over_tiles, over_asks) = match window.layer() {
        Some(Layer::Asks) => (None, filling),
        _ => (filling, None),
    };
    layers.extend(over_tiles);
    match window.layer() {
        Some(Layer::Palette(Palette::Search)) => layers.push(crate::palette::view(state, t)),
        Some(Layer::Palette(Palette::Files)) => layers.push(crate::opener::view(state, t)),
        Some(Layer::NewSession) => layers.extend(crate::picker::dialog(state, t)),
        Some(Layer::Ledger) => {
            layers.push(crate::ledger::view(state, t));
            layers.extend(crate::ledger::row_menu(state, t));
        }
        Some(Layer::Notifications) => layers.push(crate::notifications::panel(state, t)),
        Some(Layer::CloseDesktop) => layers.extend(crate::desktop::close_confirmation(state, t)),
        Some(Layer::RemoveBot) => {
            layers.extend(crate::sidebar::bots::remove_confirmation(state, t))
        }
        Some(Layer::Settings) => crate::settings::dialog(state, t, scale, &mut layers),
        Some(Layer::Shortcuts) => shortcuts(state, t, &mut layers),
        Some(Layer::ShortcutEditor) => crate::shortcut_editor::view(state, t, &mut layers),
        Some(Layer::ProfileSwitcher) => layers.extend(crate::profile_switcher::view(state, t)),
        Some(Layer::WhatsNew) => crate::whats_new::dialog(state, t, &mut layers),
        Some(Layer::DiagnosticReport) => crate::diagnostic_report::dialog(state, t, &mut layers),
        Some(Layer::Notebook) => layers.push(crate::notebook::fullscreen(state, t)),
        Some(Layer::Crew) => crate::crew::overlays(state, t, scale, &mut layers),
        Some(Layer::SharedCodex) => crate::harness::codex::confirm(state, t, &mut layers),
        Some(Layer::Asks) => {
            layers.push(crate::asks::sheet(state, t, scale));
            layers.extend(over_asks);
        }
        Some(Layer::BannerDetails(band, shown)) => {
            banner_details(state, band, shown, t, &mut layers)
        }
        None => crate::settings::route_overlay(state, t, scale, &mut layers),
        Some(Layer::Overview | Layer::Arrange) => {}
    }
    crate::garden::overlay(state, t, &mut layers);
    crate::machines::overlay(state, t, &mut layers);
    layers.extend(crate::home::pull_requests::merge_confirmation(state, t));
    layers.extend(crate::module::confirmation(state, t));
    layers.extend(crate::notebook::boards::delete_confirmation(state, t));
    crate::notebook::root_picker_overlay(state, t, &mut layers);
    crate::automations::form::overlay(state, t, &mut layers);
    layers.extend(crate::desktop::width_control_layer(state, t));
    layers.extend(crate::desktop::peek(state, t));
    if !crate::desktop::header_pop::is_in_sheet(state) {
        layers.extend(crate::desktop::header_popover(state, t));
    }
    layers.extend(crate::sidebar::bar_peek::view(state, t));
    layers.extend(crate::module::popovers(state, t));
    layers.extend(crate::machines::card(state, t));
    layers.extend(crate::harness_menu::view(state, cx, t));
    layers.extend(crate::sidebar::session_menu::view(state, t));
    layers.extend(crate::sidebar::crew::menu_view(state, t));
    crate::chief::setup::overlay(state, t, &mut layers);
    layers.extend(crate::sidebar::rename::view(state, cx, t));
    crate::context_cap::view(state, t, &mut layers);
    layers.extend(crate::desktop::width_label(state, t));
    layers.extend(crate::desktop::drag_overlay(state, t));
    crate::chat::overlays(state, t, &mut layers);
    crate::sender_pairing::view(state, t, &mut layers);
    layers
}

pub(crate) fn app_focused(state: &mut State, focused: bool, _: &mut Tx) {
    state.shared.set_main_focus(focused);
}

fn window_focused(state: &mut State, focused: bool, tx: &mut Tx) {
    crate::terminal::window_focused(state, focused, tx);
    if focused {
        crate::browser::window_focused(state);
    }
    state.scripts.window_focused(focused);
    if !focused {
        crate::desktop::arrange::end(&mut state.window);
    }
}

pub(crate) fn uncover_tiles(state: &mut State, tx: &mut Tx) {
    if crate::asks::is_open(state) {
        crate::asks::close(state, tx);
    }
    if crate::crew::is_open(state) {
        crate::crew::close(state, tx);
    }
    if crate::garden::mode(state) == crate::garden::Mode::Full {
        crate::garden::close(state, tx);
    }
    if state.notebook.fullscreen.is_some() {
        crate::notebook::close_fullscreen(state, tx);
    }
    if crate::settings::is_open(state) {
        crate::settings::close(state, tx);
    }
}

fn close_layer(state: &mut State, tx: &mut Tx) {
    if let Some(layer) = state.window.layer() {
        crate::focus::close_layer(state, layer, tx);
    }
}

pub(crate) fn show_desktop(state: &mut State, tx: &mut Tx) {
    state.window.show_desktop(tx);
    if state.window.layer().is_none() {
        crate::callouts::on_layers_cleared(state, tx);
    }
    crate::picker::follow(state, tx);
    crate::focus::sync_tile_keyboard(state, tx);
    state.tick(tx);
}

fn shortcuts(state: &State, t: &Tokens, layers: &mut Vec<El>) {
    let [left, right] = crate::cheat_sheet::columns(&state.keymap, &state.facts, t);
    let right = right
        .into_iter()
        .chain(crate::cheat_sheet::modules(&state.keymap, &state.facts, t))
        .collect();
    Dialog::new("shortcuts", "Keyboard Shortcuts")
        .size(DialogSize::Sheet)
        .body_key("shortcuts.list")
        .aside(
            attn_ui::system::Button::new("Edit shortcuts")
                .size(Size::Compact)
                .on_press(crate::shortcut_editor::open)
                .build(t)
                .key("shortcuts.edit"),
        )
        .on_close_tx(close_layer)
        .push(
            Columns::new("shortcuts.columns")
                .column(left)
                .column(right)
                .build(),
        )
        .build(t, layers);
}

fn told(notice: &Notice, foot: Foot, t: &Tokens) -> El {
    let said = words(notice.text.clone(), Type::Body, t.text_primary)
        .key("notice.text")
        .role("status")
        .label(notice.text.clone())
        .wrap()
        .grow(1.0)
        .min_w(0.0);
    at_foot(
        "notice",
        toast_card(
            match notice.went_well {
                true => toast_glyph("✓", t.text_secondary, t),
                false => toast_glyph("!", t.error, t),
            },
            said,
            t,
        ),
        foot,
    )
    .modal_exempt(true)
}

fn offering(notice: &Notice, offer: &Offer, foot: Foot, t: &Tokens) -> El {
    let said = if offer.done { "✓ Done" } else { offer.label };
    let face = notice.text.clone();
    let (ink, said_ink) = (
        t.text_primary,
        if offer.done { t.text_muted } else { t.brand },
    );
    let button = Button::new(format!("{} {said}", notice.text))
        .variant(ButtonVariant::Ghost)
        .disabled(offer.done)
        .on_press(|state: &mut State, tx: &mut Tx| take_offer(state, tx))
        .label_with(move |_, _| {
            Inline::joined()
                .w_full()
                .child(words(face, Type::Body, ink).grow(1.0).min_w(0.0))
                .child(words(said, Type::Small, said_ink))
        })
        .build(attn_ui::kit(t))
        .key("notice.offer")
        .grow(1.0)
        .min_w(0.0);
    at_foot(
        "notice",
        toast_card(toast_glyph("✓", t.text_secondary, t), button, t).on_hover_change(
            |state: &mut State, inside, tx: &mut Tx| hold_notice(state, inside, tx),
        ),
        foot,
    )
    .modal_exempt(true)
}

fn toast_glyph(glyph: &str, ink: rune::Color, t: &Tokens) -> El {
    attn_ui::system::chip_edge(words(glyph.to_owned(), Type::Tag, ink), t).a11y_hidden()
}

fn toast_card(glyph: El, body: El, t: &Tokens) -> El {
    Frame::panel(t)
        .draw_holding(Inline::joined().w_full().child(glyph).child(body))
        .key(NOTICE_CARD)
        .w(TOAST_W)
}

const TOAST_W: f32 = 360.0;

pub(crate) const NOTICE_CARD: &str = "notice.card";

fn hold_notice(state: &mut State, inside: bool, tx: &mut Tx) {
    let Some(notice) = &mut state.window.ephemeral.notice else {
        return;
    };
    notice.held = inside;
    if !inside {
        notice.until = tx.clock() + notice.seconds;
        tx.wake_at(notice.until);
    }
}

fn take_offer(state: &mut State, tx: &mut Tx) {
    let Some(offer) = state
        .window
        .ephemeral
        .notice
        .as_mut()
        .and_then(|n| n.offer.as_mut())
    else {
        return;
    };
    if offer.done {
        return;
    }
    offer.done = true;
    let action = offer.action.clone();
    crate::dispatch::dispatch(state, action, tx);
}

fn floating_status(key: &str, message: String, t: &Tokens) -> El {
    let status = words(message.clone(), Type::Body, t.text_primary)
        .key(format!("{key}.text"))
        .role("status")
        .label(message);
    at_foot(key, Frame::panel(t).draw_holding(status), Foot::Centre).modal_exempt(true)
}
