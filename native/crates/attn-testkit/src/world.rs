use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use attn_app::State;
use attn_app::screen::Screens;
use attn_client::{
    Clock, Connection, Frame, Link, LinkConfig, ManualClock, Parked, Performance, Pulse, Store,
    Subscription, TerminalEvent,
};
use rune::{Chord, Env, Key, KeyEvent, Mods, Runtime, Tx};

use attn_app::automation::AppHooks;
use attn_automation::Attempt;
use serde_json::Value;

use crate::daemon::{CLIENT_TOKEN, Daemon, INSTANCE};
use crate::screen::{Screen, Target};

/// A wire test's settle takes milliseconds; one that has not gone quiet after this long is
/// stuck, and the test says where.
const STUCK: Duration = Duration::from_secs(10);
/// Settles a window takes to land its motion. What a settle lands can set more going: the app
/// answers the layout it reports, or text draws its masks a frame after it lands. The wire suite
/// needs 3 at most (measured). A loop or a playing video never lands, and stops landing here.
pub(crate) const LANDING_SETTLES: usize = 8;
/// Frames a window can owe in one zero-time exchange before it is stuck in a repaint or
/// immediate-wake loop. On `module_draw::a_full_page_stays_drawn_while_much_of_it_is_erased_or_moved`,
/// 386 to 479 frames were measured at normal speed and 642 with a quarter of the placing time, and
/// a slower machine takes more. A real spin trips this limit cleanly in ~71 s instead of hanging.
pub(crate) const OWED_FRAMES: usize = 8192;
pub const VIEWPORT: (f32, f32) = (960.0, 640.0);

/// The wall clock when every world starts: 2026-11-12T09:00:00Z.
pub const WALL_START_MS: i64 = 1_794_474_000_000;

fn wall_clock(ms: &Arc<AtomicI64>) -> attn_app::WallClock {
    let ms = ms.clone();
    attn_app::WallClock::new(move || ms.load(Ordering::SeqCst))
}

/// The computer the app runs on, as its system counts the person: when they last gave any app
/// an input, on the wall clock, whether its screen is locked, and whether it lacks a program that
/// plays sound. The person launched the app when the world starts, and every input to the app is
/// input to the computer.
#[derive(Clone)]
struct Computer {
    wall_ms: Arc<AtomicI64>,
    input_at_ms: Arc<AtomicI64>,
    locked: Arc<AtomicBool>,
    lacks_sound_player: Arc<AtomicBool>,
}

impl Computer {
    fn new(wall_ms: &Arc<AtomicI64>) -> Computer {
        Computer {
            wall_ms: wall_ms.clone(),
            input_at_ms: Arc::new(AtomicI64::new(wall_ms.load(Ordering::SeqCst))),
            locked: Arc::default(),
            lacks_sound_player: Arc::default(),
        }
    }

    fn heard_input(&self) {
        self.input_at_ms
            .store(self.wall_ms.load(Ordering::SeqCst), Ordering::SeqCst);
    }

    fn probe(&self) -> attn_client::SystemProbe {
        let computer = self.clone();
        attn_client::SystemProbe::new(move || {
            let idle = computer.wall_ms.load(Ordering::SeqCst)
                - computer.input_at_ms.load(Ordering::SeqCst);
            attn_client::SystemPresence {
                idle: Some(Duration::from_millis(idle.max(0) as u64)),
                locked: computer.locked.load(Ordering::SeqCst),
            }
        })
    }
}

/// The app on a windowless `Runtime`, with its real link connected to a scripted daemon over
/// loopback. Time moves only when the test calls `advance`.
pub struct World {
    pub daemon: Daemon,
    /// The daemon of the machine the app runs on, when `daemon` relays the app to a home
    /// elsewhere (`World::start_relaying`).
    pub machine: Option<Daemon>,
    /// The clipboard the app copies to and pastes from, in place of the system's.
    pub clipboard: rune::clipboard::MemoryClipboard,
    /// What the app's link answers the daemon's performance requests with.
    pub performance: Performance,
    /// The user's folders the app saves into: `Downloads` and `home` under one temporary folder.
    files: tempfile::TempDir,
    path_requests: Vec<rune::PathRequest>,
    runtime: Runtime<State>,
    readbacks: crate::frames::Readbacks,
    screens: Screens,
    covered: bool,
    terminal_frames: usize,
    reader: rune::AccessibilityLink,
    window_frames: usize,
    link: Option<Link>,
    /// The link to the daemon of the machine the app runs on, which connects only while the
    /// daemon on the app's port relays the app to a home elsewhere.
    machine_link: Option<Link>,
    _window: Subscription,
    inbox: Arc<Mutex<Vec<attn_app::UpdateIf>>>,
    frames: Arc<Mutex<Vec<Frame>>>,
    terminals: attn_app::TerminalInbox,
    clock: ManualClock,
    wall_ms: Arc<AtomicI64>,
    computer: Computer,
    pulse: Pulse,
    store: Store,
    data_dir: std::path::PathBuf,
    orders: crate::tiles::Orders,
    tiles: Vec<crate::tiles::TileRuntime>,
    capture_window: Arc<crate::capture::HeadlessPanel>,
    capture: Option<crate::capture::CaptureRuntime>,
    /// The tile window that has the keyboard, by key; none while the main window has it.
    keyboard: Option<String>,
    focus_trail: Option<Vec<Option<String>>>,
    played_sounds: Arc<Mutex<Vec<attn_app::audio::PlayRequest>>>,
}

struct RecordingPlayer {
    played: Arc<Mutex<Vec<attn_app::audio::PlayRequest>>>,
    computer: Computer,
}

impl attn_app::audio::SoundPlayer for RecordingPlayer {
    fn play(&self, request: &attn_app::audio::PlayRequest) {
        self.played.lock().unwrap().push(request.clone());
    }

    fn can_play(&self) -> bool {
        !self.computer.lacks_sound_player.load(Ordering::SeqCst)
    }
}

type OnKey = fn(&mut State, &KeyEvent, &mut Tx) -> bool;

/// The app's own key handler, which [`heard`] stands in for.
static APP_ON_KEY: OnceLock<OnKey> = OnceLock::new();

thread_local! {
    /// The app's key handler left the last key it heard.
    static LEFT: Cell<bool> = const { Cell::new(false) };
    /// What happens once before the app's key handler hears the next key.
    static BEFORE_KEY: RefCell<Option<Box<dyn FnOnce()>>> = const { RefCell::new(None) };
}

/// The app's key handler, noting the keys it leaves: macOS's menu bar acts on a standard
/// item's key, such as Window > Close's ⌘W, only when the window leaves it.
fn heard(state: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if let Some(deliver) = BEFORE_KEY.take() {
        deliver();
    }
    let took = APP_ON_KEY.get().expect("the app's key handler")(state, ev, tx);
    LEFT.set(!took);
    took
}

/// What a gesture can do to a window of the app: the main window's or a tile window's, or the
/// Quick Capture panel's, whose state is `S`.
pub struct Driver<'a, S: 'static = State> {
    pub runtime: &'a mut Runtime<S>,
}

impl Driver<'_, State> {
    /// Opens a link with the app, as the system hands one to `App::on_open_url`.
    pub fn open_link(&mut self, url: &str) {
        self.runtime
            .update(|state, tx| attn_app::open_link(state, url, tx));
    }
}

impl<S: 'static> Driver<'_, S> {
    /// Changes the window's state as a handler would.
    pub fn update(&mut self, f: impl FnOnce(&mut S, &mut Tx)) {
        self.runtime.update(f);
    }

    /// Resizes the window to `size` points on the display it is on, as the person drags its
    /// edge.
    pub fn resize(&mut self, size: (f32, f32)) {
        let scale = self.runtime.window_scale();
        self.runtime.set_viewport(size, scale);
    }

    /// Presses a key, as the window hears it from the keyboard.
    pub fn key(&mut self, ev: KeyEvent) {
        attn_app::acts::acted_now();
        self.runtime.key(ev);
    }

    /// Presses `chord` as this platform's keyboard sends it: "mod+shift+k" is ⇧⌘K on macOS
    /// and Ctrl+Shift+K on Linux.
    pub fn press(&mut self, chord: &str) {
        let chord = Chord::parse(chord).unwrap_or_else(|why| panic!("{why}"));
        self.key(key_event(&chord));
    }

    /// Types `text` one character at a time.
    pub fn type_text(&mut self, text: &str) {
        for c in text.chars() {
            self.key(KeyEvent {
                key: Key::Text(c.to_string()),
                mods: Mods::default(),
            });
        }
    }

    /// Clicks the element `target` names.
    pub fn click(&mut self, target: Target) {
        let screen = Screen(attn_automation::tree(self.runtime));
        let key = screen
            .get(target.clone())
            .key
            .unwrap_or_else(|| panic!("{target:?} has no key to click by:\n{screen}"));
        let (x, y) = self
            .runtime
            .find(&key)
            .unwrap_or_else(|| panic!("{key} is not laid out:\n{screen}"));
        self.click_at((x, y));
    }

    /// Right-clicks the element `target` names, as the secondary button presses and lets go on
    /// it.
    pub fn right_click(&mut self, target: Target) {
        self.click_with(rune::PointerButton::Secondary, target);
    }

    /// Clicks the element `target` names with the middle button.
    pub fn middle_click(&mut self, target: Target) {
        self.click_with(rune::PointerButton::Middle, target);
    }

    fn click_with(&mut self, button: rune::PointerButton, target: Target) {
        let screen = Screen(attn_automation::tree(self.runtime));
        let key = screen
            .get(target.clone())
            .key
            .unwrap_or_else(|| panic!("{target:?} has no key to click by:\n{screen}"));
        let (x, y) = self
            .runtime
            .find(&key)
            .unwrap_or_else(|| panic!("{key} is not laid out:\n{screen}"));
        attn_app::acts::acted_now();
        self.runtime.pointer_move(x, y);
        self.runtime.button_down(x, y, button);
        self.runtime.button_up(x, y, button);
    }

    /// Presses and lets go at `at` in window points.
    pub fn click_at(&mut self, at: (f32, f32)) {
        attn_app::acts::acted_now();
        self.runtime.pointer_down(at.0, at.1);
        self.runtime.pointer_up(at.0, at.1);
    }

    /// Presses the element `target` names, drags to `to` in window points, and lets go there.
    pub fn drag(&mut self, target: Target, to: (f32, f32)) {
        self.drag_over(target, to);
        self.release(to);
    }

    /// Moves the held pointer to `at` in window points.
    pub fn move_to(&mut self, at: (f32, f32)) {
        self.runtime.pointer_move(at.0, at.1);
        crate::frames::draw(self.runtime, 0.0);
    }

    /// Holds down `mods`, or lets go of the modifiers with `Mods::default()`.
    pub fn hold(&mut self, mods: rune::Mods) {
        self.runtime
            .physical_input(rune::PhysicalInput::Modifiers(mods));
    }

    /// Lets go of the pointer at `at`.
    pub fn release(&mut self, at: (f32, f32)) {
        self.runtime.pointer_up(at.0, at.1);
    }

    /// Presses the element `target` names and drags to `to` in window points, still held.
    pub fn drag_over(&mut self, target: Target, to: (f32, f32)) {
        let screen = Screen(attn_automation::tree(self.runtime));
        let key = screen
            .get(target.clone())
            .key
            .unwrap_or_else(|| panic!("{target:?} has no key to drag by:\n{screen}"));
        let (x, y) = self
            .runtime
            .find(&key)
            .unwrap_or_else(|| panic!("{key} is not laid out:\n{screen}"));
        self.drag_from((x, y), to);
    }

    /// Presses at `from` and drags to `to`, both in window points, still held.
    pub fn drag_from(&mut self, from: (f32, f32), to: (f32, f32)) {
        let (x, y) = from;
        attn_app::acts::acted_now();
        self.runtime.pointer_down(x, y);
        crate::frames::draw(self.runtime, 0.0);
        let steps = 4;
        for i in 1..=steps {
            let f = i as f32 / steps as f32;
            self.runtime
                .pointer_move(x + (to.0 - x) * f, y + (to.1 - y) * f);
            crate::frames::draw(self.runtime, 0.0);
        }
    }
}

/// The key event the keyboard sends for `chord` on this platform.
pub fn key_event(chord: &Chord) -> KeyEvent {
    attn_automation::key_event(chord, crate::platform()).unwrap_or_else(|why| panic!("{why}"))
}

/// An element as a screen reader heard it change: its text, and its caret as (line, character).
#[derive(Debug)]
pub struct Heard {
    pub value: String,
    pub caret: Option<(usize, usize)>,
}

fn scripted_app(prefs: rune::prefs::Prefs) -> rune::App<State> {
    attn_app::use_prefs(prefs);
    attn_app::app()
}

/// How far a wash reaches past its words, at most.
const WASH_PAD: f32 = 2.0;

impl World {
    /// Starts the app against `daemon` and returns once both are quiet: after the handshake,
    /// or after the app gave up on the daemon.
    /// The app on a machine whose daemon, `daemon`, relays it to a home elsewhere
    /// (`Daemon::relaying_to`), with `machine` serving the terminals that run on this machine.
    pub fn start_relaying(daemon: Daemon, machine: Daemon, size: (f32, f32)) -> World {
        World::relaying(daemon, machine, size, None)
    }

    /// [`World::start_relaying`] keeping the app's data under `data_dir`, so it starts with what
    /// an earlier world on the same folder left there.
    pub fn start_relaying_in(
        daemon: Daemon,
        machine: Daemon,
        size: (f32, f32),
        data_dir: std::path::PathBuf,
    ) -> World {
        World::relaying(daemon, machine, size, Some(data_dir))
    }

    fn relaying(
        daemon: Daemon,
        machine: Daemon,
        size: (f32, f32),
        data_dir: Option<std::path::PathBuf>,
    ) -> World {
        World::start_with(
            daemon.serving_machine(&machine),
            Some(machine),
            size,
            scripted_app(attn_app::whats_new::seen_prefs()),
            INSTANCE,
            data_dir,
        )
    }

    pub fn start(daemon: Daemon) -> World {
        World::start_sized(daemon, VIEWPORT)
    }

    /// [`World::start`] with a window `size` points wide and tall.
    pub fn start_sized(daemon: Daemon, size: (f32, f32)) -> World {
        World::start_with(
            daemon,
            None,
            size,
            scripted_app(attn_app::whats_new::seen_prefs()),
            INSTANCE,
            None,
        )
    }

    /// [`World::start`] keeping its instance data under `data_dir`, so a later world on the same
    /// folder sees what an earlier run cached on disk.
    pub fn start_with_data_dir(daemon: Daemon, data_dir: std::path::PathBuf) -> World {
        World::start_with(
            daemon,
            None,
            VIEWPORT,
            scripted_app(attn_app::whats_new::seen_prefs()),
            INSTANCE,
            Some(data_dir),
        )
    }

    /// [`World::start`] for an app of `instance`, against a daemon of the same instance.
    pub fn start_as_instance(daemon: Daemon, instance: &str) -> World {
        World::start_with(
            daemon.instance(instance),
            None,
            VIEWPORT,
            scripted_app(attn_app::whats_new::seen_prefs()),
            instance,
            None,
        )
    }

    /// [`World::start`] for someone whose app settings are `prefs`, such as a first launch's
    /// empty store or a file an earlier world saved to.
    pub fn start_with_prefs(daemon: Daemon, prefs: rune::prefs::Prefs) -> World {
        World::start_with(daemon, None, VIEWPORT, scripted_app(prefs), INSTANCE, None)
    }

    pub fn launch_native_app(daemon: Daemon, prefs: rune::prefs::Prefs) -> World {
        let app = attn_app::native_app("com.attn.wire", prefs);
        World::start_with(daemon, None, VIEWPORT, app, INSTANCE, None)
    }

    /// [`World::start_with_prefs`] with a window `size` points wide and tall.
    pub fn start_sized_with_prefs(
        daemon: Daemon,
        size: (f32, f32),
        prefs: rune::prefs::Prefs,
    ) -> World {
        World::start_with(daemon, None, size, scripted_app(prefs), INSTANCE, None)
    }

    fn start_with(
        daemon: Daemon,
        machine: Option<Daemon>,
        size: (f32, f32),
        app: rune::App<State>,
        instance: &str,
        custom_data_dir: Option<std::path::PathBuf>,
    ) -> World {
        crate::machine::settle();
        attn_app::use_hour_cycle(attn_app::HourCycle::TwentyFour);
        attn_app::record_editor_launches();
        attn_app::record_system_links();
        let files = tempfile::tempdir().expect("a temporary folder for the user's files");
        std::fs::create_dir(files.path().join("Downloads")).expect("a Downloads folder");
        attn_app::use_folders(attn_app::Folders {
            downloads: Some(files.path().join("Downloads")),
            home: Some(files.path().join("home")),
        });
        let data_dir = custom_data_dir.unwrap_or_else(|| files.path().join("data"));
        let store = Store::default();
        let pulse = daemon.pulse();
        let inbox: Arc<Mutex<Vec<attn_app::UpdateIf>>> = Arc::default();
        let frames: Arc<Mutex<Vec<Frame>>> = Arc::default();
        let clock = ManualClock::default();
        let wall_ms = Arc::new(AtomicI64::new(WALL_START_MS));
        let computer = Computer::new(&wall_ms);
        let received = frames.clone();
        let terminals = attn_app::TerminalInbox::default();
        let to_app = {
            let pulse = pulse.clone();
            terminals.sink(move || pulse.beat())
        };
        let shared = Arc::new(attn_app::AppStore::for_instance(instance));
        let deliver: attn_app::DeliverIf = {
            let (inbox, pulse) = (inbox.clone(), pulse.clone());
            Arc::new(move |update: attn_app::UpdateIf| {
                inbox.lock().unwrap().push(update);
                pulse.beat();
            })
        };
        shared.register_main(deliver.clone());
        let answers = attn_app::reply_sink(shared.clone());
        let performance = Performance::default();
        let to_app_here = terminals.machine_sink();
        let received_here = frames.clone();
        let answers_here = attn_app::reply_sink(shared.clone());
        let config = LinkConfig {
            daemon: daemon.address().to_string(),
            reach: attn_client::Reach::Home,
            client_token: CLIENT_TOKEN.into(),
            host_token: None,
            instance: instance.into(),
            browser_host: false,
            profile_id: None,
            client_id: "wire-client".into(),
            app_pid: std::process::id(),
            clock: Clock::Manual(clock.clone()),
            wall: wall_clock(&wall_ms),
            system: computer.probe(),
            pulse: pulse.clone(),
            terminals: Box::new(move |event| {
                if let TerminalEvent::Frame(frame) = &event {
                    received.lock().unwrap().push(frame.clone());
                }
                to_app(event);
            }),
            replies: answers,
            start_daemon: Some(daemon.starter()),
            migration_marker: Some(daemon.migration_marker()),
            performance: performance.clone(),
        };
        let machine_config = machine.is_some().then(|| {
            config.for_machine(
                Box::new(move |event| {
                    if let TerminalEvent::Frame(frame) = &event {
                        received_here.lock().unwrap().push(frame.clone());
                    }
                    to_app_here(event);
                }),
                answers_here,
            )
        });
        let link = Link::start(config, store.clone());
        let machine_link = machine_config.map(|cfg| Link::start(cfg, store.clone()));
        let machine_commands = machine_link
            .as_ref()
            .map(Link::commands)
            .unwrap_or_default();
        let window = attn_app::bind(
            shared,
            &store,
            (link.commands(), machine_commands),
            terminals.clone(),
            wall_clock(&wall_ms),
            attn_app::LastProfile::in_dir(&data_dir),
            move |update: attn_app::Update| {
                deliver(Box::new(move |state, tx| {
                    update(state, tx);
                    true
                }))
            },
        );
        let env = Env {
            system_dark: true,
            scale: 2.0,
        };
        let mut runtime = app.headless_runtime(size, env);
        crate::machine::frame_window(&mut runtime);
        runtime.set_in_window_popup_menus(true);
        runtime.set_key_platform(crate::platform());
        APP_ON_KEY.get_or_init(|| runtime.on_key.expect("the app hears keys"));
        runtime.on_key = Some(heard);
        let clipboard = rune::clipboard::memory();
        runtime.use_clipboard(&clipboard);
        let orders = crate::tiles::Orders {
            list: Arc::default(),
            pulse: pulse.clone(),
        };
        {
            let opener = Arc::new(crate::tiles::HeadlessOpener(orders.clone()));
            runtime.update(move |state, _| state.open_tile_windows(opener));
        }
        let capture_window = crate::capture::HeadlessPanel::new(pulse.clone());
        let played_sounds: Arc<Mutex<Vec<attn_app::audio::PlayRequest>>> = Arc::default();
        {
            let window: Arc<dyn attn_app::quick_capture::Window> = capture_window.clone();
            let data_dir = data_dir.clone();
            let system = computer.probe();
            let player: Arc<dyn attn_app::audio::SoundPlayer> = Arc::new(RecordingPlayer {
                played: played_sounds.clone(),
                computer: computer.clone(),
            });
            runtime.update(move |state, _| {
                state.use_quick_capture(window, &data_dir);
                state.quick_capture_runs();
                state.use_system_probe(system);
                state.use_sound_player(player);
                state.cache_logos_in(data_dir.join("cache").join("harness-logos"));
                state.copy_drafts_in(&data_dir);
                state.log_input_to(&data_dir.join("debug"));
            });
        }
        let readbacks = crate::frames::Readbacks::of(&mut runtime);
        let mut world = World {
            performance,
            files,
            path_requests: Vec::new(),
            daemon,
            machine,
            clipboard,
            runtime,
            readbacks,
            screens: Screens::default(),
            covered: false,
            terminal_frames: 0,
            reader: rune::AccessibilityLink::new(),
            window_frames: 0,
            link: Some(link),
            machine_link,
            _window: window,
            inbox,
            frames,
            terminals,
            clock,
            wall_ms,
            computer,
            pulse,
            store,
            data_dir,
            orders,
            tiles: Vec::new(),
            capture_window,
            capture: None,
            keyboard: None,
            focus_trail: None,
            played_sounds,
        };
        world.settle();
        world
    }

    /// The person resizes the window to `size` points wide and tall, then settles.
    pub fn resize(&mut self, size: (f32, f32)) {
        self.computer.heard_input();
        Driver {
            runtime: &mut self.runtime,
        }
        .resize(size);
        self.settle();
    }

    /// The person resizes the window to `size` points wide and tall, and it draws one frame.
    pub fn resize_one_frame(&mut self, size: (f32, f32)) {
        self.computer.heard_input();
        Driver {
            runtime: &mut self.runtime,
        }
        .resize(size);
        self.next_frame();
    }

    /// The window's own controls take `leading` points of the title bar's leading edge, as a
    /// macOS window reports its traffic lights (0 in full screen), and `trailing` points of its
    /// trailing edge, as Rune's own Linux frame reports its caption buttons, then the window
    /// settles.
    pub fn window_controls_take(&mut self, leading: f32, trailing: f32) {
        let mut insets = self.runtime.chrome_insets();
        insets.leading = leading;
        insets.trailing = trailing;
        self.runtime.set_chrome_insets(insets);
        self.settle();
    }

    /// The system's Reduce Motion preference turns on, then the window settles.
    pub fn reduce_motion(&mut self) {
        self.runtime.set_system_reduced_motion(true);
        self.settle();
    }

    /// The person goes to another app's window, so the main window loses focus.
    pub fn leave_window(&mut self) {
        self.runtime.window_focus(false);
        self.settle();
    }

    /// The OS gives or takes focus on the main window, then settles.
    pub fn focus_window(&mut self, focused: bool) {
        self.runtime.window_focus(focused);
        self.settle();
    }

    /// The OS gives or takes focus on popped-out tile window `key`, then settles.
    pub fn focus_tile_window(&mut self, key: &str, focused: bool) {
        self.tile_mut(key).runtime.window_focus(focused);
        self.settle();
    }

    /// Takes and clears the sound cues played on the main window so far.
    pub fn take_played_sounds(&self) -> Vec<attn_app::audio::PlayRequest> {
        std::mem::take(&mut *self.played_sounds.lock().unwrap())
    }

    /// Presses `ev` as macOS's menu bar hands the window the key of a standard item, such as
    /// Window > Close's ⌘W or Edit > Redo's ⇧⌘Z, then settles. True when the app left the key,
    /// so the item acts: Close closes the window, and with the only window the app quits.
    pub fn press_menu_key(&mut self, ev: KeyEvent) -> bool {
        self.computer.heard_input();
        LEFT.set(false);
        attn_app::acts::acted_now();
        self.runtime.key(ev);
        self.settle();
        LEFT.get()
    }

    /// Runs a user action, then returns once the app's poll has seen what the action changed
    /// and the app and the daemon have stopped exchanging messages. Rune polls at the start of
    /// a frame, before its input, as a window's next frame after a keystroke does.
    pub fn gesture(&mut self, f: impl FnOnce(&mut Driver)) {
        self.computer.heard_input();
        f(&mut Driver {
            runtime: &mut self.runtime,
        });
        self.settle();
        self.main_frame(0.0);
        self.settle();
    }

    /// Runs a user action as a window at rest takes it, then settles: the frame that takes the
    /// input polls before it, and no later frame comes unless what the input changed asks for
    /// one. Unlike [`Self::gesture`], no extra frame lets the app's poll see the change.
    pub fn input_at_rest(&mut self, f: impl FnOnce(&mut Driver)) {
        self.computer.heard_input();
        f(&mut Driver {
            runtime: &mut self.runtime,
        });
        self.settle();
    }

    /// Types `text` while the daemon sends `frame`, which the app's link hears after the
    /// window's frame took the terminals' events and before its key handler runs: output that
    /// arrived before the key left, which the window takes only on its next frame.
    pub fn type_while_earlier_output_arrives(&mut self, frame: Vec<u8>, text: &str) {
        self.computer.heard_input();
        let (key_started, await_key) = std::sync::mpsc::channel();
        let (output_queued, await_output) = std::sync::mpsc::channel();
        BEFORE_KEY.set(Some(Box::new(move || {
            key_started.send(()).unwrap();
            await_output.recv_timeout(STUCK).unwrap();
        })));
        std::thread::scope(|scope| {
            let daemon = &self.daemon;
            let terminals = self.terminals.clone();
            let pulse = &self.pulse;
            scope.spawn(move || {
                await_key.recv_timeout(STUCK).unwrap();
                daemon.emit_frame(frame);
                loop {
                    let seen = pulse.count();
                    if !terminals.is_empty() {
                        break;
                    }
                    assert!(
                        pulse.wait_past(seen, STUCK),
                        "the app link never queued the output"
                    );
                }
                output_queued.send(()).unwrap();
            });
            Driver {
                runtime: &mut self.runtime,
            }
            .type_text(text);
            crate::frames::draw(&mut self.runtime, 0.0);
        });
        self.settle();
    }

    /// Runs a user action in the frame that takes `event`, which the daemon sends first: the
    /// app's link has queued it for the window, and no frame drew it, when the action's input
    /// reaches the window. Then returns as [`Self::gesture`] does.
    pub fn gesture_while_daemon_sends(
        &mut self,
        event: impl serde::Serialize,
        f: impl FnOnce(&mut Driver),
    ) {
        self.daemon.emit(event);
        loop {
            let seen = self.pulse.count();
            if !self.inbox.lock().unwrap().is_empty() {
                break;
            }
            assert!(
                self.pulse.wait_past(seen, STUCK),
                "the app link never queued the daemon's event"
            );
        }
        self.gesture(f);
    }

    /// Delivers a daemon event through the link and draws one frame without advancing time
    /// or settling any follow-up wakes.
    pub fn deliver_one_frame(&mut self, event: impl serde::Serialize) {
        self.daemon.emit(event);
        self.next_frame();
    }

    /// Draws one frame without advancing time or settling any follow-up wakes, once the daemon
    /// has heard everything the app sent and the link has taken in what the daemon sent back:
    /// a daemon that answers each message before the window's next frame.
    pub fn next_frame(&mut self) {
        self.await_heard();
        self.await_delivery();
        let updates = std::mem::take(&mut *self.inbox.lock().unwrap());
        for update in updates {
            self.runtime.update_if(update);
        }
        self.main_frame(0.0);
    }

    /// Runs a user action while something moves and draws the frame that takes it: unlike
    /// [`Self::gesture`], the motion goes on.
    pub fn gesture_in_motion(&mut self, f: impl FnOnce(&mut Driver)) {
        self.computer.heard_input();
        f(&mut Driver {
            runtime: &mut self.runtime,
        });
        self.main_frame(0.0);
    }

    /// Plays `by` of the window's motion at 60 frames a second and lands none of it.
    pub fn play(&mut self, by: Duration) {
        for _ in 0..(by.as_secs_f64() * 60.0).round() as usize {
            self.main_frame(1.0 / 60.0);
        }
    }

    /// Hears what the daemon sent as a covered window does: it polls, and the view waits for the
    /// frame that uncovers it.
    pub fn wake_covered(&mut self) {
        self.await_heard();
        self.await_delivery();
        let updates = std::mem::take(&mut *self.inbox.lock().unwrap());
        for update in updates {
            self.runtime.update_if(update);
        }
        self.runtime.covered_wake();
    }

    /// Has an agent ask for `request` while nobody is at the windows, and returns the app's answer
    /// once they rest, or none when they rest without one. The answer to a press at a point waits
    /// on a read that a read asked for: a window draws a frame for that, but a windowless
    /// `Runtime` does not report it, so each window draws one more after such a press.
    pub fn agent_asks(
        &mut self,
        request: attn_protocol::TileRequestMessage,
    ) -> Option<crate::daemon::Request> {
        let id = request.request_id.clone();
        let points = request.action == attn_protocol::TileAction::Press && request.keys.is_none();
        self.daemon.emit(request);
        self.settle();
        if points {
            self.main_frame(0.0);
            for tile in &mut self.tiles {
                tile.advance(Duration::ZERO);
            }
        }
        self.await_heard();
        (self.daemon.sent_of("tile_result").into_iter()).find(|r| r["request_id"] == id.as_str())
    }

    /// Returns once the daemon has heard every message the app's link sent it.
    fn await_heard(&self) {
        loop {
            let seen = self.pulse.count();
            let (link, daemon) = (self.link().traffic(), self.daemon.traffic());
            if link.connection != daemon.connection as u64
                || daemon.cut
                || link.sent <= daemon.received
            {
                return;
            }
            assert!(
                self.pulse.wait_past(seen, STUCK),
                "the daemon did not hear what the app sent after {STUCK:?}: link {link:?}, daemon {daemon:?}",
            );
        }
    }

    /// Returns once nothing is in flight: every message each side sent has been handled, the
    /// window has drawn what the link delivered with its motion landed and every module screen's
    /// items placed, and the link waits on the socket or on a time the clock has not reached.
    pub fn settle(&mut self) {
        self.exchange(None);
    }

    /// Settles until `done` holds, waiting between tries for the pulse a change beats: for what
    /// reaches the app or the daemon on a socket of its own, such as an artifact's `/events`.
    pub fn settle_until(&mut self, what: &str, done: impl Fn(&World) -> bool) {
        loop {
            let seen = self.pulse.count();
            self.settle();
            if done(self) {
                return;
            }
            assert!(
                self.pulse.wait_past(seen, STUCK),
                "nothing changed for {STUCK:?} while waiting for {what}\n{}",
                self.screen()
            );
        }
    }

    /// Draws the window's last frame on a GPU and settles, so a picture the app asked for of the
    /// frame as it shows is taken. A terminal's text is not in it: the app draws that itself.
    pub fn present(&mut self) {
        let gpu = rune::render::Gpu::headless();
        let format = rune::render::OFFSCREEN_FORMAT;
        let scale = self.runtime.env.scale;
        let (width, height) = self.runtime.viewport;
        let [width, height] = [width, height].map(|side| (side * scale).round() as u32);
        let target = rune::render::Offscreen::with_format(&gpu.device, width, height, format);
        rune::render::Renderer::new(&gpu.device, format).render_runtime_to_offscreen(
            &gpu.device,
            &gpu.queue,
            &target,
            &mut self.runtime,
        );
        self.settle();
    }

    /// The pixels the element keyed `key` draws once `shown` holds of them, for a picture, which
    /// draws nothing until its decode wakes the app. `key` names an element as [`Target::key`]
    /// does, a module screen's part included.
    pub fn pixels_when(
        &mut self,
        key: &str,
        shown: impl Fn(&rune::Pixels) -> bool,
    ) -> rune::Pixels {
        loop {
            let seen = self.pulse.count();
            self.settle();
            let drawn_as = (self
                .screen()
                .find(Target::key(key))
                .and_then(|node| node.key))
            .unwrap_or_else(|| key.to_owned());
            let drawn = self
                .runtime
                .capture_subtree_pixels(&drawn_as)
                .unwrap_or_else(|why| panic!("capture {key}: {why}\n{}", self.screen()));
            if shown(&drawn) {
                return drawn;
            }
            assert!(
                self.pulse.wait_past(seen, STUCK),
                "nothing changed for {STUCK:?} while waiting for what {key} draws\n{}",
                self.screen()
            );
        }
    }

    /// Runs `cause`, a user action or a change the daemon sends, and records the window for the
    /// motion gate: the app and the daemon finish their exchange before the app's clock moves,
    /// then `secs` of motion play at `hz` frames a second, and the window settles.
    pub fn record(
        &mut self,
        hz: f64,
        secs: f64,
        cause: impl FnOnce(&Daemon, &mut Driver),
    ) -> rune::motion_gate::Recording {
        self.settle();
        let mut sampler = rune::motion_gate::Sampler::new(&mut self.runtime, hz);
        self.sample(&mut sampler, 0.0);
        sampler.input("gesture");
        self.computer.heard_input();
        cause(
            &self.daemon,
            &mut Driver {
                runtime: &mut self.runtime,
            },
        );
        self.exchange(Some(&mut sampler));
        for _ in 0..(secs * hz).round() as usize {
            self.sample(&mut sampler, 1.0 / hz);
        }
        self.settle();
        sampler.rec
    }

    /// Returns once each link has taken in everything its daemon sent while it reads, so a change
    /// a daemon sends lands on the next frame the window draws.
    fn await_delivery(&self) {
        loop {
            let seen = self.pulse.count();
            let machine = match (self.machine.as_ref(), self.machine_link.as_ref()) {
                (Some(machine), Some(link)) => taken_in(link.traffic(), machine.traffic()),
                _ => true,
            };
            let (link, daemon) = (self.link().traffic(), self.daemon.traffic());
            if machine && taken_in(link, daemon) {
                return;
            }
            assert!(
                self.pulse.wait_past(seen, STUCK),
                "the link did not take in what the daemon sent after {STUCK:?}: link {link:?}, daemon {daemon:?}",
            );
        }
    }

    fn still_frame(&mut self, sampler: &mut Option<&mut rune::motion_gate::Sampler>) {
        match sampler {
            Some(sampler) => self.sample(sampler, 0.0),
            None => {
                self.main_frame(0.0);
            }
        }
    }

    /// Lands the motion the last frame started, unless a sampler records it.
    fn land_motion(&mut self, sampler: &Option<&mut rune::motion_gate::Sampler>) {
        if sampler.is_none() {
            for _ in 0..LANDING_SETTLES {
                if !self.runtime.animating {
                    break;
                }
                self.runtime.update(|_, tx| tx.settle_keep_scroll());
                self.main_frame(0.0);
            }
        }
    }

    fn sample(&mut self, sampler: &mut rune::motion_gate::Sampler, dt: f64) {
        sampler.before(&mut self.runtime);
        let awake = self.main_frame(dt);
        sampler.frame(&mut self.runtime, awake);
    }

    fn main_frame(&mut self, dt: f64) -> bool {
        self.window_frames += 1;
        let awake = self.readbacks.draw(&mut self.runtime, dt);
        if !self.covered && self.screens.draw_without_gpu(&mut self.runtime) {
            self.terminal_frames += 1;
        }
        if let Some(mut trail) = self.focus_trail.take() {
            trail.push(self.screen().focused().and_then(|n| n.key));
            self.focus_trail = Some(trail);
        }
        awake
    }

    /// Starts noting the key of the element that has the focus after each frame the main
    /// window draws, which [`World::focus_trail`] hands back: a focus that falls to nothing for
    /// one frame and is taken back on the next shows in it, where a screen read at rest shows
    /// it only when no frame happens to follow.
    pub fn trail_focus(&mut self) {
        self.focus_trail = Some(Vec::new());
    }

    /// The focus after each frame since [`World::trail_focus`] or the last call, and keeps noting.
    pub fn focus_trail(&mut self) -> Vec<Option<String>> {
        self.focus_trail
            .as_mut()
            .map(std::mem::take)
            .unwrap_or_default()
    }

    /// Delivers what each side sent until both are quiet, on frames that move no time and draw
    /// only once the links have taken in what the daemons sent, so a frame never runs on before a
    /// change the daemon already sent. A window draws only when something asks it to, as an idle
    /// one does. With no `sampler` the window lands its motion; with one, each frame is recorded
    /// and the motion keeps running.
    fn exchange(&mut self, mut sampler: Option<&mut rune::motion_gate::Sampler>) {
        loop {
            self.await_delivery();
            let seen = self.pulse.count();
            let updates = std::mem::take(&mut *self.inbox.lock().unwrap());
            for update in updates {
                self.runtime.update_if(update);
            }
            let mut draws = crate::frames::woken(&mut self.runtime);
            for _ in 0..OWED_FRAMES {
                if !draws {
                    break;
                }
                self.still_frame(&mut sampler);
                self.land_motion(&sampler);
                draws = crate::frames::owed(&mut self.runtime);
            }
            assert!(
                !draws,
                "the window kept asking for another frame without settling after {OWED_FRAMES} frames"
            );
            self.follow_orders();
            for tile in &mut self.tiles {
                tile.settle();
            }
            if self.capture.is_none() && self.capture_window.shown() {
                self.ensure_capture();
            }
            if let Some(capture) = &mut self.capture {
                capture.settle();
            }
            if self.quiet()
                && self
                    .capture
                    .as_ref()
                    .is_none_or(crate::capture::CaptureRuntime::idle)
                && self.orders.list.lock().unwrap().is_empty()
                && self.tiles.iter().all(|t| t.idle())
                && self.inbox.lock().unwrap().is_empty()
                && self.terminals.is_empty()
                && !self.runtime.state.pictures.decoding()
                && !self.runtime.state.logos.loading()
            {
                return;
            }
            assert!(
                self.pulse.wait_past(seen, STUCK),
                "the app and the daemon were still busy after {STUCK:?}: link {:?}, daemon {:?}, clock at {:?}",
                self.link().traffic(),
                self.daemon.traffic(),
                self.clock.now(),
            );
        }
    }

    /// Moves the app's clock, the link's and the wall clock together, then settles.
    pub fn advance(&mut self, by: Duration) {
        self.wall_ms
            .fetch_add(by.as_millis() as i64, Ordering::SeqCst);
        self.clock.advance(by);
        self.pulse.beat();
        self.main_frame(by.as_secs_f64());
        for tile in &mut self.tiles {
            tile.advance(by);
        }
        if let Some(capture) = &mut self.capture {
            capture.advance(by);
        }
        self.settle();
    }

    /// The Mac sleeps for `by` and wakes: the wall clock moves while the app's and the link's
    /// clocks stand still, as `Instant` does on macOS. Nothing runs until the test acts or
    /// advances time.
    pub fn sleep(&mut self, by: Duration) {
        self.wall_ms
            .fetch_add(by.as_millis() as i64, Ordering::SeqCst);
    }

    /// The person gives another app an input: the computer's idle time starts over, and the app
    /// hears nothing of it.
    pub fn input_elsewhere(&mut self) {
        self.computer.heard_input();
    }

    /// The person locks the computer's screen, or unlocks it.
    pub fn lock_screen(&mut self, locked: bool) {
        self.computer.locked.store(locked, Ordering::SeqCst);
    }

    /// The person removes every program that plays sound from the computer, or installs one.
    pub fn lack_sound_player(&mut self, lacks: bool) {
        self.computer
            .lacks_sound_player
            .store(lacks, Ordering::SeqCst);
    }

    /// The system tells the app that the network changed, and the window settles.
    pub fn network_changed(&mut self) {
        self.link().commands().network_changed();
        self.settle();
    }

    /// Hangs up, waits out the link's retry, and returns once the app has connected again and
    /// finished its handshake.
    pub fn reconnect(&mut self) {
        let before = self.daemon.connections();
        self.daemon.disconnect();
        self.settle();
        self.wait_for_reconnect(before);
    }

    /// Waits out the link's retries until the app has opened a connection past the
    /// `before`th and finished its handshake.
    pub fn wait_for_reconnect(&mut self, before: usize) {
        while self.daemon.connections() == before
            || self.runtime.state.facts.connection != Connection::Connected
        {
            let Parked::Until(at) = self.link().traffic().parked else {
                panic!(
                    "the link is not waiting to reconnect: {:?}\n{}",
                    self.link().traffic(),
                    self.screen()
                );
            };
            self.advance(at.saturating_sub(self.clock.now()));
        }
    }

    fn follow_orders(&mut self) {
        let orders = std::mem::take(&mut *self.orders.list.lock().unwrap());
        for order in orders {
            match order {
                crate::tiles::Order::Open { key, frame, setup } => {
                    let tile =
                        crate::tiles::TileRuntime::open(key.clone(), frame, setup, &self.pulse);
                    self.tiles.push(tile);
                    self.keyboard = Some(key);
                }
                crate::tiles::Order::Place {
                    key,
                    frame,
                    keyboard,
                } => {
                    let tile = self.tile_mut(&key);
                    *tile.frame.lock().unwrap() = frame;
                    tile.shown = true;
                    if keyboard {
                        self.keyboard = Some(key);
                    }
                }
                crate::tiles::Order::Focus { key } => {
                    let tile = self.tile_mut(&key);
                    if tile.shown {
                        tile.runtime.window_focus(true);
                        self.keyboard = Some(key);
                    }
                }
                crate::tiles::Order::Hide { key } => {
                    self.tile_mut(&key).shown = false;
                    self.lose_keyboard(&key);
                }
                crate::tiles::Order::Update { key, update } => {
                    self.tile_mut(&key).inbox.lock().unwrap().push(update);
                }
            }
        }
    }

    /// Tile window `key` went off screen: the keyboard goes back to the main window if it had it.
    fn lose_keyboard(&mut self, key: &str) {
        if self.keyboard.as_deref() == Some(key) {
            self.keyboard = None;
        }
    }

    /// The tile window that has the keyboard, by key; none while the main window has it.
    pub fn keyboard_window(&self) -> Option<&str> {
        self.keyboard.as_deref()
    }

    /// Presses keys in whichever window has the keyboard, then settles.
    pub fn keystrokes(&mut self, f: impl FnOnce(&mut Driver)) {
        match self.keyboard.clone() {
            Some(key) => self.tile_gesture(&key, f),
            None => self.gesture(f),
        }
    }

    fn tile_mut(&mut self, key: &str) -> &mut crate::tiles::TileRuntime {
        self.tiles
            .iter_mut()
            .find(|t| t.key == key)
            .unwrap_or_else(|| panic!("the app has no tile window {key}"))
    }

    /// The tile windows the app opened, shown or hidden, and has not closed for good, oldest
    /// first.
    pub fn tile_windows(&self) -> Vec<crate::TileWindowView> {
        self.tiles.iter().map(|t| t.view()).collect()
    }

    /// Tile window `key`'s runtime, as `runtime` gives the main window's.
    pub fn tile_runtime(&self, key: &str) -> &Runtime<State> {
        &self
            .tiles
            .iter()
            .find(|t| t.key == key)
            .unwrap_or_else(|| panic!("the app has no tile window {key}"))
            .runtime
    }

    /// What tile window `key` shows to assistive tech.
    pub fn tile_screen(&self, key: &str) -> Screen {
        self.tiles
            .iter()
            .find(|t| t.key == key)
            .unwrap_or_else(|| panic!("the app has no tile window {key}"))
            .screen()
    }

    /// The text on terminal `terminal_id`'s screen in tile window `key`, row by row.
    pub fn tile_terminal_text(&mut self, key: &str, terminal_id: &str) -> Vec<String> {
        self.tile_mut(key)
            .runtime
            .state
            .terminals
            .screen_text(terminal_id)
            .unwrap_or_else(|| panic!("tile window {key} draws no terminal {terminal_id}"))
    }

    /// The person resizes tile window `key` to `size` points, then settles.
    pub fn resize_tile_window(&mut self, key: &str, size: (f32, f32)) {
        self.computer.heard_input();
        let tile = self.tile_mut(key);
        Driver {
            runtime: &mut tile.runtime,
        }
        .resize(size);
        let mut frame = tile.frame.lock().unwrap();
        frame.width = f64::from(size.0);
        frame.height = f64::from(size.1);
        drop(frame);
        tile.advance(Duration::ZERO);
        self.settle();
    }

    /// Runs a user action in tile window `key`, then settles.
    pub fn tile_gesture(&mut self, key: &str, f: impl FnOnce(&mut Driver)) {
        self.computer.heard_input();
        f(&mut Driver {
            runtime: &mut self.tile_mut(key).runtime,
        });
        self.settle();
    }

    /// The person moves tile window `key` to `frame` and then works in another window.
    pub fn move_tile_window(&mut self, key: &str, frame: attn_app::desktop::layout::Frame) {
        let tile = self.tile_mut(key);
        tile.runtime.window_focus(true);
        *tile.frame.lock().unwrap() = frame;
        tile.runtime.window_focus(false);
        self.lose_keyboard(key);
        self.settle();
    }

    /// Changes a popped-out window's visibility without closing its tile.
    pub fn cover_tile_window(&mut self, key: &str, covered: bool) {
        let tile = self.tile_mut(key);
        tile.runtime.set_live_visible(!covered);
        tile.advance(Duration::ZERO);
        self.settle();
    }

    /// The person closes tile window `key` from its title bar: it hides if its app keeps
    /// running, and otherwise ends with its state.
    pub fn close_tile_window(&mut self, key: &str) {
        let at = self
            .tiles
            .iter()
            .position(|t| t.key == key)
            .unwrap_or_else(|| panic!("the app has no tile window {key}"));
        let tile = &mut self.tiles[at];
        tile.runtime.update(attn_app::desktop::tile_window_closed);
        if tile.keeps_running {
            tile.shown = false;
        } else {
            self.tiles.remove(at);
        }
        self.lose_keyboard(key);
        self.settle();
    }

    /// The app quits with its tile windows open: each runs its quit, then closes.
    pub fn quit_tile_windows(&mut self) {
        for mut tile in std::mem::take(&mut self.tiles) {
            tile.runtime.update(attn_app::desktop::tile_window_quits);
            tile.runtime.update(attn_app::desktop::tile_window_closed);
        }
        self.keyboard = None;
        self.settle();
    }

    /// Whether every tile window is idle: no frame requested and no wake deadline.
    pub fn tile_windows_are_at_rest(&self) -> bool {
        self.tiles
            .iter()
            .all(|t| !t.runtime.animating && t.runtime.wake_deadline().is_none())
    }

    pub fn now(&self) -> Duration {
        self.clock.now()
    }

    /// Answers one automation request on this world's runtime, as the app's server would,
    /// settling after each attempt. The app's server tries again only after the window beats:
    /// for input the attempt queued, a frame while something moves, or a change from the
    /// daemon. A request that waits with none of those, or waits again on a screen that did
    /// not change, fails with what it waited for, as it would time out in the app.
    pub fn automate(&mut self, action: &str, payload: Value) -> Result<Value, String> {
        let mut last = None;
        loop {
            let attempt = attn_automation::act(&mut self.runtime, &AppHooks, action, &payload);
            self.settle();
            match attempt {
                Attempt::Done(value) => return Ok(value),
                Attempt::Fail(why) => return Err(why),
                Attempt::Wait(what) => {
                    let screen = attn_automation::tree(&self.runtime);
                    if last.as_ref() == Some(&screen) {
                        return Err(format!(
                            "{action}: the world is quiet and still waits for {what}"
                        ));
                    }
                    last = Some(screen);
                }
            }
        }
    }

    /// Where the element keyed `key` sits once it stops moving, `[x, y, width, height]` in
    /// points, as automation's `find` reports it.
    pub fn rect(&mut self, key: &str) -> [f64; 4] {
        let found = self
            .automate("find", serde_json::json!({"target": {"key": key}}))
            .unwrap_or_else(|why| panic!("{why}"));
        serde_json::from_value(found["rect"].clone()).unwrap_or_else(|e| panic!("{key}: {e}"))
    }

    /// Presses the current desktop's sidebar row the way a person does, which leaves no tile with
    /// the keyboard, then takes the pointer out of the window and lets the row's hover fade out.
    pub fn open_desktop(&mut self) {
        let desktop = {
            let profiles = &self.runtime.state.facts.profiles;
            profiles
                .all
                .iter()
                .find(|p| p.id.as_str() == profiles.selected)
                .map(|p| p.current_desktop_id.as_str())
                .filter(|id| !id.is_empty())
                .unwrap_or_else(|| {
                    panic!(
                        "the selected profile {:?} has no current desktop",
                        profiles.selected
                    )
                })
                .to_owned()
        };
        self.gesture(|app| {
            app.click(Target::key(format!("sidebar.desktop.{desktop}")));
            app.runtime.pointer_leave();
        });
        let mut waited = 0.0;
        while self.runtime.animating {
            assert!(
                waited < STUCK.as_secs_f64(),
                "the window still animated {waited} s after opening the desktop"
            );
            self.main_frame(1.0);
            waited += 1.0;
        }
        if waited > 0.0 {
            self.settle();
        }
    }

    pub fn screen(&self) -> Screen {
        Screen::read(&self.runtime)
    }

    /// No frame requested and no wake within `quiet`: an idle window that draws nothing for at
    /// least that long, such as one whose only wake is an open ask's next reminder.
    pub fn runtime_rests_for(&self, quiet: Duration) -> bool {
        let now = self.now().as_secs_f64();
        !self.runtime.animating
            && self
                .runtime
                .wake_deadline()
                .is_none_or(|at| at - now >= quiet.as_secs_f64())
            && self
                .capture
                .as_ref()
                .is_none_or(crate::capture::CaptureRuntime::at_rest)
    }

    /// [`World::runtime_is_at_rest`] once each list has filled the rows past its edges, which it
    /// does one time, a tenth of a second after it came to rest.
    pub fn comes_to_rest(&mut self) -> bool {
        self.advance(Duration::from_millis(100));
        self.runtime_is_at_rest()
    }

    /// No frame requested and no wake deadline: an idle window that draws nothing.
    pub fn runtime_is_at_rest(&self) -> bool {
        !self.runtime.animating
            && self.runtime.wake_deadline().is_none()
            && self
                .capture
                .as_ref()
                .is_none_or(crate::capture::CaptureRuntime::at_rest)
    }

    fn ensure_capture(&mut self) -> &mut crate::capture::CaptureRuntime {
        if self.capture.is_none() {
            let commands = self.link().commands();
            self.capture = Some(crate::capture::CaptureRuntime::start_with_window(
                self.capture_window.clone(),
                &self.store,
                commands,
                &self.data_dir,
                wall_clock(&self.wall_ms),
            ));
        }
        self.capture.as_mut().expect("Quick Capture started")
    }

    /// Runs a user action in the Quick Capture panel, then settles.
    pub fn capture_gesture(&mut self, f: impl FnOnce(&mut Driver<attn_app::quick_capture::Panel>)) {
        self.computer.heard_input();
        let capture = self.ensure_capture();
        f(&mut Driver {
            runtime: &mut capture.runtime,
        });
        self.settle();
    }

    /// What the Quick Capture panel shows, whether or not its window does.
    pub fn capture_screen(&self) -> Screen {
        self.capture
            .as_ref()
            .expect("Quick Capture has not opened")
            .screen()
    }

    /// Runs one automation request on the Quick Capture panel, as its server does.
    pub fn capture_automate(&mut self, action: &str, payload: Value) -> Result<Value, String> {
        self.ensure_capture();
        let hooks = attn_app::quick_capture::automation::CaptureHooks;
        let mut last = None;
        loop {
            let attempt = attn_automation::act(
                &mut self
                    .capture
                    .as_mut()
                    .expect("Quick Capture started")
                    .runtime,
                &hooks,
                action,
                &payload,
            );
            self.settle();
            match attempt {
                Attempt::Done(value) => return Ok(value),
                Attempt::Fail(why) => return Err(why),
                Attempt::Wait(what) => {
                    let capture = self.capture.as_ref().expect("Quick Capture started");
                    let screen = attn_automation::tree(&capture.runtime);
                    if last.as_ref() == Some(&screen) {
                        return Err(format!(
                            "{action}: the panel is quiet and still waits for {what}"
                        ));
                    }
                    last = Some(screen);
                }
            }
        }
    }

    /// How much the Quick Capture panel zooms what it draws.
    pub fn capture_zoom(&self) -> f32 {
        self.capture
            .as_ref()
            .expect("Quick Capture has not opened")
            .runtime
            .zoom()
    }

    /// The shortcut the system would open Quick Capture on, as Rune names it.
    pub fn capture_shortcut(&self) -> Option<String> {
        self.capture_window
            .bound
            .lock()
            .unwrap()
            .as_ref()
            .map(ToString::to_string)
    }

    /// Whether the platform would show the Quick Capture panel's window.
    pub fn capture_shown(&self) -> bool {
        self.capture_window.shown()
    }

    /// How often the shown Quick Capture panel asked the system for the keyboard back.
    pub fn capture_took_keys(&self) -> usize {
        self.capture_window.took_keys()
    }

    /// Whether the Quick Capture panel's last hide handed the keyboard back to the app it opened
    /// over; none before it first hides.
    pub fn capture_handed_keys_back(&self) -> Option<bool> {
        self.capture_window.handed_back()
    }

    /// The clipboard the Quick Capture panel pastes from.
    pub fn capture_clipboard(&self) -> &rune::clipboard::MemoryClipboard {
        &self
            .capture
            .as_ref()
            .expect("Quick Capture has not opened")
            .clipboard
    }

    /// The instance data folder, where Quick Capture keeps each profile's draft.
    pub fn data_dir(&self) -> &std::path::Path {
        &self.data_dir
    }

    /// The terminal incidents the app logged, in order, as `attn debug incidents` reads them.
    pub fn incidents(&self) -> Vec<Value> {
        let log = self.data_dir().join("debug/terminal-incidents.jsonl");
        std::fs::read_to_string(log)
            .unwrap_or_default()
            .lines()
            .map(|line| serde_json::from_str(line).expect("an incident is one JSON line"))
            .collect()
    }

    /// Quits and relaunches the Quick Capture panel, as an app restart does: it keeps only what
    /// it wrote to disk.
    pub fn restart_capture(&mut self) {
        self.restart_capture_before_it_runs();
        self.capture_runs();
    }

    /// Relaunches the Quick Capture panel as [`Self::restart_capture`] does, stopping before the
    /// system reports that the panel's app runs, the moment it can first bind a shortcut.
    pub fn restart_capture_before_it_runs(&mut self) {
        let capture_window = crate::capture::HeadlessPanel::new(self.pulse.clone());
        let capture = crate::capture::CaptureRuntime::start_with_window(
            capture_window.clone(),
            &self.store,
            self.link().commands(),
            &self.data_dir,
            wall_clock(&self.wall_ms),
        );
        self.capture_window = capture_window;
        self.capture = Some(capture);
        let window: Arc<dyn attn_app::quick_capture::Window> = self.capture_window.clone();
        let data_dir = self.data_dir.clone();
        self.runtime
            .update(move |state, _| state.use_quick_capture(window, &data_dir));
        self.settle();
    }

    /// The system reports that the Quick Capture panel's app runs.
    pub fn capture_runs(&mut self) {
        self.runtime.update(|state, _| state.quick_capture_runs());
        self.settle();
    }

    /// Covers the window or uncovers it: a covered window, such as a parked or occluded one,
    /// is off screen and draws no terminal frames until it is uncovered.
    pub fn cover(&mut self, covered: bool) {
        self.covered = covered;
        self.runtime.set_live_visible(!covered);
        self.settle();
    }

    /// Draws terminal text in `family` from here on, as on a machine whose installed terminal
    /// font that is. Without one, terminal text falls back to the face the harness carries.
    pub fn install_terminal_face(&mut self, family: &str) {
        self.runtime.set_font_families(attn_ui::FAMILIES.0, family);
        self.settle();
    }

    pub fn runtime(&self) -> &Runtime<State> {
        &self.runtime
    }

    /// Listens to the window as a screen reader does, from its whole tree now on to the changes
    /// [`Self::screen_reader_heard`] reads.
    pub fn listen_as_screen_reader(&mut self) {
        self.reader.activate();
        self.reader.service(&mut self.runtime, "attn");
        self.settle();
        self.reader.service(&mut self.runtime, "attn");
    }

    /// What the listening screen reader was last told through `Tx::announce`. The window holds the
    /// next announcement until the reader took this one.
    pub fn said(&mut self) -> Option<String> {
        self.reader.service(&mut self.runtime, "attn");
        self.screen().announced()
    }

    /// What the window sent a screen reader for the element keyed `key` since the last call:
    /// `None` when it sent nothing new for it.
    pub fn screen_reader_heard(&mut self, key: &str) -> Option<Heard> {
        let update = self.reader.service(&mut self.runtime, "attn")?;
        let (_, node) = update
            .nodes
            .iter()
            .find(|(_, node)| node.author_id() == Some(key))?;
        let caret = node.text_selection().and_then(|selection| {
            let line = node
                .children()
                .iter()
                .position(|child| *child == selection.focus.node)?;
            Some((line, selection.focus.character_index))
        });
        Some(Heard {
            value: node.value().unwrap_or_default().to_owned(),
            caret,
        })
    }

    /// The named actions a screen reader offers on the element keyed `key`.
    pub fn screen_reader_actions(&self, key: &str) -> Vec<String> {
        let actions = self.custom_actions(key).into_iter();
        actions.map(|(_, said)| said).collect()
    }

    /// Does one of those actions.
    pub fn screen_reader_does(&mut self, key: &str, action: &str) {
        let (id, _) = (self.custom_actions(key).into_iter())
            .find(|(_, said)| said == action)
            .unwrap_or_else(|| panic!("no action {action} on {key}"));
        let data = Some(rune::a11y::ActionData::CustomAction(id));
        self.gesture(|app| {
            let custom = rune::a11y::Action::CustomAction;
            assert!(app.runtime.accessibility_action(key, custom, data));
        });
    }

    fn custom_actions(&self, key: &str) -> Vec<(i32, String)> {
        let tree = self.runtime.accessibility_tree();
        let on = |node: &&(_, rune::a11y::Node)| node.1.author_id() == Some(key);
        let node = tree.nodes.iter().find(on);
        node.into_iter()
            .flat_map(|(_, node)| node.custom_actions())
            .map(|action| (action.id, action.description.to_string()))
            .collect()
    }

    /// The texts a line runs through, each with the byte ranges the lines cover.
    pub fn struck(&self) -> Vec<(String, Vec<[usize; 2]>)> {
        let rt = &self.runtime;
        let bars: Vec<[f32; 4]> = (crate::drawn(rt).iter())
            .filter(|i| i.uv == [0.0; 4])
            .map(|i| i.rect.map(|px| px / rt.env.scale))
            .filter(|[_, _, w, h]| *h <= 2.5 && *w > *h)
            .collect();
        let struck = |e: &rune::ElementInfo| -> Option<(String, Vec<[usize; 2]>)> {
            let line = e.text_style.as_ref()?.line_height;
            let [x, y, w, h] = e.rect;
            let ranges: Vec<[usize; 2]> = (bars.iter())
                .filter_map(|[bx, by, bw, bh]| {
                    let (left, right, mid) = (bx + 0.5, bx + bw - 0.5, by + bh / 2.0);
                    let inside = left >= x && right <= x + w && mid > y && mid < y + h;
                    let down = (mid - y).rem_euclid(line) / line;
                    if !inside || !(0.4..0.7).contains(&down) {
                        return None;
                    }
                    let at = |x| Some(rt.text_at_in(&e.path, x, mid, false)?.offset());
                    Some([at(left)?, at(right)?])
                })
                .collect();
            (!ranges.is_empty()).then(|| (e.text.clone().unwrap_or_default(), ranges))
        };
        rt.elements().iter().filter_map(struck).collect()
    }

    /// The words under `key` that stand on the wash of a search, in the order they are drawn.
    pub fn washed_in(&self, key: &str) -> Vec<String> {
        let rt = &self.runtime;
        let tokens = attn_ui::colors::scheme_for(None)
            .colors(rt.env.system_dark)
            .ui;
        let gold = [tokens.find.r, tokens.find.g, tokens.find.b].map(rune::color::srgb_encode);
        let is_gold = |fill: [f32; 4]| {
            fill[3] > 0.0 && (0..3).all(|at| (fill[at] / fill[3] - gold[at]).abs() < 0.01)
        };
        let washes: Vec<[f32; 4]> = (crate::drawn(rt).iter())
            .filter(|i| i.kind() == Some(rune::render::Kind::Rect) && is_gold(i.fill))
            .map(|i| i.rect.map(|px| px / rt.env.scale))
            .collect();
        let all = rt.elements();
        let under = |e: &rune::ElementInfo| {
            std::iter::successors(Some(e), |e| Some(&all[e.parent?]))
                .any(|e| e.key.as_deref() == Some(key))
        };
        let washed = |e: &rune::ElementInfo| -> Vec<String> {
            let text = e.text.clone().unwrap_or_default();
            let [x, y, w, h] = e.rect;
            let at = |x, y| Some(rt.text_at_in(&e.path, x, y, false)?.offset());
            let words = washes.iter().filter_map(|[wx, wy, ww, wh]| {
                let mid = wy + wh / 2.0;
                if wx + ww / 2.0 < x || wx + ww / 2.0 > x + w || mid < y || mid > y + h {
                    return None;
                }
                let from = at((wx + WASH_PAD).max(x + 0.5), mid)?;
                let to = at((wx + ww - WASH_PAD).min(x + w - 0.5), mid)?;
                text.get(from..to).map(str::to_owned)
            });
            words.collect()
        };
        (all.iter())
            .filter(|e| e.text.is_some() && under(e))
            .flat_map(washed)
            .collect()
    }

    /// The text that has a screen reader's focus, by the lines the reader reads, and its caret
    /// as (line, character).
    pub fn read_lines(&self) -> (Vec<String>, (usize, usize)) {
        let tree = self.runtime.accessibility_tree();
        let node = |id| tree.nodes.iter().find(|(n, _)| *n == id).map(|(_, n)| n);
        let focused = node(tree.focus).expect("a screen reader has a focus");
        let lines = focused.children().iter();
        let read = lines.filter_map(|id| Some(node(*id)?.value()?.to_owned()));
        let caret = focused
            .text_selection()
            .expect("the text has a caret")
            .focus;
        let line = focused.children().iter().position(|id| *id == caret.node);
        (
            read.collect(),
            (line.expect("the caret's line"), caret.character_index),
        )
    }

    /// Terminal `id`'s `terminal-view` slice as the automation server reads it: what its screen
    /// holds now, whether or not a frame drew it.
    pub fn terminal_view(&mut self, id: &str) -> Option<serde_json::Value> {
        self.runtime.state.terminals.view_state(id)
    }

    /// The links the app asked the system to open since the last call, which a test run
    /// keeps instead of opening.
    pub fn opened_links(&mut self) -> Vec<String> {
        let files = self
            .take_path_requests(rune::PathAction::Open)
            .into_iter()
            .map(|path| attn_term::links::file_url(&path));
        let mut links: Vec<String> = files.collect();
        links.extend(self.runtime.take_url_requests());
        links.extend(attn_app::take_system_links());
        links
    }

    /// The editors the app started since the last call, which a test run keeps instead of
    /// starting.
    pub fn editor_launches(&self) -> Vec<attn_app::EditorLaunch> {
        attn_app::take_editor_launches()
    }

    /// The temporary folder that holds the user's `Downloads` and `home`.
    pub fn files(&self) -> &std::path::Path {
        self.files.path()
    }

    /// Gives the app other folders to save into, such as a machine that names no Downloads.
    pub fn use_folders(&self, folders: attn_app::Folders) {
        attn_app::use_folders(folders);
    }

    /// Has the system write the hours of the day in `cycle`, as the user's clock setting does.
    /// A world starts on a 24-hour clock.
    pub fn use_hour_cycle(&self, cycle: attn_app::HourCycle) {
        attn_app::use_hour_cycle(cycle);
    }

    /// The paths the app asked the file manager to show since the last call, which a test run
    /// keeps instead of showing.
    pub fn revealed_paths(&mut self) -> Vec<String> {
        self.take_path_requests(rune::PathAction::Reveal)
    }

    fn take_path_requests(&mut self, action: rune::PathAction) -> Vec<String> {
        self.path_requests.extend(self.runtime.take_path_requests());
        self.path_requests
            .extract_if(.., |request| request.action == action)
            .map(|request| request.path.to_string_lossy().into_owned())
            .collect()
    }

    /// The file dialog the app shows, and its title.
    pub fn file_dialog(&self) -> Option<(rune::FileDialogKind, String)> {
        self.runtime
            .file_dialog()
            .map(|(kind, options)| (kind, options.title.clone()))
    }

    /// Answers the file dialog the app shows as the user would, choosing `path` or cancelling
    /// with `None`.
    pub fn answer_file_dialog(&mut self, path: Option<&str>) {
        self.runtime
            .resolve_file_dialog(path.map(std::path::PathBuf::from))
            .expect("a file dialog is open");
        self.main_frame(0.0);
        self.settle();
    }

    /// How many settles left a terminal screen the renderer had not yet taken, which a
    /// window asked for a frame by a key or a timer would present: a key whose echo has not
    /// come back leaves none.
    pub fn terminal_frames(&self) -> usize {
        self.terminal_frames
    }

    /// How many frames the world has run the main window: each settle runs one at least, and
    /// one more each time what the daemon sent arrives while it waits, so a loaded machine runs
    /// more. A pointer's frames inside a gesture are not among them.
    pub fn window_frames(&self) -> usize {
        self.window_frames
    }

    /// The text on a terminal's screen, by its runtime id, row by row.
    pub fn terminal_text(&mut self, runtime_id: &str) -> Vec<String> {
        self.runtime
            .state
            .terminals
            .screen_text(runtime_id)
            .unwrap_or_else(|| panic!("no terminal {runtime_id} is drawn"))
    }

    /// The size of a terminal's own screen, which follows its PTY.
    pub fn terminal_size(&mut self, runtime_id: &str) -> (u16, u16) {
        self.runtime
            .state
            .terminals
            .screen_size(runtime_id)
            .unwrap_or_else(|| panic!("no terminal {runtime_id} is drawn"))
    }

    /// The binary frames the link has handed on, oldest first, emptying the list.
    pub fn take_frames(&mut self) -> Vec<Frame> {
        std::mem::take(&mut *self.frames.lock().unwrap())
    }

    /// The chat of `session` as the app's store holds it, where the chat tile reads it.
    pub fn chat(&self, session: &str) -> Option<Arc<attn_client::Chat>> {
        self.store.facts().chats.get(session).cloned()
    }

    pub fn link(&self) -> &Link {
        self.link
            .as_ref()
            .expect("the link runs until the world drops")
    }

    /// Messages in flight on a connection that has ended are lost with it, so the counts are
    /// compared only while the link reads the daemon's newest connection, and not once the
    /// daemon has cut it, as nothing the link sends then arrives.
    fn quiet(&self) -> bool {
        let machine_quiet = match (self.machine.as_ref(), self.machine_link.as_ref()) {
            (Some(machine), Some(link)) => self.caught_up(link.traffic(), machine.traffic()),
            _ => true,
        };
        machine_quiet && self.caught_up(self.link().traffic(), self.daemon.traffic())
    }

    fn caught_up(&self, link: attn_client::Traffic, daemon: crate::daemon::Traffic) -> bool {
        match link.parked {
            Parked::Reading(wake) => {
                let delivered = link.connection == daemon.connection as u64
                    && (daemon.cut
                        || link.sent == daemon.received && link.received == daemon.queued);
                delivered && wake > self.clock.now()
            }
            Parked::Stopped => true,
            Parked::Until(at) => at > self.clock.now(),
            Parked::Busy => false,
        }
    }
}

fn taken_in(link: attn_client::Traffic, daemon: crate::daemon::Traffic) -> bool {
    matches!(link.parked, Parked::Until(_) | Parked::Stopped)
        || link.connection != daemon.connection as u64
        || daemon.cut
        || link.received >= daemon.queued
}

impl Drop for World {
    fn drop(&mut self) {
        self.link.take();
        self.machine_link.take();
        let mut violations = self.daemon.violations();
        violations.extend(self.machine.iter().flat_map(Daemon::violations));
        if !violations.is_empty() && !std::thread::panicking() {
            panic!(
                "the app broke the daemon's script:\n{}",
                violations.join("\n")
            );
        }
    }
}
