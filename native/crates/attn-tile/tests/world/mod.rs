//! A window of scripted tiles on a windowless Rune runtime, for the tests and the measuring
//! example: the test moves the frame clock and says what the last frame's update cost.

use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::AtomicU32;

use attn_tile::{Called, Data, Given, Pictures, Scripts, Stats};
use rune::{App, AppSpec, Cx, El, Env, Runtime, Tx, Waker, col, el, row};

pub const CELL: (f32, f32) = (300.0, 200.0);
pub const COLUMNS: usize = 5;
pub const FRAME: f64 = 1.0 / 60.0;
pub const SCREEN: &str = "screen.luau";

pub type ScreenFiles = Arc<BTreeMap<String, String>>;

pub struct World {
    pub scripts: Scripts<World>,
    pub screens: Vec<(String, String, ScreenFiles)>,
    pub pictures: Option<Pictures>,
    pub subjects: BTreeMap<String, Data>,
    /// As [`Given::body_held`].
    pub body_held: Option<bool>,
    pub shown: HashSet<String>,
    pub update_ms: f64,
    /// Follows the scripts twice in the next frame, as the app's window sometimes does before it draws.
    pub follows_twice: bool,
    pub called: Vec<Called>,
    pub wakes: Arc<AtomicU32>,
    pub asks: BTreeMap<String, String>,
    pub cell: (f32, f32),
    /// How many screens stand side by side before the next row.
    pub columns: usize,
    pub poll_ms: std::cell::Cell<f64>,
    pub view_ms: std::cell::Cell<f64>,
}

fn cpu_ms<T>(f: impl FnOnce() -> T) -> (T, f64) {
    let mark = rune::thread_cpu_mark();
    let out = f();
    (
        out,
        mark.and_then(rune::thread_cpu_since)
            .map_or(0.0, |ns| ns / 1e6),
    )
}

fn script(path: &str) -> String {
    let manifest_dir = std::env::var("CARGO_MANIFEST_DIR")
        .unwrap_or_else(|_| env!("CARGO_MANIFEST_DIR").to_string());
    let path = format!("{manifest_dir}/{path}");
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"))
}

/// The screen of the example module `name` in `examples/modules/`.
pub fn example(name: &str) -> String {
    script(&format!("../../../examples/modules/{name}/{name}.luau"))
}

/// The hostile screen `name` in `tiles/`.
pub fn hostile(name: &str) -> String {
    script(&format!("tiles/{name}.luau"))
}

pub fn files(source: &str) -> ScreenFiles {
    Arc::new(BTreeMap::from([(SCREEN.to_owned(), source.to_owned())]))
}

fn view(world: &World, cx: &mut Cx<World>) -> El {
    cx.labelled_buttons_keep_text();
    let (el, ms) = cpu_ms(|| grid(world, cx));
    world.view_ms.set(world.view_ms.get() + ms);
    el
}

fn grid(world: &World, _: &mut Cx<World>) -> El {
    let shown: Vec<_> = (world.screens.iter())
        .filter(|(key, ..)| world.shown.contains(key))
        .collect();
    let mut grid = col()
        .key("root")
        .on_window_focus(|world: &mut World, focused, _| world.scripts.window_focused(focused));
    for line in shown.chunks(world.columns) {
        let mut cells = row();
        for (key, module, files) in line {
            cells = cells.child(
                el().key(format!("cell.{key}"))
                    .size(world.cell.0, world.cell.1)
                    .child(world.scripts.draw_screen(
                        world,
                        key,
                        key,
                        module,
                        SCREEN,
                        files,
                        world.pictures.as_ref(),
                        Given {
                            dark: true,
                            subject: world.subjects.get(key).cloned().unwrap_or(Data::Nil),
                            body_held: world.body_held,
                            ..Given::default()
                        },
                    )),
            );
        }
        grid = grid.child(cells);
    }
    let opened = shown
        .iter()
        .flat_map(|(key, ..)| world.scripts.popovers(key));
    grid.children(opened)
}

fn poll(world: &mut World, now: f64, tx: &mut Tx) -> bool {
    let (follow, ms) = cpu_ms(|| world.scripts.follow(&world.shown, now, world.update_ms, tx));
    world.poll_ms.set(world.poll_ms.get() + ms);
    world.called.extend(follow.called);
    if std::mem::take(&mut world.follows_twice) {
        return poll(world, now, tx) || follow.changed;
    }
    follow.changed
}

fn setup(world: &mut World, _: Waker) {
    let wakes = world.wakes.clone();
    world.scripts.set_waker(Arc::new(move || {
        wakes.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }));
}

pub struct Window {
    pub rt: Runtime<World>,
}

impl Window {
    /// What assistive technology reads of the last frame.
    pub fn tree(&self) -> serde_json::Value {
        serde_json::from_str(&self.rt.accessibility_json().to_string())
            .expect("accessibility_json emits valid JSON")
    }

    /// Module screens, each `(key, source)`, all shown, laid out `COLUMNS` to a row, each in a
    /// `CELL`.
    pub fn new(screens: &[(&str, &str)]) -> Window {
        Window::sized(screens, CELL)
    }

    pub fn sized(screens: &[(&str, &str)], cell: (f32, f32)) -> Window {
        let rows = screens.len().div_ceil(COLUMNS).max(1);
        let size = (
            cell.0 * screens.len().clamp(1, COLUMNS) as f32,
            cell.1 * rows as f32,
        );
        let world = World {
            scripts: Scripts::default(),
            shown: screens.iter().map(|(k, _)| (*k).to_owned()).collect(),
            screens: (screens.iter())
                .map(|(key, source)| ((*key).to_owned(), (*key).to_owned(), files(source)))
                .collect(),
            pictures: None,
            subjects: BTreeMap::new(),
            body_held: None,
            update_ms: 0.0,
            follows_twice: false,
            called: Vec::new(),
            wakes: Arc::default(),
            cell,
            columns: COLUMNS,
            asks: BTreeMap::new(),
            poll_ms: Default::default(),
            view_ms: Default::default(),
        };
        let spec = AppSpec {
            poll: Some(poll),
            setup: Some(setup),
            ..AppSpec::new("tiles", size, World::unused, view)
        };
        let rt = App::new(spec)
            .init(move || world)
            .headless_runtime(size, Env::new(true, 1.0));
        Window { rt }
    }

    /// Module screens, each `(key, source)` in a `cell` of its own, one below the other.
    pub fn screens(
        screens: &[(&str, &str)],
        cell: (f32, f32),
        setup: impl FnOnce(&mut World),
    ) -> Window {
        let size = (cell.0, cell.1 * screens.len().max(1) as f32);
        let mut window = Window::sized(&[], size);
        window.update(|world| {
            world.cell = cell;
            world.columns = 1;
            setup(world);
            for (key, source) in screens {
                world
                    .screens
                    .push(((*key).to_owned(), (*key).to_owned(), files(source)));
                world.shown.insert((*key).to_owned());
            }
        });
        window
    }

    /// Multiple drawings of one `module`'s screens, each `(key, source)` in a `cell` of its own.
    pub fn module_screens(
        module: &str,
        screens: &[(&str, &str)],
        cell: (f32, f32),
        setup: impl FnOnce(&mut World),
    ) -> Window {
        let size = (cell.0, cell.1 * screens.len().max(1) as f32);
        let mut window = Window::sized(&[], size);
        window.update(|world| {
            world.cell = cell;
            world.columns = 1;
            setup(world);
            for (key, source) in screens {
                world
                    .screens
                    .push(((*key).to_owned(), module.to_owned(), files(source)));
                world.shown.insert((*key).to_owned());
            }
        });
        window
    }

    /// A module's screen `key`, its script `source`, alone in the window and shown.
    pub fn screen(key: &str, source: &str) -> Window {
        Window::screen_beside(key, source, &[])
    }

    /// [`Window::screen`] in a module that also holds `beside`, files by name the script requires.
    pub fn screen_beside(key: &str, source: &str, beside: &[(&str, &str)]) -> Window {
        let mut window = Window::new(&[]);
        let files = (beside
            .iter()
            .map(|(name, text)| ((*name).to_owned(), (*text).to_owned())))
        .chain([(SCREEN.to_owned(), source.to_owned())]);
        let files = Arc::new(files.collect::<BTreeMap<_, _>>());
        window.update(|world| {
            world.screens.push((key.to_owned(), key.to_owned(), files));
            world.shown.insert(key.to_owned());
        });
        window
    }

    pub fn frames(&mut self, n: usize) {
        for _ in 0..n {
            self.rt.frame(FRAME);
        }
    }

    /// Frames until every item has its place in its list. How many that takes depends on how busy
    /// the machine is, because a frame places items only for a few milliseconds.
    pub fn frames_until_placed(&mut self) {
        while self.world().scripts.placing() {
            self.frames(1);
        }
    }

    pub fn world(&self) -> &World {
        &self.rt.state
    }

    pub fn world_mut(&mut self) -> &mut World {
        &mut self.rt.state
    }

    pub fn update(&mut self, f: impl FnOnce(&mut World)) {
        self.rt.update(|world, _| f(world));
    }

    pub fn update_tx(&mut self, f: impl FnOnce(&mut World, &mut Tx)) {
        self.rt.update(f);
    }

    pub fn stats(&self, tile: &str) -> Stats {
        self.world()
            .scripts
            .stats(&tile.to_owned())
            .unwrap_or_else(|| panic!("no tile {tile}"))
    }
}

impl World {
    fn unused() -> World {
        unreachable!("the window's world comes from Window::new")
    }
}
