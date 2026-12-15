mod accounts;
mod action;
pub mod annotations;
mod app_actions;
mod artifact;
mod asks;
pub mod audio;
pub mod automation;
mod automations;
pub mod browser;
mod calendar;
mod callouts;
mod chat;
mod cheat_sheet;
mod chief;
mod closing;
mod cold;
mod connection;
mod context_cap;
mod crew;
pub mod daemon;
mod deep_link;
pub mod desktop;
mod diagnostic_report;
mod dispatch;
mod editor;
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
#[cfg(target_os = "macos")]
pub mod network;
mod notebook;
mod notifications;
mod opener;
mod outpost;
mod outpost_updates;
mod palette;
mod picker;
mod presence;
mod profile_switcher;
pub mod prompts;
pub mod quick_capture;
mod requests;
mod review;
mod routing;
pub mod screen;
mod sender_pairing;
mod settings;
mod setup;
mod shell;
mod shortcut_editor;
pub mod sidebar;
mod system_idle;
#[cfg(target_os = "macos")]
pub mod tauri_settings;
mod terminal;
mod title_bar;
mod update_run;
mod view;
mod vim;
mod warnings;
pub mod whats_new;
pub mod window_host;

use std::sync::Arc;

pub use attn_client::WallClock;
use attn_client::{
    Commands, Facts, Link, LinkConfig, Pulse, ReplySink, Slices, Store, Subscription, TerminalSink,
    setting,
};
use rune::{AppSpec, KeyPlatform, MenuItem, Shortcut, Titlebar, Tx};

pub use action::{Action, Category, Resize};
pub use calendar::{HourCycle, use_hour_cycle};
pub use chat::DetailPreset;
pub use cold::LastProfile;
pub use deep_link::open_link;
pub use dispatch::dispatch;
pub use editor::{EditorLaunch, record_editor_launches, take_editor_launches};
pub use frame::{Folders, use_folders, use_prefs};
pub use home::BuiltInView;
pub use home::pull_requests::Role as PullRequestRole;
pub use keymap::{Binding, Keymap, PageKey, Zoom, page_key};
pub use requests::reply_sink;
pub use review::places_built;
pub use shell::{Drawer, Holder, Layer, View, Window};
pub use terminal::{TerminalInbox, Terminals};
pub use view::FrameCost;

/// The color scheme the `color_scheme` setting names, under the `color_overrides` setting's
/// colors. Each thread keeps the last one until either setting changes.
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

/// The colors a window draws in: the color scheme's, in the appearance the `theme` setting and
/// the system choose.
pub(crate) fn colors(
    settings: &std::collections::BTreeMap<String, String>,
    system_dark: bool,
) -> attn_ui::colors::Colors {
    let appearance = attn_ui::Appearance::from_setting(settings.get("theme").map(String::as_str));
    *color_scheme(settings).colors(appearance.is_dark(system_dark))
}

/// A change for a window's state, made on the link's thread and run on the UI thread.
pub type Update = Box<dyn FnOnce(&mut State, &mut Tx) + Send>;

/// An `Update` that says whether it changed what the view reads, as Rune's `update_if` takes:
/// on false the window draws nothing for it.
pub type UpdateIf = Box<dyn FnOnce(&mut State, &mut Tx) -> bool + Send>;

#[derive(Default)]
pub struct State {
    pub facts: Facts,
    pub keymap: Arc<Keymap>,
    pub window: Window,
    pub terminals: Terminals,
    pub pictures: markdown::Pictures,
    pub logos: harness::logo::Logos,
    pub drafts: markdown::Drafts,
    pub readings: markdown::Readings,
    pub(crate) views: view::Tiles,
    pub opener: opener::Opener,
    pub notebook: notebook::Notebook,
    pub(crate) browser: browser::Browsers,
    /// The Quick Capture panel's window, on a platform that has one.
    capture: Option<Arc<dyn quick_capture::Window>>,
    capture_shortcut: quick_capture::shortcut::Global,
    daemon: Commands,
    requests: requests::Requests,
    wall: WallClock,
    /// The next turn age, staleness or Sessions list window change: its wall time, and the
    /// runtime time the window wakes for it.
    age_wake: Option<AgeWake>,
    /// Gives the menu bar's items the keys of each new keymap.
    menus: Option<Menus>,
    /// The instance the window's link serves, `default` for production.
    instance: String,
    /// The window is off screen: minimized, hidden, or covered whole.
    hidden: bool,
    frame_cost: view::FrameCost,
    pub(crate) audio: audio::Audio,
}

/// Sets the menu bar's items for a keymap.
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

    /// Writes the terminals' input incidents and input samples into `debug_dir`, the app's
    /// debug folder, where `attn debug incidents` and `attn debug input` read them.
    pub fn log_input_to(&mut self, debug_dir: &std::path::Path) {
        self.terminals.latency.log_to(debug_dir);
        self.terminals.trace.lock().unwrap().log_to(debug_dir);
    }

    pub fn cache_logos_in(&mut self, dir: std::path::PathBuf) {
        self.logos.cache_in(dir);
    }

    /// Charges the scripted tiles the update time of each frame `cost` records.
    pub fn measure_frames(&mut self, cost: view::FrameCost) {
        self.frame_cost = cost;
    }

    pub(crate) fn wall_ms(&self) -> i64 {
        self.wall.now_ms()
    }

    /// Reads the wall clock into the window and wakes it when the next turn age, activity
    /// staleness, Sessions list window or view's age would change.
    fn tick(&mut self, tx: &mut Tx) {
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
            .chain(view::next_change(&self.facts.tile_contents, now_ms))
            .chain(chat::next_change(self, now_ms))
            .min()
            .map(|at| match self.age_wake {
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
    /// Asks the window to wake when the wall clock reaches `at_ms`. A wake that comes early,
    /// as when the wall clock is set back, arms again for the time left.
    fn arm(at_ms: i64, now_ms: i64, tx: &mut Tx) -> AgeWake {
        let due = tx.clock() + (at_ms - now_ms).max(0) as f64 / 1000.0;
        tx.wake_at(due);
        AgeWake { at_ms, due }
    }
}

const READS: Slices = Slices::ALL;

/// Device pixels per point the app decodes pictures for: a Mac's Retina screen.
pub const PICTURE_SCALE: f32 = 2.0;

/// Hands the window every change to a slice it reads, through `deliver`: `AppHandle::update`
/// in the app, the world's inbox in a wire test. The window sends its commands on `daemon` and
/// takes what the link hears about terminals from `terminals`; the answers to its requests come
/// through `deliver` too, from the sink [`reply_sink`] makes. Before the home answers, the window
/// shows this machine's terminals of the profile `last_profile` keeps.
pub fn bind(
    store: &Store,
    (daemon, machine): (Commands, Commands),
    terminals: TerminalInbox,
    wall: WallClock,
    instance: String,
    last_profile: LastProfile,
    deliver: impl Fn(Update) + Send + Sync + 'static,
) -> Subscription {
    let deliver = Arc::new(deliver);
    let woken = deliver.clone();
    let wake: rune::Waker = Arc::new(move || woken(Box::new(|_, _| {})));
    deliver(Box::new(move |state, _| {
        state.pictures.start(wake.clone());
        state.window.artifacts.feeds.start(wake.clone());
        state.views.sounds.start(wake.clone());
        state.views.scripts.set_waker(wake.clone());
        state.logos.start(wake);
        state
            .terminals
            .trace
            .lock()
            .unwrap()
            .started_at(wall.clone());
        state.wall = wall;
        state.instance = instance;
        state.terminals.links.home = daemon.clone();
        state.daemon = daemon;
        state.terminals.links.machine = machine;
        state.terminals.inbox = terminals;
    }));
    store.subscribe(READS, move |facts, changed| {
        let facts = cold::view(facts.clone(), &last_profile);
        let keymap = changed.intersects(Slices::SETTINGS).then(|| {
            let setting = facts.settings.get(keymap::SETTING).map(String::as_str);
            Arc::new(Keymap::from_setting(setting, KeyPlatform::current()))
        });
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
            state.facts = facts;
            if tiles_moved {
                state.views.follow_moves(&state.facts.moved_tiles);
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
            }
            if was && !is {
                harness::logo::disconnected(state);
                notebook::disconnected(state);
                settings::disconnected(state);
            }
            if machine_lost {
                requests::forget(state, attn_client::Reach::Machine, tx);
            }
            if !was && is {
                warnings::connected(state);
                sender_pairing::connected(state);
                picker::reconnected(state, tx);
                crew::reconnected(state, tx);
                view::scripts_reconnected(state);
                state.window.artifacts.feeds.reconnected();
                asks::panel::reconnected(state);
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
            desktop::follow_windows(state);
            desktop::follow_window_title(state, tx);
            let _ = picker::follow(state, tx);
            launcher::follow(state, tx);
            deep_link::settle(state, tx);
            state.tick(tx);
            sidebar::snooze::follow(state);
            sidebar::session_menu::follow(state);
            sidebar::rename::follow(state);
            context_cap::follow(state);
            sender_pairing::follow(state, tx);
            sidebar::width::follow(state);
            palette::follow(state);
            asks::follow(state, tx);
            ledger::follow(state, was, tx);
            ledger::follow_supervisor_closes(state, tx);
            notifications::follow(state, was, tx);
            audio::follow(state, changed, home_closed);
            update_run::follow(state, tx);
            outpost_updates::follow(state, tx);
            harness::logo::follow(state, tx);
            settings::follow(state, changed, home_closed, tx);
            shortcut_editor::follow(state);
            quick_capture::shortcut::follow(state);
            sidebar::advance(state, tx);
            garden::follow(state, tx);
            state.terminals.know_sessions(&state.facts);
            markdown::ids::follow(state);
            markdown::keys::follow(state);
            chat::follow(state, tx);
            crew::follow(state, tx);
            automations::follow(state, tx);
            follow_terminals(state, tx);
            annotations::draft::follow(state, tx);
            presence::follow(state);
        }));
    })
}

/// Keeps the terminals this window draws attached, with the keyboard's terminal focused.
pub(crate) fn follow_terminals(state: &mut State, tx: &mut Tx) {
    let keyboard = asks::panel::keys_terminal(state)
        .or_else(|| held_shell::keys_terminal(state))
        .or_else(|| state.window.keyboard_terminal(&state.facts));
    let mut drawn = desktop::drawn_terminals(&state.facts, &state.window);
    drawn.extend(asks::panel::drawn_terminals(state, &state.facts));
    drawn.extend(held_shell::drawn_terminals(state, &state.facts));
    state
        .terminals
        .follow(&state.facts, &drawn, keyboard, tx.clock());
    desktop::follow_overview(state);
}

/// Connects a window to the daemon: the link starts from what `config` makes of the terminal
/// and reply sinks, the terminal sink calling `wake` for each terminal event, and the replies and
/// the store's changes reach the state through `deliver`. `changed` beats once each change the
/// link hears is in the state, a terminal's output once the window took it, so a request waiting
/// for the screen wakes for it even in a covered window, which draws no frame.
pub fn connect(
    store: &Store,
    last_profile: LastProfile,
    config: impl FnOnce(TerminalSink, ReplySink) -> LinkConfig,
    changed: Pulse,
    wake: impl Fn() + Send + Sync + 'static,
    deliver: impl Fn(UpdateIf) + Send + Sync + 'static,
) -> (Links, Subscription) {
    let terminals = TerminalInbox::beating(changed.clone());
    let deliver = Arc::new(deliver);
    let replied = deliver.clone();
    let replied_here = deliver.clone();
    let config = config(
        terminals.sink(wake),
        reply_sink(move |update| replied(update)),
    );
    let (instance, wall, system) = (
        config.instance.clone(),
        config.wall.clone(),
        config.system.clone(),
    );
    let machine = config.for_machine(
        terminals.machine_sink(),
        reply_sink(move |update| replied_here(update)),
    );
    let links = Links {
        home: Link::start(config, store.clone()),
        machine: Link::start(machine, store.clone()),
    };
    deliver(Box::new(move |state, _| {
        state.use_system_probe(system);
        false
    }));
    let window = bind(
        store,
        links.commands(),
        terminals,
        wall,
        instance,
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

/// The app's links: to the daemon on its port, and, while that daemon relays the app to a home
/// elsewhere, to the same daemon for the terminals that run on this machine.
pub struct Links {
    pub home: Link,
    pub machine: Link,
}

impl Links {
    pub fn commands(&self) -> (Commands, Commands) {
        (self.home.commands(), self.machine.commands())
    }
}

fn poll(state: &mut State, now: f64, tx: &mut Tx) -> bool {
    let typing = keys::keyboard_terminal(state, tx);
    let recounted = state.terminals.drain(typing.as_deref(), tx);
    let recounted =
        held_shell::follow(state, tx) | asks::panel::follow_drawn(state, tx) | recounted;
    let said = state.terminals.take_said();
    let told = said.is_some();
    if let Some(said) = said {
        state.window.notify(said, tx);
    }
    let answered = requests::drain(state, tx);
    asks::save_drafts(state, now, tx);
    let unanswered = asks::give_up_unanswered(state, now, tx);
    view::keep_writing(state, now, tx);
    annotations::draft::follow(state, tx);
    let expired = annotations::draft::expire(state, now) | annotations::draft::due(state, now, tx);
    let launched = picker::follow(state, tx)
        | launch_desktop::poll(state, tx)
        | launcher::follow_highlight(state, answered, tx);
    let browsed = launcher::tick(state, tx) | opener::browse_due(state, tx);
    let pictured = markdown::follow_images(state, now, tx)
        | harness::logo::poll(state, tx)
        | view::follow_sounds(state, tx);
    let reviewed = review::follow(state, tx);
    let noted = notebook::follow(state, now, tx);
    let drafted = markdown::drafts::follow(state, now, tx)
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
    let pulsed = asks::motion::poll(state, now, tx);
    let drains = sidebar::follow_countdowns(state, state.wall_ms())
        | desktop::follow_settling(state, state.wall_ms());
    let greeted = whats_new::greet(state, tx);
    let settings =
        settings::poll(state, now, tx) | crew::poll(state, now, tx) | chief::poll(state, tx);
    let updating = update_run::poll(state, now, tx)
        | outpost_updates::poll(state, now, tx)
        | harness::codex::poll(state, tx)
        | shell::follow_details(state)
        | home::pull_requests::poll(state, now);
    let automated = automations::poll(state, now, tx);
    machines::poll(state, now, tx);
    let pointed =
        callouts::poll(state, tx) | desktop::header_pop::follow_hosts(state) | hints::follow(state);
    let reported = diagnostic_report::poll(state, now, tx);
    presence::follow(state);
    let expired = shell::expire(state, now, tx) || expired;
    desktop::header_pop::preview_marks(state);
    let artifacts = artifact::feeds::poll(state);
    let browsed_pages = browser::follow(state, tx);
    let scrolled_chat = chat::follow_scroll(state);
    let launch_tiles = launch_tile::poll(state, now, tx);
    let scripted = view::follow_scripts(state, now, tx);
    asks::panel::follow_view(state, tx);
    expired
        || unanswered
        || scripted
        || pulsed
        || automated
        || settings
        || updating
        || pointed
        || greeted
        || reported
        || recounted
        || browsed_pages
        || artifacts
        || scrolled_chat
        || told
        || aged
        || answered
        || browsed
        || launched
        || pictured
        || reviewed
        || noted
        || drafted
        || drains
        || launch_tiles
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
    .on_ime(keys::on_ime)
    .on_field_key(keys::on_field_key)
    .on_open_url(open_link)
    .on_modifiers(keys::on_modifiers)
    .on_focus(shell::app_focused)
    .on_visibility(presence::visibility)
    .on_input(presence::input)
}

/// The app as every window runs it, and as `App::headless_runtime` runs it in tests.
pub fn app() -> rune::App<State> {
    build_app(State::default)
}

/// The app of a window that shows one popped-out tile, `size` points large;
/// `desktop::Setup` makes a bound window of it a tile window. Closing it hides it, keeping its
/// state for the next tile.
pub fn tile_window_app(size: (f32, f32)) -> rune::App<State> {
    rune::App::new(AppSpec {
        on_key: Some(keys::on_key),
        poll: Some(poll),
        fonts: attn_ui::FONTS,
        families: attn_ui::FAMILIES,
        min_size: Some((320.0, 200.0)),
        ..AppSpec::new("attn", size, State::default, desktop::windows_view)
    })
    .compositor(screen::Screens::default())
    .on_ime(keys::on_ime)
    .on_field_key(keys::on_field_key)
    .on_modifiers(keys::on_modifiers)
    .on_input(presence::input)
    .on_focus(desktop::window_focus)
    .on_quit(desktop::tile_window_quits)
    .on_close(desktop::tile_window_closed)
    .keep_running()
}

impl State {
    /// Lets this main window open tile windows through `opener`; `main` hands it their changes.
    pub fn open_tile_windows(&mut self, opener: Arc<dyn desktop::Opener>, main: desktop::Deliver) {
        self.window.desk.windows.opener = Some(opener);
        self.window.desk.windows.main = Some(main);
        desktop::follow_windows(self);
    }

    /// Keeps the menu bar's key equivalents on the keys the keymap gives their actions.
    pub fn follow_menus(&mut self, menus: Menus) {
        menus(&self.keymap);
        self.menus = Some(menus);
    }
}

fn quit(state: &mut State, tx: &mut Tx) {
    frame::save(state, tx);
    browser::quit();
    instance::remove_app_pid();
    frame_recorder::stop();
}

/// The person closed the main window. On macOS it hides while a tile window shows, and comes
/// back when the app is reopened or the last tile window goes; otherwise the app quits.
fn main_closed(state: &mut State, tx: &mut Tx) {
    let windows = &mut state.window.desk.windows;
    if rune::KeyPlatform::current() == rune::KeyPlatform::Mac && windows.shows_a_window() {
        windows.main_hidden = true;
    } else {
        tx.quit();
    }
}

/// The app was reopened (its Dock icon clicked, or opened again): the main window comes
/// forward, whether or not a tile window shows.
fn main_reopened(state: &mut State, _: bool, _: &mut Tx) -> bool {
    state.window.desk.windows.main_hidden = false;
    frame::open_main();
    true
}

/// The app with its window, reopened where it last closed in the prefs `bundle_id` names, and
/// the items it adds to the macOS menu bar.
pub fn native_app(bundle_id: &str) -> rune::App<State> {
    let app = build_app(State::native)
        .compositor(screen::Screens::default())
        .playground(attn_ui::playground());
    let app = frame::restored(app, bundle_id)
        .keep_running()
        .on_close(main_closed)
        .on_reopen(main_reopened)
        .on_quit(quit);
    menu_items(&Keymap::default())
        .into_iter()
        .fold(app, |app, item| app.menu_item(item))
}

/// The items attn adds to the macOS menu bar, each running an action, with the keys `keymap`
/// binds Stop Countdown to: AppKit takes ⌘. before any view, so its item is how its keys
/// arrive, and the window still hears them first.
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
