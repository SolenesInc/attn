use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use attn_ui::blocks::{Notice, Reader};
use attn_ui::system::{Button, Look};
use rune::{El, Tx, Waker, col};
use rune_luau::{Data, LogLevel, Script, ScriptOptions, Sources, mlua};

use crate::doors::{self, Done, Doors, Failure, SharedDoors};
use crate::fences::{self, Account};
use crate::fields::{Fields, FieldsOf, Paste, PastesOf};
use crate::kinds;
use crate::local::{Kept, Saved};
use crate::nodes::{self, Dragged};
use crate::pictures::{Drawn, Pictures};
use crate::screen::{self, Screen, Shared};
use crate::store::{Change, Touched};
use crate::surface;
use crate::times::{ChangeSummary, ChangeTimes};

/// A tile's script in one file.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct OneFile {
    pub file: String,
    pub source: String,
}

/// What a script asked of attn, which the app carries out as its other parts' doors do.
#[derive(Clone, Debug, PartialEq)]
pub enum Ask {
    Answer { name: String, value: Data },
    Run { command: String, args: Data },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Asked<K = String> {
    pub tile: K,
    pub ask: Ask,
}

/// What the view gives its script, which the host asks for again when its version moves.
#[derive(Clone, Debug, Default)]
pub struct Given {
    pub values: BTreeMap<String, Data>,
    pub answers: BTreeMap<String, Data>,
    pub commands: Vec<String>,
    pub dark: bool,
    pub reduced_motion: bool,
    pub subject: Data,
}

/// A change in a tile's script: it started, failed, was stopped, logged a warning or runs again, or
/// the tile is gone and `runs` is false. `warnings` holds each distinct one since the script started.
#[derive(Clone, Debug, PartialEq)]
pub struct Report<K = String> {
    pub tile: K,
    pub runs: bool,
    pub problem: Option<String>,
    pub line: Option<u32>,
    pub warnings: Vec<String>,
}

/// What a screen's running script raised, as Luau says it, and where: the file of the module it
/// names, else the screen's own script. A failed `render` stands until one succeeds, and any
/// other error `closes` with [`Scripts::close_raised`].
#[derive(Clone, Debug, PartialEq)]
pub struct Raised {
    pub text: String,
    pub closes: bool,
    pub file: Option<String>,
    pub line: Option<u32>,
}

#[derive(Debug)]
pub struct Follow<K = String> {
    pub changed: bool,
    pub asked: Vec<Asked<K>>,
    pub called: Vec<Called<K>>,
    /// The data screens keep on this machine that the host saves now.
    pub saved: Vec<Saved>,
}

impl<K> Default for Follow<K> {
    fn default() -> Follow<K> {
        Follow {
            changed: false,
            asked: Vec::new(),
            called: Vec::new(),
            saved: Vec::new(),
        }
    }
}

/// One of attn's own commands a screen ran with `attn.run`, a module data write from `store.put`
/// or `store.remove`, or a surface action: the app carries it out and gives the outcome, which
/// the handler that ran it gets back.
#[derive(Debug)]
pub struct Called<K = String> {
    pub tile: K,
    /// The module that owns the surface whose node ran this action, which runs it as its own
    /// command; none for a command a script ran.
    pub owner: Option<String>,
    pub command: String,
    pub args: Data,
    pub write: Option<Change>,
    pub unprompted: bool,
    pub outcome: Outcome,
}

/// How a command a screen ran, or a surface's action, ended, and the run on the home it ended
/// when it has one. Dropped without an answer, it ended unknown.
pub struct Outcome {
    done: Option<Done>,
    run: Option<String>,
    result: Option<Data>,
    answered: Rc<Cell<bool>>,
}

impl Outcome {
    /// Names the run on the home that this command is, which the handler gets back as `run`
    /// however the command ends.
    pub fn run(&mut self, id: &str) {
        self.run = Some(id.to_owned());
    }

    pub fn ok(mut self) {
        self.give("ok", None);
    }

    pub fn answered(mut self, result: Data) {
        self.result = Some(result);
        self.give("ok", None);
    }

    pub fn needs_press(self, command: &str) {
        self.refused(format!(
            "attn.run(\"{command}\"): attn's own commands run only from the person's own press or key, before the handler waits"
        ));
    }

    pub fn refused(mut self, reason: impl Into<String>) {
        self.give("refused", Some(reason.into()));
    }

    pub fn unknown(mut self, reason: Option<String>) {
        self.give("unknown", reason);
    }

    fn give(&mut self, outcome: &str, reason: Option<String>) {
        match self.done.take() {
            Some(Done::Script(done)) => {
                let mut fields = BTreeMap::from([("outcome".to_owned(), Data::from(outcome))]);
                if let Some(reason) = reason {
                    fields.insert("reason".to_owned(), Data::from(reason));
                }
                if let Some(run) = self.run.take() {
                    fields.insert("run".to_owned(), Data::from(run));
                }
                if let Some(result) = self.result.take() {
                    fields.insert("result".to_owned(), result);
                }
                self.answered.set(true);
                done.complete(Data::Map(fields));
            }
            Some(Done::Surface(done)) => done(outcome, reason),
            None => {}
        }
    }
}

impl Drop for Outcome {
    fn drop(&mut self) {
        self.give("unknown", None);
    }
}

impl std::fmt::Debug for Outcome {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(if self.done.is_some() {
            "Outcome(waiting)"
        } else {
            "Outcome(given)"
        })
    }
}

/// A tile's script: a view's one file, a module's files and the screen that starts them, or the
/// one line a surface screen runs to draw the surface its module keeps under `from`.
#[derive(Clone)]
enum Source {
    View(OneFile),
    Module {
        module: String,
        entry: String,
        files: Arc<BTreeMap<String, String>>,
    },
    Surface {
        module: String,
        from: String,
    },
}

const SURFACE_SCREEN: &str = "surface.luau";
const PERSONS_ACTS: [&str; 3] = ["press", "middle-press", "link"];

impl Source {
    fn module(&self) -> String {
        match self {
            Source::View(_) => String::new(),
            Source::Module { module, .. } | Source::Surface { module, .. } => module.clone(),
        }
    }

    fn file(&self) -> &str {
        match self {
            Source::View(part) => &part.file,
            Source::Module { entry, .. } => entry,
            Source::Surface { .. } => SURFACE_SCREEN,
        }
    }

    /// The file `problem` names on the line [`line_of`] reads from it, or the screen's script when
    /// it names no other file of the source; none for a surface screen, which has no file.
    fn file_of(&self, problem: &str) -> Option<String> {
        let named = problem.split_once(".luau:").map(|(before, _)| before);
        let names = |path: &str| {
            let stem = path.strip_suffix(".luau");
            (named.zip(stem))
                .and_then(|(named, stem)| named.strip_suffix(stem))
                .is_some_and(|before| {
                    !before.ends_with(|c: char| c.is_alphanumeric() || "/_-.".contains(c))
                })
        };
        match self {
            Source::View(part) => Some(part.file.clone()),
            Source::Module { entry, files, .. } => Some(
                (files.keys().find(|path| names(path)))
                    .unwrap_or(entry)
                    .clone(),
            ),
            Source::Surface { .. } => None,
        }
    }

    fn sources(&self) -> Sources {
        match self {
            Source::View(part) => Sources::new().with(&part.file, part.source.as_str()),
            Source::Module { files, .. } => {
                files.iter().fold(Sources::new(), |sources, (path, text)| {
                    sources.with(path, text.as_str())
                })
            }
            Source::Surface { from, .. } => Sources::new().with(
                SURFACE_SCREEN,
                format!(
                    "local ui = require(\"@rune/ui\")\nreturn {{ render = function() return ui.surface({{ from = {from:?} }}) end }}\n"
                )
                .as_str(),
            ),
        }
        .entry(self.file())
    }

    fn same(&self, other: &Source) -> bool {
        match (self, other) {
            (Source::View(a), Source::View(b)) => a.source == b.source && a.file == b.file,
            (
                Source::Module {
                    module: ma,
                    entry: a,
                    files: fa,
                },
                Source::Module {
                    module: mb,
                    entry: b,
                    files: fb,
                },
            ) => ma == mb && a == b && (Arc::ptr_eq(fa, fb) || fa == fb),
            (
                Source::Surface {
                    module: ma,
                    from: a,
                },
                Source::Surface {
                    module: mb,
                    from: b,
                },
            ) => ma == mb && a == b,
            _ => false,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Stats {
    pub entries: u64,
    pub script_ms: f64,
    pub worst_entry_ms: f64,
    pub start_ms: f64,
    pub turns: u64,
    pub skipped: u64,
    pub strikes: usize,
    pub stopped: Option<String>,
    pub memory: usize,
    pub nodes: usize,
}

/// What the home last heard of a tile: whether a window shows and runs it, its problem, and its
/// warnings.
type Told = (bool, Option<String>, Vec<String>);

#[derive(Clone)]
enum Life {
    Running,
    Failed(String),
    Stopped(String),
}

struct Tile<K> {
    key: Rc<RefCell<K>>,
    name: RefCell<String>,
    script: RefCell<Rc<Script>>,
    source: RefCell<Source>,
    doors: SharedDoors,
    screen: Rc<Screen>,
    account: RefCell<Account>,
    life: RefCell<Life>,
    render_error: RefCell<Option<String>>,
    reported: RefCell<Option<Told>>,
    restart: Rc<Cell<bool>>,
    drawn: Cell<u64>,
    owes_draw: Cell<bool>,
    answered: Rc<Cell<bool>>,
    shown: Cell<bool>,
    hidden_at: Cell<f64>,
    away: Cell<Option<f64>>,
    last_frame: Cell<Option<f64>>,
    missed: RefCell<BTreeSet<String>>,
    told_size: Cell<[f32; 2]>,
    start_ms: Cell<f64>,
    starts: Cell<u64>,
    givens: Cell<u64>,
    given_version: Cell<u64>,
    reduced_motion: Cell<bool>,
    inks_given: Cell<u64>,
    quiet: Cell<u64>,
    heard_revision: Cell<u64>,
}

impl<K> Tile<K> {
    fn running(&self) -> bool {
        matches!(*self.life.borrow(), Life::Running)
    }

    /// Takes the paths a change of module data touched, and forgets what the person typed in the
    /// surface nodes that it took away.
    fn touched(&self, touched: &Touched) {
        let removed = self.screen.touched(touched);
        if !removed.is_empty() {
            let name = self.name.borrow().clone();
            let mut doors = self.doors.borrow_mut();
            for key in removed {
                doors.cleared.push((name.clone(), key));
            }
        }
    }

    fn problem(&self) -> Option<String> {
        match &*self.life.borrow() {
            Life::Stopped(why) => Some(format!("attn stopped the tile: {why}")),
            Life::Failed(error) => Some(error.clone()),
            Life::Running => self
                .render_error
                .borrow()
                .clone()
                .or_else(|| Some(self.doors.borrow().error.as_ref()?.text.clone())),
        }
    }

    fn closed(&self) -> bool {
        (self.doors.borrow().error.as_ref()).is_some_and(|error| error.closed)
    }

    fn told(&self) -> Told {
        match self.shown.get() {
            true => (true, self.problem(), self.doors.borrow().warnings.clone()),
            false => (false, None, Vec::new()),
        }
    }

    fn end(&self, life: Life) {
        self.doors.borrow().wipe_canvases();
        *self.life.borrow_mut() = life;
    }

    /// Takes what the view gives the script.
    fn take(&self, given: &Given) {
        self.reduced_motion.set(given.reduced_motion);
        self.hear(&given.values);
        let mut d = self.doors.borrow_mut();
        if d.answers != given.answers || d.commands != given.commands || d.dark != given.dark {
            self.givens.set(self.givens.get().wrapping_add(1));
        }
        d.answers.clone_from(&given.answers);
        d.commands.clone_from(&given.commands);
        if d.dark != given.dark {
            d.dark = given.dark;
            for list in d.canvases.values() {
                list.borrow_mut().dark = given.dark;
            }
        }
    }

    /// Takes the view's values, keeping each that changed for its next turn to tell the script.
    fn hear(&self, values: &BTreeMap<String, Data>) {
        let mut d = self.doors.borrow_mut();
        if d.values == *values {
            return;
        }
        self.givens.set(self.givens.get().wrapping_add(1));
        let mut missed = self.missed.borrow_mut();
        for (name, value) in values {
            if d.values.get(name) != Some(value) {
                missed.insert(name.clone());
            }
        }
        d.values.clone_from(values);
    }
}

/// The scripted tiles of one window, by where each is drawn: one VM each.
pub struct Scripts<S, K = String> {
    tiles: RefCell<BTreeMap<K, Rc<Tile<K>>>>,
    fields: Fields,
    fields_of: Option<FieldsOf<S>>,
    pastes_of: Option<PastesOf<S, K>>,
    shared: Rc<Shared>,
    waker: RefCell<Option<Waker>>,
    forgotten: Vec<K>,
    started: Cell<u64>,
    changes: u64,
    followed_at: Option<f64>,
    times: RefCell<ChangeTimes>,
    shape: std::marker::PhantomData<S>,
}

impl<S: 'static, K: Ord> Default for Scripts<S, K> {
    fn default() -> Scripts<S, K> {
        Scripts {
            tiles: RefCell::default(),
            fields: Fields::default(),
            fields_of: None,
            pastes_of: None,
            shared: Rc::default(),
            waker: RefCell::default(),
            forgotten: Vec::new(),
            started: Cell::new(0),
            changes: 0,
            followed_at: None,
            times: RefCell::default(),
            shape: std::marker::PhantomData,
        }
    }
}

impl<S: 'static, K: Ord + Hash + Clone + 'static> Scripts<S, K> {
    /// Keeps what the person types into screens' fields in these scripts' [`Fields`], which
    /// `of` reaches from the host's state. Without it a screen's fields show their text and
    /// take no typing.
    pub fn keep_fields(&mut self, of: FieldsOf<S>) {
        self.fields_of = Some(of);
    }

    /// Keeps a picture pasted into a screen's field where `of` puts it, and hands its `onPaste`
    /// what `of` says. Without it a field takes pasted text only.
    pub fn keep_pastes(&mut self, of: PastesOf<S, K>) {
        self.pastes_of = Some(of);
    }

    /// Lets module screens draw surfaces, `ui.surface`, and the kinds as `ui.<kind>`, from the
    /// next screen that starts. While `shown` is false, `ui.surface` draws nothing and its
    /// actions run nothing, in screens already running too.
    pub fn show_surfaces(&self, shown: bool) {
        self.shared.show_surfaces(shown);
    }

    /// Lets the person drag files out of tiles into other apps: what `ui.dragFile` and a surface
    /// node's `file` hold. Off until a host turns it on, since the files are the home machine's.
    pub fn let_files_out(&self, out: bool) {
        self.shared.let_files_out(out);
    }

    /// Draws every script in `scheme` from its next drawing on: the one the host draws in.
    pub fn draw_in(&self, scheme: &Rc<attn_ui::colors::ColorScheme>) {
        self.shared.inks().give(scheme);
    }

    /// What the person typed into screens' fields.
    pub fn fields_mut(&mut self) -> &mut Fields {
        &mut self.fields
    }

    /// The popovers the screen at `key` opened in its last render, for the window's layers.
    pub fn popovers(&self, key: &K) -> Vec<El> {
        (self.tiles.borrow().get(key))
            .filter(|tile| tile.running())
            .map(|tile| tile.doors.borrow().popovers.clone())
            .unwrap_or_default()
    }

    /// Whether the tile drawn at `key` currently holds an open popover.
    pub fn has_popover(&self, key: &K) -> bool {
        (self.tiles.borrow().get(key))
            .filter(|tile| tile.running())
            .is_some_and(|tile| !tile.doors.borrow().popovers.is_empty())
    }

    /// The body of the tile drawn at `key`, whose elements are keyed by `name`: its script's
    /// elements, or attn's card when the script failed or was stopped. Starts the script the
    /// first time, and reloads it when its source changed.
    ///
    /// `given` is asked for only when `version` differs from the version it last gave, so a
    /// tile that draws every frame converts the view's data only when it changes.
    pub fn draw(
        &self,
        key: &K,
        name: &str,
        script: &OneFile,
        version: u64,
        given: impl FnOnce() -> Given,
    ) -> El {
        self.draw_source(
            key,
            name,
            Source::View(script.clone()),
            version,
            None,
            given,
        )
    }

    /// The body of `module`'s screen drawn at `key`, its script `entry` among `files`, as
    /// [`Scripts::draw`] draws a view's tile, its `ui.image` parts showing `pictures`: none
    /// where the host shows no pictures. `given` holds the scheme and the subject the screen
    /// was opened for, which the screen at `key` keeps for its life.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_screen(
        &self,
        key: &K,
        name: &str,
        module: &str,
        entry: &str,
        files: &Arc<BTreeMap<String, String>>,
        pictures: Option<&Pictures>,
        given: Given,
    ) -> El {
        let source = Source::Module {
            module: module.to_owned(),
            entry: entry.to_owned(),
            files: files.clone(),
        };
        self.draw_source(key, name, source, u64::from(given.dark), pictures, || given)
    }

    /// The body of `module`'s surface screen drawn at `key`: the surface `module` keeps under
    /// `data`, drawn as a screen whose script is `ui.surface` alone.
    pub fn draw_surface_screen(
        &self,
        key: &K,
        name: &str,
        module: &str,
        data: &str,
        pictures: Option<&Pictures>,
        dark: bool,
    ) -> El {
        let source = Source::Surface {
            module: module.to_owned(),
            from: data.to_owned(),
        };
        self.draw_source(key, name, source, u64::from(dark), pictures, || Given {
            dark,
            ..Given::default()
        })
    }

    /// Whether the last render of the module screen drawn at `key` returned nil, so it draws
    /// nothing.
    pub fn returned_nil(&self, key: &K) -> bool {
        (self.tiles.borrow().get(key))
            .is_some_and(|tile| tile.running() && tile.doors.borrow().returned_nil)
    }

    /// Sends a synthetic key press (such as from `attn surface press`) to the surface drawn at
    /// `key`.
    pub fn press_surface_key(&self, key: &K, ev: &rune::KeyEvent, tx: &mut Tx) -> bool {
        let tile = self.tiles.borrow().get(key).cloned();
        let Some(tile) = tile.filter(|t| t.running()) else {
            return false;
        };
        let handled = crate::surface::press_key(&tile.screen, &tile.doors, ev);
        if handled {
            flush_doors_focus(&tile.doors, Some(&tile.screen), tx);
        }
        handled
    }

    pub fn apply_pending_focus(&self, key: &K, tx: &mut Tx) -> bool {
        let tile = self.tiles.borrow().get(key).cloned();
        tile.filter(|t| t.running())
            .is_some_and(|tile| flush_doors_focus(&tile.doors, Some(&tile.screen), tx))
    }

    fn draw_source(
        &self,
        key: &K,
        name: &str,
        source: Source,
        version: u64,
        pictures: Option<&Pictures>,
        given: impl FnOnce() -> Given,
    ) -> El {
        let tile = self.tile(key, name, source, version, given);
        tile.screen.give_pictures(pictures);
        let (dark, reduced_motion) = (tile.doors.borrow().dark, tile.reduced_motion.get());
        let inks_given = self.shared.inks().given();
        if tile.inks_given.replace(inks_given) != inks_given {
            forget_memos(&tile.script.borrow(), reduced_motion);
        }
        tile.script.borrow().set_reduced_motion(reduced_motion);
        let was_animating = tile.doors.borrow().animate;
        let wake_before = tile.screen.render_wake_at();
        let was_clocked = tile.screen.clocked();
        let body = match tile.life.borrow().clone() {
            Life::Stopped(why) => {
                card::<S, K>(&tile, "attn stopped this tile", &why, "Restart", dark)
            }
            Life::Failed(error) => {
                card::<S, K>(&tile, "The tile's script failed", &error, "Reload", dark)
            }
            Life::Running => {
                let typed = self.fields.of(&tile.name.borrow());
                surface::<S, K>(&tile, typed, dark, reduced_motion)
            }
        };
        let started_animating = !was_animating && tile.doors.borrow().animate;
        let wake_after = tile.screen.render_wake_at();
        let new_deadline = (wake_after.is_some() && wake_after != wake_before)
            || (tile.screen.clocked() && !was_clocked);
        if (*tile.reported.borrow() != Some(tile.told()) || started_animating || new_deadline)
            && let Some(waker) = self.waker.borrow().clone()
        {
            waker();
        }
        let doors = tile.doors.clone();
        let mount_doors = tile.doors.clone();
        let mount_screen = tile.screen.clone();
        col()
            .key(format!("tile.{}.script", tile.name.borrow()))
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .clip_soft(0.0)
            .on_mount(move |_: &mut S, tx: &mut Tx| {
                let _ = flush_doors_focus(&mount_doors, Some(&mount_screen), tx);
            })
            .on_layout_any(move |rect, _| doors.borrow_mut().size = [rect[2], rect[3]])
            .child(body)
    }

    fn tile(
        &self,
        key: &K,
        name: &str,
        script: Source,
        version: u64,
        given: impl FnOnce() -> Given,
    ) -> Rc<Tile<K>> {
        if let Some(tile) = self.tiles.borrow().get(key).cloned() {
            if *tile.name.borrow() != name {
                name.clone_into(&mut tile.name.borrow_mut());
                name.clone_into(&mut tile.doors.borrow_mut().name);
            }
            let changed = !tile.source.borrow().same(&script);
            if tile.given_version.replace(version) != version {
                tile.take(&given());
            }
            if changed {
                *tile.source.borrow_mut() = script;
                self.start(&tile);
            }
            return tile;
        }
        let given = given();
        let doors = Rc::new(RefCell::new(Doors {
            values: given.values.clone(),
            answers: given.answers.clone(),
            commands: given.commands.clone(),
            dark: given.dark,
            inks: self.shared.inks().clone(),
            name: name.to_owned(),
            subject: given.subject.clone(),
            fields: self.fields.of(name),
            ..Doors::default()
        }));
        let screen = Screen::new(self.shared.clone(), doors.clone(), script.module());
        let at = Rc::new(RefCell::new(key.clone()));
        let first = Rc::new(start::<S>(
            &self.vm_name(name),
            &script,
            &doors,
            &screen,
            self.fields_of,
            self.paste_at(&at),
        ));
        screen.attach(&first);
        let tile = Rc::new(Tile {
            key: at,
            name: RefCell::new(name.to_owned()),
            script: RefCell::new(first),
            source: RefCell::new(script),
            doors,
            screen,
            account: RefCell::default(),
            life: RefCell::new(Life::Running),
            render_error: RefCell::default(),
            reported: RefCell::default(),
            restart: Rc::default(),
            drawn: Cell::new(0),
            owes_draw: Cell::new(false),
            answered: Rc::default(),
            shown: Cell::new(true),
            hidden_at: Cell::new(0.0),
            away: Cell::new(None),
            last_frame: Cell::new(None),
            missed: RefCell::default(),
            told_size: Cell::new([0.0, 0.0]),
            start_ms: Cell::new(0.0),
            starts: Cell::new(0),
            givens: Cell::new(0),
            given_version: Cell::new(version),
            reduced_motion: Cell::new(given.reduced_motion),
            inks_given: Cell::new(self.shared.inks().given()),
            quiet: Cell::new(0),
            heard_revision: Cell::new(0),
        });
        self.started(&tile);
        self.tiles.borrow_mut().insert(key.clone(), tile.clone());
        tile
    }

    fn paste_at(&self, at: &Rc<RefCell<K>>) -> Option<Paste<S>> {
        let of = self.pastes_of?;
        let at = at.clone();
        Some(Rc::new(
            move |s: &mut S, image: &rune::ClipboardImage, tx: &mut Tx| {
                let key = at.borrow().clone();
                of(s, &key, image, tx)
            },
        ))
    }

    fn start(&self, tile: &Tile<K>) {
        tile.starts.set(tile.starts.get() + 1);
        {
            let mut doors = tile.doors.borrow_mut();
            doors.restart();
            doors.fields = self.fields.of(&tile.name.borrow());
        }
        tile.screen.restart(tile.source.borrow().module());
        let script = Rc::new(start::<S>(
            &self.vm_name(&tile.name.borrow()),
            &tile.source.borrow(),
            &tile.doors,
            &tile.screen,
            self.fields_of,
            self.paste_at(&tile.key),
        ));
        tile.screen.attach(&script);
        *tile.script.borrow_mut() = script;
        *tile.account.borrow_mut() = Account::default();
        *tile.life.borrow_mut() = Life::Running;
        *tile.render_error.borrow_mut() = None;
        *tile.reported.borrow_mut() = None;
        tile.missed.borrow_mut().clear();
        tile.drawn.set(0);
        tile.last_frame.set(None);
        tile.told_size.set([0.0, 0.0]);
        tile.quiet.set(0);
        self.started(tile);
    }

    /// A name no other VM of this window had: what each VM draws is cached under its name, so a
    /// VM never draws what another drew.
    fn vm_name(&self, name: &str) -> String {
        self.started.set(self.started.get() + 1);
        format!("{name}#{}", self.started.get())
    }

    fn started(&self, tile: &Tile<K>) {
        let script = tile.script.borrow();
        let metrics = script.metrics();
        tile.start_ms.set(metrics.vm_time.as_secs_f64() * 1000.0);
        if let Some(error) = script.error() {
            tile.end(match fences::is_fence(&error.message) {
                true => Life::Stopped(format!(
                    "It went past a limit while starting: {}",
                    error.summary()
                )),
                false => Life::Failed(failed_start(error.summary())),
            });
        }
        if let Some(waker) = self.waker.borrow().clone() {
            script.set_waker(waker.clone());
            waker();
        }
    }

    pub fn window_focused(&self, focused: bool) {
        if !focused {
            for tile in self.tiles.borrow().values() {
                tile.doors.borrow_mut().held.clear();
            }
        }
    }

    /// The window's waker, for script deadlines set outside a frame. A tile that already
    /// started a loop is woken once, so a host that draws only on demand gives it its frames.
    pub fn set_waker(&self, waker: Waker) {
        let tiles = self.tiles.borrow();
        for tile in tiles.values() {
            tile.script.borrow().set_waker(waker.clone());
        }
        if tiles
            .values()
            .any(|t| t.running() && t.doors.borrow().animate)
        {
            waker();
        }
        *self.waker.borrow_mut() = Some(waker);
    }

    /// Gives the tile at `key` the view's values whenever `revision` moves, before
    /// [`Scripts::follow`], so its turn tells the script each value that changed and the view
    /// that frame builds draws what the script made of it.
    pub fn hear(&self, key: &K, revision: u64, values: impl FnOnce() -> BTreeMap<String, Data>) {
        if let Some(tile) = self.tiles.borrow().get(key)
            && tile.heard_revision.replace(revision) != revision
        {
            tile.hear(&values());
        }
    }

    /// Once a display frame, before the view: charges the tiles that caused the last frame's
    /// `update_ms` of the drawing thread, then gives the tiles in `shown` their turns inside
    /// [`fences::TILE_SLICE_MS`]. A tile in debt skips turns, so the app keeps its frame and
    /// the tile's own rate drops: only the answer to a command it ran earns it a turn then, at most
    /// one each [`fences::ANSWER_EVERY_S`]. No tile outside `shown` runs an entry.
    pub fn follow(
        &mut self,
        shown: &HashSet<K>,
        now: f64,
        update_ms: f64,
        tx: &mut Tx,
    ) -> Follow<K> {
        let tiles: Vec<Rc<Tile<K>>> = self.tiles.borrow().values().cloned().collect();
        let mut follow = Follow::default();
        self.times.borrow_mut().built(self.shared.take_row_ms());
        for tile in &tiles {
            if tile.restart.take() {
                self.start(tile);
                follow.changed = true;
            }
        }
        let same_frame = self.followed_at.replace(now) == Some(now);
        for tile in &tiles {
            tile.account.borrow_mut().turn &= same_frame;
        }
        self.charge_update(&tiles, shown, update_ms, now, &mut follow);
        for tile in &tiles {
            let here = shown.contains(&*tile.key.borrow());
            if here && !tile.shown.get() {
                tile.away.set(Some(now - tile.hidden_at.get()));
            }
            if !here && tile.shown.get() {
                tile.hidden_at.set(now);
                tile.last_frame.set(None);
                tile.doors.borrow_mut().held.clear();
                tile.screen.give_pictures(None);
                tile.screen.release_keyboard();
            }
            tile.shown.set(here);
        }
        let mut cheapest_first: Vec<&Rc<Tile<K>>> = tiles
            .iter()
            .filter(|tile| shown.contains(&*tile.key.borrow()) && tile.running())
            .collect();
        cheapest_first.sort_by(|a, b| {
            a.account
                .borrow()
                .last_cost_ms
                .total_cmp(&b.account.borrow().last_cost_ms)
        });
        for tile in &tiles {
            follow.changed |= tile.screen.due();
        }
        let mut waiting = false;
        let mut planned_ms = 0.0;
        for tile in cheapest_first {
            let animate = tile.doors.borrow().animate;
            let over = tile.account.borrow().in_debt() || planned_ms >= fences::TILE_SLICE_MS;
            let answered = tile.answered.get() && tile.account.borrow().answer_due(now);
            if over && !answered {
                if animate {
                    tile.account.borrow_mut().skipped += 1;
                }
                waiting = true;
                continue;
            }
            {
                let mut account = tile.account.borrow_mut();
                if over {
                    account.answered_at = Some(now);
                }
                account.turn = true;
                account.turns += 1;
                if animate {
                    planned_ms += account.last_cost_ms;
                }
            }
            tile.answered.set(false);
            follow.changed |= tile.owes_draw.take();
            let script = tile.script.borrow().clone();
            if let Some(away) = tile.away.take() {
                match &*tile.source.borrow() {
                    Source::View(_) => {
                        entered(&tile.doors, || {
                            script.fire(
                                "changed",
                                [
                                    Data::from("shown"),
                                    Data::Map(BTreeMap::from([(
                                        "away".to_owned(),
                                        Data::Number(away),
                                    )])),
                                ],
                            )
                        });
                        follow.changed = true;
                    }
                    Source::Module { .. } => {
                        if tile.doors.borrow().has_reappear {
                            let (result, cpu_ms) = entered(&tile.doors, || {
                                script.query("reappear", [Data::Number(away)])
                            });
                            tile.doors.borrow().publish_canvases();
                            let mut account = tile.account.borrow_mut();
                            account.worst_entry_ms = account.worst_entry_ms.max(cpu_ms);
                            match result {
                                Err(error) if !fences::is_fence(&error.message) => {
                                    tile.end(Life::Failed(format!(
                                        "reappear: {}",
                                        error.summary()
                                    )));
                                }
                                Err(_) => {}
                                Ok(_) if cpu_ms > fences::OVERRUN_MS => {
                                    tile.doors.borrow_mut().fence_hits.push(format!(
                                        "reappear used {cpu_ms:.0} ms in one built-in call"
                                    ));
                                }
                                Ok(_) => {}
                            }
                            follow.changed = true;
                        }
                    }
                    Source::Surface { .. } => {}
                }
            }
            let missed = std::mem::take(&mut *tile.missed.borrow_mut());
            for name in missed {
                let value = tile
                    .doors
                    .borrow()
                    .values
                    .get(&name)
                    .cloned()
                    .unwrap_or_default();
                entered(&tile.doors, || {
                    script.fire("changed", [Data::from(name), value])
                });
                follow.changed = true;
            }
            let size = tile.doors.borrow().size;
            if size != tile.told_size.replace(size) {
                match &*tile.source.borrow() {
                    Source::View(_) => {
                        entered(&tile.doors, || {
                            script.fire("changed", [Data::from("box"), Data::Nil])
                        });
                    }
                    Source::Module { .. } | Source::Surface { .. } => tile.screen.resized(),
                }
                follow.changed = true;
            }
            follow.changed |= entered(&tile.doors, || script.poll(now, tx)).0;
            if tile.doors.borrow().animate {
                let dt = tile
                    .last_frame
                    .replace(Some(now))
                    .map_or(0.0, |last| (now - last).clamp(0.0, 0.1));
                let version = script.version();
                let (result, cpu_ms) =
                    entered(&tile.doors, || script.query("frame", [Data::Number(dt)]));
                let is_view = matches!(&*tile.source.borrow(), Source::View(_));
                let quiet = match &result {
                    Ok(Data::Bool(false)) => true,
                    Ok(Data::Bool(true)) | Err(_) => false,
                    Ok(_) => !is_view,
                };
                if quiet {
                    tile.quiet
                        .set(tile.quiet.get() + script.version().wrapping_sub(version));
                } else {
                    follow.changed = true;
                }
                tile.doors.borrow().publish_canvases();
                let mut account = tile.account.borrow_mut();
                account.worst_entry_ms = account.worst_entry_ms.max(cpu_ms);
                match result {
                    Err(error) if !fences::is_fence(&error.message) => {
                        tile.end(Life::Failed(format!("frame: {}", error.summary())));
                    }
                    Err(_) => {}
                    Ok(_) if cpu_ms > fences::OVERRUN_MS => {
                        tile.doors
                            .borrow_mut()
                            .fence_hits
                            .push(format!("frame used {cpu_ms:.0} ms in one built-in call"));
                    }
                    Ok(_) => {}
                }
                waiting = true;
            }
        }
        let written = self.shared.take_written();
        follow.changed |= !written.paths.is_empty();
        for tile in &tiles {
            tile.touched(&written);
        }
        let (saved, next_save_s) = self.shared.saves_due(now);
        follow.saved = saved;
        if let Some(s) = next_save_s {
            tx.wake_after(Duration::from_secs_f64(s));
        }
        let (still_waiting, placed_any) = self.place(&tiles, shown, tx);
        waiting |= still_waiting;
        follow.changed |= placed_any;
        for tile in &tiles {
            let (cleared, settled) = {
                let mut doors = tile.doors.borrow_mut();
                (
                    std::mem::take(&mut doors.cleared),
                    std::mem::take(&mut doors.settled),
                )
            };
            for (name, key) in cleared {
                if self.fields.forget_one(&name, &key) {
                    follow.changed = true;
                }
            }
            for (name, key, typed) in settled {
                if self.fields.settle(&name, &key, typed) {
                    follow.changed = true;
                }
            }
        }
        for tile in &tiles {
            let calls = std::mem::take(&mut tile.doors.borrow_mut().calls);
            follow.called.extend(calls.into_iter().map(|call| Called {
                tile: tile.key.borrow().clone(),
                owner: call.owner,
                command: call.command,
                args: call.args,
                write: call.write,
                unprompted: call.unprompted,
                outcome: Outcome {
                    done: Some(call.done),
                    run: None,
                    result: None,
                    answered: tile.answered.clone(),
                },
            }));
        }
        for tile in &tiles {
            let texts = std::mem::take(&mut tile.doors.borrow_mut().texts);
            for (key, mut edit) in texts {
                let held = self.fields.edit(&tile.name.borrow(), &key);
                edit.focused = held.focused;
                *held = edit;
                follow.changed = true;
            }
        }
        for tile in &tiles {
            if let Some(key) = tile.doors.borrow_mut().reveal.take() {
                reveal(&tile.name.borrow(), &key, tx);
            }
        }
        for tile in &tiles {
            let asks = std::mem::take(&mut tile.doors.borrow_mut().asks);
            follow.asked.extend(asks.into_iter().map(|ask| Asked {
                tile: tile.key.borrow().clone(),
                ask,
            }));
        }
        if waiting {
            tx.wake_after(Duration::ZERO);
        }
        if follow.changed {
            self.changes = self.changes.wrapping_add(1);
        }
        follow
    }

    /// Takes changes to the module data every screen reads: the items they affect wait to be placed
    /// again on the screens' next turns.
    pub fn apply(&self, changes: Vec<Change>) {
        let mut times = self.times.borrow_mut();
        times.built(self.shared.take_row_ms());
        let tiles = self.tiles.borrow();
        let ((), ms) = fences::cpu_ms(|| {
            let touched = self.shared.apply(changes);
            for tile in tiles.values() {
                tile.touched(&touched);
            }
        });
        times.changed(ms);
        drop(times);
        if tiles.values().any(|tile| tile.screen.waiting())
            && let Some(waker) = self.waker.borrow().clone()
        {
            waker();
        }
    }

    /// Keeps the data `names` of `profile` in this window: screens write them at once, and a write to
    /// any other name goes to the home. A name kept as before keeps its value, any other starts
    /// from what `saved` gives for it on this machine or empty, and one no longer kept goes, all
    /// of them when `profile` is another. What it returns is still to be saved.
    #[must_use]
    pub fn keep(
        &self,
        profile: &str,
        names: Kept,
        saved: impl Fn(&str, &str) -> Option<Data>,
    ) -> Vec<Saved> {
        let (changes, unsaved) = self.shared.keep(profile, names, saved);
        if !changes.is_empty() {
            self.apply(changes);
        }
        unsaved
    }

    /// Takes in what the screens of another window of the app `saved` on this machine.
    pub fn hear_saved(&self, saved: Vec<Saved>) {
        let changes = self.shared.heard(saved);
        if !changes.is_empty() {
            self.apply(changes);
        }
    }

    /// The data screens keep on this machine that [`Scripts::follow`] has yet to give the host to
    /// save, for a window that closes or stops drawing.
    #[must_use]
    pub fn take_unsaved(&self) -> Vec<Saved> {
        self.shared.take_unsaved()
    }

    /// The time screens read, as RFC 3339 in UTC.
    pub fn set_now(&self, now: &str) {
        self.shared.set_now(now);
    }

    /// The time a settling line counts down from, in milliseconds since 1970.
    pub fn set_now_ms(&self, now_ms: i64) {
        self.shared.set_now_ms(now_ms);
    }

    /// The harness logos `ui.logo` draws, which `logos` makes when `revision` differs from the
    /// last one given.
    pub fn set_logos(&self, revision: u64, logos: impl FnOnce() -> crate::screen::Logos) {
        self.shared.set_logos(revision, logos);
    }

    /// The desktop of the screen at `key`'s `ui.drop` that a part on `path` lies in, a path of
    /// element keys joined by slashes.
    pub fn drop_at(&self, key: &K, path: &str) -> Option<String> {
        let tiles = self.tiles.borrow();
        let doors = tiles.get(key)?.doors.borrow();
        (path.split('/').rev()).find_map(|segment| {
            (doors.drops.iter())
                .find(|(drop, _)| rune::path_segment(drop) == segment)
                .map(|(_, desktop)| desktop.clone())
        })
    }

    /// The keys of the first list the screen at `key` declared, in its order.
    pub fn order(&self, key: &K) -> Option<Rc<[String]>> {
        self.tiles.borrow().get(key)?.screen.order_keys()
    }

    /// Whether a running screen has items waiting to be placed, which its next frames place.
    pub fn placing(&self) -> bool {
        (self.tiles.borrow().values()).any(|tile| tile.running() && tile.screen.waiting())
    }

    /// Places each screen's waiting items within a share of [`fences::PLACE_MS`], shown or
    /// not, since attn's own actions follow a screen's order while it is hidden, and asks for
    /// the frame its next placing or its next time needs. Whether items still wait.
    fn place(&self, tiles: &[Rc<Tile<K>>], shown: &HashSet<K>, tx: &mut Tx) -> (bool, bool) {
        let placing: Vec<&Rc<Tile<K>>> = (tiles.iter())
            .filter(|tile| tile.running() && tile.screen.waiting())
            .collect();
        let budget_ms = fences::PLACE_MS / placing.len().max(1) as f64;
        let mut waiting = false;
        let mut placed_any = false;
        let mut spent_ms = 0.0;
        for tile in placing {
            let (placed, ms) = entered(&tile.doors, || tile.screen.place(budget_ms));
            waiting |= placed.waiting;
            placed_any |= placed.items > 0;
            spent_ms += ms;
        }
        self.times.borrow_mut().placed(spent_ms, waiting);
        let now_s = self.shared.now_s();
        let next_s = (tiles.iter())
            .filter(|tile| tile.running())
            .flat_map(|tile| {
                let clock = (shown.contains(&*tile.key.borrow()) && tile.screen.clocked())
                    .then(|| 60 - now_s.rem_euclid(60));
                [tile.screen.next_wake_s(), clock]
            })
            .flatten()
            .min();
        if let Some(s) = next_s {
            tx.wake_after(Duration::from_secs(s.max(1) as u64));
        }
        (waiting, placed_any)
    }

    /// A count that moves whenever a screen comes to show another set of pictures, so a host
    /// asks [`Scripts::pictures`] again only then.
    pub fn pictures_drawn(&self) -> u64 {
        self.shared.pictures_drawn()
    }

    /// How many decoded pictures the screens hold, the shown ones' alone once each hidden screen let
    /// go of its own.
    pub fn pictures_held(&self) -> usize {
        (self.tiles.borrow().values())
            .map(|tile| tile.screen.pictures_held())
            .sum()
    }

    /// The pictures the screen at `key` shows, each at the widest it draws, while its script runs.
    pub fn pictures(&self, key: &K) -> Drawn {
        (self.tiles.borrow().get(key))
            .filter(|tile| tile.running())
            .map(|tile| tile.screen.pictures_drawn())
            .unwrap_or_default()
    }

    /// Releases remembered list focus for the screen whose drawing name is `name`.
    pub fn release_keyboard_by_name(&self, name: &str) {
        for tile in self.tiles.borrow().values() {
            if *tile.name.borrow() == name {
                tile.screen.release_keyboard();
            }
        }
    }

    /// Where Escape goes in the module screen at `key` while it holds the keyboard; a screen
    /// that does not run is left.
    pub fn escape(&self, key: &K, tx: &Tx) -> nodes::Escape {
        let tiles = self.tiles.borrow();
        let Some(tile) = tiles.get(key).filter(|tile| tile.running()) else {
            return nodes::Escape::Leave;
        };
        let doors = tile.doors.borrow();
        let name = tile.name.borrow();
        nodes::escape(&doors.field_keys, &doors.keys, tx, |field| {
            self.fields.is_empty(&name, field)
        })
    }

    /// The `ui.keys` that the tile at `key` drew last, while its script runs.
    pub fn keys(&self, key: &K) -> Vec<nodes::TileKeys> {
        (self.tiles.borrow().get(key))
            .filter(|tile| tile.running())
            .map(|tile| tile.doors.borrow().keys.clone())
            .unwrap_or_default()
    }

    /// What the script running at `key` raised and [`Scripts::reports`] says: none while it runs
    /// well, none for one that failed to start or that attn stopped, whose card says why, and none
    /// for an error the person closed.
    pub fn raised(&self, key: &K) -> Option<Raised> {
        let tiles = self.tiles.borrow();
        let tile = tiles.get(key).filter(|tile| tile.running())?;
        let closes = tile.render_error.borrow().is_none();
        if closes && tile.closed() {
            return None;
        }
        let text = tile.problem()?;
        Some(Raised {
            closes,
            file: tile.source.borrow().file_of(&text),
            line: line_of(&text),
            text,
        })
    }

    /// Leaves out of [`Scripts::raised`] the error a handler or an order function of the script at
    /// `key` raised, until the script raises one again.
    pub fn close_raised(&self, key: &K) {
        if let Some(tile) = self.tiles.borrow().get(key)
            && let Some(error) = &mut tile.doors.borrow_mut().error
        {
            error.closed = true;
        }
    }

    /// Moves whenever what a tile draws may have changed: a turn that changed it, a handler the
    /// script ran, a restart, what the view gives it, or what the person typed into a field. A
    /// host that keeps the tiles' elements between builds builds them again when it moves.
    pub fn revision(&self) -> u64 {
        let mut h = DefaultHasher::new();
        self.changes.hash(&mut h);
        self.fields.hash(&mut h);
        for (key, tile) in self.tiles.borrow().iter() {
            (
                key,
                tile.script
                    .borrow()
                    .version()
                    .wrapping_sub(tile.quiet.get()),
                tile.starts.get(),
                tile.givens.get(),
                tile.problem(),
                tile.closed(),
                tile.screen.revision(),
            )
                .hash(&mut h);
        }
        h.finish()
    }

    fn charge_update(
        &self,
        tiles: &[Rc<Tile<K>>],
        shown: &HashSet<K>,
        update_ms: f64,
        now: f64,
        follow: &mut Follow<K>,
    ) {
        let caused: Vec<f64> = tiles
            .iter()
            .map(|tile| {
                tile.account.borrow_mut().script_ms_since_last(
                    tile.doors.borrow().spent_ms,
                    tile.script.borrow().metrics().vm_calls,
                )
            })
            .collect();
        let script_ms: f64 = caused.iter().sum();
        let busy = tiles
            .iter()
            .zip(&caused)
            .filter(|(tile, ms)| {
                shown.contains(&*tile.key.borrow())
                    && tile.running()
                    && (tile.doors.borrow().animate || **ms > 0.0)
            })
            .count();
        let earn_ms = fences::TILE_SLICE_MS / busy.max(1) as f64;
        for (tile, ms) in tiles.iter().zip(caused) {
            tile.script.borrow().begin_frame();
            let mut account = tile.account.borrow_mut();
            if shown.contains(&*tile.key.borrow()) {
                let charged_ms = if script_ms > 0.0 {
                    (update_ms * ms / script_ms).min(fences::CHARGE_MS)
                } else {
                    0.0
                };
                account.settle(charged_ms, earn_ms);
            }
            let hits = std::mem::take(&mut tile.doors.borrow_mut().fence_hits);
            follow.changed |= !hits.is_empty();
            for hit in hits {
                if account.strike(now) && tile.running() {
                    tile.end(Life::Stopped(format!(
                        "It went past its limits {} times in {} seconds. Last: {hit}",
                        fences::STRIKES,
                        fences::STRIKE_WINDOW_S
                    )));
                    follow.changed = true;
                }
            }
        }
    }

    /// Forgets every tile not in `keep`, with its VM. The next [`Scripts::reports`] says each
    /// forgotten tile it reported runs no more.
    pub fn forget(&mut self, keep: &HashSet<K>) {
        let (forgotten, fields) = (&mut self.forgotten, &mut self.fields);
        self.tiles.borrow_mut().retain(|key, tile| {
            let kept = keep.contains(key);
            if !kept && matches!(*tile.reported.borrow(), Some((true, ..))) {
                forgotten.push(key.clone());
            }
            if !kept {
                fields.forget(&tile.name.borrow());
            }
            kept
        });
    }

    /// Carries the VM of each tile in `moves` from where it was to where it is now. The next
    /// [`Scripts::reports`] says the tile runs no more where it was, and once it shows where it
    /// is, that it runs there, as of a tile that just started.
    pub fn moved(&mut self, moves: &[(K, K)]) {
        let mut tiles = self.tiles.borrow_mut();
        let carried: Vec<(K, Rc<Tile<K>>)> = (moves.iter())
            .filter_map(|(from, to)| tiles.remove(from).map(|tile| (to.clone(), tile)))
            .collect();
        for (to, tile) in carried {
            let from = tile.key.replace(to.clone());
            let gone = Some((false, None, Vec::new()));
            if matches!(tile.reported.replace(gone), Some((true, ..))) {
                self.forgotten.push(from);
            }
            tiles.insert(to, tile);
        }
    }

    /// Reports every tile again, as to a home that has heard none of them.
    pub fn report_again(&mut self) {
        for tile in self.tiles.borrow().values() {
            *tile.reported.borrow_mut() = None;
        }
    }

    /// What changed in each tile's script since the last call: a tile that started, failed, was
    /// stopped, logged a warning or runs again, a tile no window shows any more or shows again, and
    /// a forgotten tile.
    pub fn reports(&mut self) -> Vec<Report<K>> {
        let mut reports: Vec<Report<K>> = self
            .forgotten
            .drain(..)
            .map(|tile| Report {
                tile,
                runs: false,
                problem: None,
                line: None,
                warnings: Vec::new(),
            })
            .collect();
        for tile in self.tiles.borrow().values() {
            let told = tile.told();
            if *tile.reported.borrow() != Some(told.clone()) {
                let (runs, problem, warnings) = told.clone();
                reports.push(Report {
                    tile: tile.key.borrow().clone(),
                    runs,
                    line: problem.as_deref().and_then(line_of),
                    problem,
                    warnings,
                });
                *tile.reported.borrow_mut() = Some(told);
            }
        }
        reports
    }

    /// Module code's time for each change to module data since the window started.
    pub fn change_times(&self) -> ChangeSummary {
        self.times.borrow().summary()
    }

    pub fn stats(&self, tile: &K) -> Option<Stats> {
        let tiles = self.tiles.borrow();
        let tile = tiles.get(tile)?;
        let script = tile.script.borrow();
        let metrics = script.metrics();
        let account = tile.account.borrow();
        Some(Stats {
            entries: metrics.vm_calls,
            script_ms: metrics.vm_time.as_secs_f64() * 1000.0,
            worst_entry_ms: account.worst_entry_ms,
            start_ms: tile.start_ms.get(),
            turns: account.turns,
            skipped: account.skipped,
            strikes: account.strikes.len(),
            stopped: match &*tile.life.borrow() {
                Life::Stopped(why) => Some(why.clone()),
                _ => None,
            },
            memory: script.memory(),
            nodes: script.built(),
        })
    }
}

/// Why a script failed to start, naming what a module screen uses in place of `@attn/tile`
/// when it required it.
pub(crate) fn failed_start(summary: &str) -> String {
    match summary.contains("requiring module \"@attn/tile\"") {
        true => format!(
            "{summary}. @attn/tile is for views: a module screen reads its size with attn.size() and changes something later with task.delay"
        ),
        false => summary.to_owned(),
    }
}

pub(crate) fn line_of(problem: &str) -> Option<u32> {
    let (_, rest) = problem.split_once(".luau:")?;
    rest.split(':').next()?.parse().ok()
}

fn start<S: 'static>(
    key: &str,
    source: &Source,
    doors: &SharedDoors,
    screen: &Rc<Screen>,
    fields: Option<FieldsOf<S>>,
    pastes: Option<Paste<S>>,
) -> Script {
    let screen = matches!(source, Source::Module { .. } | Source::Surface { .. }).then_some(screen);
    let options = options::<S>(source.file(), doors, screen, fields, pastes);
    Script::with_options(key, source.sources(), options)
}

/// A tile script's options: the fences, the palette, attn's nodes and bindings, and the check
/// that the script returns a render function. A module's screen also gets its module data,
/// `ui.list` and attn's commands.
pub(crate) fn options<S: 'static>(
    file: &str,
    doors: &SharedDoors,
    screen: Option<&Rc<Screen>>,
    fields: Option<FieldsOf<S>>,
    pastes: Option<Paste<S>>,
) -> ScriptOptions {
    let (around, read, logged) = (doors.clone(), doors.clone(), doors.clone());
    let around_screen = screen.cloned();
    let (bound, started_doors, binds, exported) = (
        doors.clone(),
        doors.clone(),
        screen.cloned(),
        screen.is_some(),
    );
    let lead = match exported {
        true => lead(&doors.borrow().name),
        false => String::new(),
    };
    doors.borrow_mut().lead.clone_from(&lead);
    let file = file.to_owned();
    let mut options = ScriptOptions::new()
        .time_limit(fences::ENTRY)
        .start_limit(fences::START)
        .node_limit(fences::NODES)
        .memory_limit(fences::MEMORY)
        .palette(doors.borrow().inks.palette())
        .key_prefix(&lead)
        .setup(move |host| match &binds {
            Some(screen) => {
                let at_press = doors::bind_attn(host, bound.clone(), screen.clone())?;
                screen::bind(host, screen, bound.clone(), at_press)
            }
            None => doors::bind(host, bound.clone()),
        })
        .start(move |lua, module, _| {
            if !matches!(
                module.raw_get::<mlua::Value>("render")?,
                mlua::Value::Function(_)
            ) {
                return Err(mlua::Error::runtime(format!(
                    "{file} returns no render function"
                )));
            }
            match exported {
                true => {
                    match module.raw_get::<mlua::Value>("reappear")? {
                        mlua::Value::Nil => {}
                        mlua::Value::Function(_) => started_doors.borrow_mut().has_reappear = true,
                        _ => {
                            return Err(mlua::Error::runtime(format!(
                                "{file}: reappear must be a function"
                            )));
                        }
                    }
                    if !matches!(
                        module.raw_get::<mlua::Value>("frame")?,
                        mlua::Value::Nil | mlua::Value::Function(_)
                    ) {
                        return Err(mlua::Error::runtime(format!(
                            "{file}: frame must be a function"
                        )));
                    }
                    screen::exports(lua, module, started_doors.clone())
                }
                false => Ok(()),
            }
        })
        .around(move |_, mut tx, kind, run| {
            let (asks, hits) = {
                let mut d = around.borrow_mut();
                d.user_event = PERSONS_ACTS.contains(&kind) && !d.passive;
                (d.asks.len(), d.fence_hits.len())
            };
            let ((), ms) = fences::cpu_ms(|| run(tx.as_deref_mut()));
            around.borrow().publish_canvases();
            {
                let mut d = around.borrow_mut();
                d.spent_ms += ms;
                d.user_event = false;
                if d.fence_hits.len() > hits {
                    d.asks.truncate(asks);
                }
            }
            if let Some(tx) = tx.as_deref_mut() {
                flush_doors_focus(&around, around_screen.as_deref(), tx);
            }
        })
        .around_read(move |_, run| {
            let within = (read.try_borrow_mut())
                .is_ok_and(|mut d| std::mem::replace(&mut d.building_a_part, true));
            let ((), ms) = fences::cpu_ms(run);
            if let Ok(mut d) = read.try_borrow_mut() {
                d.building_a_part = within;
                d.spent_ms += ms;
            }
        })
        .on_log(move |level, line| {
            if let Ok(mut d) = logged.try_borrow_mut() {
                if fences::is_fence(line) {
                    d.fence_hits
                        .push(line.lines().next().unwrap_or_default().to_owned());
                } else if level == LogLevel::Error {
                    d.error = Some(Failure::new(line));
                } else if level == LogLevel::Warn {
                    d.warn(line);
                }
            }
        });
    for node in nodes::nodes::<S>(doors, screen, fields, pastes) {
        options = options.node(node);
    }
    if let Some(screen) = screen.filter(|screen| screen.shows_surfaces()) {
        for node in kinds::nodes::<S>(doors) {
            options = options.node(node);
        }
        options = options.node(surface::node::<S>(screen.clone(), doors.clone(), fields));
    }
    options
}

fn surface<S: 'static, K>(
    tile: &Tile<K>,
    typed: BTreeMap<String, crate::fields::Field>,
    dark: bool,
    reduced_motion: bool,
) -> El {
    let script = tile.script.borrow().clone();
    let mut h = DefaultHasher::new();
    (
        script.version().wrapping_sub(tile.quiet.get()),
        tile.starts.get(),
        tile.givens.get(),
        dark,
        reduced_motion,
        tile.account.borrow().strikes.len(),
        tile.screen.revision(),
        tile.screen.look_at(),
        tile.screen.shows_surfaces(),
        tile.screen.lets_files_out(),
        &typed,
    )
        .hash(&mut h);
    let mut hash = h.finish();
    if tile.drawn.get() != 0 && tile.drawn.get() != hash && !tile.account.borrow().turn {
        hash = tile.drawn.get();
        tile.owes_draw.set(true);
    }
    tile.drawn.set(hash);
    let id = rendered(&tile.name.borrow());
    rune::memo::memo_with_hash(id.clone(), hash, || {
        let outside = tile.doors.borrow_mut().error.take();
        tile.doors.borrow_mut().fields = typed;
        let (el, cpu_ms) = render::<S>(&script, &tile.screen, &tile.doors, dark);
        let root = el.key_ref().map(str::to_owned);
        {
            let mut doors = tile.doors.borrow_mut();
            let doors = &mut *doors;
            for keys in doors.keys.iter_mut() {
                if root.as_deref() == Some(&*keys.at) {
                    keys.at = Rc::from(id.as_str());
                }
            }
            for field in doors.field_keys.iter_mut() {
                if root.as_deref() == Some(&*field.at) {
                    field.at = Rc::from(id.as_str());
                }
            }
            doors.root = root;
        }
        let el = el.key(id);
        let failed = std::mem::replace(&mut tile.doors.borrow_mut().error, outside);
        let mut account = tile.account.borrow_mut();
        account.worst_entry_ms = account.worst_entry_ms.max(cpu_ms);
        if cpu_ms > fences::OVERRUN_MS && failed.is_none() {
            tile.doors
                .borrow_mut()
                .fence_hits
                .push(format!("render used {cpu_ms:.0} ms in one built-in call"));
        }
        *tile.render_error.borrow_mut() = failed.map(|failed| failed.text);
        el
    })
}

/// Runs a screen's `render` and keeps what it read, and the drawing thread's time it took.
pub(crate) fn render<S: 'static>(
    script: &Script,
    screen: &Screen,
    doors: &SharedDoors,
    dark: bool,
) -> (El, f64) {
    {
        let mut doors = doors.borrow_mut();
        doors.keys.clear();
        doors.field_keys.clear();
        doors.key_owners.clear();
        doors.popovers.clear();
        doors.menus_were = std::mem::take(&mut doors.menus);
        doors.drawing = true;
        doors.returned_nil = false;
    }
    screen.rendering();
    let drawn = entered(doors, || script.render_uncached::<S>("render", dark));
    doors.borrow_mut().drawing = false;
    screen.rendered();
    drawn
}

/// What leads the key of each part of the module screen drawn under `name`.
fn lead(name: &str) -> String {
    format!("tile.{}:", name.replace('/', ":"))
}

/// The element key of the part a module screen drawn under `drawing` keyed `key`.
pub fn part_key(drawing: &str, key: &str) -> String {
    lead(drawing) + key
}

/// The key the drawing of the screen drawn under `name` takes, in place of its root's own.
pub(crate) fn rendered(name: &str) -> String {
    format!("tile.{name}.render")
}

pub(crate) fn flush_doors_focus(doors: &SharedDoors, screen: Option<&Screen>, tx: &mut Tx) -> bool {
    let (asked, root, name, asked_reveal) = {
        let mut d = doors.borrow_mut();
        (
            d.focus.take(),
            d.root.clone(),
            d.name.clone(),
            d.reveal.take(),
        )
    };
    let focused = if let Some((key, ring)) = asked {
        let on_a_row = screen.is_some_and(|screen| screen.cursor_into(&key));
        let target = if root.as_deref() == Some(key.as_str()) {
            rendered(&name)
        } else {
            key
        };
        tx.focus_when_shown(target, ring || on_a_row);
        true
    } else {
        false
    };
    if let Some(key) = asked_reveal {
        reveal(&name, &key, tx);
    }
    focused
}

/// Scrolls the part of the drawing `name` that its script keyed `key` into view, or the row that a
/// `ui.virtualList` there keys so with `rowKey`: Rune keeps those row keys as the script gave them.
fn reveal(name: &str, key: &str, tx: &mut Tx) {
    tx.scroll_into_view_in(rendered(name), part_key(name, key));
    tx.scroll_into_view_in(rendered(name), key);
}

/// Builds again whatever a script keeps with `view:Memo` and `ui.each`, which know light from dark
/// but not one scheme from another: a script drops them all when its motion setting moves.
fn forget_memos(script: &Script, reduced_motion: bool) {
    script.set_reduced_motion(!reduced_motion);
}

fn entered<T>(doors: &SharedDoors, f: impl FnOnce() -> T) -> (T, f64) {
    let (out, ms) = fences::cpu_ms(f);
    doors.borrow_mut().spent_ms += ms;
    (out, ms)
}

fn card<S: 'static, K>(tile: &Tile<K>, title: &str, said: &str, again: &str, dark: bool) -> El {
    let t = tile.doors.borrow().tokens(dark);
    let restart = tile.restart.clone();
    let button = Button::new(again.to_owned())
        .look(Look::Primary)
        .on_press_tx(move |_: &mut S, tx: &mut Tx| {
            restart.set(true);
            tx.wake_after(Duration::ZERO);
        });
    let notice = Notice::error(
        format!("tile.{}.script.card", tile.name.borrow()),
        format!("{title}. {said}"),
    )
    .action(button.build(&t))
    .build(&t);
    Reader::new().push(notice).bare(&t)
}

/// Whether the element under a point is one a tile drags, so a host's own scrolling leaves it be.
pub fn drags(picked: &rune::Picked) -> bool {
    picked.data::<Dragged>().is_some()
}

/// The names a tile script can use from `@rune/ui` and `@attn/tile`.
pub fn names() -> Vec<String> {
    let part = OneFile {
        file: "names.luau".into(),
        source: listing(&[
            ("ui", "require(\"@rune/ui\")"),
            ("tile", "require(\"@attn/tile\")"),
        ]),
    };
    listed(&Source::View(part))
}

/// The names a module screen's script can use from `@rune/ui`, `@attn/store`, `@attn/attn` and
/// the global `task`.
pub fn screen_names() -> Vec<String> {
    let entry = "names.luau".to_owned();
    let source = listing(&[
        ("ui", "require(\"@rune/ui\")"),
        ("store", "require(\"@attn/store\")"),
        ("attn", "require(\"@attn/attn\")"),
        ("task", "task"),
    ]);
    listed(&Source::Module {
        module: "names".to_owned(),
        files: Arc::new(BTreeMap::from([(entry.clone(), source)])),
        entry,
    })
}

/// A script that lists the names in each library, each as `<prefix>.<name>`.
fn listing(libraries: &[(&str, &str)]) -> String {
    let mut lua = String::from("local ui = require(\"@rune/ui\")\nlocal names = {}\n");
    for (prefix, library) in libraries {
        lua +=
            &format!("for name in {library} do table.insert(names, \"{prefix}.\" .. name) end\n");
    }
    lua + "table.sort(names)\nreturn { names = function() return names end, render = function() return ui.col({}, {}) end }\n"
}

fn listed(source: &Source) -> Vec<String> {
    let doors = SharedDoors::default();
    let screen = Screen::new(Rc::default(), doors.clone(), source.module());
    let script = start::<()>("names", source, &doors, &screen, None, None);
    match script.query("names", []) {
        Ok(Data::List(names)) => names
            .iter()
            .filter_map(|n| n.as_str().map(str::to_owned))
            .collect(),
        other => panic!("listing the names failed: {other:?}"),
    }
}
