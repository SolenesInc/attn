//! The Quick Capture panel in a wire test: a windowless runtime bound to the world's store, in
//! a window that records whether the platform would show it.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use attn_app::quick_capture::{self, Panel, Update};
use attn_client::{Commands, Pulse, Store, Subscription};
use rune::{Env, Runtime};

use crate::screen::Screen;

/// The panel's window as the platform would hold it.
pub(crate) struct HeadlessPanel {
    active: AtomicBool,
    shown: AtomicBool,
    /// Whether the last hide handed the keyboard back to the app the panel opened over.
    handed_back: Mutex<Option<bool>>,
    /// How often the panel asked for the keyboard back while it showed.
    took_keys: std::sync::atomic::AtomicUsize,
    inbox: Mutex<Vec<Update>>,
    decoders: Decoders,
    pulse: Pulse,
    /// The shortcut the system would open the panel on.
    pub(crate) bound: Mutex<Option<rune::Shortcut>>,
}

impl HeadlessPanel {
    pub(crate) fn new(pulse: Pulse) -> Arc<HeadlessPanel> {
        Arc::new(HeadlessPanel {
            active: AtomicBool::new(false),
            shown: AtomicBool::new(false),
            handed_back: Mutex::default(),
            took_keys: Default::default(),
            inbox: Mutex::default(),
            decoders: Decoders::default(),
            pulse,
            bound: Mutex::default(),
        })
    }

    pub(crate) fn shown(&self) -> bool {
        self.shown.load(Ordering::Acquire)
    }

    pub(crate) fn took_keys(&self) -> usize {
        self.took_keys.load(Ordering::Acquire)
    }

    pub(crate) fn handed_back(&self) -> Option<bool> {
        *self.handed_back.lock().unwrap()
    }
}

/// The thread Rune decodes pictures on, which wakes the panel once a picture has decoded.
const DECODER: &str = "rune-images";

/// The decoder threads as the slowest schedule runs them: a picture finishes decoding before
/// the world next asks whether the panel is idle, and its wake reaches the panel only after.
#[derive(Default)]
struct Decoders {
    state: Mutex<Held>,
    changed: Condvar,
}

#[derive(Default)]
struct Held {
    /// Wakes of decoded pictures not yet handed the panel.
    wakes: usize,
    /// How often the world has asked whether the panel is idle.
    looks: u64,
}

impl Decoders {
    fn hold_until_looked(&self) {
        let mut held = self.state.lock().unwrap();
        held.wakes += 1;
        let looks = held.looks;
        self.changed.notify_all();
        let mut held = self
            .changed
            .wait_timeout_while(held, STUCK, |h| h.looks == looks)
            .unwrap()
            .0;
        held.wakes -= 1;
    }

    fn handed(&self) {
        let _held = self.state.lock().unwrap();
        self.changed.notify_all();
    }

    /// Waits while `decoding` and no wake is held or handed the panel yet, then counts a look.
    fn look(&self, decoding: bool, handed: impl Fn() -> bool) {
        let held = self.state.lock().unwrap();
        let mut held = self
            .changed
            .wait_timeout_while(held, STUCK, |h| decoding && h.wakes == 0 && !handed())
            .unwrap()
            .0;
        held.looks += 1;
        self.changed.notify_all();
    }
}

const STUCK: Duration = Duration::from_secs(10);

impl quick_capture::Window for HeadlessPanel {
    fn show(&self) {
        self.active.store(true, Ordering::Release);
        self.shown.store(true, Ordering::Release);
        self.pulse.beat();
    }

    fn take_keys(&self) {
        self.took_keys.fetch_add(1, Ordering::AcqRel);
    }

    fn hide(&self, holding_keys: bool) -> quick_capture::HandBack {
        *self.handed_back.lock().unwrap() = Some(holding_keys);
        self.shown.store(false, Ordering::Release);
        self.pulse.beat();
        if holding_keys {
            quick_capture::HandBack::Returned
        } else {
            quick_capture::HandBack::KeptByAttn
        }
    }

    fn update(&self, update: Update) {
        if !self.active.load(Ordering::Acquire) {
            return;
        }
        self.inbox.lock().unwrap().push(update);
        self.pulse.beat();
    }

    /// As the system does, refuses a shortcut already registered, this panel's own included.
    fn bind(&self, shortcut: Option<&rune::Shortcut>) -> Result<(), String> {
        let mut bound = self.bound.lock().unwrap();
        if shortcut.is_some() && bound.as_ref() == shortcut {
            return Err(rune::ShortcutError::Conflict.to_string());
        }
        *bound = shortcut.cloned();
        Ok(())
    }
}

pub(crate) struct CaptureRuntime {
    pub runtime: Runtime<Panel>,
    pub window: Arc<HeadlessPanel>,
    pub clipboard: rune::clipboard::MemoryClipboard,
    pub copies_held: bool,
    _bound: Subscription,
}

impl CaptureRuntime {
    pub(crate) fn start_with_window(
        window: Arc<HeadlessPanel>,
        store: &Store,
        daemon: Commands,
        data_dir: &Path,
        wall: attn_app::WallClock,
    ) -> CaptureRuntime {
        window.active.store(true, Ordering::Release);
        let env = Env {
            system_dark: true,
            scale: 2.0,
        };
        let mut runtime = quick_capture::app().headless_runtime(quick_capture::SIZE, env);
        runtime.set_key_platform(crate::platform());
        let clipboard = rune::clipboard::memory();
        runtime.use_clipboard(&clipboard);
        let pending = std::mem::take(&mut *window.inbox.lock().unwrap());
        let bound = {
            let window = window.clone();
            quick_capture::bind(
                store,
                daemon,
                window.clone(),
                data_dir.to_owned(),
                wall,
                move |u| {
                    let decoded = std::thread::current().name() == Some(DECODER);
                    if decoded {
                        window.decoders.hold_until_looked();
                    }
                    quick_capture::Window::update(&*window, u);
                    if decoded {
                        window.decoders.handed();
                    }
                },
            )
        };
        if !pending.is_empty() {
            window.inbox.lock().unwrap().extend(pending);
        }
        CaptureRuntime {
            runtime,
            window,
            clipboard,
            copies_held: false,
            _bound: bound,
        }
    }

    pub(crate) fn screen(&self) -> Screen {
        Screen::read(&self.runtime)
    }

    /// Runs what was handed the panel, and draws it.
    pub(crate) fn settle(&mut self) {
        let updates = std::mem::take(&mut *self.window.inbox.lock().unwrap());
        for update in updates {
            self.runtime.update(update);
        }
        let mut draws = crate::frames::woken(&mut self.runtime);
        while draws {
            self.frame();
            draws = self.runtime.has_pending_input() || self.runtime.needs_commit();
        }
    }

    fn frame(&mut self) {
        crate::frames::draw(&mut self.runtime, 0.0);
        if self.runtime.animating {
            self.runtime.update(|_, tx| tx.settle_keep_scroll());
            crate::frames::draw(&mut self.runtime, 0.0);
        }
    }

    pub(crate) fn advance(&mut self, by: std::time::Duration) {
        crate::frames::draw(&mut self.runtime, by.as_secs_f64());
    }

    pub(crate) fn idle(&self) -> bool {
        let inbox = &self.window.inbox;
        self.window
            .decoders
            .look(self.runtime.state.decoding(), || {
                !inbox.lock().unwrap().is_empty()
            });
        inbox.lock().unwrap().is_empty()
            && (self.copies_held || !self.runtime.state.copying())
            && !self.runtime.state.decoding()
    }

    pub(crate) fn at_rest(&self) -> bool {
        !self.runtime.animating && self.runtime.wake_deadline().is_none()
    }
}
