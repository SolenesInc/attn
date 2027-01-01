#![recursion_limit = "256"]

mod accounts;
mod action;
pub mod acts;
pub mod annotations;
mod app_actions;
mod app_store;
mod artifact;
mod asks;
mod attndoc;
pub mod audio;
pub mod automation;
mod automations;
mod block_width;
pub mod browser;
mod build;
mod calendar;
mod callouts;
mod chat;
mod cheat_sheet;
mod chief;
mod closing;
mod cold;
mod connection;
mod context_cap;
mod context_menu;
pub mod crash_log;
mod crew;
pub mod daemon;
mod deep_link;
pub mod desktop;
mod diagnostic_report;
mod dispatch;
mod draft_keeping;
mod draft_local;
mod draft_sync;
mod durable;
mod editor;
mod file_openers;
mod files;
mod focus;
mod folders;
mod frame;
pub mod frame_recorder;
pub mod garden;
mod harness;
mod harness_menu;
pub mod headless;
mod held_shell;
mod hints;
mod home;
pub mod instance;
mod keymap;
mod keys;
pub mod launch;
mod launch_desktop;
mod launch_tile;
mod launcher;
mod ledger;
mod machine;
mod machines;
mod markdown;
mod migration_failure;
mod module;
#[cfg(target_os = "macos")]
pub mod network;
mod notebook;
mod notifications;
mod opener;
mod outpost;
mod outpost_updates;
mod palette;
mod picker;
mod places;
mod presence;
mod profile_switcher;
pub mod prompts;
pub mod quick_capture;
mod reads;
mod references;
mod requests;
mod review;
mod routing;
pub mod screen;
mod scripts;
mod scroll;
mod sender_pairing;
mod settings;
mod setup;
mod shell;
mod shortcut_editor;
pub mod sidebar;
mod surface;
pub(crate) mod sync_queue;
mod system_idle;
mod system_links;
#[cfg(target_os = "macos")]
pub mod tauri_settings;
mod terminal;
mod tile_agent;
mod tile_kinds;
mod title_bar;
mod update_run;
mod uploads;
mod vim;
mod visibility;
mod warnings;
pub mod whats_new;
pub mod window_host;

use std::sync::Arc;

pub use attn_client::WallClock;
use attn_client::{
    Commands, Facts, Link, LinkConfig, Pulse, ReplySink, Slices, Store, Subscription, TerminalSink,
    setting,
};
use parking_lot::Mutex;
use rune::{AppSpec, KeyPlatform, MenuItem, Shortcut, Titlebar, Tx};

pub use action::{Action, Category, Resize};
pub use app_store::{AppStore, DeliverIf};
pub use calendar::{HourCycle, use_hour_cycle};
pub use cold::LastProfile;
pub use deep_link::open_link;
pub use dispatch::dispatch;
pub use editor::{EditorLaunch, record_editor_launches, take_editor_launches};
pub use frame::{Folders, use_folders, use_prefs};
pub use home::pull_requests::Role as PullRequestRole;
pub use keymap::{
    Binding, CommandScope, KeyContext, Keymap, PageKey, ScopedCommand, SurfaceContext, Zoom,
    page_key,
};
pub use requests::reply_sink;
pub use review::places_built;
pub use scripts::FrameCost;
pub use shell::{Drawer, Holder, Layer, View, Window, WindowEphemeral};
pub use system_links::{record_system_links, take_system_links};
pub use terminal::{TerminalInbox, Terminals};

pub(crate) fn color_scheme(
    settings: &std::collections::BTreeMap<String, String>,
) -> std::rc::Rc<attn_ui::colors::ColorScheme> {
    thread_local! {
        static KEPT: std::cell::RefCell<Option<(String, String, std::rc::Rc<attn_ui::colors::ColorScheme>)>> =
            const { std::cell::RefCell::new(None) };
    }
    let setting = |key: &str| settings.get(key).map_or("", String::as_str);
    let (id, overrides) = (setting("color_scheme"), setting("color_overrides"));
    KEPT.with_borrow_mut(|kept| match kept {
        Some((kept_id, kept_overrides, scheme)) if kept_id == id && kept_overrides == overrides => {
            scheme.clone()
        }
        _ => {
            let scheme =
                std::rc::Rc::new(attn_ui::colors::scheme_for(Some(id)).with_overrides(overrides));
            *kept = Some((id.to_owned(), overrides.to_owned(), scheme.clone()));
            scheme
        }
    })
}

pub(crate) fn colors(
    settings: &std::collections::BTreeMap<String, String>,
    system_dark: bool,
) -> attn_ui::colors::Colors {
    let appearance = attn_ui::Appearance::from_setting(settings.get("theme").map(String::as_str));
    let mut colors = *color_scheme(settings).colors(appearance.is_dark(system_dark));
    colors.ui.document_blocks = block_width::chosen(settings);
    colors
}

pub type Update = Box<dyn FnOnce(&mut State, &mut Tx) + Send>;

pub type UpdateIf = Box<dyn FnOnce(&mut State, &mut Tx) -> bool + Send>;

#[derive(Default)]
pub struct State {
    pub shared: Arc<AppStore>,
    synced_domain_rev: u64,
    pub facts: Arc<Facts>,
    pub keymap: Arc<Keymap>,
    pub window: Window,
    pub terminals: Terminals,
    pub pictures: markdown::Pictures,
    pub logos: harness::logo::Logos,
    pub drafts: markdown::Drafts,
    pub readings: markdown::Readings,
    pub(crate) scripts: scripts::Scripts,
    pub opener: opener::Opener,
    pub notebook: notebook::Notebook,
    places: places::Places,
    leaving_docs: attndoc::leaving::LeavingDocs,
    pub(crate) browser: browser::Browsers,
    capture: Option<Arc<dyn quick_capture::Window>>,
    capture_shortcut: quick_capture::shortcut::Global,
    daemon: Commands,
    requests: requests::Requests,
    wall: WallClock,
    age_wake: Option<AgeWake>,
    menus: Option<Menus>,
    instance: String,
    frame_cost: scripts::FrameCost,
    pub(crate) audio: audio::Audio,
    modules: module::Feed,
    module_pastes: module::Pastes,
    awaited_action: Option<module::AwaitedAction>,
    module_starts: module::Refusals,
    module_confirm: Option<module::commands::Confirming>,
}

pub type Menus = Arc<dyn Fn(&Keymap) + Send + Sync>;

impl State {
    fn native() -> State {
        let mut state = State::default();
        state.audio.set_player(audio::native_player());
        state
    }

    pub fn use_sound_player(&mut self, player: Arc<dyn audio::SoundPlayer>) {
        self.audio.set_player(player);
    }

    pub fn use_system_probe(&mut self, system: attn_client::SystemProbe) {
        self.audio.set_system_probe(system);
    }

    pub fn log_input_to(&mut self, debug_dir: &std::path::Path) {
        self.shared.set_debug_dir(debug_dir.to_path_buf());
        self.terminals.latency.log_to(debug_dir);
        self.terminals.trace.lock().log_to(debug_dir);
    }

    pub fn cache_logos_in(&mut self, dir: std::path::PathBuf) {
        self.shared.set_logo_cache_dir(dir);
    }

    pub fn copy_drafts_in(&mut self, data_dir: &std::path::Path) {
        self.shared.set_draft_copies(draft_local::root(data_dir));
    }

    pub fn measure_frames(&mut self, cost: scripts::FrameCost) {
        self.shared.set_frame_cost(cost.clone());
        self.frame_cost = cost;
    }

    pub fn module_screens_placing(&self) -> bool {
        self.scripts.placing()
    }

    pub(crate) fn attach_shared(&mut self, shared: Arc<AppStore>) {
        if let Some(dir) = self.shared.logo_cache_dir()
            && shared.logo_cache_dir().is_none()
        {
            shared.set_logo_cache_dir(dir);
        }
        if let Some(dir) = self.shared.draft_copies() {
            shared.set_draft_copies(dir.to_owned());
        }
        if let Some(dir) = self.shared.debug_dir()
            && shared.debug_dir().is_none()
        {
            shared.set_debug_dir(dir);
        }
        self.audio.attach(shared.audio_focus());
        self.readings.attach(shared.clone());
        self.window.garden.attach(shared.clone());
        self.synced_domain_rev = 0;
        if self.instance.is_empty() {
            self.instance = shared.instance();
        }
        self.frame_cost = shared.frame_cost();
        self.shared = shared;
    }

    pub(crate) fn set_window_key(&mut self, key: Option<String>) {
        self.readings.set_window_key(key.clone());
        self.window.garden.set_window_key(key);
    }

    pub(crate) fn wall_ms(&self) -> i64 {
        self.wall.now_ms()
    }

    pub(crate) fn current_profile_gen(&self) -> requests::ProfileGen {
        self.window.profile.generation
    }

    pub(crate) fn sync_profile(&mut self, next: &str) {
        if self.window.profile.id == next {
            return;
        }
        let next_gen = self.window.profile.generation.next();
        self.window.profile = shell::ProfileScope::new(next, next_gen);
        self.window.leave_profile_overlays();
        self.window.copied.clear();
        if self
            .window
            .ephemeral
            .notice
            .as_ref()
            .is_some_and(|n| n.is_for_other_profile(next))
        {
            self.window.ephemeral.notice = None;
        }
        if self
            .window
            .callout
            .as_ref()
            .is_some_and(|c| c.is_for_other_profile(next))
        {
            self.window.callout = None;
        }
        self.window.garden.revision += 1;
        self.window.machines.revision += 1;
        self.terminals.reset_profile(next);
        self.synced_domain_rev = 0;
        self.drafts.reset_shared_rev();
        self.readings.reset_shared_rev();
        self.window.garden.reset_shared_rev();
        if self.window.tile.is_none() {
            self.shared.sync_garden_profile(next);
            self.shared.sync_drafts_profile(next);
        }
    }

    pub(crate) fn reset_ephemeral_window(&mut self, tx: &mut Tx) {
        tx.blur();
        self.window.reset_ephemeral();
        self.pictures.clear_overlays();
        self.readings.clear_ephemeral();
        self.notebook.finder = None;
        self.notebook.root_picker = None;
        self.synced_domain_rev = 0;
        self.drafts.reset_shared_rev();
        self.readings.reset_shared_rev();
        self.window.garden.reset_shared_rev();
        crate::module::commands::clear(self);
    }

    fn tick(&mut self, tx: &mut Tx) {
        if !tx.window_visible() {
            self.age_wake = None;
            return;
        }
        self.window.now_ms = self.wall_ms();
        let now_ms = self.window.now_ms;
        self.age_wake = sidebar::next_change(self, now_ms)
            .into_iter()
            .chain(home::next_change(&self.facts, now_ms))
            .chain(home::pull_requests::next_change(&self.facts, now_ms))
            .chain(palette::next_change(self, now_ms))
            .chain(asks::next_change(self, now_ms))
            .chain(settings::phones::next_change(self, now_ms))
            .chain(review::setup::next_change(self, now_ms))
            .chain(ledger::next_change(self, now_ms))
            .chain(chat::next_change(self, now_ms, true))
            .min()
            .map(|at| match self.age_wake {
                Some(armed) if armed.at_ms == at => armed,
                _ => AgeWake::arm(at, now_ms, tx),
            });
    }

    pub(crate) fn tick_tile_window(&mut self, tx: &mut Tx) {
        if !tx.window_visible() {
            self.age_wake = None;
            return;
        }
        self.window.now_ms = self.wall_ms();
        let now_ms = self.window.now_ms;
        self.age_wake = chat::next_change(self, now_ms, true).map(|at| match self.age_wake {
            Some(armed) if armed.at_ms == at => armed,
            _ => AgeWake::arm(at, now_ms, tx),
        });
    }
}

#[derive(Clone, Copy)]
struct AgeWake {
    at_ms: i64,
    due: f64,
}

impl AgeWake {
    fn arm(at_ms: i64, now_ms: i64, tx: &mut Tx) -> AgeWake {
        let due = tx.clock() + (at_ms - now_ms).max(0) as f64 / 1000.0;
        tx.wake_at(due);
        AgeWake { at_ms, due }
    }
}

const READS: Slices = Slices::ALL;

/// Device pixels per point the app decodes pictures for: a Mac's Retina screen.
pub const PICTURE_SCALE: f32 = 2.0;

pub fn bind(
    shared: Arc<AppStore>,
    store: &Store,
    (daemon, machine): (Commands, Commands),
    terminals: TerminalInbox,
    wall: WallClock,
    last_profile: LastProfile,
    deliver: impl Fn(Update) + Send + Sync + 'static,
) -> Subscription {
    let deliver = Arc::new(deliver);
    let woken = deliver.clone();
    let wake: rune::Waker = Arc::new(move || woken(Box::new(|_, _| {})));
    shared.set_runtime((daemon.clone(), machine.clone()), wall.clone());
    let shared_sub = shared.clone();
    deliver(Box::new(move |state, _| {
        state.attach_shared(shared.clone());
        state.pictures.start(wake.clone());
        state.shared.start_artifact_feeds();
        state.scripts.set_waker(wake.clone());
        state.logos.start(wake);
        state.terminals.trace.lock().started_at(wall.clone());
        state.wall = wall;
        state.instance = shared.instance();
        state.terminals.links.home = daemon.clone();
        acts::report_to(daemon.clone());
        state.daemon = daemon;
        state.terminals.links.machine = machine;
        state.terminals.inbox = terminals;
    }));
    let keyed_modules = Mutex::new(Arc::default());
    store.subscribe(READS, move |facts, changed| {
        let facts = Arc::new(cold::view(facts.clone(), &last_profile));
        let modules = std::mem::replace(&mut *keyed_modules.lock(), facts.modules.clone());
        let rekeyed =
            changed.intersects(Slices::SETTINGS) || !Arc::ptr_eq(&modules, &facts.modules);
        let keymap = rekeyed.then(|| Arc::new(module::offered::stored_keymap(&facts)));
        shared_sub.publish_snapshot(facts.clone(), keymap.clone());
        deliver(Box::new(move |state, tx| {
            let connected = |facts: &Facts| facts.connection == attn_client::Connection::Connected;
            let (was, is) = (connected(&state.facts), connected(&facts));
            if desktop::moves_tiles(state, &facts) {
                tx.animated();
            }
            let alone = desktop::shown_alone(state);
            let on_screen = desktop::arrival::on_screen(state);
            let moved = (&state.facts.machine.id, &state.facts.machine.home)
                != (&facts.machine.id, &facts.machine.home);
            let home_closed = facts.home_closes != state.facts.home_closes;
            let machine_lost = state.facts.machine.connected && !facts.machine.connected;
            let tiles_moved = !Arc::ptr_eq(&state.facts.moved_tiles, &facts.moved_tiles);
            let previous = std::mem::replace(&mut state.facts, facts);
            let next_profile = state.facts.profiles.selected.clone();
            state.sync_profile(&next_profile);
            if tiles_moved {
                state.scripts.moved(&state.facts.moved_tiles);
                state.module_pastes.moved(&state.facts.moved_tiles);
                files::videos::moved(state);
                sidebar::tab_folds::moved(state);
                browser::closed::moved(state);
                places::moved(state);
            }
            desktop::keep_away_active(state);
            if moved {
                tx.invalidate_memos_by_prefix("");
            }
            if cold::shows(&state.facts) || state.facts.home_desktop().is_some() {
                state.window.view = shell::View::Desktop;
            }
            if home_closed || (was && !is) {
                requests::forget(state, attn_client::Reach::Home, tx);
                files::videos::disconnected(state);
            }
            if was && !is {
                harness::logo::disconnected(state);
                attndoc::leaving::disconnected(state);
                notebook::disconnected(state);
                garden::disconnected(state);
                settings::disconnected(state);
                chat::clear_refused_all(state);
            }
            if machine_lost {
                requests::forget(state, attn_client::Reach::Machine, tx);
            }
            if !was && is {
                warnings::connected(state);
                sender_pairing::connected(state);
                picker::reconnected(state, tx);
                crew::reconnected(state, tx);
                settings::reconnected(state, tx);
                scripts::reconnected(state);
                chat::clear_refused_all(state);
                state.shared.artifact_feeds_reconnected();
            }
            if let Some(keymap) = keymap {
                if let Some(menus) = &state.menus {
                    menus(&keymap);
                }
                browser::claim_keys(&keymap);
                state.keymap = keymap;
            }
            let ahead = state.window.ahead_terminal(&state.facts);
            state.window.follow(&state.facts);
            if desktop::drop_left_behind(state, ahead) {
                let text = desktop::lost_while_switching("the desktop changed");
                state.window.notify(text, tx);
            }
            desktop::arrange::follow(state);
            if desktop::shown_alone(state) != alone {
                tx.instant();
            }
            desktop::settle(state, tx);
            desktop::arrival::follow(state, on_screen, tx);
            desktop::follow_windows(state, tiles_moved);
            desktop::follow_window_title(state, tx);
            let _ = picker::follow(state, tx);
            launcher::follow(state, tx);
            deep_link::settle(state, tx);
            state.tick(tx);
            sidebar::snooze::follow(state);
            sidebar::session_menu::follow(state);
            sidebar::rename::follow(state);
            notebook::boards::follow(state);
            context_cap::follow(state);
            sender_pairing::follow(state, tx);
            callouts::follow_profile(state);
            sidebar::width::follow(state);
            sidebar::roles::follow(state);
            sidebar::tab_folds::follow(state);
            palette::follow(state);
            asks::follow(state, tx);
            if changed.intersects(Slices::ASKS) {
                state.shared.mark_artifact_feeds_dirty();
            }
            ledger::follow(state, was, tx);
            ledger::follow_supervisor_closes(state, tx);
            notifications::follow(state, was, tx);
            audio::follow(state, changed, home_closed);
            update_run::follow(state, tx);
            outpost_updates::follow(state, tx);
            harness::logo::follow(state, tx);
            settings::follow_catalogs(state, &previous, tx);
            settings::follow(state, changed, home_closed, tx);
            shortcut_editor::follow(state);
            quick_capture::shortcut::follow(state);
            sidebar::advance(state, tx);
            garden::follow(state, tx);
            state.terminals.know_sessions(&state.facts);
            markdown::ids::follow(state);
            file_openers::follow(state);
            markdown::keys::follow(state);
            chat::follow(state, tx);
            sidebar::bots::follow(state, tx);
            crew::follow(state, tx);
            chief::follow(state, tx);
            automations::follow(state, tx);
            machines::follow(state);
            follow_terminals(state, tx);
            focus::sync_tile_keyboard(state, tx);
            annotations::draft::follow(state, tx);
            presence::follow(state, tx.window_visible());
            state.shared.notify_pop_outs_snapshot();
        }));
    })
}

pub(crate) fn sync_tile_window_snapshot(state: &mut State, tx: &mut Tx) -> bool {
    if !take_shared_snapshot(state, tx) {
        return sync_shared_domains(state, tx.clock());
    }
    follow_tile_window(state, tx);
    true
}

pub(crate) fn take_shared_snapshot(state: &mut State, tx: &mut Tx) -> bool {
    let facts = state.shared.facts();
    let keymap = state.shared.keymap();
    let facts_changed = !Arc::ptr_eq(&state.facts, &facts);
    let keymap_changed = !Arc::ptr_eq(&state.keymap, &keymap);
    if !facts_changed && !keymap_changed {
        return false;
    }
    let connected = |facts: &Facts| facts.connection == attn_client::Connection::Connected;
    let (was, is) = (connected(&state.facts), connected(&facts));
    let moved = (&state.facts.machine.id, &state.facts.machine.home)
        != (&facts.machine.id, &facts.machine.home);
    let home_closed = facts.home_closes != state.facts.home_closes;
    let machine_lost = state.facts.machine.connected && !facts.machine.connected;
    let tiles_moved = !Arc::ptr_eq(&state.facts.moved_tiles, &facts.moved_tiles);
    let previous = std::mem::replace(&mut state.facts, facts);
    if keymap_changed {
        state.keymap = keymap;
    }
    let next_profile = state.facts.profiles.selected.clone();
    state.sync_profile(&next_profile);
    if tiles_moved {
        state.scripts.moved(&state.facts.moved_tiles);
        state.module_pastes.moved(&state.facts.moved_tiles);
    }
    if moved {
        tx.invalidate_memos_by_prefix("");
    }
    if home_closed || (was && !is) {
        requests::forget(state, attn_client::Reach::Home, tx);
        files::videos::disconnected(state);
    }
    if was && !is {
        harness::logo::disconnected(state);
        attndoc::leaving::disconnected(state);
        notebook::disconnected(state);
        garden::disconnected(state);
        chat::clear_refused_all(state);
    }
    if machine_lost {
        requests::forget(state, attn_client::Reach::Machine, tx);
    }
    settings::follow_catalogs(state, &previous, tx);
    if !was && is {
        scripts::reconnected(state);
        chat::clear_refused_all(state);
        state.shared.artifact_feeds_reconnected();
    }
    true
}

pub(crate) fn follow_tile_window(state: &mut State, tx: &mut Tx) {
    state.window.follow(&state.facts);
    asks::follow_drafts(state);
    desktop::follow_window_title(state, tx);
    state.tick_tile_window(tx);
    harness::logo::follow(state, tx);
    machines::follow(state);
    sync_shared_domains(state, tx.clock());
    garden::follow(state, tx);
    state.terminals.know_sessions(&state.facts);
    markdown::ids::follow(state);
    file_openers::follow(state);
    markdown::keys::follow(state);
    settings::follow_route_picker(state, tx);
    sidebar::snooze::follow(state);
    sidebar::rename::follow(state);
    notebook::boards::follow(state);
    sidebar::bots::follow(state, tx);
    chat::follow(state, tx);
    follow_terminals(state, tx);
    focus::sync_tile_keyboard(state, tx);
    annotations::draft::follow(state, tx);
}

pub(crate) fn follow_terminals(state: &mut State, tx: &mut Tx) {
    let vis = visibility::SurfaceVisibility::of(state, tx);
    follow_terminals_for(state, &vis, tx);
}

fn follow_terminals_for(state: &mut State, vis: &visibility::SurfaceVisibility, tx: &mut Tx) {
    state.window.ephemeral.terminal_vis =
        Some(visibility::TerminalVisibilityKey::from_visibility(vis));
    let keyboard = asks::panel::keys_terminal(state)
        .or_else(|| held_shell::keys_terminal(state))
        .or_else(|| state.window.keyboard_terminal(&state.facts));
    let drawn = visibility::drawn_terminals(state, &state.facts, vis);
    state.terminals.follow(
        &state.facts,
        &drawn,
        keyboard,
        vis.window_visible,
        tx.clock(),
    );
    desktop::follow_overview(state);
}

fn sync_terminal_visibility(
    state: &mut State,
    vis: &visibility::SurfaceVisibility,
    tx: &mut Tx,
) -> bool {
    if state
        .window
        .ephemeral
        .terminal_vis
        .as_ref()
        .is_some_and(|seen| seen.matches(vis))
    {
        return false;
    }
    follow_terminals_for(state, vis, tx);
    true
}

fn sync_pane_tick(
    state: &mut State,
    vis: &visibility::SurfaceVisibility,
    tile_window: bool,
    tx: &mut Tx,
) -> bool {
    if state
        .window
        .ephemeral
        .pane_vis
        .as_ref()
        .is_some_and(|seen| seen.matches(vis))
    {
        return false;
    }
    state.window.ephemeral.pane_vis = Some(visibility::PaneVisibilityKey::from_visibility(vis));
    let before_now = state.window.now_ms;
    let before_wake = state.age_wake.map(|wake| wake.at_ms);
    if tile_window {
        state.tick_tile_window(tx);
    } else {
        state.tick(tx);
    }
    state.window.now_ms != before_now || state.age_wake.map(|wake| wake.at_ms) != before_wake
}

pub fn connect(
    store: &Store,
    last_profile: LastProfile,
    config: impl FnOnce(TerminalSink, ReplySink) -> LinkConfig,
    changed: Pulse,
    wake: impl Fn() + Send + Sync + 'static,
    deliver: impl Fn(UpdateIf) + Send + Sync + 'static,
) -> (Links, Subscription) {
    let shared = Arc::new(AppStore::default());
    let terminals = TerminalInbox::beating(changed.clone());
    let deliver: DeliverIf = Arc::new(deliver);
    shared.register_main(deliver.clone());
    let config = config(terminals.sink(wake), reply_sink(shared.clone()));
    let (instance, wall, system) = (
        config.instance.clone(),
        config.wall.clone(),
        config.system.clone(),
    );
    shared.set_instance(&instance);
    let machine = config.for_machine(terminals.machine_sink(), reply_sink(shared.clone()));
    let links = Links {
        home: Link::start(config, store.clone()),
        machine: Link::start(machine, store.clone()),
    };
    deliver(Box::new(move |state, _| {
        state.use_system_probe(system);
        false
    }));
    let window = bind(
        shared,
        store,
        links.commands(),
        terminals,
        wall,
        last_profile,
        move |update| {
            let changed = changed.clone();
            deliver(Box::new(move |state, tx| {
                update(state, tx);
                changed.beat();
                true
            }));
        },
    );
    (links, window)
}

pub struct Links {
    pub home: Link,
    pub machine: Link,
}

impl Links {
    pub fn commands(&self) -> (Commands, Commands) {
        (self.home.commands(), self.machine.commands())
    }
}

pub(crate) fn sync_shared_domains(state: &mut State, now: f64) -> bool {
    let rev = state.shared.domain_rev();
    if rev == state.synced_domain_rev {
        return false;
    }
    state.synced_domain_rev = rev;
    markdown::drafts::sync_shared(state, now)
        | state.readings.sync_shared()
        | garden::sync_shared(state)
}

fn poll(state: &mut State, now: f64, tx: &mut Tx) -> bool {
    places::before_poll(state, tx);
    let synced_domains = sync_shared_domains(state, now);
    let typing = keys::keyboard_terminal(state, tx);
    let recounted = state.terminals.drain(typing.as_deref(), tx);
    let said = state.terminals.take_said();
    let told = said.is_some();
    if let Some(said) = said {
        state.window.notify(said, tx);
    }
    let answered = requests::drain(state, tx);
    let mut vis = visibility::SurfaceVisibility::of(state, tx);
    let synced_terminals = sync_terminal_visibility(state, &vis, tx);
    let synced_panes = sync_pane_tick(state, &vis, false, tx);
    let covered_chats = chat::follow_cover(state, tx);

    let asks_open = asks::is_open(state);
    let ask_shown = asks_open || asks::tile::on_screen(state).is_some();
    let recounted = held_shell::follow(state, tx)
        | ((ask_shown || state.window.asks.panels.has_drawn())
            && asks::panel::follow_drawn(state, tx))
        | recounted;
    let followed = draft_keeping::poll(state, now, tx);
    let unanswered = asks::give_up_unanswered(state, now, tx);
    annotations::draft::follow(state, tx);
    let expired = annotations::draft::expire(state, now);
    let launched = (state.window.launch_desktop.is_active() && launch_desktop::poll(state, tx))
        | launcher::follow_highlight(state, answered, tx);
    let browsed = launcher::tick(state, tx) | opener::browse_due(state, tx);
    let review_active =
        vis.has_drawn_tile_kind(&state.facts, "markdown") || state.readings.reviews.has_tiles();
    let reviewed = review_active && review::follow(state, tx);
    let notebook_active = state.window.layer() == Some(shell::Layer::Notebook)
        || vis.has_any_drawn_tile_kind(&state.facts, &["notebook", "markdown"])
        || notebook::has_pending_work(state);
    let noted = notebook_active && notebook::follow(state, now, tx);
    let drafts_active = !state.drafts.is_idle()
        || state.window.layer() == Some(shell::Layer::Notebook)
        || garden::mode(state) != garden::Mode::Closed
        || (ask_shown && asks::panel::shown_markdown(state).is_some())
        || vis.has_any_drawn_tile_kind(&state.facts, &["markdown", "notebook", "seed"]);
    let drafted = (drafts_active && markdown::drafts::follow(state, now, tx))
        | markdown::annotating::expire(state, now)
        | markdown::sending::expire(state, now);
    let aged = match state.age_wake {
        Some(wake) if state.wall_ms() >= wake.at_ms => true,
        Some(wake) if now >= wake.due => {
            state.age_wake = Some(AgeWake::arm(wake.at_ms, state.wall_ms(), tx));
            false
        }
        _ => false,
    };
    if aged {
        ledger::follow_clock(state, tx);
        chat::follow_clock(state);
        state.tick(tx);
        asks::motion::sync(state, tx);
    }
    let pulsed = (asks_open != state.window.asks.motion.sheet_open
        || state.window.asks.motion.is_active())
        && asks::motion::poll(state, now, tx);
    let drains = sidebar::follow_countdowns(state, state.wall_ms())
        | desktop::follow_settling(state, state.wall_ms());
    let greeted = whats_new::greet(state, tx);
    let settings = settings::poll(state, now, tx) | crew::poll(state, now, tx);
    let updating = update_run::poll(state, now, tx)
        | outpost_updates::poll(state, now, tx)
        | harness::codex::poll(state, tx)
        | (matches!(state.window.layer(), Some(shell::Layer::BannerDetails(..)))
            && shell::follow_details(state))
        | ((home::shown(state) || state.window.pull_requests.has_active_work())
            && home::pull_requests::poll(state, now));
    let automated = (automations::is_open(state)
        || !state.window.profile.automations.running.is_empty())
        && automations::poll(state, now, tx);
    let pointed = desktop::header_pop::follow_hosts(state, tx)
        | sidebar::bar_peek::follow(state)
        | hints::follow(state);
    let reported =
        state.window.diagnostic_report.is_some() && diagnostic_report::poll(state, now, tx);
    let expired = shell::expire(state, now, tx) || expired;
    desktop::header_pop::preview_marks(state);
    let asks_has_artifacts = state.window.asks.panels.has_artifacts();
    let artifacts_active = (ask_shown && asks_has_artifacts)
        || state.shared.artifacts_needs_poll(
            &state.facts,
            state.daemon.daemon(),
            Some(asks_has_artifacts),
        );
    let artifacts = artifacts_active && artifact::feeds::poll(state);

    let pre_changed = expired
        || followed
        || synced_domains
        || unanswered
        || pulsed
        || automated
        || settings
        || updating
        || pointed
        || greeted
        || reported
        || recounted
        || artifacts
        || told
        || aged
        || answered
        || browsed
        || launched
        || reviewed
        || noted
        || drafted
        || drains
        || synced_terminals
        || synced_panes
        || covered_chats;
    if pre_changed {
        vis = visibility::SurfaceVisibility::of(state, tx);
        sync_terminal_visibility(state, &vis, tx);
        sync_pane_tick(state, &vis, false, tx);
    }

    let pictured = markdown::follow_images(state, now, &vis, tx)
        | harness::logo::poll(state, tx)
        | files::player::follow(state, now, &vis, tx);
    machines::poll(state, now, &vis, tx);
    presence::follow(state, vis.window_visible);
    let browsed_pages = browser::follow(state, &vis, tx);
    let launch_tiles = launch_tile::poll(state, now, &vis, tx);
    let lost_keyboard = focus::return_tile_keyboard(state, tx)
        | chat::write_when_held(state, tx)
        | asks::tile::take_keyboard(state, tx);
    let scripted = scripts::follow(state, now, &vis, tx);
    let acted = tile_agent::follow(state, now, tx);
    state.terminals.ask_for_frame(tx);
    places::follow(state, now, tx);
    pre_changed || lost_keyboard || scripted || acted || browsed_pages || pictured || launch_tiles
}

fn poll_tile_window(state: &mut State, now: f64, tx: &mut Tx) -> bool {
    places::before_poll(state, tx);
    let synced_domains = sync_shared_domains(state, now);
    let typing = keys::keyboard_terminal(state, tx);
    let recounted = state.terminals.drain(typing.as_deref(), tx);
    let said = state.terminals.take_said();
    let told = said.is_some();
    if let Some(said) = said {
        state.window.notify(said, tx);
    }
    let answered = requests::drain(state, tx);
    let mut vis = visibility::SurfaceVisibility::of(state, tx);
    let synced_terminals = sync_terminal_visibility(state, &vis, tx);
    let synced_panes = sync_pane_tick(state, &vis, true, tx);
    let followed = draft_keeping::poll(state, now, tx);

    let parked = state
        .window
        .tile
        .as_ref()
        .is_none_or(|tile| tile.leaf.is_empty());
    if parked {
        let expired = annotations::draft::expire(state, now) | shell::expire(state, now, tx);
        let noted = notebook::has_pending_work(state) && notebook::follow(state, now, tx);
        let drafted = (!state.drafts.is_idle() && markdown::drafts::follow(state, now, tx))
            | markdown::annotating::expire(state, now)
            | markdown::sending::expire(state, now);
        places::follow(state, now, tx);
        return recounted
            || told
            || followed
            || answered
            || synced_terminals
            || expired
            || noted
            || drafted;
    }

    let (is_review, is_notebook_or_md, is_draft_tile, is_artifact, is_machines) =
        match vis.pop_out_tile_kind(state, &state.facts) {
            Some("markdown") => (true, true, true, false, false),
            Some("notebook") => (false, true, true, false, false),
            Some("seed") => (false, false, true, false, false),
            Some("artifact") => (false, false, false, true, false),
            Some(kind) if kind == machines::KIND => (false, false, false, false, true),
            _ => (false, false, false, false, false),
        };
    annotations::draft::follow(state, tx);
    let expired = annotations::draft::expire(state, now) | shell::expire(state, now, tx);
    let reviewed = (is_review || state.readings.reviews.has_tiles()) && review::follow(state, tx);
    let noted = (is_notebook_or_md || notebook::has_pending_work(state))
        && notebook::follow(state, now, tx);
    let drafted = ((is_draft_tile || !state.drafts.is_idle())
        && markdown::drafts::follow(state, now, tx))
        | markdown::annotating::expire(state, now)
        | markdown::sending::expire(state, now);
    let aged = match state.age_wake {
        Some(wake) if state.wall_ms() >= wake.at_ms => true,
        Some(wake) if now >= wake.due => {
            state.age_wake = Some(AgeWake::arm(wake.at_ms, state.wall_ms(), tx));
            false
        }
        _ => false,
    };
    if aged {
        chat::follow_clock(state);
        state.tick_tile_window(tx);
    }
    let pointed = desktop::header_pop::follow_hosts(state, tx)
        | hints::follow(state)
        | settings::poll_route_picker(state, tx);
    desktop::header_pop::preview_marks(state);
    let artifacts = is_artifact
        && state
            .shared
            .artifacts_needs_poll(&state.facts, state.daemon.daemon(), None)
        && artifact::feeds::poll(state);

    let pre_changed = expired
        || synced_domains
        || pointed
        || recounted
        || artifacts
        || told
        || aged
        || answered
        || reviewed
        || noted
        || drafted
        || synced_terminals
        || synced_panes;
    if pre_changed {
        vis = visibility::SurfaceVisibility::of(state, tx);
        sync_terminal_visibility(state, &vis, tx);
        sync_pane_tick(state, &vis, true, tx);
    }

    let pictured = markdown::follow_images(state, now, &vis, tx)
        | harness::logo::poll(state, tx)
        | files::player::follow(state, now, &vis, tx);
    if is_machines {
        machines::poll(state, now, &vis, tx);
    }
    let browsed_pages = browser::follow(state, &vis, tx);
    let launch_tiles = launch_tile::poll(state, now, &vis, tx);
    let lost_keyboard = focus::return_tile_keyboard(state, tx) | chat::write_when_held(state, tx);
    let scripted = scripts::follow(state, now, &vis, tx);
    let acted = tile_agent::follow(state, now, tx);
    state.terminals.ask_for_frame(tx);
    places::follow(state, now, tx);
    pre_changed || lost_keyboard || scripted || acted || browsed_pages || pictured || launch_tiles
}

fn build_app(init: fn() -> State) -> rune::App<State> {
    rune::App::new(AppSpec {
        on_key: Some(keys::on_key),
        poll: Some(poll),
        fonts: attn_ui::FONTS,
        families: attn_ui::FAMILIES,
        min_size: Some((800.0, 600.0)),
        ..AppSpec::new("attn", (1200.0, 800.0), init, shell::view)
    })
    .titlebar(
        Titlebar::new(shell::TITLE_BAR_HEIGHT)
            .traffic_lights(shell::TRAFFIC_LIGHTS.0, shell::TRAFFIC_LIGHTS.1),
    )
    .keyboard_dispatch(rune::KeyboardDispatch::Immediate)
    .on_ime(keys::on_ime)
    .on_key_capture(|state, ev, tx| tx.text_focused() && keys::on_field_key(state, ev, tx))
    .on_open_url(open_link)
    .on_popup_menu(context_menu::asked)
    .on_modifiers(keys::on_modifiers)
    .on_focus(shell::app_focused)
    .on_visibility(presence::visibility)
    .on_window_key(acts::key)
    .on_window_pointer(acts::pointer)
}

pub fn app() -> rune::App<State> {
    build_app(State::default)
}

/// Tells what draws its own text whether a screen reader reads it.
pub(crate) fn told_whether_read_aloud(state: &State, cx: &rune::Cx<State>) {
    let listening = cx.a11y_active();
    state.terminals.listened_to(listening);
    state.notebook.read_aloud.set(listening);
}

pub fn tile_window_app(size: (f32, f32)) -> rune::App<State> {
    rune::App::new(AppSpec {
        on_key: Some(keys::on_key),
        poll: Some(poll_tile_window),
        fonts: attn_ui::FONTS,
        families: attn_ui::FAMILIES,
        min_size: Some((320.0, 200.0)),
        ..AppSpec::new("attn", size, State::default, desktop::windows_view)
    })
    .compositor(screen::Screens::default())
    .keyboard_dispatch(rune::KeyboardDispatch::Immediate)
    .on_ime(keys::on_ime)
    .on_key_capture(|state, ev, tx| tx.text_focused() && keys::on_field_key(state, ev, tx))
    .on_open_url(open_link)
    .on_popup_menu(context_menu::asked)
    .on_modifiers(keys::on_modifiers)
    .on_visibility(presence::visibility)
    .on_window_key(acts::key)
    .on_window_pointer(acts::pointer)
    .on_focus(desktop::window_focus)
    .on_quit(desktop::tile_window_quits)
    .on_close(desktop::tile_window_closed)
    .keep_running()
}

impl State {
    pub fn open_tile_windows(&mut self, opener: Arc<dyn desktop::Opener>) {
        self.window.desk.windows.opener = Some(opener);
        desktop::follow_windows(self, false);
    }

    pub fn follow_menus(&mut self, menus: Menus) {
        menus(&self.keymap);
        self.menus = Some(menus);
    }
}

fn quit(state: &mut State, tx: &mut Tx) {
    frame::save(state, tx);
    places::quit(state, tx);
    browser::quit();
    instance::remove_app_pid();
    frame_recorder::stop();
    crash_log::quits_in_order();
}

fn main_closed(state: &mut State, tx: &mut Tx) {
    let windows = &mut state.window.desk.windows;
    if attn_ui::platform() == rune::KeyPlatform::Mac && windows.shows_a_window() {
        windows.main_hidden = true;
    } else {
        tx.quit();
    }
}

fn main_reopened(state: &mut State, _: bool, _: &mut Tx) -> bool {
    state.window.desk.windows.main_hidden = false;
    frame::open_main();
    true
}

pub fn native_app(bundle_id: &str, prefs: rune::prefs::Prefs) -> rune::App<State> {
    let app = build_app(State::native)
        .compositor(screen::Screens::default())
        .playground(attn_ui::playground());
    let app = frame::restored(app, bundle_id, prefs)
        .keep_running()
        .on_close(main_closed)
        .on_reopen(main_reopened)
        .on_quit(quit);
    menu_items(&Keymap::default())
        .into_iter()
        .fold(app, |app, item| app.menu_item(item))
}

pub fn menu_items(keymap: &Keymap) -> Vec<MenuItem<State>> {
    let stop = MenuItem::new("Stop Countdown", |state, tx| {
        dispatch(state, Action::SessionCancelCountdown, tx);
    })
    .id(Action::SessionCancelCountdown.id())
    .menu("File")
    .keys_first();
    let stop_keys = match keymap.binding(&Action::SessionCancelCountdown) {
        Some(Binding::Chord(chord)) => {
            Shortcut::parse_on(&chord.to_string(), KeyPlatform::Mac).ok()
        }
        _ => None,
    };
    vec![
        match stop_keys {
            Some(keys) => stop.key_equivalent(keys),
            None => stop,
        },
        MenuItem::new("Close Pane", |state, tx| {
            dispatch(state, Action::SessionClose, tx);
        })
        .id(Action::SessionClose.id())
        .menu("File"),
        MenuItem::new("Pop Out or Bring Back Tile", |state, tx| {
            dispatch(state, Action::TilePopOut, tx);
        })
        .id(Action::TilePopOut.id())
        .menu("File"),
        MenuItem::new("Quick Capture", |state, tx| {
            dispatch(state, Action::OpenQuickCapture, tx);
        })
        .id(Action::OpenQuickCapture.id())
        .menu("File"),
    ]
}
