//! A module's VM as the measured cases run it: the screen attn runs in a tile, over its own
//! store, placing every waiting item at once unless a case slices it.

use std::cell::Cell;
use std::rc::Rc;

use rune_luau::Script;

use crate::doors::SharedDoors;
use crate::host;
use crate::screen::{Logos, Screen, Shared};
use crate::store::{Change, path};

pub(crate) struct Vm {
    pub(crate) script: Rc<Script>,
    pub(crate) screen: Rc<Screen>,
    shared: Rc<Shared>,
    doors: SharedDoors,
    drawn: Cell<Option<u64>>,
}

impl Vm {
    pub(crate) fn new(name: &str, source: &str, now: &str) -> Vm {
        let file = format!("{name}.luau");
        Vm::module(name, &file, &[(&file, source)], now)
    }

    /// A module's VM from `entry` and the files it requires, each by its path in the module.
    pub(crate) fn module(name: &str, entry: &str, files: &[(&str, &str)], now: &str) -> Vm {
        let shared = Rc::new(Shared::default());
        shared.set_now(now);
        shared.set_logos(1, || Logos {
            other: Some((&attn_ui::icon::AGENT).into()),
            ..Default::default()
        });
        let doors = SharedDoors::default();
        name.clone_into(&mut doors.borrow_mut().name);
        let screen = Screen::new(shared.clone(), doors.clone(), name.to_owned());
        let options = host::options::<()>(entry, &doors, &screen, host::Hooks::default());
        let sources = (files.iter()).fold(rune_luau::Sources::new(), |sources, (path, text)| {
            sources.with(path, *text)
        });
        let script = Rc::new(Script::with_options(name, sources.entry(entry), options));
        if let Some(error) = script.error() {
            panic!("{name}: {}", error.message);
        }
        script
            .with_lua(super::gc::observe)
            .expect("the VM runs")
            .expect("the GC observer installs");
        screen.attach(&script);
        Vm {
            script,
            screen,
            shared,
            doors,
            drawn: Cell::new(None),
        }
    }

    pub(crate) fn apply(&self, changes: Vec<Change>) {
        let touched = self.shared.apply(changes);
        self.screen.touched(&touched);
    }

    /// Takes every stored value away and places the lists empty again.
    pub(crate) fn empty(&self, roots: &[&str]) {
        self.apply(
            roots
                .iter()
                .map(|root| Change::remove(path(&[root])))
                .collect(),
        );
        self.place_all();
    }

    /// Places every waiting item, a turn at a time.
    pub(crate) fn place_all(&self) {
        while self.screen.place(f64::INFINITY).waiting {}
    }

    /// Draws the screen again when something its last render read has moved, as a tile does.
    pub(crate) fn render(&self) {
        let revision = Some(self.screen.revision());
        if self.drawn.replace(revision) == revision {
            return;
        }
        self.script.begin_frame();
        let (drawn, _) = host::render::<()>(&self.script, &self.screen, &self.doors, true);
        self.expect_drawn("render", &drawn);
    }

    pub(crate) fn row(&self, id: usize, key: &str) {
        self.script.begin_frame();
        let drawn = self.screen.build_shown::<()>(id, key);
        self.expect_drawn(key, &drawn);
    }

    fn expect_drawn(&self, what: &str, drawn: &rune::El) {
        if drawn.key_ref() == Some("luau-error") {
            panic!("{what}: {:?}", self.script.log().last());
        }
    }

    pub(crate) fn keys(&self, id: usize) -> Vec<String> {
        self.screen
            .top(id, usize::MAX)
            .into_iter()
            .map(|(k, _)| k)
            .collect()
    }

    pub(crate) fn gc_step(&self) {
        self.script.with_lua(|lua| lua.gc_step().ok());
    }

    pub(crate) fn memory(&self) -> usize {
        self.script.memory()
    }
}

pub(crate) fn ms(d: std::time::Duration) -> f64 {
    d.as_secs_f64() * 1e3
}
