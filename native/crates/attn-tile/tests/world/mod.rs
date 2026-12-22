//! A window of scripted tiles on a windowless Rune runtime, for the tests and the measuring
//! example: the test moves the frame clock and says what the last frame's update cost.

use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::AtomicU32;

use attn_protocol::ViewPartScript;
use attn_tile::{Asked, Called, Data, Given, Pictures, Saved, Scripts, Stats};
use rune::{App, AppSpec, Cx, El, Env, Runtime, Tx, Waker, col, el, row};

pub const CELL: (f32, f32) = (300.0, 200.0);
pub const COLUMNS: usize = 5;
pub const FRAME: f64 = 1.0 / 60.0;
pub const SCREEN: &str = "screen.luau";

pub type ScreenFiles = Arc<BTreeMap<String, String>>;

pub struct World {
    pub scripts: Scripts<World>,
    pub tiles: Vec<(String, ViewPartScript)>,
    pub screens: Vec<(String, String, ScreenFiles)>,
    pub pictures: Option<Pictures>,
    pub subjects: BTreeMap<String, Data>,
    pub shown: HashSet<String>,
    pub update_ms: f64,
    /// Follows the scripts twice in the next frame, as the app's window sometimes does before it draws.
    pub follows_twice: bool,
    pub asked: Vec<Asked>,
    pub called: Vec<Called>,
    pub saved: Vec<Saved>,
    pub wakes: Arc<AtomicU32>,
    pub given: Given,
    pub givens_taken: std::cell::Cell<u32>,
    pub cell: (f32, f32),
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

/// The tile `name`: one of the view language's reference tiles, which `attn view guide script`
/// shows, or one of this crate's own test tiles in `tiles/`.
pub fn tile(name: &str) -> ViewPartScript {
    let manifest = env!("CARGO_MANIFEST_DIR");
    let path = [
        format!("{manifest}/../../../internal/viewlang/testdata/v1/tiles/{name}.luau"),
        format!("{manifest}/tiles/{name}.luau"),
    ]
    .into_iter()
    .find(|path| std::path::Path::new(path).exists())
    .unwrap_or_else(|| panic!("no tile {name}"));
    let source = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
    ViewPartScript {
        file: format!("{name}.luau"),
        source,
    }
}

/// Sixty cards in four columns, as a view's `board` source gives them.
pub fn board() -> Data {
    let text = |s: String| Data::String(s);
    let columns = ["Backlog", "Doing", "Review", "Done"].map(|c| text(c.to_owned()));
    let cards = (0..60).map(|i| {
        Data::Map(
            [
                ("id".to_owned(), text(format!("c-{i}"))),
                ("title".to_owned(), text(format!("Card {i}"))),
                ("column".to_owned(), Data::Integer(i % 4 + 1)),
            ]
            .into(),
        )
    });
    Data::Map(
        [
            ("columns".to_owned(), Data::List(columns.into())),
            ("cards".to_owned(), Data::List(cards.collect())),
        ]
        .into(),
    )
}

pub fn inline(source: &str) -> ViewPartScript {
    ViewPartScript {
        file: "tile.luau".into(),
        source: source.into(),
    }
}

fn view(world: &World, cx: &mut Cx<World>) -> El {
    let (el, ms) = cpu_ms(|| grid(world, cx));
    world.view_ms.set(world.view_ms.get() + ms);
    el
}

fn grid(world: &World, _: &mut Cx<World>) -> El {
    let shown: Vec<&(String, ViewPartScript)> = world
        .tiles
        .iter()
        .filter(|(key, _)| world.shown.contains(key))
        .collect();
    let mut grid = col()
        .key("root")
        .on_window_focus(|world: &mut World, focused, _| world.scripts.window_focused(focused));
    for (key, module, files) in &world.screens {
        if world.shown.contains(key) {
            grid = grid.child(
                el().key(format!("cell.{key}"))
                    .size(world.cell.0, world.cell.1)
                    .child(world.scripts.draw_screen(
                        key,
                        key,
                        module,
                        SCREEN,
                        files,
                        world.pictures.as_ref(),
                        Given {
                            dark: true,
                            subject: world.subjects.get(key).cloned().unwrap_or(Data::Nil),
                            ..Given::default()
                        },
                    )),
            );
        }
    }
    for line in shown.chunks(COLUMNS) {
        let mut cells = row();
        for (key, part) in line {
            cells = cells.child(
                el().key(format!("cell.{key}"))
                    .size(world.cell.0, world.cell.1)
                    .child(
                        world
                            .scripts
                            .draw(key, key, part, given_version(&world.given), || {
                                world.givens_taken.set(world.givens_taken.get() + 1);
                                world.given.clone()
                            }),
                    ),
            );
        }
        grid = grid.child(cells);
    }
    grid
}

fn poll(world: &mut World, now: f64, tx: &mut Tx) -> bool {
    let version = given_version(&world.given);
    for key in &world.shown {
        (world.scripts).hear(key, version, || world.given.values.clone());
    }
    let (follow, ms) = cpu_ms(|| world.scripts.follow(&world.shown, now, world.update_ms, tx));
    world.poll_ms.set(world.poll_ms.get() + ms);
    world.asked.extend(follow.asked);
    world.called.extend(follow.called);
    world.saved.extend(follow.saved);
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
    /// The tiles, all shown, laid out `COLUMNS` to a row, each in a `CELL`.
    pub fn new(tiles: Vec<(&str, ViewPartScript)>) -> Window {
        Window::sized(tiles, CELL)
    }

    pub fn sized(tiles: Vec<(&str, ViewPartScript)>, cell: (f32, f32)) -> Window {
        let tiles: Vec<(String, ViewPartScript)> =
            tiles.into_iter().map(|(k, p)| (k.to_owned(), p)).collect();
        let rows = tiles.len().div_ceil(COLUMNS).max(1);
        let size = (
            cell.0 * tiles.len().clamp(1, COLUMNS) as f32,
            cell.1 * rows as f32,
        );
        let world = World {
            scripts: Scripts::default(),
            shown: tiles.iter().map(|(k, _)| k.clone()).collect(),
            tiles,
            screens: Vec::new(),
            pictures: None,
            subjects: BTreeMap::new(),
            update_ms: 0.0,
            follows_twice: false,
            asked: Vec::new(),
            called: Vec::new(),
            saved: Vec::new(),
            wakes: Arc::default(),
            cell,
            givens_taken: std::cell::Cell::new(0),
            poll_ms: Default::default(),
            view_ms: Default::default(),
            given: Given {
                values: [("board".to_owned(), board())].into(),
                ..Given::default()
            },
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
        let mut window = Window::sized(Vec::new(), size);
        window.update(|world| {
            world.cell = cell;
            setup(world);
            for (key, source) in screens {
                let files = Arc::new(BTreeMap::from([(SCREEN.to_owned(), (*source).to_owned())]));
                world
                    .screens
                    .push(((*key).to_owned(), (*key).to_owned(), files));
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
        let mut window = Window::sized(Vec::new(), size);
        window.update(|world| {
            world.cell = cell;
            setup(world);
            for (key, source) in screens {
                let files = Arc::new(BTreeMap::from([(SCREEN.to_owned(), (*source).to_owned())]));
                world
                    .screens
                    .push(((*key).to_owned(), module.to_owned(), files));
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
        let mut window = Window::new(Vec::new());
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

fn given_version(given: &Given) -> u64 {
    let mut hasher = std::hash::DefaultHasher::new();
    std::hash::Hash::hash(&format!("{given:?}"), &mut hasher);
    std::hash::Hasher::finish(&hasher)
}
