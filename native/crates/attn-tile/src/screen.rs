//! A module screen's data side: the module data every screen of a window reads, the keyed lists a
//! screen declares with `store.list`, each held in order by its order function and placed a
//! slice at a time, the rows its row function builds, and the `read` both functions get. Items
//! and read values reach the script read-only.

use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::rc::{Rc, Weak};

use attn_ui::Glyph;
use attn_ui::blocks::{Armed, Arming, Countdown};
use attn_ui::calendar::{HourCycle, clock};
use rune::{El, GrowthSpec, KeyEvent, ScrollSpec, Tx, col};
use rune_kit::ScrollBar;
use rune_luau::mlua::{self, IntoLua, Lua, Table, Value};
use rune_luau::{Data, Host, Press, Script};

use crate::asks::{Asks, AsksAt};
use crate::cards::{CardLook, CardShown, Opens, PartAt};
use crate::choice::Picks;
use crate::controls::{self, Entry};
use crate::doors::{self, Failure, SharedDoors};
use crate::fences;
use crate::inks::Inks;
use crate::order::{Ordered, Part, Position, Readers, Run};
use crate::pictures::{self, Drawn, Pictures, Shown};
use crate::places::Places;
use crate::seeds::{GardenAsk, SeedAsk, SeedReads, SeedsAsk};
use crate::steps::{Move, Progress};
use crate::store::{Change, Path, Store, Touched};
use crate::surface::Surfaces;

const STORE: &str = r##"
local own_owner, make_reader, declare, item_of, current, count, len, put, remove, next_item, placed, items, heading, sections, keys, desc = ...
local lists = {}
local List = {}
List.__index = List
function List.count(self, section: string): number
	return count(self.id, section)
end
function List.len(self): number
	return len(self.id)
end
function List.items(self, section: string?, n: number?)
	return items(self.id, section, n)
end
function List.keys(self, section: string?, n: number?): { string }
	return keys(self.id, section, n)
end
function List.sections(self): { string }
	return sections(self.id)
end
local function check_parts(fn_name: string, n: number, ...)
	if n < 1 then
		error(fn_name .. ": path needs at least one part", 3)
	end
	local path = table.create(n)
	for i = 1, n do
		local part = select(i, ...)
		if part == nil then
			error(fn_name .. ": part " .. i .. " is nil", 3)
		end
		if type(part) ~= "string" then
			error(fn_name .. ": part " .. i .. " is not text", 3)
		end
		if part == "" then
			error(fn_name .. ": part " .. i .. " is empty", 3)
		end
		path[i] = part
	end
	return path
end
local function make_owner(owner: string, with_writes: boolean)
	local reader = make_reader(owner)
	local view = {
		read = reader,
		list = function(...)
			local n = select("#", ...)
			if n < 2 then
				if n == 0 or type(select(1, ...)) == "table" then
					error("store.list: path needs at least one part", 2)
				end
				check_parts("store.list", 1, ...)
				error("store.list: spec table is missing", 2)
			end
			local path = check_parts("store.list", n - 1, ...)
			local spec = select(n, ...)
			if type(spec) ~= "table" or type(spec.order) ~= "function" or (spec.row ~= nil and type(spec.row) ~= "function") or (spec.head ~= nil and type(spec.head) ~= "function") then
				error("store.list: spec must be { order = function(item, read, key), row = function(item, read, at)?, head = function(section)? }", 2)
			end
			local id = declare(owner, path, spec.head ~= nil, spec.row ~= nil)
			lists[id] = { spec = spec, read = reader }
			return setmetatable({ id = id }, List)
		end,
	}
	if with_writes then
		view.put = put
		view.remove = remove
		view.of = function(...)
			local n = select("#", ...)
			local owner_arg = if n >= 1 then select(1, ...) else nil
			if owner_arg == nil then
				error("store.of: owner is nil", 2)
			end
			if type(owner_arg) ~= "string" then
				error("store.of: owner is not text", 2)
			end
			if owner_arg == "" then
				error("store.of: owner is empty", 2)
			end
			return make_owner(owner_arg, false)
		end
		view.desc = function(value)
			local kind = type(value)
			if kind ~= "string" and kind ~= "number" and kind ~= "boolean" then
				error("store.desc(value) takes text, a number or a boolean", 2)
			end
			return table.freeze({ [desc] = value })
		end
	end
	return table.freeze(view)
end
local store = make_owner(own_owner, true)
local function place()
	while true do
		local id, key = next_item()
		if id == nil then
			return
		end
		local entry = lists[id]
		placed(entry.spec.order(item_of(id, key), entry.read, key))
	end
end
local function row()
	local id, key, at = current()
	local entry = lists[id]
	return entry.spec.row(item_of(id, key), entry.read, at)
end
local function head()
	local id, section = heading()
	return lists[id].spec.head(section)
end
return store, place, row, head
"##;

const TOLD_OF_NIL: &str = "
local render, returned_nil = ...
return function(view)
	local drawn = render(view)
	if drawn == nil then
		returned_nil()
	end
	return drawn
end
";

/// The names of the functions attn calls in a screen's VM, set on the table its script returns.
pub(crate) const PLACE: &str = "__place";
pub(crate) const ROW: &str = "__row";
pub(crate) const HEAD: &str = "__head";

/// What every screen of a window reads: attn's module data, the time as RFC 3339 in UTC and how the
/// host writes one, the logos of the harnesses, and the icons of the crew.
#[derive(Default)]
pub struct Shared {
    pub(crate) store: RefCell<Store>,
    /// What screens have read and the home withholds, and what they asked to have loaded, since the host last took them.
    missed: RefCell<BTreeSet<Path>>,
    now: RefCell<String>,
    now_s: Cell<i64>,
    now_ms: Cell<i64>,
    row_ms: Cell<f64>,
    logos: RefCell<Logos>,
    logos_at: Cell<Option<u64>>,
    member_icons: RefCell<HashMap<String, Glyph>>,
    member_icons_at: Cell<Option<u64>>,
    hour_cycle: Cell<HourCycle>,
    inks: Rc<Inks>,
    files_out: Cell<bool>,
    local_machine: RefCell<String>,
    drew: Cell<u64>,
    card: RefCell<CardShown>,
    /// A count that moves when the card shown makes a row look otherwise.
    card_turns: Cell<u64>,
}

/// Each harness's logo by harness id, and the logo of a harness the host does not know.
#[derive(Default)]
pub struct Logos {
    pub of: HashMap<String, rune::IconSource>,
    pub other: Option<rune::IconSource>,
    /// The harness that runs no agent, whose mark draws no ring of a state.
    pub terminal: String,
}

impl Shared {
    pub(crate) fn set_logos(&self, revision: u64, logos: impl FnOnce() -> Logos) {
        if self.logos_at.get() != Some(revision) {
            self.logos_at.set(Some(revision));
            *self.logos.borrow_mut() = logos();
        }
    }

    pub(crate) fn set_member_icons(
        &self,
        revision: u64,
        icons: impl FnOnce() -> HashMap<String, Glyph>,
    ) {
        if self.member_icons_at.get() != Some(revision) {
            self.member_icons_at.set(Some(revision));
            *self.member_icons.borrow_mut() = icons();
        }
    }

    pub(crate) fn set_hour_cycle(&self, cycle: HourCycle) {
        self.hour_cycle.set(cycle);
    }

    pub(crate) fn inks(&self) -> &Rc<Inks> {
        &self.inks
    }

    pub(crate) fn logo(&self, harness: &str) -> Option<rune::IconSource> {
        let logos = self.logos.borrow();
        logos.of.get(harness).or(logos.other.as_ref()).cloned()
    }

    pub(crate) fn let_files_out(&self, out: bool) {
        self.files_out.set(out);
    }

    pub(crate) fn set_local_machine(&self, id: &str) {
        let mut held = self.local_machine.borrow_mut();
        if *held != id {
            id.clone_into(&mut held);
        }
    }

    pub(crate) fn apply(&self, changes: Vec<Change>) -> Touched {
        self.store.borrow_mut().apply(changes)
    }

    /// Notes what the home withholds of `path`, which a screen reads, and says whether that is anything.
    fn miss(&self, path: &[String]) -> bool {
        let store = self.store.borrow();
        let held: Vec<Path> = store.withheld_at(path).cloned().collect();
        let any = !held.is_empty();
        self.missed.borrow_mut().extend(held);
        any
    }

    pub(crate) fn take_missed(&self) -> BTreeSet<Path> {
        self.missed.take()
    }

    pub(crate) fn set_now(&self, now: &str) {
        if *self.now.borrow() != now {
            now.clone_into(&mut self.now.borrow_mut());
            self.now_s.set(epoch(now));
        }
    }

    pub(crate) fn set_now_ms(&self, now_ms: i64) {
        self.now_ms.set(now_ms);
    }

    pub(crate) fn now(&self) -> String {
        self.now.borrow().clone()
    }

    pub(crate) fn now_s(&self) -> i64 {
        self.now_s.get()
    }

    /// A count that moves whenever a screen comes to show another set of pictures.
    pub(crate) fn pictures_drawn(&self) -> u64 {
        self.drew.get()
    }

    pub(crate) fn card_turns(&self) -> u64 {
        self.card_turns.get()
    }

    /// Takes the card the host shows now, and gives the one it showed before.
    pub(crate) fn show_card(&self, now: CardShown) -> CardShown {
        self.card.replace(now)
    }

    fn drew_others(&self) {
        self.drew.set(self.drew.get().wrapping_add(1));
    }

    /// The time rows took to build since the last call.
    pub(crate) fn take_row_ms(&self) -> f64 {
        self.row_ms.replace(0.0)
    }
}

/// What one `ui.list` shows of its list: the sections it names, in the order it names them, or
/// every section, and the sections whose items it folds away under their heads.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) struct Shows {
    pub(crate) sections: Option<Rc<[String]>>,
    pub(crate) folded: Rc<[String]>,
}

impl Shows {
    fn folds(&self, section: Option<&str>) -> bool {
        section.is_some_and(|s| self.folded.iter().any(|f| f == s))
    }
}

struct List {
    path: Path,
    headed: bool,
    rowed: bool,
    ordered: Ordered,
    waiting: BTreeSet<String>,
    rows: Readers,
    row_reads: HashMap<String, Vec<Path>>,
    pictured: HashMap<String, Drawn>,
    /// The redraw each row was last asked for in, counted over the whole list, so an item that comes
    /// back under a key never stands at a version its row was drawn at before.
    versions: HashMap<String, u64>,
    redraws: u64,
    /// The key each item's row gave itself, and the key its list drew it under.
    drawn_as: HashMap<String, (String, String)>,
    clocked: HashSet<String>,
    /// The names of the fields that each row and head drew.
    fields: HashMap<String, BTreeSet<String>>,
    shown: bool,
    cursor: Option<String>,
    keys: Option<Rc<[String]>>,
    sectioned: HashMap<Shows, Rc<[String]>>,
    rows_by_sections: HashMap<Shows, Rc<[Row]>>,
    drawn: Vec<DrawnList>,
    held: Option<Held>,
    moved: u64,
}

/// A `ui.list` the last render drew from a keyed list, and whether it scrolls on its own.
#[derive(Clone)]
struct DrawnList {
    key: String,
    shows: Shows,
    open: Option<Press>,
    scrolls: bool,
}

/// The drawn list of a keyed list that holds the keyboard, and whether it lost it by emptying.
struct Held {
    key: String,
    emptied: bool,
}

impl List {
    fn new(path: Path, headed: bool, rowed: bool, store: &Store) -> List {
        List {
            headed,
            rowed,
            waiting: store.keys(&path).into_iter().collect(),
            ordered: Ordered::new(path.clone()),
            path,
            rows: Readers::default(),
            row_reads: HashMap::new(),
            pictured: HashMap::new(),
            versions: HashMap::new(),
            redraws: 0,
            drawn_as: HashMap::new(),
            clocked: HashSet::new(),
            fields: HashMap::new(),
            shown: false,
            cursor: None,
            keys: None,
            sectioned: HashMap::new(),
            rows_by_sections: HashMap::new(),
            drawn: Vec::new(),
            held: None,
            moved: 0,
        }
    }

    /// The list a new VM declares over the same path as `before`: it starts from the order and the
    /// cursor `before` left, places every item again with the new VM's functions, and takes away
    /// each placed item that is no longer in module data.
    fn after(before: List, headed: bool, rowed: bool, store: &Store) -> List {
        let mut list = List {
            ordered: before.ordered,
            cursor: before.cursor,
            ..List::new(before.path, headed, rowed, store)
        };
        let gone: Vec<String> = (list.ordered.keys())
            .filter(|key| store.get_child(&list.path, key).is_none())
            .map(str::to_owned)
            .collect();
        for key in &gone {
            list.ordered.place(key, None);
        }
        if list.cursor.as_ref().is_some_and(|key| gone.contains(key)) {
            list.cursor = None;
        }
        list
    }

    fn redraw(&mut self, key: &str) {
        self.redraws += 1;
        self.versions.insert(key.to_owned(), self.redraws);
    }

    /// Puts the cursor on the row `key` and draws the row it leaves and the one it comes to again.
    fn move_cursor(&mut self, key: &str) {
        if let Some(left) = self.cursor.replace(key.to_owned()) {
            self.redraw(&left);
        }
        self.redraw(key);
    }

    /// Forgets what was worked out from the order, which changed.
    fn order_moved(&mut self) {
        self.keys = None;
        self.sectioned.clear();
        self.rows_by_sections.clear();
        self.moved += 1;
    }

    fn keys(&mut self) -> Rc<[String]> {
        self.keys
            .get_or_insert_with(|| self.ordered.keys().map(str::to_owned).collect())
            .clone()
    }

    /// The keys of the items `shows` draws, in the order it draws them.
    fn keys_in(&mut self, shows: &Shows) -> Rc<[String]> {
        if *shows == Shows::default() {
            return self.keys();
        }
        if let Some(keys) = self.sectioned.get(shows) {
            return keys.clone();
        }
        let ordered = &self.ordered;
        let keys: Rc<[String]> = match &shows.sections {
            None => (ordered.keys())
                .filter(|key| !shows.folds(ordered.section(key)))
                .map(str::to_owned)
                .collect(),
            Some(sections) => (sections.iter())
                .filter(|section| !shows.folds(Some(section)))
                .flat_map(|section| ordered.keys_of(section))
                .map(str::to_owned)
                .collect(),
        };
        self.sectioned.insert(shows.clone(), keys.clone());
        keys
    }

    /// The rows `ui.list` draws for `shows`: with a head function, each section's head before
    /// its first item, and the head alone for a folded section.
    fn rows_in(&mut self, shows: &Shows) -> Rc<[Row]> {
        if let Some(rows) = self.rows_by_sections.get(shows) {
            return rows.clone();
        }
        let ordered = &self.ordered;
        let mut rows = Vec::with_capacity(ordered.len() + 8);
        match &shows.sections {
            None => {
                let mut last = None;
                for key in ordered.keys() {
                    let section = ordered.section(key);
                    if self.headed && section != last {
                        rows.extend(section.map(|s| Row::Head(s.to_owned())));
                        last = section;
                    }
                    if !shows.folds(section) {
                        rows.push(Row::Item(key.to_owned()));
                    }
                }
            }
            Some(sections) => {
                for section in sections.iter() {
                    let mut keys = ordered.keys_of(section).peekable();
                    if keys.peek().is_none() {
                        continue;
                    }
                    if self.headed {
                        rows.push(Row::Head(section.clone()));
                    }
                    if !shows.folds(Some(section)) {
                        rows.extend(keys.map(|key| Row::Item(key.to_owned())));
                    }
                }
            }
        }
        let rows: Rc<[Row]> = rows.into();
        self.rows_by_sections.insert(shows.clone(), rows.clone());
        self.forget_heads_of_empty_sections();
        rows
    }

    /// The keys the list's cursor walks: those of every `ui.list` the last render drew from this
    /// list, in the order it drew them.
    fn walked(&mut self) -> Vec<String> {
        let drawn: Vec<Shows> = (self.drawn.iter())
            .map(|drawn| drawn.shows.clone())
            .collect();
        (drawn.iter())
            .flat_map(|shows| self.keys_in(shows).to_vec())
            .collect()
    }

    /// The `ui.list` that draws the item `key`.
    fn drawing(&mut self, key: &str) -> Option<DrawnList> {
        let drawn = self.drawn.clone();
        (drawn.into_iter()).find(|drawn| self.draws(&drawn.shows, key))
    }

    fn draws(&mut self, shows: &Shows, key: &str) -> bool {
        self.keys_in(shows).iter().any(|k| k == key)
    }

    fn focus_changed(&mut self, key: &str, focused: bool, current: Option<&str>) -> Option<String> {
        if focused {
            self.held = Some(Held {
                key: key.to_owned(),
                emptied: false,
            });
            return None;
        }
        if current.is_some() {
            self.held = None;
            return None;
        }
        let held_key = self
            .held
            .as_ref()
            .filter(|h| h.key == key)
            .map(|h| h.key.clone())?;
        let drawn: Vec<(String, Shows)> = self
            .drawn
            .iter()
            .map(|drawn| (drawn.key.clone(), drawn.shows.clone()))
            .collect();
        let shows = &drawn.iter().find(|(k, _)| k == &held_key)?.1;
        if !self.rows_in(shows).is_empty() {
            self.held = None;
            return None;
        }
        let other = drawn
            .iter()
            .find(|(_, shows)| !self.rows_in(shows).is_empty());
        match other {
            Some((other_key, _)) => {
                self.held = Some(Held {
                    key: other_key.clone(),
                    emptied: false,
                });
                Some(other_key.clone())
            }
            None => {
                self.held = Some(Held {
                    key: held_key,
                    emptied: true,
                });
                None
            }
        }
    }

    fn regained_rows(&mut self, key: &str, current: Option<&str>) -> Option<String> {
        if current.is_some() {
            self.held = None;
            return None;
        }
        let held = self.held.as_ref().filter(|h| h.emptied)?;
        let _ = held;
        self.held = Some(Held {
            key: key.to_owned(),
            emptied: false,
        });
        Some(key.to_owned())
    }

    fn forget_heads_of_empty_sections(&mut self) {
        let present: HashSet<&str> = self.ordered.sections().collect();
        let gone: Vec<String> = (self.row_reads.keys())
            .filter(|key| {
                key.strip_prefix(HEAD_ROW)
                    .is_some_and(|s| !present.contains(s))
            })
            .cloned()
            .collect();
        for key in gone {
            if let Some(reads) = self.row_reads.remove(&key) {
                self.rows.remove(&key, &reads);
            }
            self.pictured.remove(&key);
            self.versions.remove(&key);
            self.drawn_as.remove(&key);
            self.fields.remove(&key);
        }
    }
}

const HEAD_ROW: &str = "\u{1}head:";

/// The path a head or a row reads when it asks list `id` for its order, such as a count of it.
fn order_path(id: usize) -> Path {
    vec!["\u{1}order".to_owned(), id.to_string()]
}

#[derive(Clone)]
enum Row {
    Item(String),
    Head(String),
}

impl Row {
    fn key(&self) -> String {
        match self {
            Row::Item(key) => key.clone(),
            Row::Head(section) => format!("{HEAD_ROW}{section}"),
        }
    }
}

/// The element key of the row `row` of the list drawn under the element key `list`.
pub(crate) fn row_key(list: &str, row: &str) -> String {
    format!("{list}/{row}")
}

/// The function of a script that a part is built by: `render`, or the row or head function of the
/// list with this id.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum BuiltBy {
    Render,
    Row(usize, String),
    Head(usize, String),
}

/// One screen's lists and the reads of the function running now.
pub(crate) struct Screen {
    shared: Rc<Shared>,
    doors: SharedDoors,
    module: RefCell<String>,
    lists: RefCell<Vec<List>>,
    before: RefCell<Vec<List>>,
    reads: RefCell<Vec<Path>>,
    render_reads: RefCell<Vec<Path>>,
    read_box: Cell<bool>,
    render_read_box: Cell<bool>,
    wake_at: RefCell<Option<String>>,
    render_wake_at: RefCell<Option<String>>,
    read_clock: Cell<bool>,
    render_clocked: Cell<bool>,
    building: RefCell<Option<(usize, String, bool)>>,
    heading: RefCell<Option<(usize, String)>>,
    placing: RefCell<Option<Placing>>,
    script: RefCell<Weak<Script>>,
    revision: Cell<u64>,
    minute: Cell<i64>,
    surfaces: RefCell<Surfaces>,
    pictures: RefCell<Option<Pictures>>,
    drew: RefCell<Drawn>,
    drew_before: RefCell<Drawn>,
    drawing: RefCell<Drawn>,
    asks: Asks,
    places: Places,
    seeds_reads: SeedReads<SeedsAsk>,
    seed_reads: SeedReads<SeedAsk>,
    /// The items a press's change left waiting, by their list, until each has its place.
    pressed: RefCell<BTreeSet<(usize, String)>>,
    /// The parts that open something of the host's, as the last build of each function drew them.
    drawn_parts: RefCell<HashMap<BuiltBy, HashSet<PartAt>>>,
    countdowns: RefCell<HashMap<String, Settling>>,
    armed: RefCell<Armed>,
    /// A count that moves with the armed pill.
    armed_turns: Cell<u64>,
    picks: RefCell<Picks>,
    /// How far the person is through each `ui.steps`, by its key.
    steps: RefCell<HashMap<String, Progress>>,
    /// A count that moves with each pick in a `ui.choice` and each move in a `ui.steps`.
    answer_turns: Cell<u64>,
}

/// What decides how a screen's parts look besides what its script says: a drawing kept from before
/// one of these moved is out of date.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) struct LookAt {
    logos: Option<u64>,
    member_icons: Option<u64>,
    hour_cycle: HourCycle,
    pub(crate) inks: u64,
    dark: bool,
    armed: u64,
    answers: u64,
    pub(crate) references: Option<u64>,
}

/// A countdown a settling line draws, and the list item its row is of.
struct Settling {
    countdown: Countdown,
    fires_at_ms: i64,
    item: Option<(usize, String)>,
}

/// A turn of placing: when it started, what it may spend, what it placed, and the item whose order
/// function runs now.
struct Placing {
    mark: Option<rune::ThreadCpuMark>,
    started: rune::time::Instant,
    budget_ms: f64,
    items: usize,
    current: Option<(usize, String)>,
}

impl Placing {
    fn spent(&self) -> bool {
        let cpu_ms = (self.mark)
            .and_then(rune::thread_cpu_since)
            .map_or(0.0, |ns| ns / 1e6);
        let wall_ms = self.started.elapsed().as_secs_f64() * 1e3;
        cpu_ms.max(wall_ms) >= self.budget_ms
    }
}

/// What a turn of placing did.
#[derive(Clone, Copy, Debug, Default)]
pub struct Placed {
    pub items: usize,
    pub waiting: bool,
}

impl Screen {
    pub(crate) fn new(shared: Rc<Shared>, doors: SharedDoors, module: String) -> Rc<Screen> {
        Rc::new(Screen {
            shared,
            doors,
            module: RefCell::new(module),
            lists: RefCell::default(),
            before: RefCell::default(),
            reads: RefCell::default(),
            render_reads: RefCell::default(),
            read_box: Cell::new(false),
            render_read_box: Cell::new(false),
            wake_at: RefCell::default(),
            render_wake_at: RefCell::default(),
            read_clock: Cell::new(false),
            render_clocked: Cell::new(false),
            building: RefCell::default(),
            heading: RefCell::default(),
            placing: RefCell::default(),
            script: RefCell::default(),
            revision: Cell::new(0),
            minute: Cell::new(0),
            surfaces: RefCell::default(),
            pictures: RefCell::default(),
            drew: RefCell::default(),
            drew_before: RefCell::default(),
            drawing: RefCell::default(),
            countdowns: RefCell::default(),
            asks: Asks::default(),
            seeds_reads: SeedReads::default(),
            seed_reads: SeedReads::default(),
            places: Places::default(),
            pressed: RefCell::default(),
            drawn_parts: RefCell::default(),
            armed: RefCell::default(),
            armed_turns: Cell::default(),
            picks: RefCell::default(),
            steps: RefCell::default(),
            answer_turns: Cell::default(),
        })
    }

    pub(crate) fn module(&self) -> String {
        self.module.borrow().clone()
    }

    fn built_by(&self) -> BuiltBy {
        if let Some((id, key, _)) = &*self.building.borrow() {
            return BuiltBy::Row(*id, key.clone());
        }
        match &*self.heading.borrow() {
            Some((id, section)) => BuiltBy::Head(*id, section.clone()),
            None => BuiltBy::Render,
        }
    }

    /// Keeps that the function running now drew the part `at`.
    pub(crate) fn drew_part(&self, at: PartAt) {
        (self.drawn_parts.borrow_mut())
            .entry(self.built_by())
            .or_default()
            .insert(at);
    }

    /// Whether a row or a head of a list is being built.
    pub(crate) fn builds_a_list(&self) -> bool {
        self.building.borrow().is_some() || self.heading.borrow().is_some()
    }

    /// How the card shown marks the rows of `agent`.
    pub(crate) fn card_look(&self, agent: &str) -> CardLook {
        self.shared.card.borrow().look(agent)
    }

    /// Whether the script's render drew a part itself, outside a `ui.list`.
    pub(crate) fn render_drew_parts(&self) -> bool {
        (self.drawn_parts.borrow()).contains_key(&BuiltBy::Render)
    }

    /// Whether the screen still draws the part `at`.
    pub(crate) fn draws_part(&self, at: &PartAt) -> bool {
        let drawn = self.drawn_parts.borrow();
        let mut lists = self.lists.borrow_mut();
        (drawn.iter())
            .filter(|(_, parts)| parts.contains(at))
            .any(|(by, _)| match by {
                BuiltBy::Render => true,
                BuiltBy::Row(id, key) => (lists.get_mut(*id))
                    .is_some_and(|list| list.shown && list.drawing(key).is_some()),
                BuiltBy::Head(id, section) => (lists.get(*id)).is_some_and(|list| {
                    list.shown && list.ordered.sections().any(|present| present == section)
                }),
            })
    }

    /// The first part by its key that the screen drew and that opens `opens`.
    pub(crate) fn part_opening(&self, opens: &Opens) -> Option<PartAt> {
        (self.drawn_parts.borrow().values().flatten())
            .filter(|at| at.opens == *opens)
            .min_by(|one, other| one.key.cmp(&other.key))
            .cloned()
    }

    /// Builds again each row that the card shown now marks otherwise than `was` did.
    pub(crate) fn card_moved(&self, was: &CardShown) {
        let now = self.shared.card.borrow();
        if *now == *was {
            return;
        }
        let mut moved = false;
        for (by, parts) in self.drawn_parts.borrow().iter() {
            let marked_as_before = |at: &PartAt| match &at.opens {
                Opens::AgentCard(agent) => was.look(agent) == now.look(agent),
                Opens::WaitingList | Opens::RunsList | Opens::Notifications => true,
            };
            if parts.iter().all(marked_as_before) {
                continue;
            }
            moved = true;
            let (id, key) = match by {
                BuiltBy::Render => {
                    self.moved();
                    continue;
                }
                BuiltBy::Row(id, key) => (*id, key.clone()),
                BuiltBy::Head(id, section) => (*id, format!("{HEAD_ROW}{section}")),
            };
            if let Some(list) = self.lists.borrow_mut().get_mut(id) {
                list.redraw(&key);
            }
        }
        if moved {
            let turns = &self.shared.card_turns;
            turns.set(turns.get().wrapping_add(1));
        }
    }

    pub(crate) fn places(&self) -> &Places {
        &self.places
    }

    pub(crate) fn asks(&self) -> &Asks {
        &self.asks
    }

    pub(crate) fn lets_files_out(&self) -> bool {
        self.shared.files_out.get()
    }

    pub(crate) fn local_machine(&self) -> String {
        self.shared.local_machine.borrow().clone()
    }

    pub(crate) fn is_local_machine(&self, machine: Option<&str>) -> bool {
        match machine {
            Some(machine) => {
                let local = self.shared.local_machine.borrow();
                if local.is_empty() {
                    self.lets_files_out()
                } else {
                    *local == machine
                }
            }
            None => self.lets_files_out(),
        }
    }

    pub(crate) fn store(&self) -> std::cell::Ref<'_, Store> {
        self.shared.store.borrow()
    }

    pub(crate) fn drawing(&self) -> bool {
        self.doors.borrow().drawing || self.placing.borrow().is_some()
    }

    pub(crate) fn surfaces(&self) -> std::cell::Ref<'_, Surfaces> {
        self.surfaces.borrow()
    }

    pub(crate) fn surfaces_mut(&self) -> std::cell::RefMut<'_, Surfaces> {
        self.surfaces.borrow_mut()
    }

    pub(crate) fn picks(&self) -> std::cell::Ref<'_, Picks> {
        self.picks.borrow()
    }

    /// Keeps what the person picked in the `ui.choice` keyed `key`, and draws the screen again.
    pub(crate) fn pick(&self, key: &str, picked: Vec<String>) {
        self.picks.borrow_mut().set(key, picked);
        self.answered();
    }

    /// How far the person is through the `ui.steps` keyed `key`, which draws `items` now.
    pub(crate) fn progress(&self, key: &str, items: &[String]) -> Progress {
        let mut steps = self.steps.borrow_mut();
        let progress = steps.entry(key.to_owned()).or_default();
        progress.hold(items);
        progress.clone()
    }

    /// Goes `to` another of the `items` of the `ui.steps` keyed `key`, and draws the screen again.
    pub(crate) fn step(&self, key: &str, to: Move, items: &[String]) {
        (self.steps.borrow_mut().entry(key.to_owned()).or_default()).go(to, items);
        self.answered();
    }

    fn answered(&self) {
        self.answer_turns
            .set(self.answer_turns.get().wrapping_add(1));
        self.moved();
    }

    /// Draws the screen again: what the person did to a surface, or its outcome, changed.
    pub(crate) fn surface_moved(&self) {
        self.moved();
    }

    /// Sets the lists of the VM before aside, for a new VM to declare its own: a list it declares
    /// over the same path keeps their order and cursor until its items are placed again.
    pub(crate) fn restart(&self, module: String) {
        if *self.module.borrow() != module {
            self.picks.borrow_mut().clear();
            self.steps.borrow_mut().clear();
        }
        *self.module.borrow_mut() = module;
        *self.before.borrow_mut() = std::mem::take(&mut *self.lists.borrow_mut());
        *self.script.borrow_mut() = Weak::new();
        *self.wake_at.borrow_mut() = None;
        *self.render_wake_at.borrow_mut() = None;
        self.render_clocked.set(false);
        self.armed.borrow_mut().disarm();
        self.drawn_parts.borrow_mut().clear();
        self.pressed.borrow_mut().clear();
        self.moved();
        self.shared.drew_others();
    }

    /// Takes the pictures the host gives the screen, before it draws: the drawings that showed a
    /// picture that now shows otherwise draw again, a row of a list included. `None` when the
    /// host gives none, as the phone does: each `ui.image` shows its `alt`.
    pub(crate) fn give_pictures(&self, now: Option<&Pictures>) {
        let mut held = self.pictures.borrow_mut();
        let same = match (held.as_ref(), now) {
            (Some(before), Some(now)) => Rc::ptr_eq(before, now),
            (None, None) => true,
            _ => false,
        };
        if same {
            return;
        }
        let moved = |src: &String| pictures::moved(held.as_ref(), now, src);
        let mut changed = self.drew.borrow().keys().any(moved);
        for list in self.lists.borrow_mut().iter_mut() {
            let redraw: Vec<String> = (list.pictured.iter())
                .filter(|(_, drawn)| drawn.keys().any(moved))
                .map(|(key, _)| key.clone())
                .collect();
            changed |= !redraw.is_empty();
            for key in &redraw {
                list.redraw(key);
            }
        }
        changed |= self.surfaces.borrow_mut().pictures_moved(moved);
        *held = now.cloned();
        drop(held);
        if changed {
            self.moved();
        }
    }

    pub(crate) fn pictures_held(&self) -> usize {
        (self.pictures.borrow().as_ref()).map_or(0, |held| held.values().flatten().count())
    }

    /// The picture `src` as the host gave it, for a `ui.image` `w` points wide in the drawing
    /// running now, which records that it shows it.
    pub(crate) fn picture(&self, src: &str, w: f32) -> Shown {
        let mut drawn = match self.builds_a_list() {
            true => self.drawing.borrow_mut(),
            false => self.drew.borrow_mut(),
        };
        pictures::draw(&mut drawn, src, w);
        pictures::shown(self.pictures.borrow().as_ref(), src)
    }

    /// Every picture the screen's last drawing shows, its lists' rows included, each at the
    /// widest it draws.
    pub(crate) fn pictures_drawn(&self) -> Drawn {
        let mut all = self.drew.borrow().clone();
        for list in self.lists.borrow().iter().filter(|list| list.shown) {
            for (src, w) in list.pictured.values().flatten() {
                pictures::draw(&mut all, src, *w);
            }
        }
        self.surfaces.borrow().pictures_drawn(&mut all);
        all
    }

    fn pictured(&self, list: &mut List, key: &str) {
        let drawn = std::mem::take(&mut *self.drawing.borrow_mut());
        let before = match drawn.is_empty() {
            true => list.pictured.remove(key),
            false => list.pictured.insert(key.to_owned(), drawn.clone()),
        };
        if before.unwrap_or_default() != drawn {
            self.shared.drew_others();
        }
    }

    pub(crate) fn attach(&self, script: &Rc<Script>) {
        *self.script.borrow_mut() = Rc::downgrade(script);
    }

    pub(crate) fn revision(&self) -> u64 {
        self.revision.get()
    }

    /// What moves when attn's logos or colours do, light and dark included: everything the screen
    /// drew is drawn again.
    pub(crate) fn look_at(&self) -> LookAt {
        LookAt {
            logos: self.shared.logos_at.get(),
            member_icons: self.shared.member_icons_at.get(),
            hour_cycle: self.shared.hour_cycle.get(),
            inks: self.shared.inks.given(),
            dark: self.doors.borrow().dark,
            armed: self.armed_turns.get(),
            answers: self.answer_turns.get(),
            references: (self.doors.borrow().references.as_ref()).map(|ids| ids.version()),
        }
    }

    /// The icon of the crew member `id`, or none for one that keeps the crew's own.
    pub(crate) fn member_icon(&self, id: &str) -> Option<Glyph> {
        self.shared.member_icons.borrow().get(id).cloned()
    }

    /// The clock at `at`, or its day when that is not today. The row or the render that writes it
    /// runs again each minute.
    pub(crate) fn clock_or_date(&self, at: &str) -> String {
        self.read_clock.set(true);
        attn_ui::calendar::clock_or_date(epoch_ms(at), self.now_ms(), self.hour_cycle())
    }

    pub(crate) fn hour_cycle(&self) -> HourCycle {
        self.shared.hour_cycle.get()
    }

    pub(crate) fn now_ms(&self) -> i64 {
        self.shared.now_ms.get()
    }

    /// Where the pill drawn as `key` stands between its two presses.
    pub(crate) fn arming(&self, key: &str) -> Option<Arming> {
        self.armed.borrow().phase(key)
    }

    /// A press on the pill drawn as `key`: whether it starts now, as [`Armed::press`] says.
    pub(crate) fn press_to_arm(&self, key: &str, at_once: bool, tx: &mut Tx) -> bool {
        let starts = self.armed.borrow_mut().press(key, at_once, tx);
        self.arming_moved(true);
        starts
    }

    /// Lets go of the screen's armed pill: whether one was.
    pub(crate) fn disarm(&self) -> bool {
        let armed = self.armed.borrow_mut().disarm();
        self.arming_moved(armed)
    }

    pub(crate) fn disarm_key(&self, key: &str) -> bool {
        let armed = self.armed.borrow_mut().disarm_key(key);
        self.arming_moved(armed)
    }

    /// Lets go of a pill whose time is over or that the keyboard left: whether it did.
    pub(crate) fn poll_armed(&self, tx: &Tx) -> bool {
        let over = self.armed.borrow_mut().poll(tx.clock(), tx.focused());
        self.arming_moved(over)
    }

    fn arming_moved(&self, moved: bool) -> bool {
        if moved {
            self.armed_turns.set(self.armed_turns.get().wrapping_add(1));
            self.moved();
        }
        moved
    }

    pub(crate) fn logo(&self, harness: &str) -> Option<rune::IconSource> {
        self.shared.logo(harness)
    }

    pub(crate) fn is_terminal(&self, harness: &str) -> bool {
        self.shared.logos.borrow().terminal == harness
    }

    /// Keeps the countdown of the part `key` to `fires_at`, from when it was first drawn, and lets
    /// go of the ones that ended or whose row left its list.
    pub(crate) fn keep_countdown(&self, key: &str, fires_at: &str) {
        let now_ms = self.shared.now_ms.get();
        let item = (self.building.borrow().as_ref()).map(|(id, item, _)| (*id, item.clone()));
        let lists = self.lists.borrow();
        let mut kept = self.countdowns.borrow_mut();
        kept.retain(|_, c| {
            c.fires_at_ms > now_ms
                && c.item.as_ref().is_none_or(|(id, item)| {
                    lists
                        .get(*id)
                        .is_some_and(|l| l.row_reads.contains_key(item))
                })
        });
        if (kept.get(key)).is_some_and(|c| c.countdown.fires_at == fires_at) {
            return;
        }
        let fires_at_ms = epoch_ms(fires_at);
        let left_ms = u64::try_from(fires_at_ms - now_ms).unwrap_or(0);
        let countdown = Countdown::seen(
            fires_at.to_owned(),
            std::time::Duration::from_millis(left_ms),
        );
        kept.insert(
            key.to_owned(),
            Settling {
                countdown,
                fires_at_ms,
                item,
            },
        );
    }

    pub(crate) fn with_countdown<R>(
        &self,
        key: &str,
        with: impl FnOnce(Option<&Countdown>) -> R,
    ) -> R {
        with(self.countdowns.borrow().get(key).map(|c| &c.countdown))
    }

    /// The key of the element drawn for the part `key` by the last render, which draws its root
    /// under a key of its own, as a `ui.list` does a part that is a whole row of it.
    pub(crate) fn drawn_key(&self, key: String) -> String {
        if let Some(root) = self.doors.borrow().root_drawn_as(&key) {
            return root;
        }
        (self.lists.borrow().iter())
            .flat_map(|list| list.drawn_as.values())
            .find(|(part, _)| *part == key)
            .map_or(key, |(_, drawn)| drawn.clone())
    }

    pub(crate) fn moved(&self) {
        self.revision.set(self.revision.get().wrapping_add(1));
    }

    /// Takes the paths a change of module data touched: the items that left the data leave their
    /// lists at once, the others they affect wait to be placed again, the rows that read them are
    /// built again, and the screen draws again when its last render read one of them, a path under
    /// it or a path above it.
    pub(crate) fn touched(&self, touched: &Touched) -> Vec<String> {
        if touched.paths.is_empty() {
            return Vec::new();
        }
        let store = self.shared.store.borrow();
        for list in self.lists.borrow().iter() {
            self.shared.miss(&list.path);
        }
        let mut moved = (touched.paths.iter()).any(|path| {
            (self.render_reads.borrow().iter())
                .any(|read| read.starts_with(path) || path.starts_with(read))
        });
        let before = self.orders();
        for (id, list) in self.lists.borrow_mut().iter_mut().enumerate() {
            let affected = list.ordered.affected(&store, touched);
            let mut redraw = BTreeSet::new();
            list.rows.of(touched, &mut redraw);
            for path in &touched.paths {
                if path.len() > list.path.len() && path.starts_with(&list.path) {
                    redraw.insert(path[list.path.len()].clone());
                } else if list.path.starts_with(path) {
                    redraw.extend(affected.iter().cloned());
                }
            }
            for key in &redraw {
                list.redraw(key);
            }
            moved |= !affected.is_empty() || !redraw.is_empty();
            list.waiting.extend(affected);
            let gone: Vec<String> = (list.waiting)
                .extract_if(.., |key| store.get_child(&list.path, key).is_none())
                .collect();
            for key in &gone {
                self.take_away(id, list, key);
            }
        }
        self.redraw_readers_of_moved_orders(&before);
        let removed = self.surfaces.borrow_mut().touched(&store, touched);
        if moved {
            self.moved();
        }
        removed
    }

    /// Makes the items whose order asked about a time that has now passed wait to be placed, and
    /// draws again when a time `render` asked about has passed or when the minute turns while the
    /// drawing shows a time relative to now.
    pub(crate) fn due(&self) -> bool {
        let now = self.shared.now();
        let mut moved = false;
        for list in self.lists.borrow_mut().iter_mut() {
            list.waiting.extend(list.ordered.due(&now));
        }
        if self
            .render_wake_at
            .borrow()
            .as_deref()
            .is_some_and(|at| at <= now.as_str())
        {
            *self.render_wake_at.borrow_mut() = None;
            moved = true;
        }
        let minute = self.shared.now_s().div_euclid(60);
        if self.minute.replace(minute) != minute && self.clocked() {
            moved = true;
        }
        if moved {
            self.moved();
        }
        moved
    }

    /// The earliest time an order or render asked about that has not come, in seconds from now.
    pub(crate) fn next_wake_s(&self) -> Option<i64> {
        let now = self.shared.now();
        let list_min = (self.lists.borrow().iter())
            .filter_map(|list| list.ordered.next_wake(&now).map(epoch))
            .min();
        let render_min = self
            .render_wake_at
            .borrow()
            .as_deref()
            .filter(|at| *at > now.as_str())
            .map(epoch);
        match (list_min, render_min) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
        .map(|at| at - self.shared.now_s())
    }

    pub(crate) fn render_wake_at(&self) -> Option<String> {
        self.render_wake_at.borrow().clone()
    }

    /// Whether the last render, or a row of a list it drew, shows a time relative to now.
    pub(crate) fn clocked(&self) -> bool {
        self.render_clocked.get()
            || self
                .lists
                .borrow()
                .iter()
                .any(|list| list.shown && !list.clocked.is_empty())
    }

    /// Puts the cursor on the row `key`, a list's key and an item's as `<list key>/<item key>`. The
    /// key of the `ui.list` that draws the row.
    pub(crate) fn cursor_onto(&self, key: &str) -> Option<String> {
        let mut lists = self.lists.borrow_mut();
        let drawing = lists.iter_mut().find_map(|list| {
            let (drawing, item) = (list.drawn.iter()).find_map(|drawn| {
                let item = key.strip_prefix(&drawn.key)?.strip_prefix('/')?;
                Some((drawn.clone(), item))
            })?;
            list.draws(&drawing.shows, item).then(|| {
                list.move_cursor(item);
                drawing
            })
        })?;
        drop(lists);
        self.moved();
        Some(drawing.key)
    }

    /// Puts the cursor of the `ui.list` keyed `key` on its first row when it is on none of its
    /// rows, as the screen hands that list the keyboard. Whether that list has a row for it.
    pub(crate) fn cursor_into(&self, key: &str) -> bool {
        let mut lists = self.lists.borrow_mut();
        for list in lists.iter_mut() {
            let Some(shows) = (list.drawn.iter())
                .find(|drawn| drawn.key == key)
                .map(|drawn| drawn.shows.clone())
            else {
                continue;
            };
            let keys = list.keys_in(&shows);
            let Some(first) = keys.first() else {
                return false;
            };
            if list
                .cursor
                .as_ref()
                .is_some_and(|cursor| keys.contains(cursor))
            {
                return true;
            }
            list.move_cursor(first);
            drop(lists);
            self.moved();
            return true;
        }
        false
    }

    pub(crate) fn list_focus_changed(&self, id: usize, key: &str, focused: bool, tx: &mut Tx) {
        let current = tx.focused().map(str::to_owned);
        let next = self
            .lists
            .borrow_mut()
            .get_mut(id)
            .and_then(|list| list.focus_changed(key, focused, current.as_deref()));
        if let Some(target) = next {
            tx.focus_and_reveal(target, false);
        }
    }

    pub(crate) fn list_regained_rows(&self, id: usize, key: &str, tx: &mut Tx) {
        let current = tx.focused().map(str::to_owned);
        let next = self
            .lists
            .borrow_mut()
            .get_mut(id)
            .and_then(|list| list.regained_rows(key, current.as_deref()));
        if let Some(target) = next {
            tx.focus_and_reveal(target, false);
        }
    }

    /// Releases remembered list focus so a hidden or exited screen never reclaims focus.
    pub(crate) fn release_keyboard(&self) {
        for list in self.lists.borrow_mut().iter_mut() {
            list.held = None;
        }
    }

    /// Forgets which lists the last render drew and what it read, before the script renders
    /// again.
    pub(crate) fn rendering(&self) {
        for list in self.lists.borrow_mut().iter_mut() {
            list.shown = false;
            list.drawn.clear();
        }
        self.reads.borrow_mut().clear();
        self.seeds_reads.rendering();
        self.seed_reads.rendering();
        self.drawn_parts.borrow_mut().remove(&BuiltBy::Render);
        *self.wake_at.borrow_mut() = None;
        self.read_clock.set(false);
        self.read_box.set(false);
        *self.drew_before.borrow_mut() = std::mem::take(&mut *self.drew.borrow_mut());
    }

    /// Keeps what the render that just ran read, so a change to it draws the screen again, and
    /// tells the window when the render came to show other pictures.
    pub(crate) fn rendered(&self) {
        *self.render_reads.borrow_mut() = std::mem::take(&mut *self.reads.borrow_mut());
        self.seeds_reads.rendered();
        self.seed_reads.rendered();
        *self.render_wake_at.borrow_mut() = self.wake_at.borrow_mut().take();
        self.render_clocked.set(self.read_clock.take());
        self.render_read_box.set(self.read_box.take());
        if *self.drew.borrow() != *self.drew_before.borrow() {
            self.shared.drew_others();
        }
    }

    pub(crate) fn read_box(&self) {
        self.read_box.set(true);
    }

    /// Draws the screen again for its drawing's new size when its last render read the size.
    pub(crate) fn resized(&self) {
        if self.render_read_box.get() {
            self.moved();
        }
    }

    pub(crate) fn waiting(&self) -> bool {
        self.lists
            .borrow()
            .iter()
            .any(|list| !list.waiting.is_empty())
    }

    /// Keeps the items that wait now as the ones a press moves.
    pub(crate) fn hold_pressed(&self) {
        let lists = self.lists.borrow();
        let waiting = (lists.iter().enumerate())
            .flat_map(|(id, list)| list.waiting.iter().map(move |key| (id, key.clone())));
        self.pressed.borrow_mut().extend(waiting);
    }

    /// Whether an item that a press moves still waits for its place.
    pub(crate) fn press_waits(&self) -> bool {
        !self.pressed.borrow().is_empty()
    }

    /// Places waiting items until `budget_ms` is spent, at most [`fences::PLACE_MS`] so the one
    /// entry into the screen's VM stays inside its watchdog; an order function that fails leaves
    /// its item out and the turn goes on.
    pub(crate) fn place(&self, budget_ms: f64) -> Placed {
        let Some(script) = self.script.borrow().upgrade() else {
            return Placed::default();
        };
        let before = self.orders();
        *self.placing.borrow_mut() = Some(Placing {
            mark: rune::thread_cpu_mark(),
            started: rune::time::now(),
            budget_ms: budget_ms.min(fences::PLACE_MS),
            items: 0,
            current: None,
        });
        while let Err(error) = script.query(PLACE, []) {
            self.doors.borrow_mut().error = Some(Failure::new(error.summary()));
            let failed = (self.placing.borrow_mut().as_mut()).and_then(|p| p.current.take());
            let Some((id, key)) = failed else { break };
            self.finish(id, &key, Run::default());
        }
        let items = self.placing.borrow_mut().take().map_or(0, |p| p.items);
        if items > 0 {
            self.redraw_readers_of_moved_orders(&before);
            self.moved();
        }
        Placed {
            items,
            waiting: self.waiting(),
        }
    }

    /// How often each list's order has moved.
    fn orders(&self) -> Vec<u64> {
        self.lists.borrow().iter().map(|list| list.moved).collect()
    }

    /// Draws again each head and row that asked a list for its order, once that list moved from
    /// where `before` has it.
    fn redraw_readers_of_moved_orders(&self, before: &[u64]) {
        let mut lists = self.lists.borrow_mut();
        let moved = Touched {
            paths: (lists.iter().zip(before).enumerate())
                .filter(|(_, (list, before))| list.moved != **before)
                .map(|(id, _)| order_path(id))
                .collect(),
        };
        for list in lists.iter_mut() {
            let mut redraw = BTreeSet::new();
            list.rows.of(&moved, &mut redraw);
            for key in &redraw {
                list.redraw(key);
            }
        }
    }

    /// The next waiting item whose order function runs; none once the turn has spent its budget or
    /// nothing waits.
    fn next_item(&self) -> Option<(usize, String)> {
        let mut placing = self.placing.borrow_mut();
        let placing = placing.as_mut().filter(|placing| !placing.spent())?;
        let next = (self.lists.borrow_mut().iter_mut().enumerate())
            .find_map(|(id, list)| list.waiting.pop_first().map(|key| (id, key)))?;
        self.pressed.borrow_mut().remove(&next);
        self.reads.borrow_mut().clear();
        *self.wake_at.borrow_mut() = None;
        placing.current = Some(next.clone());
        Some(next)
    }

    fn placed(&self, position: &Data) {
        let current = (self.placing.borrow_mut().as_mut()).and_then(|p| p.current.take());
        let Some((id, key)) = current else { return };
        let run = Run {
            position: position_of(position),
            reads: std::mem::take(&mut *self.reads.borrow_mut()),
            wake_at: self.wake_at.borrow_mut().take(),
        };
        self.finish(id, &key, run);
    }

    fn finish(&self, id: usize, key: &str, run: Run) {
        let mut lists = self.lists.borrow_mut();
        let list = &mut lists[id];
        list.ordered.place(key, Some(run));
        list.order_moved();
        drop(lists);
        if let Some(placing) = self.placing.borrow_mut().as_mut() {
            placing.items += 1;
        }
    }

    /// Takes the item `key`, which left the data, out of `list` and forgets its row.
    fn take_away(&self, id: usize, list: &mut List, key: &str) {
        list.ordered.place(key, None);
        if let Some(reads) = list.row_reads.remove(key) {
            list.rows.remove(key, &reads);
        }
        if list.pictured.remove(key).is_some() {
            self.shared.drew_others();
        }
        list.versions.remove(key);
        list.drawn_as.remove(key);
        list.clocked.remove(key);
        list.fields.remove(key);
        self.pressed.borrow_mut().remove(&(id, key.to_owned()));
        (self.drawn_parts.borrow_mut()).remove(&BuiltBy::Row(id, key.to_owned()));
        if list.cursor.as_deref() == Some(key) {
            list.cursor = None;
        }
        list.order_moved();
    }

    /// The time as RFC 3339 in UTC, to the second.
    pub(crate) fn now(&self) -> String {
        self.shared.now()
    }

    /// The keys of the screen's first list, in order: what attn's own actions follow.
    pub(crate) fn order_keys(&self) -> Option<Rc<[String]>> {
        self.lists.borrow_mut().first_mut().map(List::keys)
    }

    /// The first `n` keys of list `id` in order, each with the version its row is built at.
    pub(crate) fn top(&self, id: usize, n: usize) -> Vec<(String, u64)> {
        let lists = self.lists.borrow();
        let Some(list) = lists.get(id) else {
            return Vec::new();
        };
        (list.ordered.keys().take(n))
            .map(|key| (key.to_owned(), list.versions.get(key).copied().unwrap_or(0)))
            .collect()
    }

    /// The first `n` rows list `id` draws, heads among them, each keyed as `ui.list` keys it with
    /// the version it is built at: a head's moves whenever its list does.
    pub(crate) fn shown(&self, id: usize, n: usize) -> Vec<(String, u64)> {
        let mut lists = self.lists.borrow_mut();
        let Some(list) = lists.get_mut(id) else {
            return Vec::new();
        };
        let rows = list.rows_in(&Shows::default());
        (rows.iter().take(n))
            .map(|row| {
                let key = row.key();
                let version = list.versions.get(&key).copied().unwrap_or(0);
                match row {
                    Row::Item(_) => (key, version),
                    Row::Head(_) => (key, version ^ list.moved.rotate_left(32)),
                }
            })
            .collect()
    }

    /// The row keyed `key` that `shown` gives, built as `ui.list` builds it.
    pub(crate) fn build_shown<S: 'static>(&self, id: usize, key: &str) -> El {
        match key.strip_prefix(HEAD_ROW) {
            Some(section) => self.build_head::<S>(id, section),
            None => self.build_row::<S>(id, key, false),
        }
    }

    pub(crate) fn lists(&self) -> usize {
        self.lists.borrow().len()
    }

    pub(crate) fn sections(&self, id: usize, names: &[&str]) -> Vec<(String, usize)> {
        names
            .iter()
            .map(|n| ((*n).to_owned(), self.count(id, n)))
            .collect()
    }

    pub(crate) fn len(&self, id: usize) -> usize {
        (self.lists.borrow().get(id)).map_or(0, |list| list.ordered.len())
    }

    pub(crate) fn count(&self, id: usize, section: &str) -> usize {
        (self.lists.borrow().get(id)).map_or(0, |list| list.ordered.count(section))
    }

    /// Whether a press on the row being built opens its item, or none while no row is.
    pub(crate) fn row_opens(&self) -> Option<bool> {
        let building = self.building.borrow();
        let (id, ..) = building.as_ref()?;
        let lists = self.lists.borrow();
        Some(
            lists
                .get(*id)?
                .drawn
                .iter()
                .any(|drawn| drawn.open.is_some()),
        )
    }

    fn with_asks<S>(
        &self,
        place: &str,
        asks: Option<&AsksAt<S>>,
        state: &S,
        build: impl Fn() -> El,
    ) -> El {
        let (subject, dark) = {
            let doors = self.doors.borrow();
            (doors.subject.clone(), doors.dark)
        };
        self.asks
            .build(place, asks.map(|of| (of, state)), (&subject, dark), build)
    }

    /// The row of `key` in list `id`, as its row function builds it, recording what it read.
    pub(crate) fn build_row<S: 'static>(&self, id: usize, key: &str, selected: bool) -> El {
        if fences::stops(&self.doors) {
            return rune::el();
        }
        let Some(script) = self.script.borrow().upgrade() else {
            return rune::el();
        };
        self.reads.borrow_mut().clear();
        self.drawing.borrow_mut().clear();
        self.read_clock.set(false);
        *self.building.borrow_mut() = Some((id, key.to_owned(), selected));
        self.drawn_parts.borrow_mut().remove(&self.built_by());
        let dark = self.doors.borrow().dark;
        self.doors.borrow_mut().drawing = true;
        let (el, ms) = fences::entered(&self.doors, "a list's row function", || {
            script.render_uncached::<S>(ROW, dark)
        });
        self.doors.borrow_mut().drawing = false;
        *self.building.borrow_mut() = None;
        self.shared.row_ms.set(self.shared.row_ms.get() + ms);
        let reads = std::mem::take(&mut *self.reads.borrow_mut());
        let mut lists = self.lists.borrow_mut();
        if let Some(list) = lists.get_mut(id) {
            if let Some(old) = list.row_reads.remove(key) {
                list.rows.remove(key, &old);
            }
            list.rows.add(key, &reads);
            list.row_reads.insert(key.to_owned(), reads);
            self.pictured(list, key);
            match self.read_clock.get() {
                true => list.clocked.insert(key.to_owned()),
                false => list.clocked.remove(key),
            };
        }
        el
    }

    /// The head of `section` in list `id`, as the list's head function builds it, recording what
    /// it read.
    pub(crate) fn build_head<S: 'static>(&self, id: usize, section: &str) -> El {
        if fences::stops(&self.doors) {
            return rune::el();
        }
        let Some(script) = self.script.borrow().upgrade() else {
            return rune::el();
        };
        self.reads.borrow_mut().clear();
        self.drawing.borrow_mut().clear();
        *self.heading.borrow_mut() = Some((id, section.to_owned()));
        self.drawn_parts.borrow_mut().remove(&self.built_by());
        let dark = self.doors.borrow().dark;
        self.doors.borrow_mut().drawing = true;
        let (el, _) = fences::entered(&self.doors, "a list's head function", || {
            script.render_uncached::<S>(HEAD, dark)
        });
        self.doors.borrow_mut().drawing = false;
        *self.heading.borrow_mut() = None;
        let reads = std::mem::take(&mut *self.reads.borrow_mut());
        let key = format!("{HEAD_ROW}{section}");
        if let Some(list) = self.lists.borrow_mut().get_mut(id) {
            if let Some(old) = list.row_reads.remove(&key) {
                list.rows.remove(&key, &old);
            }
            list.rows.add(&key, &reads);
            self.pictured(list, &key);
            list.row_reads.insert(key, reads);
        }
        el
    }

    /// Builds the row or head `row` of list `id` as the `ui.list` keyed `list` draws it, and keeps
    /// the key it gave itself and the fields it drew.
    fn entry(&self, id: usize, list: &str, row: &str, build: impl FnOnce() -> El) -> El {
        self.doors.borrow_mut().entry = Some(Entry::default());
        let drawn = build();
        let mut entry = (self.doors.borrow_mut().entry.take()).unwrap_or_default();
        let fields = std::mem::take(&mut entry.fields);
        let drawn_as = row_key(list, row);
        if let Some(kept) = self.lists.borrow_mut().get_mut(id) {
            if let Some(own) = drawn.key_ref() {
                (kept.drawn_as).insert(row.to_owned(), (own.to_owned(), drawn_as.clone()));
            }
            match fields.is_empty() {
                true => kept.fields.remove(row),
                false => kept.fields.insert(row.to_owned(), fields),
            };
        }
        controls::standing(drawn, entry, &drawn_as, &self.doors)
    }

    /// Hashes what the fields that `list` drew in `row` hold: a row or a head shows the text it was
    /// built with.
    fn hash_fields(&self, list: &List, row: &str, h: &mut DefaultHasher) {
        if let Some(names) = list.fields.get(row) {
            let doors = self.doors.borrow();
            for held in names
                .iter()
                .filter_map(|name| doors.fields.get_key_value(name))
            {
                held.hash(h);
            }
        }
    }

    /// The sections of list `id` that hold placed items, in the list's order.
    pub(crate) fn sections_of(&self, id: usize) -> Vec<String> {
        (self.lists.borrow().get(id))
            .map(|list| list.ordered.sections().map(str::to_owned).collect())
            .unwrap_or_default()
    }

    /// The element of `ui.list` over list `id`: rows layout asks for as they come into view, in a
    /// scrolling viewport of their own or, without `scroll`, in the scrolling part around them,
    /// each built again only when its item, its reads or its cursor moved, or, for a row that
    /// shows a time relative to now, when the minute did. A screen without a turn keeps this
    /// element, which then draws nothing for an item that has left the data or a section left empty.
    pub(crate) fn list_el<S: 'static>(
        self: &Rc<Self>,
        id: usize,
        key: String,
        row_height: f32,
        open: Option<Press>,
        shows: Shows,
        scroll: bool,
        asks: Option<AsksAt<S>>,
    ) -> El {
        let prefix = (self.script.borrow().upgrade())
            .map(|script| script.memo_prefix().to_owned())
            .unwrap_or_default();
        let Some((moved, rows)) = (self.lists.borrow_mut().get_mut(id)).map(|list| {
            list.shown = true;
            list.drawn.push(DrawnList {
                key: key.clone(),
                shows: shows.clone(),
                open: open.clone(),
                scrolls: scroll,
            });
            let mut h = DefaultHasher::new();
            (list.moved, &shows).hash(&mut h);
            (h.finish(), list.rows_in(&shows))
        }) else {
            return col().key(key);
        };
        let minute = self.shared.now_s() / 60;
        let row_keys = rows.clone();
        let screen = self.clone();
        let open_row = open.clone();
        let list_key = key.clone();
        let head_prefix = format!("{prefix}{list_key}/");
        let head_list = key.clone();
        let row_asks = asks.clone();
        let build = move |state: &S, key: &str| {
            let asks = row_asks.as_ref();
            let memo = format!("{prefix}{list_key}/{key}");
            if !screen.holds(id, key) {
                return rune::el().key(memo);
            }
            let (selected, version) = {
                let lists = screen.lists.borrow();
                let list = &lists[id];
                let selected = list.cursor.as_deref() == Some(key);
                let mut h = DefaultHasher::new();
                (list.versions.get(key), selected, screen.look_at()).hash(&mut h);
                (screen.asks)
                    .reads(&memo, asks.map(|of| (of, state)))
                    .hash(&mut h);
                screen.hash_fields(list, key, &mut h);
                if list.clocked.contains(key) {
                    minute.hash(&mut h);
                }
                (selected, h.finish())
            };
            rune::memo::memo_with_hash(memo.clone(), version, || {
                let row = screen.with_asks(&memo, asks, state, || {
                    screen.entry(id, &list_key, key, || {
                        screen.build_row::<S>(id, key, selected)
                    })
                });
                let row = match &open_row {
                    Some(open) => {
                        crate::references::held(open.attach(row, vec![("key", Data::from(key))]))
                    }
                    None => row,
                };
                row.key(memo)
            })
        };
        let screen = self.clone();
        let head = move |state: &S, section: &str| {
            let asks = asks.as_ref();
            let key = format!("{HEAD_ROW}{section}");
            let memo = format!("{head_prefix}{key}");
            if screen.count(id, section) == 0 {
                return rune::el().key(memo);
            }
            let mut h = DefaultHasher::new();
            {
                let lists = screen.lists.borrow();
                let list = &lists[id];
                (moved, list.versions.get(&key), screen.look_at()).hash(&mut h);
                screen.hash_fields(list, &key, &mut h);
            }
            (screen.asks)
                .reads(&memo, asks.map(|of| (of, state)))
                .hash(&mut h);
            rune::memo::memo_with_hash(memo.clone(), h.finish(), || {
                let head = screen.with_asks(&memo, asks, state, || {
                    screen.entry(id, &head_list, &key, || screen.build_head::<S>(id, section))
                });
                head.key(memo)
            })
        };
        let count = rows.len();
        let mount_screen = self.clone();
        let mount_key = key.clone();
        let rows_of = key.clone();
        let stack = col()
            .key("rows")
            .w_full()
            .growth(GrowthSpec::default())
            .virtual_rows(
                count,
                row_height,
                move |_: &S, i| {
                    let row = row_keys.get(i).map(Row::key).unwrap_or_default();
                    Cow::Owned(row_key(&rows_of, &row))
                },
                move |state: &S, i| match rows.get(i) {
                    Some(Row::Item(key)) => build(state, key),
                    Some(Row::Head(section)) => head(state, section),
                    None => rune::el(),
                },
            )
            .virtual_rows_version(moved)
            .on_mount(move |_: &mut S, tx: &mut Tx| {
                mount_screen.list_regained_rows(id, &mount_key, tx);
            });
        let screen = self.clone();
        let focus_screen = self.clone();
        let focus_key = key.clone();
        let own_key = key.clone();
        let at = (self.lists.borrow_mut().get_mut(id))
            .and_then(|list| {
                let at = list.cursor.clone()?;
                list.draws(&shows, &at).then(|| row_key(&key, &at))
            })
            .unwrap_or_default();
        let list = col()
            .key(key)
            .w_full()
            .focusable(true)
            .active_descendant(at)
            .on_focus_change(move |_: &mut S, focused: bool, tx: &mut Tx| {
                focus_screen.list_focus_changed(id, &focus_key, focused, tx);
            })
            .on_key(move |s: &mut S, ev: &KeyEvent, tx: &mut Tx| {
                screen.key(s, id, &own_key, ev, tx)
            })
            .children((count > 0).then_some(stack));
        let t = self.doors.borrow().tokens(self.doors.borrow().dark);
        match scroll {
            true => list
                .grow(1.0)
                .min_h(0.0)
                .scroll(ScrollSpec::default())
                .scroll_bar_styled(attn_ui::scroll_bar(&t)),
            false => list,
        }
    }

    fn key<S: 'static>(
        &self,
        s: &mut S,
        id: usize,
        own_key: &str,
        ev: &KeyEvent,
        tx: &mut Tx,
    ) -> bool {
        if ev.mods.cmd || ev.mods.ctrl || ev.mods.alt {
            return false;
        }
        match ev.key {
            rune::Key::Up | rune::Key::Down => {
                let mut lists = self.lists.borrow_mut();
                let Some(list) = lists.get_mut(id) else {
                    return false;
                };
                let keys = list.walked();
                if keys.is_empty() {
                    return false;
                }
                let at = (list.cursor.as_ref()).and_then(|c| keys.iter().position(|k| k == c));
                let last = keys.len() - 1;
                let next = match (at, ev.key == rune::Key::Down) {
                    (None, true) => 0,
                    (None, false) => last,
                    (Some(at), true) if at == last => 0,
                    (Some(at), true) => at + 1,
                    (Some(0), false) => last,
                    (Some(at), false) => at - 1,
                };
                let to = keys[next].clone();
                let Some(drawing) = list.drawing(&to) else {
                    return false;
                };
                let row = row_key(&drawing.key, &to);
                list.move_cursor(&to);
                drop(lists);
                self.moved();
                if drawing.key != own_key {
                    tx.focus_and_reveal(drawing.key.clone(), true);
                }
                match drawing.scrolls {
                    true => tx.scroll_into_view_in(drawing.key, row),
                    false => tx.scroll_into_view(row),
                }
                true
            }
            rune::Key::Enter => {
                let opened = (self.lists.borrow_mut().get_mut(id)).and_then(|list| {
                    let key = list.cursor.clone()?;
                    Some((list.drawing(&key)?.open?, key))
                });
                match opened {
                    Some((open, key)) => {
                        open.run(s, tx, vec![("key", Data::from(key))]);
                        true
                    }
                    None => false,
                }
            }
            _ => false,
        }
    }

    fn item(&self, lua: &Lua, id: usize, key: &str) -> mlua::Result<Value> {
        let lists = self.lists.borrow();
        let Some(list) = lists.get(id) else {
            return Ok(Value::Nil);
        };
        frozen(lua, self.shared.store.borrow().get_child(&list.path, key))
    }

    /// Whether the item `key` of list `id` is in the data.
    fn holds(&self, id: usize, key: &str) -> bool {
        let lists = self.lists.borrow();
        let store = self.shared.store.borrow();
        (lists.get(id)).is_some_and(|list| store.get_child(&list.path, key).is_some())
    }

    /// The first `n` items of list `id` in its order, of `section` when given, read-only.
    fn items(
        &self,
        lua: &Lua,
        id: usize,
        section: Option<String>,
        n: usize,
    ) -> mlua::Result<Vec<Value>> {
        let keys = self.keys_of(id, section);
        let lists = self.lists.borrow();
        let store = self.shared.store.borrow();
        (keys.iter())
            .filter_map(|key| store.get_child(&lists[id].path, key))
            .take(n)
            .map(|item| frozen(lua, Some(item)))
            .collect()
    }

    /// The keys of list `id` in its order, of `section` when given.
    fn keys_of(&self, id: usize, section: Option<String>) -> Rc<[String]> {
        let mut lists = self.lists.borrow_mut();
        let Some(list) = lists.get_mut(id) else {
            return Rc::from([]);
        };
        list.keys_in(&Shows {
            sections: section.map(|s| Rc::from([s])),
            ..Shows::default()
        })
    }

    /// Whether list `id` has a row function, so a `ui.list` can draw it.
    pub(crate) fn rowed(&self, id: usize) -> bool {
        self.lists.borrow().get(id).is_none_or(|list| list.rowed)
    }

    fn read(&self, lua: &Lua, path: Path) -> mlua::Result<Value> {
        let value = frozen(lua, self.shared.store.borrow().get(&path));
        self.shared.miss(&path);
        self.reading(path);
        value
    }

    /// Whether the home has sent all there is at `path`.
    fn loaded(&self, path: Path) -> bool {
        let missed = self.shared.miss(&path);
        if path[0] == self.module() {
            (self.shared.missed.borrow_mut()).insert(path.iter().take(3).cloned().collect());
        }
        self.reading(path);
        !missed
    }

    /// What the garden holds for `ask`, or what it held for the ask this call made before, until attn
    /// has looked. `name` is the read that a module calls.
    fn read_garden<A: GardenAsk>(
        &self,
        lua: &Lua,
        (owner, name): (&str, &str),
        reads: &SeedReads<A>,
        ask: impl FnOnce() -> mlua::Result<A>,
    ) -> mlua::Result<Value> {
        if owner != "attn" {
            return Err(mlua::Error::runtime(format!(
                "read.{name}: only attn's store has seeds. Call store.of(\"attn\").read.{name}"
            )));
        }
        if !reads.in_a_render() || self.builds_a_list() {
            return Err(mlua::Error::runtime(format!(
                "read.{name}: call only while render runs, not in handlers or in order, row, or head functions"
            )));
        }
        let ask = ask()?;
        let path = ask.path();
        let store = &self.shared.store;
        let given = reads.called(ask, |ask| store.borrow().get(&ask.path()).is_some());
        self.reading(path);
        self.read(lua, given.path())
    }

    pub(crate) fn seeds_reads(&self) -> &SeedReads<SeedsAsk> {
        &self.seeds_reads
    }

    pub(crate) fn seed_reads(&self) -> &SeedReads<SeedAsk> {
        &self.seed_reads
    }

    /// Notes that the render running now read `path`.
    pub(crate) fn reading(&self, path: Path) {
        self.reads.borrow_mut().push(path);
    }

    /// Notes that the head or row being built asked list `id` for its order. The screen's render
    /// runs again whenever any list moves, so it notes nothing.
    fn reading_order(&self, id: usize) {
        if self.building.borrow().is_some() || self.heading.borrow().is_some() {
            self.reading(order_path(id));
        }
    }

    fn passed(&self, at: &str) -> bool {
        let at = &utc(at);
        if at.as_ref() <= self.shared.now.borrow().as_str() {
            return true;
        }
        let mut wake = self.wake_at.borrow_mut();
        if wake.as_deref().is_none_or(|w| at.as_ref() < w) {
            *wake = Some(at.to_string());
        }
        false
    }

    fn since(&self, at: &str) -> i64 {
        self.read_clock.set(true);
        self.shared.now_s() - epoch(at)
    }

    /// A label changes only as the local day turns, so a render waits for that; a list's row has
    /// no wake of its own and follows the minute.
    fn time_label(&self, at: &str) -> String {
        let (at, now) = (epoch(at) * 1000, self.shared.now_s() * 1000);
        if self.building.borrow().is_some() || self.heading.borrow().is_some() {
            self.read_clock.set(true);
        } else {
            let today = rune::time::LocalTime::at(now);
            let spent = i64::from(today.hour) * 3600 + i64::from(today.minute) * 60;
            let left_s = 86_400 - spent - self.shared.now_s().rem_euclid(60);
            self.passed(&instant(now + left_s * 1000));
        }
        let local = rune::time::LocalTime::at(at);
        let time = clock(at, self.shared.hour_cycle.get());
        let day = |ms: i64| {
            let l = rune::time::LocalTime::at(ms);
            (l.year, l.month, l.day)
        };
        if day(at) == day(now) {
            return time;
        }
        if day(at) == day(now + 86_400_000) {
            return format!("tmrw {time}");
        }
        let days = (at.div_euclid(1000) + i64::from(local.offset)).div_euclid(86_400);
        let weekday =
            ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"][(days + 4).rem_euclid(7) as usize];
        format!("{weekday} {time}")
    }

    fn declare(&self, owner: String, parts: Path, headed: bool, rowed: bool) -> usize {
        let mut path = Vec::with_capacity(parts.len() + 1);
        path.push(owner);
        path.extend(parts);
        self.shared.miss(&path);
        let store = self.shared.store.borrow();
        let before = {
            let mut before = self.before.borrow_mut();
            (before.iter().position(|list| list.path == path)).map(|at| before.remove(at))
        };
        let list = match before {
            Some(before) => List::after(before, headed, rowed, &store),
            None => List::new(path, headed, rowed, &store),
        };
        let mut lists = self.lists.borrow_mut();
        lists.push(list);
        lists.len() - 1
    }
}

/// The path under `owner` that a script gave the read `called`, one text argument for each part.
fn read_path(called: &str, owner: &str, args: &mlua::MultiValue) -> mlua::Result<Path> {
    let refuse = |why: String| Err(mlua::Error::runtime(format!("{called}: {why}")));
    if args.is_empty() {
        return refuse("path needs at least one part".into());
    }
    let mut path = Vec::with_capacity(args.len() + 1);
    path.push(owner.to_owned());
    for (i, value) in args.iter().enumerate() {
        let n = i + 1;
        match value {
            Value::Nil => return refuse(format!("part {n} is nil")),
            Value::String(text) => {
                let part = text.to_str()?;
                if part.is_empty() {
                    return refuse(format!("part {n} is empty"));
                }
                path.push(part.to_owned());
            }
            _ => return refuse(format!("part {n} is not text")),
        }
    }
    Ok(path)
}

/// A copy of `data` for module code, whose tables refuse writes.
fn frozen(lua: &Lua, data: Option<&Data>) -> mlua::Result<Value> {
    match data {
        None => Ok(Value::Nil),
        Some(Data::String(s)) => Ok(Value::String(lua.create_string(s)?)),
        Some(data @ (Data::List(_) | Data::Map(_))) => {
            // SAFETY: `push_frozen` leaves exactly the one value it builds on the stack.
            unsafe { lua.exec_raw::<Value>((), |state| push_frozen(state, data, 0)) }
        }
        Some(other) => other.clone().into_lua(lua),
    }
}

/// Deeper tables than this read as nil, as rune-luau's own copy of data reads them.
const FROZEN_DEPTH: usize = 64;

/// Pushes `data` with Luau's C API, each table read-only once its entries are set: one protected
/// call for a whole item instead of one through mlua for each field.
unsafe fn push_frozen(state: *mut mlua::ffi::lua_State, data: &Data, depth: usize) {
    use mlua::ffi;
    // SAFETY: each branch pushes exactly one value; a table's entries are pushed and set in turn.
    unsafe {
        match data {
            Data::Nil => ffi::lua_pushnil(state),
            Data::Bool(b) => ffi::lua_pushboolean(state, i32::from(*b)),
            Data::Integer(i) => ffi::lua_pushnumber(state, *i as f64),
            Data::Number(n) => ffi::lua_pushnumber(state, *n),
            Data::String(s) => {
                ffi::lua_pushlstring(state, s.as_ptr().cast(), s.len());
            }
            Data::List(_) | Data::Map(_) if depth >= FROZEN_DEPTH => ffi::lua_pushnil(state),
            Data::List(items) => {
                ffi::luaL_checkstack(state, 3, std::ptr::null());
                ffi::lua_createtable(state, items.len().try_into().unwrap_or(0), 0);
                for (i, item) in items.iter().enumerate() {
                    push_frozen(state, item, depth + 1);
                    ffi::lua_rawseti(state, -2, (i + 1) as _);
                }
                ffi::lua_setreadonly(state, -1, 1);
            }
            Data::Map(fields) => {
                ffi::luaL_checkstack(state, 4, std::ptr::null());
                ffi::lua_createtable(state, 0, fields.len().try_into().unwrap_or(0));
                for (k, v) in fields {
                    ffi::lua_pushlstring(state, k.as_ptr().cast(), k.len());
                    push_frozen(state, v, depth + 1);
                    ffi::lua_rawset(state, -3);
                }
                ffi::lua_setreadonly(state, -1, 1);
            }
        }
    }
}

/// The key of the one field of the table `store.desc` returns.
const DESC: &str = "\u{1}desc";

fn position_of(out: &Data) -> Option<Position> {
    let Data::List(parts) = out else { return None };
    Some(parts.iter().map(part_of).collect())
}

fn part_of(part: &Data) -> Part {
    match part {
        Data::Bool(b) => Part::Bool(*b),
        Data::Integer(i) => Part::Number(*i as f64),
        Data::Number(n) => Part::Number(*n),
        Data::String(s) => Part::Text(s.clone()),
        Data::Map(fields) if fields.len() == 1 && fields.contains_key(DESC) => {
            Part::Desc(Box::new(part_of(&fields[DESC])))
        }
        _ => Part::Text(String::new()),
    }
}

fn list_id(id: i64) -> usize {
    usize::try_from(id - 1).unwrap_or(usize::MAX)
}

/// Lets `ui.words` take a number for its text, as `ui.text` does. A host node is handed its leading
/// argument only when it is a string.
const WORDS_OF_A_NUMBER: &str = r#"
local ui = require("@rune/ui")
local words = ui.words
ui.words = function(said, ...)
	return words(if type(said) == "number" then tostring(said) else said, ...)
end
"#;

/// Binds `@attn/store` for the screen and keeps the functions attn calls, which
/// [`exports`] sets on the table the script returns.
pub(crate) fn bind(
    host: &Host<'_>,
    screen: &Rc<Screen>,
    doors: SharedDoors,
    typed_then: Table,
) -> mlua::Result<()> {
    let lua = host.lua();
    lua.load(WORDS_OF_A_NUMBER).exec()?;
    let s_passed = screen.clone();
    let read_passed = lua.create_function(move |_, at: String| Ok(s_passed.passed(&at)))?;
    let s_since = screen.clone();
    let read_since = lua.create_function(move |_, at: String| Ok(s_since.since(&at) as f64))?;
    let s_time = screen.clone();
    let read_time_label = lua.create_function(move |_, at: String| Ok(s_time.time_label(&at)))?;
    let s_reader = screen.clone();
    let make_reader = lua.create_function(move |lua, owner: String| {
        let read = lua.create_table()?;
        let (s, own) = (s_reader.clone(), owner.clone());
        read.raw_set(
            "value",
            lua.create_function(move |lua, args: mlua::MultiValue| {
                s.read(lua, read_path("read.value", &own, &args)?)
            })?,
        )?;
        let (s, own) = (s_reader.clone(), owner.clone());
        read.raw_set(
            "loaded",
            lua.create_function(move |_, args: mlua::MultiValue| {
                Ok(s.loaded(read_path("read.loaded", &own, &args)?))
            })?,
        )?;
        let (s, of) = (s_reader.clone(), owner.clone());
        read.raw_set(
            "seeds",
            lua.create_function(move |lua, ask: Option<Table>| {
                s.read_garden(lua, (&of, "seeds"), &s.seeds_reads, || SeedsAsk::of(ask))
            })?,
        )?;
        let s = s_reader.clone();
        read.raw_set(
            "seed",
            lua.create_function(move |lua, (id, ask): (Value, Option<Table>)| {
                s.read_garden(lua, (&owner, "seed"), &s.seed_reads, || {
                    SeedAsk::of(id, ask)
                })
            })?,
        )?;
        read.raw_set("passed", read_passed.clone())?;
        read.raw_set("since", read_since.clone())?;
        read.raw_set("timeLabel", read_time_label.clone())?;
        read.set_readonly(true);
        Ok(read)
    })?;
    let (put, remove) = doors::bind_store_writes(host, screen, doors, typed_then)?;
    let s = screen.clone();
    let declare = lua.create_function(
        move |_, (owner, parts, headed, rowed): (String, Vec<String>, bool, bool)| {
            Ok(s.declare(owner, parts, headed, rowed) as i64 + 1)
        },
    )?;
    let s = screen.clone();
    let item =
        lua.create_function(move |lua, (id, key): (i64, String)| s.item(lua, list_id(id), &key))?;
    let s = screen.clone();
    let current = lua.create_function(move |lua, ()| {
        let (id, key, selected) = s
            .building
            .borrow()
            .clone()
            .ok_or_else(|| mlua::Error::runtime("no row is being built"))?;
        let at = lua.create_table()?;
        at.raw_set("selected", selected)?;
        at.raw_set("key", key.as_str())?;
        at.set_readonly(true);
        Ok((id as i64 + 1, key, at))
    })?;
    let s = screen.clone();
    let count = lua.create_function(move |_, (id, section): (i64, String)| {
        s.reading_order(list_id(id));
        Ok(s.count(list_id(id), &section) as i64)
    })?;
    let s = screen.clone();
    let len = lua.create_function(move |_, id: i64| {
        s.reading_order(list_id(id));
        Ok(s.len(list_id(id)) as i64)
    })?;
    let s = screen.clone();
    let next_item = lua.create_function(move |_, ()| {
        Ok(match s.next_item() {
            Some((id, key)) => (Some(id as i64 + 1), Some(key)),
            None => (None, None),
        })
    })?;
    let s = screen.clone();
    let placed = lua.create_function(move |_, position: Data| {
        s.placed(&position);
        Ok(())
    })?;
    let s = screen.clone();
    let items = lua.create_function(
        move |lua, (id, section, n): (i64, Option<String>, Option<i64>)| {
            s.reading_order(list_id(id));
            s.items(
                lua,
                list_id(id),
                section,
                n.map_or(usize::MAX, |n| n.max(0) as usize),
            )
        },
    )?;
    let s = screen.clone();
    let heading = lua.create_function(move |_, ()| {
        let (id, section) = s
            .heading
            .borrow()
            .clone()
            .ok_or_else(|| mlua::Error::runtime("no head is being built"))?;
        Ok((id as i64 + 1, section))
    })?;
    let s = screen.clone();
    let sections = lua.create_function(move |_, id: i64| {
        s.reading_order(list_id(id));
        Ok(s.sections_of(list_id(id)))
    })?;
    let s = screen.clone();
    let keys = lua.create_function(
        move |_, (id, section, n): (i64, Option<String>, Option<i64>)| {
            s.reading_order(list_id(id));
            let keys = s.keys_of(list_id(id), section);
            let n = n.map_or(usize::MAX, |n| n.max(0) as usize);
            Ok(keys.iter().take(n).cloned().collect::<Vec<String>>())
        },
    )?;
    let own_owner = screen.module();
    let (store, place, row, head): (Table, mlua::Function, mlua::Function, mlua::Function) =
        lua.load(STORE).set_name("=@attn/store").call((
            own_owner,
            make_reader,
            declare,
            item,
            current,
            count,
            len,
            put,
            remove,
            next_item,
            placed,
            items,
            heading,
            sections,
            keys,
            DESC,
        ))?;
    lua.set_named_registry_value(PLACE, place)?;
    lua.set_named_registry_value(ROW, row)?;
    lua.set_named_registry_value(HEAD, head)?;
    host.register_module("@attn/store", store)
}

/// Sets the functions attn calls on `module`, the table the screen's script returned.
pub(crate) fn exports(lua: &Lua, module: &Table, doors: SharedDoors) -> mlua::Result<()> {
    let returned_nil = lua.create_function(move |_, ()| {
        doors.borrow_mut().returned_nil = true;
        Ok(())
    })?;
    let render: mlua::Function = lua
        .load(TOLD_OF_NIL)
        .set_name("=@attn/render")
        .call((module.raw_get::<mlua::Function>("render")?, returned_nil))?;
    module.raw_set("render", render)?;
    for name in [PLACE, ROW, HEAD] {
        module.raw_set(name, lua.named_registry_value::<mlua::Function>(name)?)?;
    }
    Ok(())
}

/// Seconds since 1970 of an RFC 3339 time in UTC, `2026-12-18T23:00:00.000000Z`.
pub fn epoch(at: &str) -> i64 {
    let n = |from: usize, to: usize| {
        at.get(from..to)
            .and_then(|s| s.parse::<i64>().ok())
            .unwrap_or(0)
    };
    let (y, m, d) = (n(0, 4), n(5, 7), n(8, 10));
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    let offset_s = match at.get(19..).and_then(|rest| rest.find(['+', '-'])) {
        Some(sign) => {
            let sign = 19 + sign;
            let ahead = n(sign + 1, sign + 3) * 3600 + n(sign + 4, sign + 6) * 60;
            if at[sign..].starts_with('-') {
                -ahead
            } else {
                ahead
            }
        }
        None => 0,
    };
    days * 86_400 + n(11, 13) * 3600 + n(14, 16) * 60 + n(17, 19) - offset_s
}

/// An RFC 3339 time written in UTC, so two of them compare as text.
fn utc(at: &str) -> Cow<'_, str> {
    if at.ends_with('Z') {
        Cow::Borrowed(at)
    } else {
        Cow::Owned(instant(epoch(at) * 1000))
    }
}

/// Milliseconds since 1970 of an RFC 3339 time in UTC.
fn epoch_ms(at: &str) -> i64 {
    let fraction = (at.get(19..).and_then(|rest| rest.strip_prefix('.'))).unwrap_or("");
    let ms = (fraction.bytes().chain(std::iter::repeat(b'0')))
        .take(3)
        .fold((0, true), |(ms, digits), b| {
            match digits && b.is_ascii_digit() {
                true => (ms * 10 + i64::from(b - b'0'), true),
                false => (ms * 10, false),
            }
        })
        .0;
    epoch(at) * 1000 + ms
}

/// The RFC 3339 time in UTC, to the second, of `ms` since 1970.
pub fn instant(ms: i64) -> String {
    let t = ms.div_euclid(1000);
    let (days, secs) = (t.div_euclid(86_400), t.rem_euclid(86_400));
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        secs / 3600,
        secs / 60 % 60,
        secs % 60
    )
}
