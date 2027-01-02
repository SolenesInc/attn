use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use attn_ui::blocks::{Notice, Reader};
use attn_ui::system::{Button, Look};
use rune::{El, Tx, Waker, col};
use rune_luau::{Data, LogLevel, Script, ScriptOptions, Sources, mlua};

use crate::asks::{AsksAt, AsksOf};
use crate::body::Body;
use crate::cards::{CardShown, Opens, PartAt, Parts, PartsOf};
use crate::controls::Controls;
use crate::doors::{self, Done, Doors, Failure, Popover, SharedDoors, Shown};
use crate::editors::{EditorsOf, Heard};
use crate::fences::{self, Account, entered};
use crate::fields::{Fields, FieldsOf, HostEditor, Paste, PastesOf};
use crate::give_way::GivesWay;
use crate::kinds;
use crate::nodes::{self, Dragged, FieldEscape, TileKeys};
use crate::pictures::{Drawn, Pictures};
use crate::places::{self, PlacesOf};
use crate::references::{self, References};
use crate::screen::{self, LookAt, Screen, Shared};
use crate::seeds::{SeedAsk, SeedsAsk, Wanted};
use crate::store::{Change, Path, Touched};
use crate::surface;
use crate::times::{ChangeSummary, ChangeTimes};
use crate::video::{DrawnVideo, NoVideos, VideoAct, VideoNow};

/// What a module screen is drawn with: the light or dark scheme, and what it was opened for.
#[derive(Clone, Default)]
pub struct Given {
    pub dark: bool,
    pub subject: Data,
    /// Whether what stands at the screen's edge, such as a focus ring or the count on a chip's
    /// corner, may draw past it. The host leaves room for it.
    pub reaches_out: bool,
    /// Whether the drawing is as large as what the screen draws and shrinks to the host's room,
    /// rather than filling that room.
    pub hugs: bool,
    /// Whether the dialog that the screen draws takes no typing in its body for now, none where it
    /// has no body.
    pub body_held: Option<bool>,
    /// The step the title bar draws at, for a screen in it.
    pub bar_step: Option<u32>,
    /// Whether the host draws the screen over the whole window now, none where it lets no screen
    /// fill the window.
    pub fills_window: Option<bool>,
    /// Whether the screen may show things but change nothing.
    pub view_only: bool,
    /// What the ids in the screen's words do, none where they are only words.
    pub references: Option<Rc<dyn References>>,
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

/// Why what a screen last drew is not fit to show.
#[derive(Clone, Debug, PartialEq)]
pub enum Fault {
    Broke(String),
    DrawsNothing,
}

#[derive(Debug)]
pub struct Follow<K = String> {
    pub changed: bool,
    pub called: Vec<Called<K>>,
}

impl<K> Default for Follow<K> {
    fn default() -> Follow<K> {
        Follow {
            changed: false,
            called: Vec::new(),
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
    /// The name of the agent whose input led to it, or "" for one without a name; none for the person
    /// or the script itself.
    pub agent: Option<Rc<str>>,
    pub pressed: bool,
    pub outcome: Outcome,
}

/// How a command a screen ran, or a surface's action, ended, and the run on the home it ended
/// when it has one. Dropped without an answer, it ended unknown.
pub struct Outcome {
    done: Option<Done>,
    run: Option<String>,
    result: Option<Data>,
    answered: Rc<Cell<bool>>,
    /// Set too when what ended is a change that the screen saved.
    saved: Option<Rc<Cell<bool>>>,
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
                if let Some(saved) = &self.saved {
                    saved.set(true);
                }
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

/// A tile's script: a module's files and the screen that starts them, or the
/// one line a surface screen runs to draw the surface its module keeps under `from`.
#[derive(Clone)]
enum Source {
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
const RENDER: &str = "";

impl Source {
    fn module(&self) -> String {
        match self {
            Source::Module { module, .. } | Source::Surface { module, .. } => module.clone(),
        }
    }

    fn file(&self) -> &str {
        match self {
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
    focused_in_drawing: RefCell<Option<String>>,
    owes_draw: Cell<bool>,
    /// Whether what a press changed is not all drawn yet, so the draws that show it animate.
    slides: Cell<bool>,
    asks_drawn: Cell<Option<u64>>,
    place_drawn: Cell<Option<u64>>,
    answered: Rc<Cell<bool>>,
    /// An answer that waits is to a change that the screen saved.
    saved: Rc<Cell<bool>>,
    shown: Cell<bool>,
    hidden_at: Cell<f64>,
    away: Cell<Option<f64>>,
    last_frame: Cell<Option<f64>>,
    told_size: Cell<[f32; 2]>,
    start_ms: Cell<f64>,
    /// Which of the window's script starts is its last: what a VM draws is kept under it, so a VM
    /// never shows what another drew.
    start: Cell<u64>,
    looked_at: Cell<LookAt>,
    quiet: Cell<u64>,
}

/// Calls the function `name` that the screen's script exports, which cannot wait.
fn tell<K>(tile: &Tile<K>, name: &str, args: Vec<Data>) {
    let script = tile.script.borrow().clone();
    let (result, cpu_ms) = entered(&tile.doors, &format!("{name}()"), || {
        script.query(name, args)
    });
    tile.doors.borrow().publish_canvases();
    let mut account = tile.account.borrow_mut();
    account.worst_entry_ms = account.worst_entry_ms.max(cpu_ms);
    drop(account);
    if let Err(error) = result
        && !fences::is_fence(&error.message)
    {
        tile.end(Life::Failed(format!("{name}: {}", error.summary())));
    }
}

impl<K> Tile<K> {
    fn running(&self) -> bool {
        matches!(*self.life.borrow(), Life::Running)
    }

    /// Whether this tile hears that a change was saved soon enough after it was hidden to earn it a
    /// turn, in which it saves the rest.
    fn finishes(&self, now: f64) -> bool {
        let hidden_for = now - self.hidden_at.get();
        self.saved.get() && (self.shown.get() || hidden_for <= fences::FINISH_HIDDEN_S)
    }

    /// The `ui.keys` that can hear a key with the keyboard where `tx` says, innermost first: those
    /// of a row or a head with the keyboard inside them, then the render's own.
    fn keys(&self, tx: &Tx) -> Vec<TileKeys> {
        let doors = self.doors.borrow();
        let in_entries = (doors.standing.values())
            .flat_map(|controls| controls.keys.iter())
            .filter(|keys| tx.focus_within(&keys.at));
        in_entries.chain(&doors.keys).cloned().collect()
    }

    /// The `ui.keys` that can hear an agent's key: those of the row or the head with the part that
    /// its last input asked the keyboard for, then those that hear the person's.
    fn agents_keys(&self, tx: &Tx) -> Vec<TileKeys> {
        let doors = self.doors.borrow();
        let asked = (doors.agents_part.iter())
            .flat_map(|part| (doors.standing.values()).filter(|controls| controls.hold(part)))
            .flat_map(|controls| controls.keys.iter().cloned());
        asked.chain(self.keys(tx)).collect()
    }

    /// The `ui.field`s drawn now.
    fn fields(&self) -> Vec<FieldEscape> {
        let doors = self.doors.borrow();
        let in_entries = (doors.standing.values()).flat_map(|controls| controls.escapes.iter());
        doors.field_keys.iter().chain(in_entries).cloned().collect()
    }

    /// The asks its last build named, none once it no longer runs.
    fn asks_named(&self) -> BTreeSet<String> {
        match self.running() {
            true => self.screen.asks().named(),
            false => BTreeSet::new(),
        }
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

    fn draw_dark(&self, dark: bool) {
        let mut d = self.doors.borrow_mut();
        d.dark = dark;
        for list in d.canvases.values() {
            list.borrow_mut().dark = dark;
        }
    }
}

/// The scripted tiles of one window, by where each is drawn: one VM each.
pub struct Scripts<S, K = String> {
    tiles: RefCell<BTreeMap<K, Rc<Tile<K>>>>,
    fields: Fields,
    fields_of: Option<FieldsOf<S>>,
    pastes_of: Option<PastesOf<S, K>>,
    asks_of: Option<AsksOf<S, K>>,
    editors_of: Option<EditorsOf>,
    places_of: Option<PlacesOf<S, K>>,
    parts_of: Option<PartsOf<S, K>>,
    shared: Rc<Shared>,
    waker: RefCell<Option<Waker>>,
    forgotten: Vec<K>,
    unseen: HashSet<K>,
    started: Cell<u64>,
    changes: u64,
    no_videos: Option<NoVideos>,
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
            asks_of: None,
            editors_of: None,
            places_of: None,
            parts_of: None,
            shared: Rc::default(),
            waker: RefCell::default(),
            forgotten: Vec::new(),
            unseen: HashSet::new(),
            started: Cell::new(0),
            changes: 0,
            no_videos: None,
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

    /// Draws the `ui.editor`s that the person writes in with the host's own editor. Without it, or
    /// without [`Scripts::keep_fields`], such an editor is a `ui.field` of several lines.
    pub fn draw_editors(&mut self, of: EditorsOf) {
        self.editors_of = Some(of);
    }

    /// Draws an ask in module screens, `ui.ask`, as `of` does. An ask is the app's, so a screen
    /// draws it again when it moves also while the screen's script has no turn.
    pub fn draw_asks(&mut self, of: AsksOf<S, K>) {
        self.asks_of = Some(of);
    }

    /// Draws what the host has at its places inside module screens, `ui.screen`, as `of` does. A
    /// screen draws it again when it moves also while the screen's script has no turn.
    pub fn draw_places(&mut self, of: PlacesOf<S, K>) {
        self.places_of = Some(of);
    }

    /// Whether the last build of the screen drawn at `key` named a place of the host's.
    pub fn draws_a_place(&self, key: &K) -> bool {
        (self.tiles.borrow().get(key))
            .is_some_and(|tile| tile.running() && tile.screen.places().names_one())
    }

    /// Moves when what the screen at `key` draws does, as it was last drawn.
    pub fn drawn_version(&self, key: &K) -> u64 {
        let mut h = DefaultHasher::new();
        if let Some(tile) = self.tiles.borrow().get(key) {
            let ended = match &*tile.life.borrow() {
                Life::Running => None,
                Life::Failed(why) | Life::Stopped(why) => Some(why.clone()),
            };
            let dark = tile.doors.borrow().dark;
            (tile.drawn.get(), tile.start.get(), ended, dark).hash(&mut h);
        }
        h.finish()
    }

    /// Opens what the host has for the parts of screens that open something of attn's own, such as
    /// the chain mark of a `ui.agentRow` without `onChain`, as `of` does. Without it they open
    /// nothing.
    pub fn open_from_parts(&mut self, of: PartsOf<S, K>) {
        self.parts_of = Some(of);
    }

    /// Marks the rows of the agents that the host's card shows now, and builds again only the rows
    /// that this makes look otherwise.
    pub fn show_card(&self, now: CardShown) {
        let was = self.shared.show_card(now);
        for tile in self.tiles.borrow().values() {
            tile.screen.card_moved(&was);
        }
    }

    /// Whether the screen at `key` still draws the part `at`.
    pub fn draws_part(&self, key: &K, at: &PartAt) -> bool {
        (self.tiles.borrow().get(key))
            .is_some_and(|tile| tile.running() && tile.screen.draws_part(at))
    }

    /// The part that the screen at `key` drew and that opens `opens`.
    pub fn part_opening(&self, key: &K, opens: &Opens) -> Option<PartAt> {
        let tiles = self.tiles.borrow();
        tiles.get(key)?.screen.part_opening(opens)
    }

    /// The key of the element that the screen at `key` drew its part keyed `part` as.
    pub fn part_drawn_as(&self, key: &K, part: String) -> String {
        match self.tiles.borrow().get(key) {
            Some(tile) => tile.screen.drawn_key(part),
            None => part,
        }
    }

    /// The paths that the home withholds and that screens have read since the last call.
    pub fn take_missed(&self) -> BTreeSet<Path> {
        self.shared.take_missed()
    }

    /// What each running screen's last render asked of the garden with `read.seeds`, for those that asked.
    pub fn seeds_wanted(&self) -> Vec<(K, Wanted<SeedsAsk>)> {
        self.wanted(|screen| screen.seeds_reads().wanted())
    }

    /// As `seeds_wanted`, with `read.seed`.
    pub fn whole_seeds_wanted(&self) -> Vec<(K, Wanted<SeedAsk>)> {
        self.wanted(|screen| screen.seed_reads().wanted())
    }

    fn wanted<A>(&self, of: impl Fn(&Screen) -> Wanted<A>) -> Vec<(K, Wanted<A>)> {
        (self.tiles.borrow().iter())
            .filter(|(_, tile)| tile.running())
            .map(|(key, tile)| (key.clone(), of(&tile.screen)))
            .filter(|(_, wanted)| !wanted.asked.is_empty())
            .collect()
    }

    /// The asks that running screens named in their last builds.
    pub fn asks_named(&self) -> BTreeSet<String> {
        self.asks_by_screen().into_values().flatten().collect()
    }

    /// The asks that each drawn screen named in its last build.
    pub fn asks_by_screen(&self) -> BTreeMap<K, BTreeSet<String>> {
        (self.tiles.borrow().iter())
            .map(|(key, tile)| (key.clone(), tile.asks_named()))
            .collect()
    }

    /// The asks that the screen drawn at `key` named in its last build, once it was drawn there.
    pub fn asks_named_at(&self, key: &K) -> Option<BTreeSet<String>> {
        Some(self.tiles.borrow().get(key)?.asks_named())
    }

    /// Lets the person drag files out of tiles into other apps: what `ui.dragFile` and a surface
    /// node's `file` hold. Off until a host turns it on, since the files are the home machine's.
    pub fn let_files_out(&self, out: bool) {
        self.shared.let_files_out(out);
    }

    pub fn set_local_machine(&self, id: &str) {
        self.shared.set_local_machine(id);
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
        let tiles = self.tiles.borrow();
        let Some(tile) = tiles.get(key).filter(|tile| tile.running()) else {
            return Vec::new();
        };
        let place = |popover| match popover {
            Popover::Opened { anchor, beside } => beside(tile.screen.drawn_key(anchor)),
            Popover::Placed(layers) => layers,
        };
        let opened = std::mem::take(&mut tile.doors.borrow_mut().popovers);
        let standing: Vec<Controls> = tile.doors.borrow().standing.values().cloned().collect();
        let mut placed: Vec<El> = Vec::new();
        let in_entries = standing.iter().flat_map(|controls| &*controls.overlays);
        for overlay in opened.iter().chain(in_entries) {
            let layers = place(overlay.popover.replace(Popover::Placed(Vec::new())));
            placed.extend(layers.iter().cloned());
            overlay.popover.replace(Popover::Placed(layers));
        }
        tile.doors.borrow_mut().popovers = opened;
        (placed.into_iter())
            .map(|layer| stirs::<S>(layer, &tile.doors))
            .collect()
    }

    /// The screens that hold open a menu, or a popover that holds the keyboard, in view or not.
    pub fn with_modals(&self) -> Vec<K> {
        (self.tiles.borrow().iter())
            .filter(|(_, tile)| tile.running() && tile.doors.borrow().has_modal())
            .map(|(key, _)| key.clone())
            .collect()
    }

    /// Whether the keyboard is on a control of the screen at `key`, such as a button: on neither a
    /// field nor a part with keys of its own.
    pub fn on_a_control(&self, key: &K, tx: &Tx) -> bool {
        (self.tiles.borrow().get(key)).is_some_and(|tile| tile.doors.borrow().on_a_control(tx))
    }

    /// The screens that hold a popover open, in view or not.
    pub fn with_popovers(&self) -> Vec<K> {
        (self.tiles.borrow().iter())
            .filter(|(_, tile)| tile.running() && tile.doors.borrow().has_popover())
            .map(|(key, _)| key.clone())
            .collect()
    }

    /// The body of `module`'s screen drawn at `key`, whose elements are keyed by `name`: the
    /// elements of its script `entry` among `files`, or attn's card when the script failed or was
    /// stopped. Starts the script the first time, and reloads it when its source changed. Its
    /// `ui.image` parts show `pictures`: none where the host shows no pictures. The screen at
    /// `key` keeps the subject it was first `given` for its life.
    pub fn draw_screen(
        &self,
        state: &S,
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
        let places = self.places_of.map(|of| (of, state, key, given.dark));
        self.draw_source(key, name, source, pictures, (Some(state), places), given)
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
        given: Given,
    ) -> El {
        let source = Source::Surface {
            module: module.to_owned(),
            from: data.to_owned(),
        };
        self.draw_source(key, name, source, pictures, (None, None), given)
    }

    /// Whether the last render of the module screen drawn at `key` returned nil, so it draws
    /// nothing.
    pub fn returned_nil(&self, key: &K) -> bool {
        (self.tiles.borrow().get(key))
            .is_some_and(|tile| tile.running() && tile.doors.borrow().returned_nil)
    }

    /// What stands in the way of showing the screen drawn at `key` as it was last drawn: its script
    /// failed, was stopped or cut short, raised an error, or draws nothing.
    pub fn fault(&self, key: &K) -> Option<Fault> {
        let tiles = self.tiles.borrow();
        let tile = tiles.get(key)?;
        if let Some(problem) = tile.problem() {
            return Some(Fault::Broke(problem));
        }
        let doors = tile.doors.borrow();
        if doors.was_cut {
            let hit = doors.fence_hits.last().cloned();
            return Some(Fault::Broke(
                hit.unwrap_or_else(|| "It went past a limit".to_owned()),
            ));
        }
        let empty = doors.laid_out && doors.size.contains(&0.0);
        (doors.returned_nil || empty).then_some(Fault::DrawsNothing)
    }

    /// Ends the script of the screen drawn at `key` for `why`, which [`Scripts::reports`] says.
    pub fn give_up(&self, key: &K, why: String) {
        if let Some(tile) = (self.tiles.borrow().get(key)).filter(|tile| tile.running()) {
            tile.end(Life::Failed(why));
        }
    }

    /// Changes what the screen drawn at `key` was opened for, which draws it again.
    pub fn give_subject(&self, key: &K, subject: &Data) {
        let tiles = self.tiles.borrow();
        let Some(tile) = tiles.get(key) else { return };
        if tile.doors.borrow().subject != *subject {
            tile.doors.borrow_mut().subject = subject.clone();
            tile.screen.moved();
        }
    }

    /// Puts `body` where the screen of the open dialog draws it, or takes the last one away.
    pub fn put_body(&self, body: Option<&Body>) {
        let change = body.map_or_else(|| Change::remove(crate::body::path()), Body::put);
        self.apply(vec![change]);
    }

    /// Hands the keyboard to the first input of `body` in the dialog drawn at `key`, a field's text
    /// chosen.
    pub fn start_in_body(&self, key: &K, body: &Body) {
        if let Some((tile, first)) = self.tiles.borrow().get(key).zip(body.first()) {
            let mut doors = tile.doors.borrow_mut();
            let field = format!("{}/{}/{first}", doors.name, crate::body::DRAWN_FROM);
            doors.ask_keyboard(field, true, false);
        }
    }

    /// Whether the keyboard is in the body of the dialog drawn at `key`.
    pub fn writes_in_body(&self, key: &K, tx: &Tx) -> bool {
        let tiles = self.tiles.borrow();
        let body = (tiles.get(key))
            .map(|tile| format!("{}/{}/", tile.doors.borrow().name, crate::body::DRAWN_FROM));
        body.zip(tx.focused())
            .is_some_and(|(body, focused)| focused.starts_with(&body))
    }

    /// What the person put in the body of the dialog drawn at `key`, with nothing for a field that
    /// does not fit. Where `all_must_fit`, attn refuses such a field instead, which shows the
    /// reason and takes the keyboard.
    pub fn answers(
        &self,
        key: &K,
        all_must_fit: bool,
        tx: &mut Tx,
    ) -> Result<BTreeMap<String, Data>, String> {
        let tile = self.tiles.borrow().get(key).cloned();
        let Some(tile) = tile.filter(|tile| tile.running()) else {
            return Ok(BTreeMap::new());
        };
        let typed = self.fields.of(&tile.name.borrow());
        let answers = crate::surface::answers(&tile.screen, &tile.doors, &typed, all_must_fit);
        if answers.is_err() {
            flush_doors_focus(&tile.doors, &tile.screen, tx);
        }
        answers
    }

    /// Shows `why` under `field` of the body of the dialog drawn at `key`, and hands it the keyboard.
    pub fn refuse_answer(&self, key: &K, field: &str, why: &str, tx: &mut Tx) {
        let tile = self.tiles.borrow().get(key).cloned();
        if let Some(tile) = tile.filter(|tile| tile.running()) {
            crate::surface::refuse_answer(&tile.screen, &tile.doors, field, why);
            flush_doors_focus(&tile.doors, &tile.screen, tx);
        }
    }

    /// The start of the script that runs at `key`, which no other start in this window shares.
    pub fn start_at(&self, key: &K) -> Option<u64> {
        let tiles = self.tiles.borrow();
        let tile = tiles.get(key).filter(|tile| tile.running())?;
        Some(tile.start.get())
    }

    /// Where the script that started as `start` runs now, if it still does.
    pub fn running_since(&self, start: u64) -> Option<K> {
        let tiles = self.tiles.borrow();
        let mut running = tiles.iter().filter(|(_, tile)| tile.running());
        running
            .find(|(_, tile)| tile.start.get() == start)
            .map(|(key, _)| key.clone())
    }

    /// How the title-bar screen drawn at `key` gives way, as it was last drawn.
    pub fn gives_way(&self, key: &K) -> GivesWay {
        (self.tiles.borrow().get(key))
            .filter(|tile| tile.running())
            .map(|tile| tile.doors.borrow().gives_way.clone())
            .unwrap_or_default()
    }

    /// Names the tiles drawn for an agent alone, which never take the keyboard.
    pub fn draw_unseen(&mut self, unseen: HashSet<K>) {
        for (key, tile) in self.tiles.borrow().iter() {
            tile.doors.borrow_mut().unseen = unseen.contains(key);
        }
        self.unseen = unseen;
    }

    /// Whether the screen drawn at `key` has drawn what it has now at the size it has now. A
    /// screen whose script stopped draws attn's card, which has nothing more to come.
    pub fn caught_up(&self, key: &K) -> bool {
        self.tiles.borrow().get(key).is_none_or(|tile| {
            let size = tile.doors.borrow().size;
            !tile.running()
                || (size != [0.0, 0.0]
                    && tile.told_size.get() == size
                    && !tile.owes_draw.get()
                    && !tile.screen.waiting())
        })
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
            flush_doors_focus(&tile.doors, &tile.screen, tx);
        }
        handled
    }

    /// Whether the screen drawn at `key` runs its script.
    pub fn runs(&self, key: &K) -> bool {
        self.tiles.borrow().get(key).is_some_and(|t| t.running())
    }

    /// Calls the `action(name, args)` that the script of the screen drawn at `key` exports, as a
    /// person's act. Returns whether the script exports one.
    pub fn act(&self, key: &K, name: &str, args: Data, tx: &mut Tx) -> bool {
        let tile = self.tiles.borrow().get(key).cloned();
        let Some(tile) = tile.filter(|t| t.running()) else {
            return false;
        };
        let script = tile.script.borrow().clone();
        let exported = (script.module()).and_then(|m| m.raw_get::<mlua::Function>("action").ok());
        let Some(action) = exported else {
            return false;
        };
        tile.doors.borrow_mut().acting = Some(name.to_owned());
        handled(&tile.doors, &tile.screen, Some(tx), &mut |tx| {
            let _ = script.spawn_fn(&action, (name, args.clone()), tx);
        });
        tile.doors.borrow_mut().acting = None;
        true
    }

    pub fn apply_pending_focus(&self, key: &K, tx: &mut Tx) -> bool {
        let tile = self.tiles.borrow().get(key).cloned();
        tile.filter(|t| t.running())
            .is_some_and(|tile| flush_doors_focus(&tile.doors, &tile.screen, tx))
    }

    fn draw_source(
        &self,
        key: &K,
        name: &str,
        source: Source,
        pictures: Option<&Pictures>,
        (asked_of, places): (Option<&S>, places::Given<S, K>),
        given: Given,
    ) -> El {
        let clips = !given.reaches_out;
        let hugs = given.hugs;
        let (bar_step, fills_window) = (given.bar_step, given.fills_window);
        let references = given.references.clone();
        let body = given.body_held.map(|is_held| Shown { is_held });
        let tile = self.tile(key, name, source, given);
        let given_moved = {
            let mut doors = tile.doors.borrow_mut();
            doors.references = references;
            let step_was = std::mem::replace(&mut doors.bar_step, bar_step);
            let filled = std::mem::replace(&mut doors.fills_window, fills_window);
            let body_was = std::mem::replace(&mut doors.body, body);
            (step_was, filled, body_was) != (bar_step, fills_window, body)
        };
        tile.screen.give_pictures(pictures);
        let dark = tile.doors.borrow().dark;
        let look_at = tile.screen.look_at();
        if tile.looked_at.replace(look_at) != look_at {
            forget_memos(&tile.script.borrow());
        }
        let was_animating = tile.doors.borrow().animate;
        let wake_before = tile.screen.render_wake_at();
        let was_clocked = tile.screen.clocked();
        let idle_before = tile.doors.borrow().idle.asked().to_vec();
        let body = match tile.life.borrow().clone() {
            Life::Stopped(why) => {
                card::<S, K>(&tile, "attn stopped this tile", &why, "Restart", dark)
            }
            Life::Failed(error) => {
                card::<S, K>(&tile, "The tile's script failed", &error, "Reload", dark)
            }
            Life::Running => {
                let typed = self.fields.of(&tile.name.borrow());
                let asks = self.asks_at(&tile.key);
                let asks = asks.as_ref().zip(asked_of);
                surface::<S, K>(&tile, typed, dark, (asks, places), given_moved)
            }
        };
        let started_animating = !was_animating && tile.doors.borrow().animate;
        let wake_after = tile.screen.render_wake_at();
        let new_deadline = (wake_after.is_some() && wake_after != wake_before)
            || (tile.screen.clocked() && !was_clocked)
            || tile.doors.borrow().idle.asked() != idle_before;
        let asks = tile.doors.borrow().asks();
        let other_videos = tile.doors.borrow_mut().videos.take_differs();
        let said_old = tile.doors.borrow_mut().videos.take_said_old();
        let asks_for_seeds =
            tile.screen.seeds_reads().take_asks_anew() | tile.screen.seed_reads().take_asks_anew();
        if said_old {
            tile.screen.moved();
            tile.owes_draw.set(true);
        }
        if (*tile.reported.borrow() != Some(tile.told())
            || started_animating
            || new_deadline
            || other_videos
            || said_old
            || asks_for_seeds
            || asks)
            && let Some(waker) = self.waker.borrow().clone()
        {
            waker();
        }
        let doors = tile.doors.clone();
        let mount_doors = tile.doors.clone();
        let mount_screen = tile.screen.clone();
        let frame = col()
            .key(format!("tile.{}.script", tile.name.borrow()))
            .min_h(0.0);
        let frame = if hugs {
            frame.min_w(0.0).shrink()
        } else {
            frame.w_full().grow(1.0)
        };
        let frame = if clips { frame.clip_soft(0.0) } else { frame };
        stirs::<S>(frame, &tile.doors)
            .on_mount(move |_: &mut S, tx: &mut Tx| {
                let _ = flush_doors_focus(&mount_doors, &mount_screen, tx);
            })
            .on_layout_any(move |[_, _, w, h], tx| {
                let mut doors = doors.borrow_mut();
                let resized = [w, h] != std::mem::replace(&mut doors.size, [w, h]);
                let first = !std::mem::replace(&mut doors.laid_out, true);
                let draws_anyway = doors.animate;
                if (resized || first) && !draws_anyway {
                    tx.request_poll();
                }
            })
            .child(body)
    }

    fn tile(&self, key: &K, name: &str, script: Source, given: Given) -> Rc<Tile<K>> {
        if let Some(tile) = self.tiles.borrow().get(key).cloned() {
            if *tile.name.borrow() != name {
                name.clone_into(&mut tile.name.borrow_mut());
                name.clone_into(&mut tile.doors.borrow_mut().name);
            }
            let changed = !tile.source.borrow().same(&script);
            if tile.doors.borrow().dark != given.dark {
                tile.draw_dark(given.dark);
            }
            if changed {
                *tile.source.borrow_mut() = script;
                self.start(&tile);
            }
            return tile;
        }
        let doors = Rc::new(RefCell::new(Doors {
            dark: given.dark,
            inks: self.shared.inks().clone(),
            name: name.to_owned(),
            subject: given.subject,
            view_only: given.view_only,
            hugs: given.hugs,
            unseen: self.unseen.contains(key),
            no_videos: self.no_videos.clone(),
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
            self.hooks_at(&at),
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
            focused_in_drawing: RefCell::new(None),
            owes_draw: Cell::new(false),
            slides: Cell::new(false),
            asks_drawn: Cell::default(),
            place_drawn: Cell::default(),
            answered: Rc::default(),
            saved: Rc::default(),
            shown: Cell::new(true),
            hidden_at: Cell::new(0.0),
            away: Cell::new(None),
            last_frame: Cell::new(None),
            told_size: Cell::new([0.0, 0.0]),
            start_ms: Cell::new(0.0),
            start: Cell::new(self.started.get()),
            looked_at: Cell::default(),
            quiet: Cell::new(0),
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

    fn asks_at(&self, at: &Rc<RefCell<K>>) -> Option<AsksAt<S>> {
        self.asks_of.map(|of| AsksAt::new(of, at))
    }

    fn hooks_at(&self, at: &Rc<RefCell<K>>) -> Hooks<S> {
        Hooks {
            fields: self.fields_of,
            pastes: self.paste_at(at),
            asks: self.asks_at(at),
            editors: self.editors_of,
            parts: self.parts_at(at),
        }
    }

    fn parts_at(&self, at: &Rc<RefCell<K>>) -> Option<Parts<S>> {
        let of = self.parts_of?;
        let at = at.clone();
        Some(Rc::new(
            move |s: &mut S, part: &PartAt, call, tx: &mut Tx| {
                let key = at.borrow().clone();
                of(s, &key, part, call, tx);
            },
        ))
    }

    fn start(&self, tile: &Tile<K>) {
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
            self.hooks_at(&tile.key),
        ));
        tile.screen.attach(&script);
        tile.screen.asks().forget();
        tile.screen.places().forget();
        tile.start.set(self.started.get());
        *tile.script.borrow_mut() = script;
        *tile.account.borrow_mut() = Account::default();
        *tile.life.borrow_mut() = Life::Running;
        *tile.render_error.borrow_mut() = None;
        *tile.reported.borrow_mut() = None;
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
                false => Life::Failed(error.summary().to_owned()),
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

    /// Once a display frame, before the view: charges the tiles that caused the last frame's
    /// `update_ms` of the drawing thread, then gives the tiles in `shown` their turns inside
    /// [`fences::TILE_SLICE_MS`]. A tile in debt skips turns, so the app keeps its frame and
    /// the tile's own rate drops: only the answer to a command it ran earns it a turn then, at most
    /// one each [`fences::ANSWER_EVERY_S`]. A tile outside `shown` runs an entry only when a
    /// change it saved is answered within [`fences::FINISH_HIDDEN_S`] of its hiding.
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
        let turning: HashSet<K> = (tiles.iter())
            .filter(|tile| shown.contains(&*tile.key.borrow()) || tile.finishes(now))
            .map(|tile| tile.key.borrow().clone())
            .collect();
        self.charge_update(&tiles, &turning, update_ms, now, &mut follow);
        for tile in &tiles {
            let here = shown.contains(&*tile.key.borrow());
            if here && !tile.shown.get() {
                tile.away.set(Some(now - tile.hidden_at.get()));
                tile.last_frame.set(None);
            }
            if !here && tile.shown.get() {
                tile.hidden_at.set(now);
                tile.last_frame.set(None);
                if tile.running() && tile.doors.borrow().has_disappear {
                    tell(tile, "disappear", Vec::new());
                    follow.changed = true;
                }
                tile.doors.borrow_mut().held.clear();
                tile.screen.give_pictures(None);
                tile.screen.release_keyboard();
            }
            tile.shown.set(here);
        }
        let mut cheapest_first: Vec<&Rc<Tile<K>>> = tiles
            .iter()
            .filter(|tile| turning.contains(&*tile.key.borrow()) && tile.running())
            .collect();
        cheapest_first.sort_by(|a, b| {
            a.account
                .borrow()
                .last_cost_ms
                .total_cmp(&b.account.borrow().last_cost_ms)
        });
        for tile in &tiles {
            follow.changed |= tile.screen.due();
            follow.changed |= tile.screen.poll_armed(tx);
        }
        for tile in &cheapest_first {
            let (changed, next_s) = {
                let mut doors = tile.doors.borrow_mut();
                let is_dragging = doors.sliders.is_dragged();
                doors.idle.follow(now, is_dragging)
            };
            if changed {
                tile.screen.moved();
                follow.changed = true;
            }
            if let Some(wait) = next_s.and_then(|s| Duration::try_from_secs_f64(s).ok()) {
                tx.wake_after(wait);
            }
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
            tile.saved.set(false);
            follow.changed |= tile.owes_draw.take();
            let script = tile.script.borrow().clone();
            if let Some(away) = tile.away.take() {
                match &*tile.source.borrow() {
                    Source::Module { .. } => {
                        if tile.doors.borrow().has_reappear {
                            tell(tile, "reappear", vec![Data::Number(away)]);
                            follow.changed = true;
                        }
                    }
                    Source::Surface { .. } => {}
                }
            }
            let size = tile.doors.borrow().size;
            if size != tile.told_size.replace(size) {
                tile.screen.resized();
                follow.changed = true;
            }
            follow.changed |= entered(&tile.doors, "a timer or task", || script.poll(now, tx)).0;
            if tile.doors.borrow().animate {
                let dt = tile
                    .last_frame
                    .replace(Some(now))
                    .map_or(0.0, |last| (now - last).clamp(0.0, 0.1));
                let version = script.version();
                let (result, cpu_ms) = entered(&tile.doors, "frame()", || {
                    script.query("frame", [Data::Number(dt)])
                });
                if !matches!(&result, Ok(Data::Bool(true)) | Err(_)) {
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
                    _ => {}
                }
                waiting = true;
            }
        }
        for tile in (tiles.iter()).filter(|tile| tile.shown.get()) {
            if tile.doors.borrow().videos.awaits_render() {
                tile.screen.moved();
                follow.changed = true;
            }
        }
        let (still_waiting, placed_any) = self.place(&tiles, shown, tx);
        waiting |= still_waiting;
        follow.changed |= placed_any;
        for tile in tiles.iter().filter(|tile| tile.slides.get()) {
            let seen = tile.shown.get() && tile.running();
            if seen && !tile.account.borrow().turn {
                continue;
            }
            if seen {
                tx.animated();
            }
            tile.slides.set(seen && tile.screen.press_waits());
        }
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
            for submitted in settled {
                if self.fields.settle(&submitted) {
                    follow.changed = true;
                }
            }
        }
        follow.called = self.take_called();
        waiting |= (tiles.iter()).any(|tile| tile.doors.borrow().videos.asks());
        for tile in &tiles {
            let texts = std::mem::take(&mut tile.doors.borrow_mut().texts);
            for (key, edit) in texts {
                self.fields.field(&tile.name.borrow(), &key).put(edit);
                follow.changed = true;
            }
        }
        for tile in &tiles {
            if let Some(key) = tile.doors.borrow_mut().reveal.take() {
                reveal(&tile.name.borrow(), &key, tx);
            }
        }
        if waiting {
            tx.wake_after(Duration::ZERO);
        }
        if follow.changed {
            self.changes = self.changes.wrapping_add(1);
        }
        follow
    }

    /// Takes the commands that screens ran and no one carried out yet. The app carries out those a
    /// press ran before it applies its changes and follows, so one frame shows what they changed.
    pub fn take_called(&self) -> Vec<Called<K>> {
        let mut called = Vec::new();
        for tile in self.tiles.borrow().values() {
            if tile.doors.borrow_mut().forget_refusals() {
                tile.owes_draw.set(true);
            }
            let calls = std::mem::take(&mut tile.doors.borrow_mut().calls);
            called.extend(calls.into_iter().map(|call| Called {
                tile: tile.key.borrow().clone(),
                owner: call.owner,
                command: call.command,
                args: call.args,
                agent: call.agent,
                pressed: call.pressed,
                outcome: Outcome {
                    done: Some(call.done),
                    run: None,
                    result: None,
                    answered: tile.answered.clone(),
                    saved: call.write.is_some().then(|| tile.saved.clone()),
                },
                write: call.write,
            }));
        }
        called
    }

    /// Takes what each screen last asked of its window since the last call: to fill it, or to stop.
    pub fn take_fills(&self) -> Vec<(K, bool)> {
        (self.tiles.borrow().values())
            .filter_map(|tile| {
                let on = tile.doors.borrow_mut().asks_to_fill.take()?;
                Some((tile.key.borrow().clone(), on))
            })
            .collect()
    }

    /// Takes changes to the module data every screen reads: the items they affect wait to be placed
    /// again on the screens' next turns.
    pub fn apply(&self, changes: Vec<Change>) {
        self.apply_from(changes, false);
    }

    /// Takes the changes that a command of attn's made for a screen, as [`Scripts::apply`] does. Each draw that shows them
    /// animates, however many frames the screen takes to place its items or to get a turn.
    pub fn apply_pressed(&self, changes: Vec<Change>) {
        self.apply_from(changes, true);
    }

    fn apply_from(&self, changes: Vec<Change>, pressed: bool) {
        let mut times = self.times.borrow_mut();
        times.built(self.shared.take_row_ms());
        let tiles = self.tiles.borrow();
        let ((), ms) = fences::cpu_ms(|| {
            let touched = self.shared.apply(changes);
            for tile in tiles.values() {
                let before = tile.screen.revision();
                tile.touched(&touched);
                if pressed && tile.screen.revision() != before {
                    tile.screen.hold_pressed();
                    tile.slides.set(true);
                }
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

    /// The icon of each crew member who has one of their own, by member id, which `icons` makes
    /// when `revision` differs from the last one given.
    pub fn set_member_icons(
        &self,
        revision: u64,
        icons: impl FnOnce() -> HashMap<String, attn_ui::Glyph>,
    ) {
        self.shared.set_member_icons(revision, icons);
    }

    /// Writes clock times as `cycle` says, which is 24-hour until the host says otherwise.
    pub fn set_hour_cycle(&self, cycle: attn_ui::calendar::HourCycle) {
        self.shared.set_hour_cycle(cycle);
    }

    /// Lets go of a pill that waits for its second press in any screen: whether one did.
    pub fn disarm(&self) -> bool {
        let tiles = self.tiles.borrow();
        tiles.values().filter(|tile| tile.screen.disarm()).count() > 0
    }

    /// The desktop of the screen at `key`'s `ui.drop` or `ui.desktopChip` that a part on `path`
    /// lies in, a path of element keys joined by slashes.
    pub fn drop_at(&self, key: &K, path: &str) -> Option<String> {
        let tiles = self.tiles.borrow();
        let tile = tiles.get(key)?;
        let doors = tile.doors.borrow();
        (path.split('/').rev()).find_map(|segment| {
            (doors.drops.iter())
                .find(|(drop, _)| {
                    rune::path_segment(&tile.screen.drawn_key(drop.to_string())) == segment
                })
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
            let (placed, ms) = entered(&tile.doors, "a list's order function", || {
                tile.screen.place(budget_ms)
            });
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

    /// Says that the host plays no videos, and why, or that it plays them.
    pub fn play_no_videos(&mut self, why: Option<NoVideos>) {
        if self.no_videos == why {
            return;
        }
        self.no_videos.clone_from(&why);
        for tile in self.tiles.borrow().values() {
            tile.doors.borrow_mut().no_videos.clone_from(&why);
            tile.screen.moved();
        }
        self.changes = self.changes.wrapping_add(1);
    }

    /// The videos that the last drawing of the screen at `key` has: none while its script has yet to
    /// draw.
    pub fn videos(&self, key: &K) -> Option<Vec<DrawnVideo>> {
        let tiles = self.tiles.borrow();
        let tile = tiles.get(key)?;
        if !tile.running() {
            return Some(Vec::new());
        }
        tile.doors.borrow().videos.drawn()
    }

    /// Whether any screen's last drawing has a video.
    pub fn draws_videos(&self) -> bool {
        (self.tiles.borrow().values()).any(|tile| {
            let doors = tile.doors.borrow();
            tile.running() && doors.videos.drawn().is_some_and(|drawn| !drawn.is_empty())
        })
    }

    /// Takes what the screens asked of their videos since the last call, in order, each with the
    /// screen and the key of the video.
    pub fn take_video_acts(&self) -> Vec<(K, String, VideoAct)> {
        (self.tiles.borrow().values())
            .flat_map(|tile| {
                let screen = tile.key.borrow().clone();
                let asked = tile.doors.borrow_mut().videos.take_asked();
                asked
                    .into_iter()
                    .map(move |(key, act)| (screen.clone(), key, act))
            })
            .collect()
    }

    /// Gives the screen at `key` how its video `video` stands now, and says whether the screen has
    /// to draw again.
    pub fn give_video(&mut self, key: &K, video: &str, now: VideoNow) -> bool {
        let moved = (self.tiles.borrow().get(key)).is_some_and(|tile| {
            let moved = tile.doors.borrow_mut().videos.give(video, now);
            if moved {
                tile.screen.moved();
            }
            moved
        });
        self.changes = self.changes.wrapping_add(moved.into());
        moved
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
    pub fn escape(&self, key: &K, tx: &mut Tx) -> nodes::Escape {
        let tiles = self.tiles.borrow();
        let Some(tile) = tiles.get(key).filter(|tile| tile.running()) else {
            return nodes::Escape::Leave;
        };
        stir(&tile.doors, tx);
        if tile.screen.disarm() {
            return nodes::Escape::Disarmed;
        }
        let name = tile.name.borrow();
        let fills = tile.doors.borrow().fills_window == Some(true);
        nodes::escape(
            &tile.fields(),
            &tile.keys(tx),
            fills,
            tx,
            |field| self.fields.is_empty(&name, field),
            |field| self.fields.holds_escape(&name, field),
        )
    }

    /// The host's editor of the `ui.editor` whose element `part` takes the keyboard.
    pub fn editor(&self, part: &str) -> Option<&dyn HostEditor> {
        let (name, drawn, _) = self.editor_drawn(part)?;
        self.fields.editor(&name, &drawn.key)
    }

    /// The same, to change. Say so with [`Scripts::editor_changed`] afterwards.
    pub fn editor_mut(&mut self, part: &str) -> Option<&mut dyn HostEditor> {
        let (name, drawn, _) = self.editor_drawn(part)?;
        self.fields.editor_mut(&name, &drawn.key)
    }

    /// The screen that drew the editor at `part`.
    pub fn editors_screen(&self, part: &str) -> Option<K> {
        (self.tiles.borrow().values())
            .find(|tile| tile.doors.borrow().editors.contains_key(part))
            .map(|tile| tile.key.borrow().clone())
    }

    /// Follows what the person did in the editor at `part`: the handler that hears of it, when they
    /// changed its text and the script asks to hear.
    pub fn editor_changed(&mut self, part: &str) -> Option<Heard> {
        let (name, drawn, doors) = self.editor_drawn(part)?;
        let field = self.fields.field(&name, &drawn.key);
        if !field.heard_anew() {
            return None;
        }
        let heard = drawn.on_change.map(|handler| Heard {
            handler,
            text: field.text().into_owned(),
            submitted: false,
        });
        (doors.borrow_mut().fields).insert(drawn.key, field.clone());
        heard
    }

    /// The handler that hears the text of the editor at `part` when the person submits it.
    pub fn editor_submitted(&self, part: &str) -> Option<Heard> {
        let (_, drawn, _) = self.editor_drawn(part)?;
        Some(Heard {
            handler: drawn.on_submit?,
            text: self.editor(part)?.text(),
            submitted: true,
        })
    }

    fn editor_drawn(&self, part: &str) -> Option<(String, crate::editors::Drawn, SharedDoors)> {
        self.tiles.borrow().values().find_map(|tile| {
            let drawn = tile.doors.borrow().editors.get(part).cloned()?;
            Some((tile.name.borrow().clone(), drawn, tile.doors.clone()))
        })
    }

    /// The `ui.keys` that the tile at `key` drew and that can hear a key, while its script runs:
    /// each after those inside it. Those of a list's row or head hear one only with the keyboard
    /// inside them.
    pub fn keys(&self, key: &K, tx: &Tx) -> Vec<TileKeys> {
        (self.tiles.borrow().get(key))
            .filter(|tile| tile.running())
            .map(|tile| tile.keys(tx))
            .unwrap_or_default()
    }

    /// The same for a key that an agent gives the tile, which never has the keyboard itself.
    pub fn agents_keys(&self, key: &K, tx: &Tx) -> Vec<TileKeys> {
        (self.tiles.borrow().get(key))
            .filter(|tile| tile.running())
            .map(|tile| tile.agents_keys(tx))
            .unwrap_or_default()
    }

    /// Whether any `ui.keys` that the tile at `key` draws hears text, while its script runs.
    pub fn hears_text(&self, key: &K) -> bool {
        (self.tiles.borrow().get(key))
            .filter(|tile| tile.running())
            .is_some_and(|tile| {
                let doors = tile.doors.borrow();
                let in_entries = (doors.standing.values()).flat_map(|c| c.keys.iter());
                in_entries.chain(&doors.keys).any(TileKeys::hear_text)
            })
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
    /// script ran, a restart, its light or dark scheme, or what the person typed into a field. A
    /// host that keeps the tiles' elements between builds builds them again when it moves.
    pub fn revision(&self) -> u64 {
        let mut h = DefaultHasher::new();
        self.changes.hash(&mut h);
        self.fields.hash(&mut h);
        self.shared.card_turns().hash(&mut h);
        for (key, tile) in self.tiles.borrow().iter() {
            (
                key,
                tile.script
                    .borrow()
                    .version()
                    .wrapping_sub(tile.quiet.get()),
                tile.start.get(),
                tile.doors.borrow().dark,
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
        turning: &HashSet<K>,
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
                turning.contains(&*tile.key.borrow())
                    && tile.running()
                    && (tile.doors.borrow().animate || **ms > 0.0)
            })
            .count();
        let earn_ms = fences::TILE_SLICE_MS / busy.max(1) as f64;
        for (tile, ms) in tiles.iter().zip(caused) {
            tile.script.borrow().begin_frame();
            let mut account = tile.account.borrow_mut();
            if turning.contains(&*tile.key.borrow()) {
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

    /// Forgets the tile at `key` alone, as [`Scripts::forget`] does.
    pub fn forget_at(&mut self, key: &K) {
        let Some(tile) = self.tiles.borrow_mut().remove(key) else {
            return;
        };
        if matches!(*tile.reported.borrow(), Some((true, ..))) {
            self.forgotten.push(key.clone());
        }
        self.fields.forget(&tile.name.borrow());
    }

    /// Whether a screen is drawn at `key`, running or not.
    pub fn has(&self, key: &K) -> bool {
        self.tiles.borrow().contains_key(key)
    }

    /// Carries the VM of each tile in `moves` from where it was to where it is now. The next
    /// [`Scripts::reports`] says the tile runs no more where it was, and once it shows where it
    /// is, that it runs there, as of a tile that just started.
    pub fn moved(&mut self, moves: &[(K, K)]) {
        let mut tiles = self.tiles.borrow_mut();
        for (from, to) in moves {
            let Some(tile) = tiles.remove(from) else {
                continue;
            };
            let from = tile.key.replace(to.clone());
            let gone = Some((false, None, Vec::new()));
            if matches!(tile.reported.replace(gone), Some((true, ..))) {
                self.forgotten.push(from);
            }
            tiles.insert(to.clone(), tile);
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

pub(crate) fn line_of(problem: &str) -> Option<u32> {
    let (_, rest) = problem.split_once(".luau:")?;
    rest.split(':').next()?.parse().ok()
}

/// What the host does for the parts of one screen that need it.
pub(crate) struct Hooks<S> {
    pub(crate) fields: Option<FieldsOf<S>>,
    pub(crate) pastes: Option<Paste<S>>,
    pub(crate) asks: Option<AsksAt<S>>,
    pub(crate) editors: Option<EditorsOf>,
    pub(crate) parts: Option<Parts<S>>,
}

impl<S> Default for Hooks<S> {
    fn default() -> Self {
        Hooks {
            fields: None,
            pastes: None,
            asks: None,
            editors: None,
            parts: None,
        }
    }
}

fn start<S: 'static>(
    key: &str,
    source: &Source,
    doors: &SharedDoors,
    screen: &Rc<Screen>,
    hooks: Hooks<S>,
) -> Script {
    let options = options::<S>(source.file(), doors, screen, hooks);
    Script::with_options(key, source.sources(), options)
}

/// A tile script's options: the fences, the palette, attn's nodes and bindings, and the check
/// that the script returns a render function.
pub(crate) fn options<S: 'static>(
    file: &str,
    doors: &SharedDoors,
    screen: &Rc<Screen>,
    hooks: Hooks<S>,
) -> ScriptOptions {
    let fields = hooks.fields;
    let (around, read, logged) = (doors.clone(), doors.clone(), doors.clone());
    let (around_screen, binds) = (screen.clone(), screen.clone());
    let (bound, started_doors, worded) = (doors.clone(), doors.clone(), doors.clone());
    let lead = lead(&doors.borrow().name);
    doors.borrow_mut().lead.clone_from(&lead);
    let file = file.to_owned();
    let mut options = ScriptOptions::new()
        .time_limit(fences::ENTRY)
        .start_limit(fences::START)
        .node_limit(fences::NODES)
        .memory_limit(fences::MEMORY)
        .palette(doors.borrow().inks.palette())
        .key_prefix(&lead)
        .rows(doors.borrow().rows.clone())
        .words(move |words| references::finished(words, &worded))
        .setup(move |host| {
            let typed_then = doors::bind(host, bound.clone(), binds.clone())?;
            screen::bind(host, &binds, bound.clone(), typed_then)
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
            for name in ["frame", "action", "reappear", "disappear"] {
                let has = match module.raw_get::<mlua::Value>(name)? {
                    mlua::Value::Nil => false,
                    mlua::Value::Function(_) => true,
                    _ => {
                        return Err(mlua::Error::runtime(format!(
                            "{file}: {name} must be a function"
                        )));
                    }
                };
                match name {
                    "reappear" => started_doors.borrow_mut().has_reappear = has,
                    "disappear" => started_doors.borrow_mut().has_disappear = has,
                    _ => {}
                }
            }
            screen::exports(lua, module, started_doors.clone())
        })
        .around(move |_, tx, _, run| handled(&around, &around_screen, tx, run))
        .around_read(move |_, run| {
            if fences::stops(&read) {
                return;
            }
            let within = (read.try_borrow_mut())
                .is_ok_and(|mut d| std::mem::replace(&mut d.building_a_part, true));
            entered(&read, "a list's row function", run);
            if let Ok(mut d) = read.try_borrow_mut() {
                d.building_a_part = within;
            }
        })
        .on_log(move |level, line| {
            if let Ok(mut d) = logged.try_borrow_mut() {
                if fences::is_fence(line) {
                    d.was_cut = true;
                    d.fence_hits
                        .push(line.lines().next().unwrap_or_default().to_owned());
                } else if level == LogLevel::Error {
                    d.error = Some(Failure::new(line));
                } else if level == LogLevel::Warn {
                    d.warn(line);
                }
            }
        });
    for node in nodes::nodes::<S>(doors, screen, hooks) {
        options = options.node(references::acting(node, doors));
    }
    for node in kinds::nodes::<S>(doors, screen) {
        options = options.node(references::acting(node, doors));
    }
    options.node(surface::node::<S>(screen.clone(), doors.clone(), fields))
}

fn surface<S: 'static, K>(
    tile: &Tile<K>,
    typed: BTreeMap<String, crate::fields::Field>,
    dark: bool,
    (asks, places): (crate::asks::Given<S>, places::Given<S, K>),
    given_moved: bool,
) -> El {
    let script = tile.script.borrow().clone();
    let asks_read = tile.screen.asks().reads(RENDER, asks);
    let asks_moved = tile.asks_drawn.replace(asks_read) != asks_read;
    let place = tile.screen.places().draw(places);
    let place_moved = tile.place_drawn.replace(place) != place;
    let mut h = DefaultHasher::new();
    (
        script.version().wrapping_sub(tile.quiet.get()),
        tile.start.get(),
        dark,
        tile.account.borrow().strikes.len(),
        tile.screen.revision(),
        tile.screen.look_at(),
        tile.screen.lets_files_out(),
        tile.screen.local_machine(),
        &typed,
        asks_read,
        place,
        (
            tile.doors.borrow().bar_step,
            tile.doors.borrow().fills_window,
            tile.doors.borrow().body,
        ),
    )
        .hash(&mut h);
    let mut hash = h.finish();
    let focused = (typed.iter())
        .find(|(_, field)| field.focused())
        .map(|(key, _)| key.clone());
    let focus_moved = tile.focused_in_drawing.replace(focused.clone()) != focused;
    let host_moved = asks_moved || place_moved || given_moved;
    let waits = !tile.account.borrow().turn && !focus_moved && !host_moved;
    if tile.drawn.get() != 0 && tile.drawn.get() != hash && waits {
        hash = tile.drawn.get();
        tile.owes_draw.set(true);
    }
    tile.drawn.set(hash);
    let id = rendered(&tile.name.borrow());
    rune::memo::memo_with_hash(id.clone(), hash, || {
        let outside = tile.doors.borrow_mut().error.take();
        tile.doors.borrow_mut().fields = typed;
        let in_bar = tile.doors.borrow().bar_step.is_some();
        let in_videos = tile.doors.borrow().videos.in_render();
        if in_bar
            || in_videos
            || tile.screen.asks().names_at(RENDER)
            || tile.screen.render_drew_parts()
        {
            forget_memos(&script);
        }
        let cpu_ms = Cell::new(0.0);
        let subject = tile.doors.borrow().subject.clone();
        let el = tile.screen.places().build(places, || {
            (tile.screen.asks()).build(RENDER, asks, (&subject, dark), || {
                let (el, ms) = render::<S>(&script, &tile.screen, &tile.doors, dark);
                cpu_ms.set(ms);
                el
            })
        });
        let cpu_ms = cpu_ms.get();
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
            let rows = doors.rows.borrow_mut().take().unwrap_or_default();
            let ends = root.as_deref().and_then(|root| doors.ends(&rows, root));
            doors.gives_way.ends = ends.unwrap_or_else(|| vec![id.clone()]);
            doors.gives_way.rows = rows;
            doors.root = root;
        }
        let el = el.key(id);
        let el = if tile.doors.borrow().hugs {
            el.max_w_frac(1.0).min_h(0.0).shrink()
        } else {
            el
        };
        let failed = std::mem::replace(&mut tile.doors.borrow_mut().error, outside);
        let mut account = tile.account.borrow_mut();
        account.worst_entry_ms = account.worst_entry_ms.max(cpu_ms);
        *tile.render_error.borrow_mut() = failed.map(|failed| failed.text);
        el
    })
}

/// The person did something in the screen; an agent's input counts for nothing.
fn stir(doors: &SharedDoors, tx: &mut Tx) {
    if tx.input_tag().is_none() && doors.borrow_mut().idle.stir(tx.clock()) {
        tx.request_poll();
    }
}

/// `drawn`, a part of a screen, telling what the person does over it to the screen's
/// `attn.screenIdle`, when its last render asked for that.
fn stirs<S: 'static>(drawn: El, doors: &SharedDoors) -> El {
    if doors.borrow().idle.asked().is_empty() {
        return drawn;
    }
    let (moved, pressed) = (doors.clone(), doors.clone());
    drawn
        .chain_on_pointer_move_local_handler(rune::PointerHandler::new(
            move |_: &mut S, _, tx: &mut Tx| {
                stir(&moved, tx);
                tx.live_only();
            },
        ))
        .chain_on_key_preview(move |_: &mut S, _: &rune::KeyEvent, tx: &mut Tx| {
            stir(&pressed, tx);
            false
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
        doors.name_cards_were = std::mem::take(&mut doors.name_cards);
        doors.drawing = true;
        doors.returned_nil = false;
        doors.idle.rendering();
        doors.gives_way = GivesWay::default();
        doors.videos.rendering();
        *doors.rows.borrow_mut() = doors.bar_step.map(|_| Vec::new());
    }
    screen.rendering();
    let drawn = entered(doors, "render()", || {
        script.render_uncached::<S>("render", dark)
    });
    {
        let mut doors = doors.borrow_mut();
        doors.drawing = false;
        doors.videos.rendered();
        doors.empty_closed_name_cards();
    }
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

pub(crate) fn flush_doors_focus(doors: &SharedDoors, screen: &Screen, tx: &mut Tx) -> bool {
    let (asked, name, asked_reveal) = {
        let mut d = doors.borrow_mut();
        (d.focus.take(), d.name.clone(), d.reveal.take())
    };
    let focused = if let Some(mut ask) = asked.filter(|ask| ask.agents || !doors.borrow().unseen) {
        if let Some(list) = screen.cursor_onto(&ask.key) {
            ask.key = list;
        }
        let on_a_row = screen.cursor_into(&ask.key);
        let target = screen.drawn_key(ask.key);
        if ask.agents {
            doors.borrow_mut().agents_part = Some(target);
        } else {
            tx.focus_when_shown_and_reveal(target, ask.ring || on_a_row);
        }
        !ask.agents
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
/// but nothing else of [`LookAt`]: a script drops them all when its motion setting moves.
fn forget_memos(script: &Script) {
    script.set_reduced_motion(true);
    script.set_reduced_motion(false);
}

/// Runs a handler of the script, then carries out the focus and the scroll it asked for.
fn handled(
    doors: &SharedDoors,
    screen: &Screen,
    mut tx: Option<&mut Tx>,
    run: &mut dyn FnMut(Option<&mut Tx>),
) {
    doors.borrow_mut().handling = true;
    entered(doors, "a handler", || run(tx.as_deref_mut()));
    doors.borrow().publish_canvases();
    doors.borrow_mut().handling = false;
    if let Some(tx) = tx {
        flush_doors_focus(doors, screen, tx);
    }
}

fn card<S: 'static, K>(tile: &Tile<K>, title: &str, said: &str, again: &str, dark: bool) -> El {
    let t = tile.doors.borrow().tokens(dark);
    let restart = tile.restart.clone();
    let button = Button::new(again.to_owned()).look(Look::Primary).on_press(
        move |_: &mut S, tx: &mut Tx| {
            restart.set(true);
            tx.wake_after(Duration::ZERO);
        },
    );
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
    picked.data::<Dragged>().is_some() || touches(picked)
}

/// The command that sends an agent a message as the person.
pub const AGENT_MESSAGE: &str = "agent.message";
pub const MESSAGE_NEEDS_A_PRESS: &str = "Only the person's own click or key sends a message to an agent: run agent.message in the handler of their press, such as onPress, onKey or onSubmit, before anything that waits";
pub const MESSAGE_OUT_OF_VIEW: &str =
    "The person does not see this screen, so it cannot send a message to an agent";

/// Whether the element under a point hears each finger and pen by itself.
pub fn touches(picked: &rune::Picked) -> bool {
    picked.data::<nodes::Touched>().is_some()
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
    let doors = SharedDoors::default();
    let screen = Screen::new(Rc::default(), doors.clone(), "names".to_owned());
    let source = Source::Module {
        module: "names".to_owned(),
        files: Arc::new(BTreeMap::from([(entry.clone(), source)])),
        entry,
    };
    let script = start::<()>("names", &source, &doors, &screen, Hooks::default());
    match script.query("names", []) {
        Ok(Data::List(names)) => names
            .iter()
            .filter_map(|n| n.as_str().map(str::to_owned))
            .collect(),
        other => panic!("listing the names failed: {other:?}"),
    }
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
