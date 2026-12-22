//! Tile windows in a wire test: the app opens, places and hides them through an opener that
//! hands each request to the world, which keeps a windowless runtime for each.

use std::sync::{Arc, Mutex};

use attn_app::State;
use attn_app::desktop::layout::Frame;
use attn_app::desktop::{Opened, Opener, Setup};
use attn_client::{Pulse, Store, Subscription};
use rune::{Compositor, Env, Runtime};

use crate::screen::Screen;

/// What the app asked of its tile windows since the world last looked.
pub(crate) enum Order {
    Open {
        key: String,
        frame: Frame,
        setup: Setup,
    },
    Place {
        key: String,
        frame: Frame,
        keyboard: bool,
    },
    Focus {
        key: String,
    },
    Hide {
        key: String,
    },
    Update {
        key: String,
        update: attn_app::UpdateIf,
    },
}

#[derive(Clone)]
pub(crate) struct Orders {
    pub list: Arc<Mutex<Vec<Order>>>,
    pub pulse: Pulse,
}

impl Orders {
    fn push(&self, order: Order) {
        self.list.lock().unwrap().push(order);
        self.pulse.beat();
    }
}

pub(crate) struct HeadlessOpener(pub Orders);

struct HeadlessWindow {
    key: String,
    orders: Orders,
}

impl Opener for HeadlessOpener {
    fn open(&self, key: &str, frame: &Frame, setup: Setup) -> Box<dyn Opened> {
        self.0.push(Order::Open {
            key: key.to_owned(),
            frame: *frame,
            setup,
        });
        Box::new(HeadlessWindow {
            key: key.to_owned(),
            orders: self.0.clone(),
        })
    }
}

impl Opened for HeadlessWindow {
    fn place(&self, frame: &Frame) {
        self.orders.push(Order::Place {
            key: self.key.clone(),
            frame: *frame,
            keyboard: false,
        });
    }

    fn pop_out(&self, frame: &Frame) {
        self.orders.push(Order::Place {
            key: self.key.clone(),
            frame: *frame,
            keyboard: true,
        });
    }

    fn focus(&self) {
        self.orders.push(Order::Focus {
            key: self.key.clone(),
        });
    }

    fn hide(&self) {
        self.orders.push(Order::Hide {
            key: self.key.clone(),
        });
    }

    fn update(&self, update: attn_app::UpdateIf) {
        self.orders.push(Order::Update {
            key: self.key.clone(),
            update,
        });
    }
}

/// A tile window as the world keeps it.
pub(crate) struct TileRuntime {
    pub key: String,
    pub runtime: Runtime<State>,
    pub inbox: Arc<Mutex<Vec<attn_app::UpdateIf>>>,
    pub shown: bool,
    /// Closing it hides it with its state, as the native host closes an app that keeps running.
    pub keeps_running: bool,
    /// Where the window is, which the app reads back as its placement.
    pub frame: Arc<Mutex<Frame>>,
    terminals: attn_app::TerminalInbox,
    screens: attn_app::screen::Screens,
    _bound: Subscription,
}

/// One of the app's tile windows, as a test sees it.
#[derive(Clone, Debug, PartialEq)]
pub struct TileWindowView {
    pub key: String,
    pub shown: bool,
    pub frame: Frame,
    /// The leaf the window shows, by desktop and leaf id.
    pub showing: Option<(String, String)>,
}

impl TileRuntime {
    pub(crate) fn open(
        key: String,
        frame: Frame,
        setup: Setup,
        store: &Store,
        daemon: (attn_client::Commands, attn_client::Commands),
        pulse: &Pulse,
        wall: attn_app::WallClock,
    ) -> TileRuntime {
        let env = Env {
            system_dark: true,
            scale: 2.0,
        };
        let size = (frame.width as f32, frame.height as f32);
        let app = attn_app::tile_window_app(size);
        let keeps_running = app.keeps_running();
        let mut runtime = app.headless_runtime(size, env);
        runtime.use_clipboard(&rune::clipboard::memory());
        let inbox: Arc<Mutex<Vec<attn_app::UpdateIf>>> = Arc::default();
        let placed = Arc::new(Mutex::new(frame));
        let read = placed.clone();
        let shared = setup.shared.clone();
        let terminals = {
            let pulse = pulse.clone();
            setup.terminals.for_window(move || pulse.beat())
        };
        let deliver_if: attn_app::DeliverIf = {
            let (inbox, pulse) = (inbox.clone(), pulse.clone());
            Arc::new(move |update: attn_app::UpdateIf| {
                inbox.lock().unwrap().push(update);
                pulse.beat();
            })
        };
        let set_up = setup.into_update(Box::new(move || Some(*read.lock().unwrap())), deliver_if);
        inbox.lock().unwrap().push(Box::new(move |state, tx| {
            set_up(state, tx);
            true
        }));
        let bound = {
            let (inbox, pulse) = (inbox.clone(), pulse.clone());
            attn_app::bind(
                shared,
                store,
                daemon,
                terminals.clone(),
                wall,
                attn_app::LastProfile::default(),
                move |update: attn_app::Update| {
                    inbox.lock().unwrap().push(Box::new(move |state, tx| {
                        update(state, tx);
                        true
                    }));
                    pulse.beat();
                },
            )
        };
        TileRuntime {
            key,
            runtime,
            inbox,
            shown: true,
            keeps_running,
            frame: placed,
            terminals,
            screens: attn_app::screen::Screens::default(),
            _bound: bound,
        }
    }

    pub(crate) fn view(&self) -> TileWindowView {
        TileWindowView {
            key: self.key.clone(),
            shown: self.shown,
            frame: *self.frame.lock().unwrap(),
            showing: attn_app::desktop::tile_window_leaf(&self.runtime.state),
        }
    }

    pub(crate) fn screen(&self) -> Screen {
        Screen::read(self.runtime.accessibility_json())
    }

    /// Runs what the app handed the window, and draws it.
    pub(crate) fn settle(&mut self) {
        let updates = std::mem::take(&mut *self.inbox.lock().unwrap());
        for update in updates {
            self.runtime.update_if(update);
        }
        crate::frames::draw(&mut self.runtime, 0.0);
        self.land_motion();
        loop {
            while crate::frames::owed(&self.runtime) {
                crate::frames::draw(&mut self.runtime, 0.0);
                self.land_motion();
            }
            if !self.shown || !attn_app::screen::ids_drawn(&mut self.runtime) {
                break;
            }
            crate::frames::draw(&mut self.runtime, 0.0);
            self.land_motion();
        }
        if self.shown && self.screens.redraws(&self.runtime) {
            self.screens.draw_without_gpu(&mut self.runtime);
        }
    }

    /// Moves the window's clock on by `by`, as `World::advance` moves the main window's.
    pub(crate) fn advance(&mut self, by: std::time::Duration) {
        crate::frames::draw(&mut self.runtime, by.as_secs_f64());
    }

    /// Lands the motion the last frame started.
    fn land_motion(&mut self) {
        for _ in 0..crate::world::LANDING_SETTLES {
            if !self.runtime.animating {
                break;
            }
            self.runtime.settle_all();
            crate::frames::draw(&mut self.runtime, 0.0);
        }
    }

    pub(crate) fn idle(&self) -> bool {
        self.inbox.lock().unwrap().is_empty()
            && self.terminals.is_empty()
            && !self.runtime.state.pictures.decoding()
    }
}
