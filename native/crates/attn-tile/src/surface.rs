//! Surfaces: trees of nodes a program describes and attn keeps as module data, each node at
//! `<data>/nodes/<id>` with its kind `k`, props `p`, `parent` and position `at`. A screen
//! draws one with `ui.surface({ from = "<data>" })`: each node is a memo of its own, built again
//! only when it, a node under it, or what the person did to it changed.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::rc::Rc;
use std::sync::Arc;

use std::borrow::Cow;

use attn_ui::Tokens;
use attn_ui::blocks::{Apart, Stack};
use attn_ui::system::{NUMBER_WIDTH, Type, words};

use rune::{El, GrowthSpec, ScrollSpec, Tx, col};
use rune_luau::{Data, HostNode, input_tag};

use attn_values::Value;

use crate::body;
use crate::choice;
use crate::doors::{Call, Done, SharedDoors};
use crate::fields::{Field, FieldsOf, Submitted};
use crate::kinds::{
    self, ChoiceParts, Edit, FieldParts, Hook, KeyAction, Node, On, Pick, Props, Step, StepsParts,
};
use crate::references::{each_acting, in_words, keeps_its_words};
use crate::screen::Screen;
use crate::steps::{self, Act, Move, Progress};
use crate::store::{Path, Store, Touched};

const ROOT: &str = "";

/// The deepest nesting a surface draws. Matches `surface.MaxDepth` in Go and `FROZEN_DEPTH`
/// in `screen.rs`: the Kanban board peaks at depth 6, and debug frames overflow an 8 MiB stack
/// around depth 1,000 (2026-12-20).
pub(crate) const MAX_DEPTH: usize = 64;

/// The height a list's row is taken to have until it is first drawn: the 98.5 points a board's
/// card of a check, a text, a badge and a date measures (`measure -- surface`, 2026-12-20).
const ROW: f32 = 98.5;

/// How many viewports of a list's rows stay mounted each side of the view, and how near its end
/// the view comes before the window moves. Rune's default (2, 1.75) mounted 2,113 layout nodes
/// of a 4,000-node board and one changed card cost a 5.7 ms frame at the 99th percentile on an
/// M5; at (0.5, 0.25) 1,073 nodes and 2.4 ms (`measure -- surface`, 2026-12-20).
const OVERSCAN: (f32, f32) = (0.5, 0.25);

fn drawn(version: u64, look: Look, depth: usize) -> u64 {
    let mut h = DefaultHasher::new();
    (version, look, depth).hash(&mut h);
    h.finish()
}

/// The appearance a surface is drawn in, which of the window's colour schemes, the version of what
/// the ids in its words do, and whether its fields take no typing for now.
type Look = (bool, u64, Option<u64>, bool);

/// One surface's nodes by parent, in order, and the version each node's drawing is at.
struct Tree {
    nodes: Path,
    at: HashMap<String, (String, String)>,
    children: HashMap<String, Vec<(String, String)>>,
    version: HashMap<String, u64>,
    next: u64,
}

fn place_of(node: &Data) -> (String, String) {
    let Data::Map(fields) = node else {
        return (ROOT.to_owned(), String::new());
    };
    let text = |name: &str| {
        fields
            .get(name)
            .and_then(Data::as_str)
            .unwrap_or_default()
            .to_owned()
    };
    (text("parent"), text("at"))
}

impl Tree {
    fn new(surface: &Path, store: &Store) -> Tree {
        let mut nodes = surface.clone();
        nodes.push("nodes".to_owned());
        let mut tree = Tree {
            nodes,
            at: HashMap::new(),
            children: HashMap::new(),
            version: HashMap::new(),
            next: 0,
        };
        tree.rebuild(store);
        tree
    }

    fn rebuild(&mut self, store: &Store) -> Vec<String> {
        let was: HashSet<String> = self.at.keys().cloned().collect();
        self.at.clear();
        self.children.clear();
        if let Some(Data::Map(nodes)) = store.get(&self.nodes) {
            for (id, node) in nodes.iter().filter(|(id, _)| id.as_str() != ROOT) {
                let (parent, at) = place_of(node);
                self.children
                    .entry(parent.clone())
                    .or_default()
                    .push((at.clone(), id.clone()));
                self.at.insert(id.clone(), (parent, at));
            }
        }
        for list in self.children.values_mut() {
            list.sort();
        }
        self.next += 1;
        let next = self.next;
        self.version = (self.at.keys().cloned())
            .chain([ROOT.to_owned()])
            .map(|id| (id, next))
            .collect();
        was.into_iter()
            .filter(|id| !self.at.contains_key(id))
            .collect()
    }

    fn touched(&mut self, store: &Store, touched: &Touched) -> Vec<String> {
        let mut ids: Vec<&str> = Vec::new();
        for path in &touched.paths {
            if self.nodes.starts_with(path) {
                return self.rebuild(store);
            }
            if path.len() > self.nodes.len() && path.starts_with(&self.nodes) {
                ids.push(&path[self.nodes.len()]);
            }
        }
        ids.retain(|id| *id != ROOT);
        ids.sort_unstable();
        ids.dedup();
        self.refresh(store, &ids)
    }

    /// Places each node of `ids` as the store holds it now, and sorts each list of siblings
    /// it changed once, so a frame that re-places a whole lane costs one sort, not one per node.
    fn refresh(&mut self, store: &Store, ids: &[&str]) -> Vec<String> {
        let mut gone: HashMap<String, HashSet<String>> = HashMap::new();
        let mut came: Vec<(String, String, String)> = Vec::new();
        let mut drawn: Vec<String> = Vec::new();
        let mut removed: Vec<String> = Vec::new();
        let mut path = self.nodes.clone();
        path.push(String::new());
        for &id in ids {
            if let Some(last) = path.last_mut() {
                id.clone_into(last);
            }
            let now = store.get(&path).map(place_of);
            let before = self.at.get(id).cloned();
            if now != before {
                if let Some((parent, _)) = before {
                    gone.entry(parent).or_default().insert(id.to_owned());
                }
                match now {
                    Some((parent, at)) => {
                        self.at.insert(id.to_owned(), (parent.clone(), at.clone()));
                        came.push((parent, at, id.to_owned()));
                    }
                    None => {
                        self.at.remove(id);
                        self.version.remove(id);
                        removed.push(id.to_owned());
                    }
                }
            }
            if self.at.contains_key(id) {
                drawn.push(id.to_owned());
            }
        }
        let mut lists: HashSet<String> = gone.keys().cloned().collect();
        for (parent, ids) in &gone {
            if let Some(list) = self.children.get_mut(parent) {
                list.retain(|(_, id)| !ids.contains(id));
            }
        }
        for (parent, at, id) in came {
            self.children
                .entry(parent.clone())
                .or_default()
                .push((at, id));
            lists.insert(parent);
        }
        for parent in &lists {
            if let Some(list) = self.children.get_mut(parent) {
                list.sort();
            }
        }
        for id in lists.iter().chain(&drawn) {
            self.touch(id);
        }
        removed
    }

    /// Moves the version of `id` and of every node above it, up to the surface itself.
    fn touch(&mut self, id: &str) {
        self.next += 1;
        let mut at = Some(id.to_owned());
        for _ in 0..=self.at.len() {
            let Some(id) = at else { break };
            at = self.at.get(&id).map(|(parent, _)| parent.clone());
            self.version.insert(id, self.next);
        }
        self.version.insert(ROOT.to_owned(), self.next);
    }

    fn version(&self, id: &str) -> u64 {
        self.version.get(id).copied().unwrap_or(0)
    }

    fn children(&self, id: &str) -> impl Iterator<Item = &str> {
        self.children
            .get(id)
            .into_iter()
            .flatten()
            .map(|(_, id)| id.as_str())
    }

    fn parent(&self, id: &str) -> Option<&str> {
        self.at.get(id).map(|(parent, _)| parent.as_str())
    }

    /// Whether `id` is `above` or lies under it.
    fn holds(&self, above: &str, id: &str) -> bool {
        let mut at = Some(id);
        for _ in 0..=self.at.len() {
            match at {
                Some(id) if id == above => return true,
                Some(id) => at = self.parent(id),
                None => return false,
            }
        }
        false
    }
}

/// What the person did to a node whose action runs, drawn until the action's outcome.
#[derive(Clone, Debug, PartialEq)]
enum Held {
    Nothing,
    Checked(bool),
    Picked(Vec<String>),
    Moved {
        dragged: String,
        before: Option<String>,
    },
}

#[derive(Clone, Debug, PartialEq)]
enum Run {
    Busy(u64, Held),
    Refused(String),
}

/// Why a field's text was refused, and the field's `typed` then: once the person types, it is gone.
struct Refused {
    typed: u64,
    why: String,
}

/// What the fields, choices and checks under a node give, and the fields whose text does not fit.
#[derive(Default)]
pub(crate) struct Gathered {
    values: BTreeMap<String, Data>,
    misfits: Vec<(String, String)>,
}

type KeyHandler = Rc<dyn Fn(&Rc<Screen>, &rune::KeyEvent) -> bool>;

/// A tile's surfaces: each one's tree, the actions its nodes run, the person's text in its
/// fields as last drawn, and view-only state for choices, local checks, steps, and media pictures.
#[derive(Default)]
pub(crate) struct Surfaces {
    trees: HashMap<Path, Tree>,
    runs: HashMap<(Path, String), Run>,
    started: u64,
    typed: HashMap<(Path, String), u64>,
    refused: HashMap<(Path, String), Refused>,
    choices: HashMap<(Path, String), Vec<String>>,
    checks: HashMap<(Path, String), bool>,
    steps: std::cell::RefCell<HashMap<(Path, String), Progress>>,
    pictured: std::cell::RefCell<HashMap<(Path, String), (String, f32)>>,
    key_handlers: std::cell::RefCell<HashMap<(Path, String), KeyHandler>>,
}

impl Surfaces {
    pub(crate) fn touched(&mut self, store: &Store, touched: &Touched) -> Vec<String> {
        let mut removed = Vec::new();
        for (surface, tree) in &mut self.trees {
            let gone = tree.touched(store, touched);
            if !gone.is_empty() {
                let from = surface.join(".");
                for id in gone {
                    removed.push(format!("{from}/{id}"));
                }
            }
        }
        if removed.is_empty() {
            return removed;
        }
        let trees = &self.trees;
        self.runs.retain(|(surface, id), _| {
            trees
                .get(surface)
                .is_some_and(|tree| tree.at.contains_key(id))
        });
        self.typed.retain(|(surface, id), _| {
            trees
                .get(surface)
                .is_some_and(|tree| tree.at.contains_key(id))
        });
        self.refused.retain(|(surface, id), _| {
            trees
                .get(surface)
                .is_some_and(|tree| tree.at.contains_key(id))
        });
        self.choices.retain(|(surface, id), _| {
            trees
                .get(surface)
                .is_some_and(|tree| tree.at.contains_key(id))
        });
        self.checks.retain(|(surface, id), _| {
            trees
                .get(surface)
                .is_some_and(|tree| tree.at.contains_key(id))
        });
        self.steps.get_mut().retain(|(surface, id), _| {
            trees
                .get(surface)
                .is_some_and(|tree| tree.at.contains_key(id))
        });
        self.pictured.borrow_mut().retain(|(surface, id), _| {
            trees
                .get(surface)
                .is_some_and(|tree| tree.at.contains_key(id))
        });
        self.key_handlers.borrow_mut().retain(|(surface, id), _| {
            trees
                .get(surface)
                .is_some_and(|tree| tree.at.contains_key(id))
        });
        removed
    }

    fn progress(&self, surface: &Path, id: &str, items: &[String]) -> Progress {
        let mut steps = self.steps.borrow_mut();
        let progress = steps.entry((surface.clone(), id.to_owned())).or_default();
        progress.hold(items);
        progress.clone()
    }

    fn set_key_handler(&self, surface: &Path, id: &str, handler: Option<KeyHandler>) {
        let mut handlers = self.key_handlers.borrow_mut();
        if handler.is_none() && handlers.is_empty() {
            return;
        }
        let key = (surface.clone(), id.to_owned());
        match handler {
            Some(handler) => {
                handlers.insert(key, handler);
            }
            None => {
                handlers.remove(&key);
            }
        }
    }

    pub(crate) fn note_picture(&self, surface: &Path, id: &str, src: &str, w: f32) {
        self.pictured
            .borrow_mut()
            .insert((surface.clone(), id.to_owned()), (src.to_owned(), w));
    }

    pub(crate) fn pictures_moved(&mut self, moved: impl Fn(&String) -> bool) -> bool {
        let dirty: Vec<(Path, String)> = self
            .pictured
            .borrow()
            .iter()
            .filter(|(_, (src, _))| moved(src))
            .map(|(k, _)| k.clone())
            .collect();
        for (surface, id) in &dirty {
            self.touch(surface, &[id]);
        }
        !dirty.is_empty()
    }

    pub(crate) fn pictures_drawn(&self, into: &mut crate::pictures::Drawn) {
        for (src, w) in self.pictured.borrow().values() {
            crate::pictures::draw(into, src, *w);
        }
    }

    fn touch(&mut self, surface: &Path, ids: &[&str]) {
        if let Some(tree) = self.trees.get_mut(surface) {
            for id in ids {
                tree.touch(id);
            }
        }
    }

    fn held_ids(run: Option<&Run>, tree: Option<&Tree>) -> Vec<String> {
        match run {
            Some(Run::Busy(_, Held::Moved { dragged, .. })) => {
                let parent = tree.and_then(|t| t.parent(dragged)).unwrap_or(ROOT);
                vec![dragged.clone(), parent.to_owned()]
            }
            _ => Vec::new(),
        }
    }

    fn set_run(&mut self, surface: &Path, id: &str, run: Option<Run>) {
        let key = (surface.clone(), id.to_owned());
        let before = self.runs.get(&key).cloned();
        let mut ids = Surfaces::held_ids(before.as_ref(), self.trees.get(surface));
        ids.extend(Surfaces::held_ids(run.as_ref(), self.trees.get(surface)));
        ids.push(id.to_owned());
        match run {
            Some(run) => self.runs.insert(key, run),
            None => self.runs.remove(&key),
        };
        let ids: Vec<&str> = ids.iter().map(String::as_str).collect();
        self.touch(surface, &ids);
    }

    /// Marks the node busy with what the person did, and names the run that `finish` ends.
    fn start(&mut self, surface: &Path, id: &str, held: Held) -> u64 {
        self.started += 1;
        self.set_run(surface, id, Some(Run::Busy(self.started, held)));
        self.started
    }

    /// Ends `run`, and says whether the node still waited for it: a node taken away, or another
    /// that took its id, does not.
    fn finish(&mut self, surface: &Path, id: &str, run: u64, refused: Option<String>) -> bool {
        let key = (surface.clone(), id.to_owned());
        let held = match self.runs.get(&key) {
            Some(Run::Busy(busy, held)) if *busy == run => held.clone(),
            _ => return false,
        };
        if let (None, Held::Picked(picked)) = (&refused, held) {
            self.choices.insert(key, picked);
        }
        self.set_run(surface, id, refused.map(Run::Refused));
        true
    }

    /// What the choice `id` shows: the pick its action runs for, else the person's last pick that
    /// stands, else the program's `value`.
    fn picked(&self, surface: &Path, id: &str, value: Option<&str>) -> Vec<String> {
        let key = (surface.clone(), id.to_owned());
        match (self.runs.get(&key), self.choices.get(&key)) {
            (Some(Run::Busy(_, Held::Picked(picked))), _) | (_, Some(picked)) => picked.clone(),
            _ => value.map(str::to_owned).into_iter().collect(),
        }
    }

    /// Whether the node `target` takes a drop of `dragged`: not onto itself or a node under it,
    /// and not while another drop of it waits for its outcome.
    fn takes_drop(&self, surface: &Path, target: &str, dragged: &str) -> bool {
        let moving = self.runs.iter().any(|((at, _), run)| {
            at == surface
                && matches!(run, Run::Busy(_, Held::Moved { dragged: held, .. }) if held == dragged)
        });
        !moving && (self.trees.get(surface)).is_some_and(|tree| !tree.holds(dragged, target))
    }

    fn busy(&self, surface: &Path, id: &str) -> bool {
        matches!(
            self.runs.get(&(surface.clone(), id.to_owned())),
            Some(Run::Busy(..))
        )
    }

    /// Moves the drawing of each field whose text the person changed since it was last drawn.
    fn note_typed(&mut self, surface: &Path, prefix: &str, typed: &BTreeMap<String, Field>) {
        let now: HashMap<String, u64> = typed
            .range(prefix.to_owned()..)
            .take_while(|(key, _)| key.starts_with(prefix))
            .map(|(key, field)| {
                let mut h = DefaultHasher::new();
                field.hash(&mut h);
                (key[prefix.len()..].to_owned(), h.finish())
            })
            .collect();
        let mut moved: Vec<String> = now
            .iter()
            .filter(|(id, hash)| self.typed.get(&(surface.clone(), (*id).clone())) != Some(*hash))
            .map(|(id, _)| id.clone())
            .collect();
        self.typed.retain(|(at, id), _| {
            if at != surface || now.contains_key(id) {
                return true;
            }
            moved.push(id.clone());
            false
        });
        for (id, hash) in now {
            self.typed.insert((surface.clone(), id), hash);
        }
        let ids: Vec<&str> = moved.iter().map(String::as_str).collect();
        self.touch(surface, &ids);
    }
}

/// What drawing one surface in one tile holds past the frame: a list's rows are built later,
/// when layout knows which of them are in view.
struct Place<S> {
    screen: Rc<Screen>,
    doors: SharedDoors,
    fields: Option<FieldsOf<S>>,
    surface: Path,
    from: String,
    tile: String,
    carried: Arc<str>,
    look: Look,
    t: Tokens,
}

impl<S: 'static> Place<S> {
    fn walk<R>(self: &Rc<Self>, draw: impl FnOnce(&Walk<'_, S>) -> R) -> Option<R> {
        let store = self.screen.store();
        let surfaces = self.screen.surfaces();
        let tree = surfaces.trees.get(&self.surface)?;
        Some(draw(&Walk {
            place: self,
            store: &store,
            surfaces: &surfaces,
            tree,
        }))
    }

    fn key(&self, id: &str) -> String {
        format!("{}/{}/{id}", self.tile, self.from)
    }
}

struct Walk<'a, S> {
    place: &'a Rc<Place<S>>,
    store: &'a Store,
    surfaces: &'a Surfaces,
    tree: &'a Tree,
}

impl<S: 'static> Walk<'_, S> {
    fn node(&self, id: &str, depth: usize) -> El {
        if depth > MAX_DEPTH {
            return rune::el();
        }
        let drawn = drawn(self.tree.version(id), self.place.look, depth);
        rune::memo::memo_with_hash(self.place.key(id), drawn, || self.build(id, depth))
    }

    /// The children of the list `id` as rows built only near the view.
    fn list(&self, id: &str, depth: usize, props: &Props, drop: Option<On<S>>) -> El {
        let ids: Rc<[String]> = self.children(id).into();
        let (keys, rows, place) = (ids.clone(), ids.clone(), self.place.clone());
        let keyed = self.place.clone();
        let row_depth = depth + 1;
        Stack::spaced(kinds::apart(props))
            .key(format!("{}/rows", self.place.key(id)))
            .growth(GrowthSpec::default())
            .virtual_rows(
                ids.len(),
                ROW,
                move |_: &S, i| Cow::Owned(keyed.key(&keys[i])),
                move |_: &S, i| {
                    place
                        .walk(|walk| {
                            let row = walk.node(&rows[i], row_depth);
                            match &drop {
                                Some(on) => kinds::drop_child(
                                    row,
                                    rows[i].clone(),
                                    rows.get(i + 1).cloned(),
                                    &place.carried,
                                    on,
                                ),
                                None => row,
                            }
                        })
                        .unwrap_or_else(rune::el)
                },
            )
            .virtual_rows_version(self.tree.version(id))
            .virtual_overscan(OVERSCAN.0, OVERSCAN.1)
    }

    fn run(&self, id: &str) -> Option<&Run> {
        if self.surfaces.runs.is_empty() {
            return None;
        }
        self.surfaces
            .runs
            .get(&(self.place.surface.clone(), id.to_owned()))
    }

    /// The children of `id` as the person left them: a card dropped elsewhere is drawn where it
    /// was dropped until its action's outcome.
    fn children(&self, id: &str) -> Vec<String> {
        let mut ids: Vec<String> = self.tree.children(id).map(str::to_owned).collect();
        if self.surfaces.runs.is_empty() {
            return ids;
        }
        for ((surface, target), run) in &self.surfaces.runs {
            let Run::Busy(_, Held::Moved { dragged, before }) = run else {
                continue;
            };
            if *surface != self.place.surface {
                continue;
            }
            ids.retain(|child| child != dragged);
            if target == id && !self.tree.holds(dragged, id) {
                let at = before
                    .as_ref()
                    .and_then(|b| ids.iter().position(|c| c == b))
                    .unwrap_or(ids.len());
                ids.insert(at, dragged.clone());
            }
        }
        ids
    }

    fn build(&self, id: &str, depth: usize) -> El {
        let Some(Data::Map(node)) = self.store.get_child(&self.tree.nodes, id) else {
            return rune::el();
        };
        let kind = node.get("k").and_then(Data::as_str).unwrap_or_default();
        let mut props = match node.get("p") {
            Some(Data::Map(props)) => Some(props.clone()),
            _ => None,
        };
        let run = self.run(id);
        if let Some(Run::Busy(_, Held::Checked(checked))) = run {
            props
                .get_or_insert_default()
                .insert("checked".to_owned(), Data::Bool(*checked));
        } else if kind == "check"
            && let Some(&local_checked) = self
                .surfaces
                .checks
                .get(&(self.place.surface.clone(), id.to_owned()))
        {
            props
                .get_or_insert_default()
                .insert("checked".to_owned(), Data::Bool(local_checked));
        }
        let actions = match props.as_ref().and_then(|p| p.get("actions")) {
            Some(Data::Map(actions)) => actions.clone(),
            _ => BTreeMap::new(),
        };
        let text = |name: &str| {
            props
                .as_ref()
                .and_then(|p| p.get(name))
                .and_then(Data::as_str)
                .map(str::to_owned)
        };
        let drop = text("drop").map(|action| self.action(id, &action, "drop", false));
        let list = kind == "col"
            && props
                .as_ref()
                .is_some_and(|p| matches!(p.get("list"), Some(Data::Bool(true))));
        let holds_field =
            kind == "row" && self.children(id).iter().any(|child| self.is_field(child));
        let children = if list {
            vec![self.list(id, depth, &Props::Data(props.as_ref()), drop.clone())]
        } else {
            let children: Vec<(String, El)> = self
                .children(id)
                .into_iter()
                .map(|child| {
                    let el = self.node(&child, depth + 1);
                    (child, el)
                })
                .collect();
            let fields: Vec<bool> = (children.iter())
                .map(|(child, _)| holds_field && self.is_field(child))
                .collect();
            let children = match &drop {
                Some(on) => kinds::drop_children(children, &self.place.carried, on),
                None => children.into_iter().map(|(_, el)| el).collect(),
            };
            let children = children.into_iter().zip(fields);
            children
                .map(|(child, is_field)| match is_field {
                    true => child.grow(1.0).flex_basis(0.0).min_w(NUMBER_WIDTH),
                    false => child,
                })
                .collect()
        };
        let clears = props
            .as_ref()
            .is_some_and(|p| matches!(p.get("clears"), Some(Data::Bool(true))));
        let is_answers_field = kind == "field" && self.place.surface == body::path();
        let enclosing_form = (kind == "button")
            .then(|| self.enclosing_form(id))
            .flatten();
        let on = |event: &str| -> Option<On<S>> {
            if kind == "check" && event == "change" && !actions.contains_key("change") {
                return Some(self.local_check(id));
            }
            if kind == "form" && event == "submit" {
                let action = actions
                    .get("submit")
                    .and_then(Data::as_str)
                    .unwrap_or("submit");
                return Some(self.form_action(id, id, action, "submit"));
            }
            if is_answers_field && event == "submit" {
                return Some(self.answer());
            }
            let action = actions.get(event)?.as_str()?;
            if kind == "field" && event == "submit" {
                return Some(self.field_action(id, action, clears));
            }
            if kind == "button"
                && event == "press"
                && let Some(form_id) = &enclosing_form
            {
                return Some(self.form_action(id, form_id, action, event));
            }
            Some(self.action(id, action, event, clears && event == "submit"))
        };
        let key = self.place.key(id);
        let field = (kind == "field").then(|| {
            let name = ["label", "placeholder"].into_iter().find_map(text);
            self.field(id, text("value").unwrap_or_default(), name)
        });
        let mut node_key_handler: Option<KeyHandler> = None;
        let choice = (kind == "choice").then(|| {
            let options = Props::Data(props.as_ref()).list("options");
            let multiple = props
                .as_ref()
                .is_some_and(|p| matches!(p.get("multiple"), Some(Data::Bool(true))));
            let initial = text("value");
            let change_action = actions
                .get("change")
                .and_then(Data::as_str)
                .map(str::to_owned);
            let (parts, handler) = self.choice(id, options, multiple, initial, change_action);
            node_key_handler = Some(handler);
            parts
        });
        let steps = (kind == "steps").then(|| {
            let submit_action = actions
                .get("submit")
                .and_then(Data::as_str)
                .unwrap_or("submit")
                .to_owned();
            let (parts, handler) = self.steps(id, submit_action);
            node_key_handler = Some(handler);
            parts
        });
        let media = (kind == "media")
            .then(|| text("src").unwrap_or_default())
            .and_then(|src| {
                let shown = kinds::media_shown(&self.place.screen, &src)?;
                self.surfaces
                    .note_picture(&self.place.surface, id, &src, kinds::MEDIA_WIDTH);
                Some(shown)
            });
        let built = kinds::build::<S>(
            kind,
            Node {
                key,
                props: Props::Data(props.as_ref()),
                children,
                t: self.place.t,
                on: &on,
                busy: matches!(run, Some(Run::Busy(..))),
                held: self.place.look.3,
                said: match run {
                    Some(Run::Refused(reason)) => Some(reason.clone()),
                    _ => None,
                },
                field,
                choice,
                steps,
                media,
                doors: &self.place.doors,
            },
        );
        let el = match built {
            Ok(el) if holds_field => in_words(el, &self.place.doors).flex_wrap(),
            Ok(el) if keeps_its_words(kind) => el,
            Ok(el) => in_words(el, &self.place.doors),
            Err(error) => words(error, Type::Small, self.place.t.error),
        };
        let bound_key_handler = self.keys_handler(id, props.as_ref());
        let el = match &bound_key_handler {
            Some(handler) => {
                let handler = handler.clone();
                let screen = Rc::downgrade(&self.place.screen);
                kinds::keyed(
                    el,
                    Rc::new(move |_: &mut S, k: &rune::KeyEvent, _: &mut Tx| {
                        screen.upgrade().is_some_and(|screen| handler(&screen, k))
                    }),
                )
            }
            None => el,
        };
        let combined_handler: Option<KeyHandler> = match (node_key_handler, bound_key_handler) {
            (Some(inner), Some(outer)) => Some(Rc::new(move |screen, k| {
                inner(screen, k) || outer(screen, k)
            })),
            (Some(h), None) | (None, Some(h)) => Some(h),
            (None, None) => None,
        };
        let combined_handler = combined_handler.filter(|_| !self.place.look.3);
        self.surfaces
            .set_key_handler(&self.place.surface, id, combined_handler);
        let mut el = el;
        each_acting(&mut el, &|words| {
            if let Some((source, props)) = self.dragged_with(id) {
                let text = std::mem::replace(words, rune::el());
                *words = self.draggable(text, source, props);
            }
        });
        let el = match &props {
            Some(props) => self.draggable(el, id, props),
            None => el,
        };
        match &drop {
            Some(on) => kinds::drop_at_end(el, &self.place.carried, on),
            None => el,
        }
    }

    fn is_field(&self, id: &str) -> bool {
        let node = self.store.get_child(&self.tree.nodes, id);
        matches!(node, Some(Data::Map(node)) if node.get("k").and_then(Data::as_str) == Some("field"))
    }

    /// The field `id`: the program's `value` while the person is not in the field and has not
    /// typed in it, else their text (D17). A new value reaches the field as `attn.setText` does.
    fn field(&self, id: &str, value: String, name: Option<String>) -> FieldParts<S> {
        let key = format!("{}/{id}", self.place.from);
        let held = (self.place.doors.borrow().fields.get(&key).cloned()).unwrap_or_default();
        let shown = if held.typed == 0 && !held.focused() && held.text() != value {
            let mut doors = self.place.doors.borrow_mut();
            let mut chosen = rune::TextEdit::new(value.clone());
            chosen.anchor = 0;
            doors.texts.push((key.clone(), chosen));
            let field = doors.fields.entry(key.clone()).or_default();
            field.put(rune::TextEdit::new(value));
            field.long_edit()
        } else {
            held.long_edit()
        };
        let refused = (self.surfaces.refused)
            .get(&(self.place.surface.clone(), id.to_owned()))
            .filter(|refused| refused.typed == held.typed)
            .map(|refused| refused.why.clone());
        let in_dialog = self.place.surface == body::path();
        let title = || in_dialog.then(|| self.place.doors.borrow().titled())?;
        let (tile, fields) = (self.place.tile.to_owned(), self.place.fields);
        let doors = self.place.doors.clone();
        let edit = fields.map(|fields| -> Edit<S> {
            let (tile, key) = (tile.clone(), key.clone());
            Rc::new(move |s: &mut S| fields(s).long_edit(&tile, &key))
        });
        let changed = fields.map(|fields| -> Hook<S> {
            let (tile, key) = (tile.clone(), key.clone());
            Rc::new(move |s: &mut S| {
                let field = fields(s).field(&tile, &key);
                field.typed += 1;
                let field = field.clone();
                doors.borrow_mut().fields.insert(key.clone(), field);
            })
        });
        let left = fields
            .map(|fields| -> Hook<S> { Rc::new(move |s: &mut S| fields(s).blur(&tile, &key)) });
        FieldParts {
            name: name.or_else(title).unwrap_or_else(|| self.place.key(id)),
            refused,
            takes_typing: !self.place.look.3,
            in_dialog,
            shown,
            edit,
            changed,
            left,
        }
    }

    /// What the event `event` of node `id` runs: the program's action `action`, sent with the
    /// node's id and the event's fields, once, until its outcome.
    fn action(&self, id: &str, action: &str, event: &str, clears: bool) -> On<S> {
        let screen = Rc::downgrade(&self.place.screen);
        let doors = self.place.doors.clone();
        let surface = self.place.surface.clone();
        let from = self.place.from.to_owned();
        let tile = self.place.tile.to_owned();
        let keyed = (event == "key").then(|| self.place.key(id));
        let (id, action, event) = (id.to_owned(), action.to_owned(), event.to_owned());
        Rc::new(
            move |_: &mut S, tx: &mut Tx, fields: Vec<(&'static str, Data)>| {
                let Some(screen) = screen.upgrade() else {
                    return;
                };
                let _tag = input_tag::of(tx);
                dispatch_action(
                    &screen,
                    &doors,
                    &surface,
                    &from,
                    &tile,
                    &id,
                    &action,
                    &event,
                    clears,
                    keyed.clone(),
                    fields,
                );
            },
        )
    }

    /// The person's Return in a field of a dialog's body, which answers yes.
    fn answer(&self) -> On<S> {
        let doors = self.place.doors.clone();
        Rc::new(move |_: &mut S, tx: &mut Tx, _| {
            let _tag = input_tag::of(tx);
            doors.borrow_mut().answer_yes();
        })
    }

    /// What the submit of the field `id` runs: the program's action, once the text fits.
    fn field_action(&self, id: &str, action: &str, clears: bool) -> On<S> {
        let run = self.action(id, action, "submit", clears);
        let screen = Rc::downgrade(&self.place.screen);
        let doors = self.place.doors.clone();
        let (surface, from) = (self.place.surface.clone(), self.place.from.clone());
        let id = id.to_owned();
        Rc::new(move |s: &mut S, tx: &mut Tx, mut fields| {
            let Some(screen) = screen.upgrade() else {
                return;
            };
            let mut gathered = gather(&screen, &doors.borrow().fields, &surface, &from, &id);
            if refuses(&screen, &doors, &surface, &from, &gathered) {
                crate::host::flush_doors_focus(&doors, &screen, tx);
                return;
            }
            if is_typed(&screen, &surface, &id)
                && let Some(value) = gathered.values.remove(&id)
            {
                fields.push(("value", value));
            }
            run(s, tx, fields);
        })
    }

    /// `el`, which drags the node `id` as its `props` say, or the file they name.
    fn draggable(&self, el: El, id: &str, props: &BTreeMap<String, Data>) -> El {
        match (props.get("drag"), props.get("file").and_then(Data::as_str)) {
            (Some(Data::Bool(true)), _) => kinds::carry(el, &self.place.carried, id),
            (_, Some(path)) => crate::files::dragged_out::<S>(el, &self.place.screen, None, path),
            _ => el,
        }
    }

    /// What a drag from inside the node `id` takes along: that node or the nearest one that holds
    /// it, and its props.
    fn dragged_with<'t>(&'t self, id: &'t str) -> Option<(&'t str, &'t BTreeMap<String, Data>)> {
        let mut at = Some(id).filter(|id| *id != ROOT);
        for _ in 0..=self.tree.at.len() {
            let held = at?;
            if let Some(Data::Map(node)) = self.store.get_child(&self.tree.nodes, held)
                && let Some(Data::Map(props)) = node.get("p")
                && (props.get("drag") == Some(&Data::Bool(true)) || props.contains_key("file"))
            {
                return Some((held, props));
            }
            at = self.tree.parent(held).filter(|parent| *parent != ROOT);
        }
        None
    }

    fn enclosing_form(&self, id: &str) -> Option<String> {
        let mut at = self.tree.parent(id);
        let mut path = self.tree.nodes.clone();
        path.push(String::new());
        let last = path.len() - 1;
        for _ in 0..=self.tree.at.len() {
            let Some(parent) = at else { break };
            if parent == ROOT {
                break;
            }
            path[last].clear();
            path[last].push_str(parent);
            if let Some(Data::Map(node)) = self.store.get(&path)
                && node.get("k").and_then(Data::as_str) == Some("form")
            {
                return Some(parent.to_owned());
            }
            at = self.tree.parent(parent);
        }
        None
    }

    fn local_check(&self, id: &str) -> On<S> {
        let screen = Rc::downgrade(&self.place.screen);
        let surface = self.place.surface.clone();
        let id = id.to_owned();
        Rc::new(
            move |_: &mut S, _: &mut Tx, fields: Vec<(&'static str, Data)>| {
                let Some(screen) = screen.upgrade() else {
                    return;
                };
                let checked = fields
                    .iter()
                    .find(|(n, _)| *n == "checked")
                    .is_some_and(|(_, v)| matches!(v, Data::Bool(true)));
                {
                    let mut surfaces = screen.surfaces_mut();
                    surfaces
                        .checks
                        .insert((surface.clone(), id.clone()), checked);
                    surfaces.touch(&surface, &[&id]);
                }
                screen.surface_moved();
            },
        )
    }

    fn form_action(&self, node_id: &str, form_id: &str, action: &str, event: &str) -> On<S> {
        let screen = Rc::downgrade(&self.place.screen);
        let doors = self.place.doors.clone();
        let surface = self.place.surface.clone();
        let from = self.place.from.to_owned();
        let tile = self.place.tile.to_owned();
        let (node_id, form_id, action, event) = (
            node_id.to_owned(),
            form_id.to_owned(),
            action.to_owned(),
            event.to_owned(),
        );
        Rc::new(
            move |_: &mut S, tx: &mut Tx, mut fields: Vec<(&'static str, Data)>| {
                let Some(screen) = screen.upgrade() else {
                    return;
                };
                let _tag = input_tag::of(tx);
                let gathered = gather(&screen, &doors.borrow().fields, &surface, &from, &form_id);
                if refuses(&screen, &doors, &surface, &from, &gathered) {
                    crate::host::flush_doors_focus(&doors, &screen, tx);
                    return;
                }
                fields.push(("values", Data::Map(gathered.values)));
                dispatch_action(
                    &screen, &doors, &surface, &from, &tile, &node_id, &action, &event, false,
                    None, fields,
                );
            },
        )
    }

    fn keys_handler(&self, id: &str, props: Option<&BTreeMap<String, Data>>) -> Option<KeyHandler> {
        let Data::Map(keys) = props?.get("keys")? else {
            return None;
        };
        let entries: Vec<(String, String)> = keys
            .iter()
            .filter_map(|(key, action)| Some((key.clone(), action.as_str()?.to_owned())))
            .collect();
        if entries.is_empty() {
            return None;
        }
        let doors = self.place.doors.clone();
        let surface = self.place.surface.clone();
        let from = self.place.from.clone();
        let tile = self.place.tile.clone();
        let keyed = self.place.key(id);
        let id = id.to_owned();
        Some(Rc::new(move |screen: &Rc<Screen>, k: &rune::KeyEvent| {
            let Some(name) = crate::nodes::key_name(k) else {
                return false;
            };
            match entries
                .iter()
                .find(|(key, _)| key.eq_ignore_ascii_case(&name))
            {
                Some((key, action)) => {
                    dispatch_action(
                        screen,
                        &doors,
                        &surface,
                        &from,
                        &tile,
                        &id,
                        action,
                        "key",
                        false,
                        Some(keyed.clone()),
                        vec![("key", Data::from(key.clone()))],
                    );
                    true
                }
                None => false,
            }
        }))
    }

    fn choice(
        &self,
        id: &str,
        options: Vec<String>,
        multiple: bool,
        initial: Option<String>,
        change_action: Option<String>,
    ) -> (ChoiceParts<S>, KeyHandler) {
        let picked = self
            .surfaces
            .picked(&self.place.surface, id, initial.as_deref());
        let doors = self.place.doors.clone();
        let surface = self.place.surface.clone();
        let from = self.place.from.clone();
        let tile = self.place.tile.clone();
        let id = id.to_owned();
        let apply_pick = Rc::new({
            let surface = surface.clone();
            let id = id.clone();
            move |screen: &Rc<Screen>, opt: String| {
                let picked = screen.surfaces().picked(&surface, &id, initial.as_deref());
                let next = choice::after(picked, opt, multiple);
                if let Some(action) = &change_action {
                    dispatch_action(
                        screen,
                        &doors,
                        &surface,
                        &from,
                        &tile,
                        &id,
                        action,
                        "change",
                        false,
                        None,
                        choice::change(next, multiple),
                    );
                    return;
                }
                {
                    let mut surfaces = screen.surfaces_mut();
                    surfaces.choices.insert((surface.clone(), id.clone()), next);
                    surfaces.touch(&surface, &[&id]);
                }
                screen.surface_moved();
            }
        });
        let on_pick: Pick<S> = {
            let apply_pick = apply_pick.clone();
            let screen = Rc::downgrade(&self.place.screen);
            Rc::new(move |_: &mut S, tx: &mut Tx, opt: String| {
                if let Some(screen) = screen.upgrade() {
                    let _tag = input_tag::of(tx);
                    apply_pick(&screen, opt);
                }
            })
        };
        let key_action: KeyHandler = Rc::new(move |screen: &Rc<Screen>, k: &rune::KeyEvent| {
            if screen.surfaces().busy(&surface, &id) {
                return false;
            }
            let Some(opt) = choice::by_digit(&options, k) else {
                return false;
            };
            apply_pick(screen, opt);
            true
        });
        let on_key: KeyAction<S> = {
            let key_action = key_action.clone();
            let screen = Rc::downgrade(&self.place.screen);
            let doors = self.place.doors.clone();
            Rc::new(move |_: &mut S, k: &rune::KeyEvent, tx: &mut Tx| {
                let Some(screen) = screen.upgrade() else {
                    return false;
                };
                let handled = key_action(&screen, k);
                if handled {
                    crate::host::flush_doors_focus(&doors, &screen, tx);
                }
                handled
            })
        };
        (
            ChoiceParts {
                picked,
                on_pick,
                on_key,
            },
            key_action,
        )
    }

    fn steps(&self, id: &str, submit_action: String) -> (StepsParts<S>, KeyHandler) {
        let child_ids = self.children(id);
        let labels: Vec<String> = child_ids
            .iter()
            .map(|cid| {
                let mut path = self.tree.nodes.clone();
                path.push(cid.clone());
                self.store
                    .get(&path)
                    .and_then(|d| match d {
                        Data::Map(m) => m.get("p"),
                        _ => None,
                    })
                    .and_then(|p| match p {
                        Data::Map(m) => m
                            .get("head")
                            .or_else(|| m.get("label"))
                            .or_else(|| m.get("text")),
                        _ => None,
                    })
                    .and_then(Data::as_str)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                    .unwrap_or_else(|| cid.clone())
            })
            .collect();
        let progress = (self.surfaces).progress(&self.place.surface, id, &child_ids);

        let make_submit = {
            let doors = self.place.doors.clone();
            let surface = self.place.surface.clone();
            let from = self.place.from.to_owned();
            let tile = self.place.tile.to_owned();
            let id = id.to_owned();
            let submit_action = submit_action.clone();
            let child_ids = child_ids.clone();
            Rc::new(move |screen: &Rc<Screen>| {
                let progress = screen.surfaces().progress(&surface, &id, &child_ids);
                let under = |id: &str| gather(screen, &doors.borrow().fields, &surface, &from, id);
                let wrong = child_ids.iter().enumerate().find_map(|(at, item)| {
                    let gathered = under(item);
                    let asks = progress.verdict(item) != Some(steps::Verdict::Skipped)
                        && !gathered.misfits.is_empty();
                    asks.then_some((at, gathered))
                });
                if let Some((at, gathered)) = wrong {
                    step_move(screen, &surface, &id, &child_ids, Move::To(at));
                    refuses(screen, &doors, &surface, &from, &gathered);
                    return;
                }
                let items = progress.answers(&child_ids, |id| Data::Map(under(id).values));
                let values = Data::Map(under(&id).values);
                dispatch_action(
                    screen,
                    &doors,
                    &surface,
                    &from,
                    &tile,
                    &id,
                    &submit_action,
                    "submit",
                    false,
                    None,
                    vec![("items", items), ("values", values)],
                );
            })
        };

        let on_move: Step<S> = {
            let screen = Rc::downgrade(&self.place.screen);
            let surface = self.place.surface.clone();
            let id = id.to_owned();
            let child_ids = child_ids.clone();
            Rc::new(move |_: &mut S, _: &mut Tx, to| {
                if let Some(screen) = screen.upgrade() {
                    step_move(&screen, &surface, &id, &child_ids, to);
                }
            })
        };
        let on_submit: On<S> = {
            let submit = make_submit.clone();
            let screen = Rc::downgrade(&self.place.screen);
            let doors = self.place.doors.clone();
            Rc::new(move |_: &mut S, tx: &mut Tx, _| {
                if let Some(screen) = screen.upgrade() {
                    let _tag = input_tag::of(tx);
                    submit(&screen);
                    crate::host::flush_doors_focus(&doors, &screen, tx);
                }
            })
        };
        let key_action: KeyHandler = {
            let doors = self.place.doors.clone();
            let surface = self.place.surface.clone();
            let tile = self.place.tile.clone();
            let from = self.place.from.clone();
            let id = id.to_owned();
            let child_ids = child_ids.clone();
            let submit = make_submit;
            Rc::new(move |screen: &Rc<Screen>, k: &rune::KeyEvent| -> bool {
                handle_steps_key(
                    screen, &doors, &surface, &tile, &from, &id, &child_ids, k, &*submit,
                )
            })
        };
        let on_key: KeyAction<S> = {
            let key_action = key_action.clone();
            let screen = Rc::downgrade(&self.place.screen);
            let doors = self.place.doors.clone();
            Rc::new(move |_: &mut S, k: &rune::KeyEvent, tx: &mut Tx| {
                let Some(screen) = screen.upgrade() else {
                    return false;
                };
                let handled = key_action(&screen, k);
                if handled {
                    crate::host::flush_doors_focus(&doors, &screen, tx);
                }
                handled
            })
        };
        (
            StepsParts {
                index: progress.index(&child_ids),
                labels,
                verdicts: (child_ids.iter().map(|id| progress.verdict(id))).collect(),
                on_move,
                on_submit,
                on_key,
            },
            key_action,
        )
    }
}

fn step_move(screen: &Rc<Screen>, surface: &Path, id: &str, items: &[String], to: Move) {
    {
        let mut surfaces = screen.surfaces_mut();
        (surfaces.steps.get_mut())
            .entry((surface.clone(), id.to_owned()))
            .or_default()
            .go(to, items);
        surfaces.touch(surface, &[id]);
    }
    screen.surface_moved();
}

fn handle_steps_key(
    screen: &Rc<Screen>,
    doors: &SharedDoors,
    surface: &Path,
    tile: &str,
    from: &str,
    id: &str,
    child_ids: &[String],
    k: &rune::KeyEvent,
    submit: &dyn Fn(&Rc<Screen>),
) -> bool {
    let at = screen
        .surfaces()
        .progress(surface, id, child_ids)
        .index(child_ids);
    let Some(act) = steps::act(k, at >= child_ids.len()) else {
        return false;
    };
    let first = |kind: &str| {
        let (store, surfaces) = (screen.store(), screen.surfaces());
        first_kind_under(&store, &surfaces, surface, child_ids.get(at)?, kind)
    };
    match act {
        Act::Go(to) => step_move(screen, surface, id, child_ids, to),
        Act::Submit => submit(screen),
        Act::Edit => {
            let Some(field) = first("field") else {
                return false;
            };
            let field = format!("{tile}/{from}/{field}");
            (doors.borrow_mut()).ask_keyboard(field, false, input_tag::current().is_some());
            screen.surface_moved();
        }
        Act::Pick => {
            let picks = first("choice").and_then(|choice| {
                let surfaces = screen.surfaces();
                let handlers = surfaces.key_handlers.borrow();
                handlers.get(&(surface.clone(), choice)).cloned()
            });
            if !picks.is_some_and(|picks| picks(screen, k)) {
                return false;
            }
            screen.surfaces_mut().touch(surface, &[id]);
            screen.surface_moved();
        }
    }
    true
}

fn collect_active_key_handlers(
    store: &Store,
    surfaces: &Surfaces,
    surface: &Path,
    node_id: &str,
    out: &mut Vec<KeyHandler>,
) {
    let Some(tree) = surfaces.trees.get(surface) else {
        return;
    };
    if node_id != ROOT
        && let Some(handler) = surfaces
            .key_handlers
            .borrow()
            .get(&(surface.clone(), node_id.to_owned()))
    {
        out.push(handler.clone());
    }
    let is_steps = node_id != ROOT
        && {
            let mut path = tree.nodes.clone();
            path.push(node_id.to_owned());
            matches!(store.get(&path), Some(Data::Map(node)) if node.get("k").and_then(Data::as_str) == Some("steps"))
        };
    if is_steps {
        let items: Vec<String> = tree.children(node_id).map(str::to_owned).collect();
        let at = surfaces.progress(surface, node_id, &items).index(&items);
        if let Some(active_child) = items.get(at) {
            collect_active_key_handlers(store, surfaces, surface, active_child, out);
        }
        return;
    }
    for child in tree.children(node_id) {
        collect_active_key_handlers(store, surfaces, surface, child, out);
    }
}

/// Sends a synthetic key event (from `attn surface press`) into the surface drawn on `screen`,
/// invoking the same keyboard handlers registered when the surface's nodes were built.
pub(crate) fn press_key(screen: &Rc<Screen>, _doors: &SharedDoors, ev: &rune::KeyEvent) -> bool {
    let handlers: Vec<KeyHandler> = {
        let store = screen.store();
        let surfaces = screen.surfaces();
        let mut out = Vec::new();
        for surface in surfaces.trees.keys() {
            collect_active_key_handlers(&store, &surfaces, surface, ROOT, &mut out);
        }
        out
    };
    handlers.into_iter().any(|handler| handler(screen, ev))
}

fn dispatch_action(
    screen: &Rc<Screen>,
    doors: &SharedDoors,
    surface: &Path,
    from: &str,
    tile: &str,
    id: &str,
    action: &str,
    event: &str,
    clears: bool,
    keyed: Option<String>,
    fields: Vec<(&'static str, Data)>,
) {
    if screen.surfaces().busy(surface, id) {
        return;
    }
    let dragged = field_text(&fields, "dragged");
    if let Some(dragged) = &dragged
        && !screen.surfaces().takes_drop(surface, id, dragged)
    {
        return;
    }
    let submitted = (event == "submit")
        .then(|| {
            let doors = doors.borrow();
            let field = doors.fields.get(&format!("{from}/{id}"))?;
            Some(Submitted {
                name: tile.to_owned(),
                key: format!("{from}/{id}"),
                typed: field.typed,
                clears,
            })
        })
        .flatten();
    let held = match event {
        "change" => fields
            .iter()
            .find_map(|(name, value)| match (*name, value) {
                ("checked", checked) => Some(Held::Checked(matches!(checked, Data::Bool(true)))),
                ("value", Data::String(picked)) => Some(Held::Picked(vec![picked.clone()])),
                ("values", Data::List(picked)) => Some(Held::Picked(
                    (picked.iter())
                        .filter_map(Data::as_str)
                        .map(str::to_owned)
                        .collect(),
                )),
                _ => None,
            })
            .unwrap_or(Held::Nothing),
        "drop" => Held::Moved {
            dragged: dragged.unwrap_or_default(),
            before: field_text(&fields, "before"),
        },
        _ => Held::Nothing,
    };
    let owner = surface.first().map(String::as_str).unwrap_or_default();
    let data = surface.get(1).map(String::as_str).unwrap_or_default();
    let mut args = BTreeMap::from([
        ("surface".to_owned(), Data::from(data)),
        ("id".to_owned(), Data::from(id)),
    ]);
    args.extend(
        fields
            .into_iter()
            .map(|(name, value)| (name.to_owned(), value)),
    );
    let run = screen.surfaces_mut().start(surface, id, held);
    screen.surface_moved();
    let (screen, doors_done, surface, id) = (
        Rc::downgrade(screen),
        doors.clone(),
        surface.clone(),
        id.to_owned(),
    );
    let agent = input_tag::current();
    let agents = agent.is_some();
    let done = Done::Surface(Box::new(move |outcome: &str, reason: Option<String>| {
        let Some(screen) = screen.upgrade() else {
            return;
        };
        let refused = (outcome != "ok").then(|| reason.unwrap_or_else(|| outcome.to_owned()));
        if !(screen.surfaces_mut()).finish(&surface, &id, run, refused) {
            return;
        }
        if outcome == "ok" {
            let mut doors = doors_done.borrow_mut();
            doors.settled.extend(submitted);
            if let Some(keyed) = keyed {
                doors.ask_keyboard(keyed, true, agents);
            }
        }
        screen.surface_moved();
    }));
    doors.borrow_mut().calls.push(Call {
        owner: Some(owner.to_owned()),
        command: action.to_owned(),
        args: Data::Map(args),
        write: None,
        agent,
        pressed: false,
        done,
    });
}

fn first_kind_under(
    store: &Store,
    surfaces: &Surfaces,
    surface: &Path,
    root_id: &str,
    want: &str,
) -> Option<String> {
    let tree = surfaces.trees.get(surface)?;
    let mut stack = vec![root_id.to_owned()];
    while let Some(id) = stack.pop() {
        let mut path = tree.nodes.clone();
        path.push(id.clone());
        if let Some(Data::Map(node)) = store.get(&path)
            && node.get("k").and_then(Data::as_str) == Some(want)
        {
            return Some(id);
        }
        let kids: Vec<String> = tree.children(&id).map(str::to_owned).collect();
        for cid in kids.into_iter().rev() {
            stack.push(cid);
        }
    }
    None
}

/// What stands under the node `root` as the person left it, each field's text read as its type.
fn gather(
    screen: &Screen,
    typed: &BTreeMap<String, Field>,
    surface: &Path,
    from: &str,
    root: &str,
) -> Gathered {
    let (store, surfaces) = (screen.store(), screen.surfaces());
    let mut gathered = Gathered::default();
    let Some(tree) = surfaces.trees.get(surface) else {
        return gathered;
    };
    let mut stack = vec![root.to_owned()];
    while let Some(id) = stack.pop() {
        if let Some(Data::Map(node)) = store.get_child(&tree.nodes, &id) {
            let kind = node.get("k").and_then(Data::as_str).unwrap_or_default();
            let props = match node.get("p") {
                Some(Data::Map(props)) => Some(props),
                _ => None,
            };
            let text = |name: &str| props.and_then(|p| p.get(name)).and_then(Data::as_str);
            let on = |name: &str| props.is_some_and(|p| p.get(name) == Some(&Data::Bool(true)));
            let value = match kind {
                "field" => {
                    let written = typed.get(&format!("{from}/{id}")).map(Field::text);
                    let written =
                        written.unwrap_or_else(|| text("value").unwrap_or_default().into());
                    let wanted = body::wanted(props);
                    Some(match wanted.read(&written) {
                        Ok(value) => data_of(value),
                        Err(misfit) => {
                            gathered.misfits.push((id.clone(), wanted.why(misfit)));
                            Data::from("")
                        }
                    })
                }
                "choice" => {
                    let picked = surfaces.picked(surface, &id, text("value"));
                    choice::answer(picked, on("multiple"))
                }
                "check" => {
                    let checked = surfaces.checks.get(&(surface.clone(), id.clone()));
                    Some(Data::Bool(
                        checked.copied().unwrap_or_else(|| on("checked")),
                    ))
                }
                _ => None,
            };
            if let Some(value) = value {
                gathered.values.insert(id.clone(), value);
            }
        }
        let children: Vec<&str> = tree.children(&id).collect();
        stack.extend(children.into_iter().rev().map(str::to_owned));
    }
    gathered
}

fn data_of(value: Value) -> Data {
    match value {
        Value::Empty => Data::from(""),
        Value::Text(text) => Data::from(text),
        Value::Number(number) if number.fract() == 0.0 && number.abs() < 2_f64.powi(53) => {
            Data::from(number as i64)
        }
        Value::Number(number) => Data::from(number),
    }
}

/// Whether the field `id` names a type, so that its submit says what attn read.
fn is_typed(screen: &Screen, surface: &Path, id: &str) -> bool {
    let (store, surfaces) = (screen.store(), screen.surfaces());
    let node = (surfaces.trees.get(surface)).and_then(|tree| store.get_child(&tree.nodes, id));
    match node {
        Some(Data::Map(node)) => {
            matches!(node.get("p"), Some(Data::Map(props)) if props.contains_key("type"))
        }
        _ => false,
    }
}

/// Shows why each misfit of `gathered` was refused, under its field, and hands the first field the
/// keyboard. Whether there is any.
fn refuses(
    screen: &Rc<Screen>,
    doors: &SharedDoors,
    surface: &Path,
    from: &str,
    gathered: &Gathered,
) -> bool {
    for (id, why) in &gathered.misfits {
        refuse(screen, doors, surface, from, id, why.clone());
    }
    let Some((first, _)) = gathered.misfits.first() else {
        return false;
    };
    let mut doors = doors.borrow_mut();
    let field = format!("{}/{from}/{first}", doors.name);
    doors.ask_keyboard(field, true, input_tag::current().is_some());
    true
}

fn refuse(
    screen: &Rc<Screen>,
    doors: &SharedDoors,
    surface: &Path,
    from: &str,
    id: &str,
    why: String,
) {
    let typed = (doors.borrow().fields.get(&format!("{from}/{id}"))).map_or(0, |f| f.typed);
    {
        let mut surfaces = screen.surfaces_mut();
        let key = (surface.clone(), id.to_owned());
        surfaces.refused.insert(key, Refused { typed, why });
        surfaces.touch(surface, &[id]);
    }
    screen.surface_moved();
}

/// What the person put in the dialog's body. Where `all_must_fit`, a field that does not fit is
/// refused instead: why shows under it, and the first one's is returned.
pub(crate) fn answers(
    screen: &Rc<Screen>,
    doors: &SharedDoors,
    typed: &BTreeMap<String, Field>,
    all_must_fit: bool,
) -> Result<BTreeMap<String, Data>, String> {
    let (surface, from) = (body::path(), body::DRAWN_FROM);
    let gathered = gather(screen, typed, &surface, from, ROOT);
    match all_must_fit && refuses(screen, doors, &surface, from, &gathered) {
        true => Err(gathered.misfits[0].1.clone()),
        false => Ok(gathered.values),
    }
}

/// Shows `why` under the field `id` of the dialog's body, which takes the keyboard.
pub(crate) fn refuse_answer(screen: &Rc<Screen>, doors: &SharedDoors, id: &str, why: &str) {
    let gathered = Gathered {
        misfits: vec![(id.to_owned(), why.to_owned())],
        ..Gathered::default()
    };
    refuses(screen, doors, &body::path(), body::DRAWN_FROM, &gathered);
}

fn field_text(fields: &[(&'static str, Data)], name: &str) -> Option<String> {
    fields
        .iter()
        .find(|(n, _)| *n == name)
        .and_then(|(_, v)| v.as_str())
        .map(str::to_owned)
}

/// The surface at `data` of `screen`'s module.
fn draw<S: 'static>(
    screen: &Rc<Screen>,
    doors: &SharedDoors,
    fields: Option<FieldsOf<S>>,
    data: &str,
    dark: bool,
) -> El {
    let owner = screen.module();
    let body = (data == body::FROM).then(|| doors.borrow().body).flatten();
    let (surface, from) = match body {
        Some(_) => (body::path(), body::DRAWN_FROM.to_owned()),
        None => (
            vec![owner.clone(), data.to_owned()],
            format!("{owner}.{data}"),
        ),
    };
    let tile = doors.borrow().name.clone();
    {
        let store = screen.store();
        let mut surfaces = screen.surfaces_mut();
        if !surfaces.trees.contains_key(&surface) {
            surfaces
                .trees
                .insert(surface.clone(), Tree::new(&surface, &store));
        }
        let typed = doors.borrow().fields.clone();
        surfaces.note_typed(&surface, &format!("{from}/"), &typed);
        if let Some(tree) = surfaces.trees.get(&surface) {
            screen.reading(tree.nodes.clone());
        }
    }
    let look_at = screen.look_at();
    let is_held = body.is_some_and(|body| body.is_held);
    let look = (dark, look_at.inks, look_at.references, is_held);
    let place = Rc::new(Place {
        screen: screen.clone(),
        doors: doors.clone(),
        fields,
        surface,
        from: from.clone(),
        carried: format!("{tile}/{from}").into(),
        tile,
        look,
        t: doors.borrow().tokens(dark),
    });
    let drawn = place.walk(|walk| {
        let version = drawn(walk.tree.version(ROOT), look, 0);
        rune::memo::memo_with_hash(place.key(ROOT), version, || {
            let nodes = walk.children(ROOT).into_iter();
            let nodes = nodes.map(|id| walk.node(&id, 1));
            match body {
                Some(_) => Stack::spaced(Apart::Large).children(nodes),
                None => col().children(nodes),
            }
        })
    });
    let drawn = col().key(format!("{}/{from}", place.tile)).children(drawn);
    match body {
        Some(_) => drawn.w_full(),
        None => drawn.grow(1.0).scroll(ScrollSpec {
            stick_bottom: false,
        }),
    }
}

/// `ui.surface({ from = "<data>" })`: the surface this module keeps under its data name `from`.
pub(crate) fn node<S: 'static>(
    screen: Rc<Screen>,
    doors: SharedDoors,
    fields: Option<FieldsOf<S>>,
) -> HostNode {
    HostNode::new("surface", move |args| {
        let from = args
            .string("from")
            .filter(|name| !name.is_empty())
            .ok_or("ui.surface needs from = this module's data name, such as \"board\"")?
            .to_owned();
        Ok(draw::<S>(&screen, &doors, fields, &from, args.dark()))
    })
    .props(|n| n == "from")
}
