//! Surfaces: trees of nodes a program describes and attn keeps as module data, each node at
//! `<data>/nodes/<id>` with its kind `k`, props `p`, `parent` and position `at`. A screen
//! draws one with `ui.surface({ from = "<data>" })`: each node is a memo of its own, built again
//! only when it, a node under it, or what the person did to it changed.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::rc::Rc;
use std::sync::Arc;

use std::borrow::Cow;

use attn_ui::blocks::Stack;
use attn_ui::system::{Type, words};

use rune::{El, GrowthSpec, ScrollSpec, Tx, col};
use rune_luau::{Data, HostNode};

use crate::doors::{Call, Done, SharedDoors};
use crate::fields::{Field, FieldsOf};
use crate::kept::{Kept, Path, Touched};
use crate::kinds::{
    self, ChoiceParts, Edit, FieldParts, Hook, Jump, Node, On, Pick, Props, StepKey, StepVerdict,
    StepsParts,
};
use crate::nodes::tokens;
use crate::screen::Screen;

const ROOT: &str = "";

/// The height a list's row is taken to have until it is first drawn: the 98.5 points a board's
/// card of a check, a text, a badge and a date measures (`measure -- surface`, 2026-12-20).
const ROW: f32 = 98.5;

/// How many viewports of a list's rows stay mounted each side of the view, and how near its end
/// the view comes before the window moves. Rune's default (2, 1.75) mounted 2,113 layout nodes
/// of a 4,000-node board and one changed card cost a 5.7 ms frame at the 99th percentile on an
/// M5; at (0.5, 0.25) 1,073 nodes and 2.4 ms (`measure -- surface`, 2026-12-20).
const OVERSCAN: (f32, f32) = (0.5, 0.25);

fn drawn(version: u64, dark: bool) -> u64 {
    version << 1 | u64::from(dark)
}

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
    fn new(surface: &Path, kept: &Kept) -> Tree {
        let mut nodes = surface.clone();
        nodes.push("nodes".to_owned());
        let mut tree = Tree {
            nodes,
            at: HashMap::new(),
            children: HashMap::new(),
            version: HashMap::new(),
            next: 0,
        };
        tree.rebuild(kept);
        tree
    }

    fn rebuild(&mut self, kept: &Kept) {
        self.at.clear();
        self.children.clear();
        if let Some(Data::Map(nodes)) = kept.get(&self.nodes) {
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
    }

    fn touched(&mut self, kept: &Kept, touched: &Touched) {
        let mut ids: Vec<&str> = Vec::new();
        for path in &touched.paths {
            if self.nodes.starts_with(path) {
                self.rebuild(kept);
                return;
            }
            if path.len() > self.nodes.len() && path.starts_with(&self.nodes) {
                ids.push(&path[self.nodes.len()]);
            }
        }
        ids.retain(|id| *id != ROOT);
        ids.sort_unstable();
        ids.dedup();
        self.refresh(kept, &ids);
    }

    /// Places each node of `ids` as the kept data holds it now, and sorts each list of siblings
    /// it changed once, so a frame that re-places a whole lane costs one sort, not one per node.
    fn refresh(&mut self, kept: &Kept, ids: &[&str]) {
        let mut gone: HashMap<String, HashSet<String>> = HashMap::new();
        let mut came: Vec<(String, String, String)> = Vec::new();
        let mut drawn: Vec<String> = Vec::new();
        let mut path = self.nodes.clone();
        path.push(String::new());
        for &id in ids {
            if let Some(last) = path.last_mut() {
                id.clone_into(last);
            }
            let now = kept.get(&path).map(place_of);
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
    Moved {
        dragged: String,
        before: Option<String>,
    },
}

#[derive(Clone, Debug, PartialEq)]
enum Run {
    Busy(Held),
    Refused(String),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct StepState {
    index: usize,
    verdicts: HashMap<String, StepVerdict>,
}

/// A tile's surfaces: each one's tree, the actions its nodes run, the person's text in its
/// fields as last drawn, and view-only state for choices, local checks, steps, and media pictures.
#[derive(Default)]
pub(crate) struct Surfaces {
    trees: HashMap<Path, Tree>,
    runs: HashMap<(Path, String), Run>,
    typed: HashMap<(Path, String), u64>,
    choices: HashMap<(Path, String), Vec<String>>,
    checks: HashMap<(Path, String), bool>,
    steps: HashMap<(Path, String), StepState>,
    pictured: std::cell::RefCell<HashMap<(Path, String), (String, f32)>>,
}

impl Surfaces {
    pub(crate) fn touched(&mut self, kept: &Kept, touched: &Touched) {
        for tree in self.trees.values_mut() {
            tree.touched(kept, touched);
        }
        let trees = &self.trees;
        self.runs.retain(|(surface, id), _| {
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
        self.steps.retain(|(surface, id), _| {
            trees
                .get(surface)
                .is_some_and(|tree| tree.at.contains_key(id))
        });
        self.pictured.borrow_mut().retain(|(surface, id), _| {
            trees
                .get(surface)
                .is_some_and(|tree| tree.at.contains_key(id))
        });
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
            Some(Run::Busy(Held::Moved { dragged, .. })) => {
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

    /// Whether the node `target` takes a drop of `dragged`: not onto itself or a node under it,
    /// and not while another drop of it waits for its outcome.
    fn takes_drop(&self, surface: &Path, target: &str, dragged: &str) -> bool {
        let moving = self.runs.iter().any(|((at, _), run)| {
            at == surface
                && matches!(run, Run::Busy(Held::Moved { dragged: held, .. }) if held == dragged)
        });
        !moving && (self.trees.get(surface)).is_some_and(|tree| !tree.holds(dragged, target))
    }

    fn busy(&self, surface: &Path, id: &str) -> bool {
        matches!(
            self.runs.get(&(surface.clone(), id.to_owned())),
            Some(Run::Busy(_))
        )
    }

    /// Moves the drawing of each field whose text the person changed since it was last drawn.
    fn note_typed(&mut self, surface: &Path, prefix: &str, typed: &BTreeMap<String, Field>) {
        let now: HashMap<String, u64> = typed
            .range(prefix.to_owned()..)
            .take_while(|(key, _)| key.starts_with(prefix))
            .map(|(key, field)| {
                let mut h = DefaultHasher::new();
                field.edit.hash(&mut h);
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
    dark: bool,
}

impl<S: 'static> Place<S> {
    fn walk<R>(self: &Rc<Self>, draw: impl FnOnce(&Walk<'_, S>) -> R) -> Option<R> {
        let kept = self.screen.kept();
        let surfaces = self.screen.surfaces();
        let tree = surfaces.trees.get(&self.surface)?;
        Some(draw(&Walk {
            place: self,
            kept: &kept,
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
    kept: &'a Kept,
    surfaces: &'a Surfaces,
    tree: &'a Tree,
}

impl<S: 'static> Walk<'_, S> {
    fn node(&self, id: &str) -> El {
        let drawn = drawn(self.tree.version(id), self.place.dark);
        rune::memo::memo_with_hash(self.place.key(id), drawn, || self.build(id))
    }

    /// The children of the list `id` as rows built only near the view.
    fn list(&self, id: &str, props: &Props, drop: Option<On<S>>) -> El {
        let ids: Rc<[String]> = self.children(id).into();
        let (keys, rows, place) = (ids.clone(), ids.clone(), self.place.clone());
        let keyed = self.place.clone();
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
                            let row = walk.node(&rows[i]);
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
            let Run::Busy(Held::Moved { dragged, before }) = run else {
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

    fn build(&self, id: &str) -> El {
        let mut path = self.tree.nodes.clone();
        path.push(id.to_owned());
        let Some(Data::Map(node)) = self.kept.get(&path) else {
            return rune::el();
        };
        let kind = node.get("k").and_then(Data::as_str).unwrap_or_default();
        let mut props = match node.get("p") {
            Some(Data::Map(props)) => Some(props.clone()),
            _ => None,
        };
        let run = self.run(id);
        if let Some(Run::Busy(Held::Checked(checked))) = run {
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
        let children = if list {
            vec![self.list(id, &Props::Data(props.as_ref()), drop.clone())]
        } else {
            let children: Vec<(String, El)> = self
                .children(id)
                .into_iter()
                .map(|child| {
                    let el = self.node(&child);
                    (child, el)
                })
                .collect();
            match &drop {
                Some(on) => kinds::drop_children(children, &self.place.carried, on),
                None => children.into_iter().map(|(_, el)| el).collect(),
            }
        };
        let clears = props
            .as_ref()
            .is_some_and(|p| matches!(p.get("clears"), Some(Data::Bool(true))));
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
            let action = actions.get(event)?.as_str()?;
            if kind == "button"
                && event == "press"
                && let Some(form_id) = &enclosing_form
            {
                return Some(self.form_action(id, form_id, action, event));
            }
            Some(self.action(id, action, event, clears && event == "submit"))
        };
        let key = self.place.key(id);
        let field = (kind == "field").then(|| self.field(id, text("value").unwrap_or_default()));
        let choice = (kind == "choice").then(|| {
            let multiple = props
                .as_ref()
                .is_some_and(|p| matches!(p.get("multiple"), Some(Data::Bool(true))));
            let initial = text("value");
            let change_action = actions
                .get("change")
                .and_then(Data::as_str)
                .map(str::to_owned);
            self.choice(id, multiple, initial, change_action)
        });
        let steps = (kind == "steps").then(|| {
            let submit_action = actions
                .get("submit")
                .and_then(Data::as_str)
                .unwrap_or("submit")
                .to_owned();
            self.steps(id, submit_action)
        });
        let media = (kind == "media")
            .then(|| text("src").unwrap_or_default())
            .filter(|src| !src.is_empty() && !kinds::is_audio_src(src))
            .map(|src| {
                self.surfaces
                    .note_picture(&self.place.surface, id, &src, 320.0);
                self.place.screen.picture(&src, 320.0)
            });
        let built = kinds::build::<S>(
            kind,
            Node {
                key,
                props: Props::Data(props.as_ref()),
                children,
                dark: self.place.dark,
                on: &on,
                busy: matches!(run, Some(Run::Busy(_))),
                said: match run {
                    Some(Run::Refused(reason)) => Some(reason.clone()),
                    _ => None,
                },
                field,
                choice,
                steps,
                media,
            },
        );
        let el = match built {
            Ok(el) => el,
            Err(error) => words(error, Type::Small, tokens(self.place.dark).error),
        };
        let bound: Vec<(String, On<S>)> = match props.as_ref().and_then(|p| p.get("keys")) {
            Some(Data::Map(keys)) => (keys.iter())
                .filter_map(|(key, action)| {
                    Some((key.clone(), self.action(id, action.as_str()?, "key", false)))
                })
                .collect(),
            _ => Vec::new(),
        };
        let el = if bound.is_empty() {
            el
        } else {
            kinds::keyed(el, bound)
        };
        let el = match props.as_ref().and_then(|p| p.get("drag")) {
            Some(Data::Bool(true)) => kinds::carry(el, &self.place.carried, id),
            _ => el,
        };
        match &drop {
            Some(on) => kinds::drop_at_end(el, &self.place.carried, on),
            None => el,
        }
    }

    /// The field `id`: the program's `value` while the person is not in the field and has not
    /// typed in it, else their text (D17). A new value reaches the field as `attn.setText` does.
    fn field(&self, id: &str, value: String) -> FieldParts<S> {
        let key = format!("{}/{id}", self.place.from);
        let held = (self.place.doors.borrow().fields.get(&key).cloned()).unwrap_or_default();
        let shown = if held.typed == 0 && !held.edit.focused && held.edit.text != value {
            let mut doors = self.place.doors.borrow_mut();
            doors.texts.push((key.clone(), value.clone()));
            let mut edit = rune::TextEdit::new(value);
            edit.focused = held.edit.focused;
            doors.fields.entry(key.clone()).or_default().edit = edit.clone();
            edit
        } else {
            held.edit
        };
        let (tile, fields) = (self.place.tile.to_owned(), self.place.fields);
        let doors = self.place.doors.clone();
        let edit = fields.map(|fields| -> Edit<S> {
            let (tile, key) = (tile.clone(), key.clone());
            Rc::new(move |s: &mut S| fields(s).edit(&tile, &key))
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
        let left = fields.map(|fields| -> Hook<S> {
            Rc::new(move |s: &mut S| fields(s).edit(&tile, &key).focused = false)
        });
        FieldParts {
            shown,
            edit,
            changed,
            left,
        }
    }

    /// What the event `event` of node `id` runs: the program's action `action`, sent with the
    /// node's id and the event's fields, once, until its outcome.
    fn action(&self, id: &str, action: &str, event: &str, clears: bool) -> On<S> {
        let screen = self.place.screen.clone();
        let doors = self.place.doors.clone();
        let surface = self.place.surface.clone();
        let from = self.place.from.to_owned();
        let tile = self.place.tile.to_owned();
        let keyed = (event == "key").then(|| self.place.key(id));
        let (id, action, event) = (id.to_owned(), action.to_owned(), event.to_owned());
        Rc::new(
            move |_: &mut S, _: &mut Tx, fields: Vec<(&'static str, Data)>| {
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
            if let Some(Data::Map(node)) = self.kept.get(&path)
                && node.get("k").and_then(Data::as_str) == Some("form")
            {
                return Some(parent.to_owned());
            }
            at = self.tree.parent(parent);
        }
        None
    }

    fn local_check(&self, id: &str) -> On<S> {
        let screen = self.place.screen.clone();
        let surface = self.place.surface.clone();
        let id = id.to_owned();
        Rc::new(
            move |_: &mut S, _: &mut Tx, fields: Vec<(&'static str, Data)>| {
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
        let screen = self.place.screen.clone();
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
            move |_: &mut S, _: &mut Tx, mut fields: Vec<(&'static str, Data)>| {
                let values = {
                    let kept = screen.kept();
                    let surfaces = screen.surfaces();
                    let doors_ref = doors.borrow();
                    collect_values(
                        &kept,
                        &surfaces,
                        &doors_ref.fields,
                        &surface,
                        &from,
                        &form_id,
                    )
                };
                fields.push(("values", Data::Map(values)));
                dispatch_action(
                    &screen, &doors, &surface, &from, &tile, &node_id, &action, &event, false,
                    None, fields,
                );
            },
        )
    }

    fn choice(
        &self,
        id: &str,
        multiple: bool,
        initial: Option<String>,
        change_action: Option<String>,
    ) -> ChoiceParts<S> {
        let key = (self.place.surface.clone(), id.to_owned());
        let picked = self
            .surfaces
            .choices
            .get(&key)
            .cloned()
            .unwrap_or_else(|| initial.clone().into_iter().collect());
        let screen = self.place.screen.clone();
        let doors = self.place.doors.clone();
        let surface = self.place.surface.clone();
        let from = self.place.from.to_owned();
        let tile = self.place.tile.to_owned();
        let id = id.to_owned();
        let on_pick: Pick<S> = Rc::new(move |_: &mut S, _: &mut Tx, opt: String| {
            let next = {
                let mut surfaces = screen.surfaces_mut();
                let entry = surfaces
                    .choices
                    .entry((surface.clone(), id.clone()))
                    .or_insert_with(|| initial.clone().into_iter().collect());
                if multiple {
                    if let Some(pos) = entry.iter().position(|v| v == &opt) {
                        entry.remove(pos);
                    } else {
                        entry.push(opt.clone());
                    }
                } else {
                    *entry = vec![opt.clone()];
                }
                let cloned = entry.clone();
                surfaces.touch(&surface, &[&id]);
                cloned
            };
            screen.surface_moved();
            if let Some(action) = &change_action {
                let payload = if multiple {
                    vec![(
                        "values",
                        Data::List(next.into_iter().map(Data::from).collect()),
                    )]
                } else {
                    vec![("value", Data::from(opt))]
                };
                dispatch_action(
                    &screen, &doors, &surface, &from, &tile, &id, action, "change", false, None,
                    payload,
                );
            }
        });
        ChoiceParts { picked, on_pick }
    }

    fn steps(&self, id: &str, submit_action: String) -> StepsParts<S> {
        let child_ids = self.children(id);
        let labels: Vec<String> = child_ids
            .iter()
            .map(|cid| {
                let mut path = self.tree.nodes.clone();
                path.push(cid.clone());
                self.kept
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
        let state = self
            .surfaces
            .steps
            .get(&(self.place.surface.clone(), id.to_owned()))
            .cloned()
            .unwrap_or_default();
        let verdicts: Vec<Option<StepVerdict>> = child_ids
            .iter()
            .map(|cid| state.verdicts.get(cid).copied())
            .collect();
        let total = child_ids.len();

        let make_submit = {
            let screen = self.place.screen.clone();
            let doors = self.place.doors.clone();
            let surface = self.place.surface.clone();
            let from = self.place.from.to_owned();
            let tile = self.place.tile.to_owned();
            let id = id.to_owned();
            let submit_action = submit_action.clone();
            let child_ids = child_ids.clone();
            Rc::new(move || {
                let (items, values) = {
                    let kept = screen.kept();
                    let surfaces = screen.surfaces();
                    let doors_ref = doors.borrow();
                    let st = surfaces
                        .steps
                        .get(&(surface.clone(), id.clone()))
                        .cloned()
                        .unwrap_or_default();
                    let mut items = BTreeMap::new();
                    for cid in &child_ids {
                        let verdict = match st.verdicts.get(cid) {
                            Some(StepVerdict::Kept) => "kept",
                            Some(StepVerdict::Skipped) => "skipped",
                            None => "unseen",
                        };
                        let item_vals = collect_values(
                            &kept,
                            &surfaces,
                            &doors_ref.fields,
                            &surface,
                            &from,
                            cid,
                        );
                        items.insert(
                            cid.clone(),
                            Data::Map(BTreeMap::from([
                                ("verdict".to_owned(), Data::from(verdict)),
                                ("values".to_owned(), Data::Map(item_vals)),
                            ])),
                        );
                    }
                    let values =
                        collect_values(&kept, &surfaces, &doors_ref.fields, &surface, &from, &id);
                    (items, values)
                };
                dispatch_action(
                    &screen,
                    &doors,
                    &surface,
                    &from,
                    &tile,
                    &id,
                    &submit_action,
                    "submit",
                    false,
                    None,
                    vec![("items", Data::Map(items)), ("values", Data::Map(values))],
                );
            })
        };

        let on_prev: On<S> = {
            let screen = self.place.screen.clone();
            let surface = self.place.surface.clone();
            let id = id.to_owned();
            Rc::new(move |_: &mut S, _: &mut Tx, _| {
                step_move(&screen, &surface, &id, total, |st| {
                    st.index = st.index.saturating_sub(1);
                });
            })
        };
        let on_keep: On<S> = {
            let screen = self.place.screen.clone();
            let surface = self.place.surface.clone();
            let id = id.to_owned();
            let child_ids = child_ids.clone();
            Rc::new(move |_: &mut S, _: &mut Tx, _| {
                step_move(&screen, &surface, &id, total, |st| {
                    if let Some(cid) = child_ids.get(st.index) {
                        st.verdicts.insert(cid.clone(), StepVerdict::Kept);
                        st.index = (st.index + 1).min(total);
                    }
                });
            })
        };
        let on_skip: On<S> = {
            let screen = self.place.screen.clone();
            let surface = self.place.surface.clone();
            let id = id.to_owned();
            let child_ids = child_ids.clone();
            Rc::new(move |_: &mut S, _: &mut Tx, _| {
                step_move(&screen, &surface, &id, total, |st| {
                    if let Some(cid) = child_ids.get(st.index) {
                        st.verdicts.insert(cid.clone(), StepVerdict::Skipped);
                        st.index = (st.index + 1).min(total);
                    }
                });
            })
        };
        let on_jump: Jump<S> = {
            let screen = self.place.screen.clone();
            let surface = self.place.surface.clone();
            let id = id.to_owned();
            Rc::new(move |_: &mut S, _: &mut Tx, target: usize| {
                step_move(&screen, &surface, &id, total, |st| {
                    st.index = target.min(total);
                });
            })
        };
        let on_submit: On<S> = {
            let submit = make_submit.clone();
            Rc::new(move |_: &mut S, _: &mut Tx, _| submit())
        };
        let key_action = {
            let screen = self.place.screen.clone();
            let doors = self.place.doors.clone();
            let surface = self.place.surface.clone();
            let tile = self.place.tile.clone();
            let from = self.place.from.clone();
            let id = id.to_owned();
            let child_ids = child_ids.clone();
            let submit = make_submit;
            Rc::new(move |k: &rune::KeyEvent| -> bool {
                handle_steps_key(
                    &screen, &doors, &surface, &tile, &from, &id, &child_ids, k, &*submit,
                )
            })
        };
        let on_key: StepKey<S> = {
            let key_action = key_action.clone();
            Rc::new(move |_: &mut S, k: &rune::KeyEvent, _: &mut Tx| key_action(k))
        };
        StepsParts {
            index: state.index,
            labels,
            verdicts,
            on_prev,
            on_keep,
            on_skip,
            on_submit,
            on_jump,
            on_key,
        }
    }
}

fn step_move(
    screen: &Rc<Screen>,
    surface: &Path,
    id: &str,
    total: usize,
    edit: impl FnOnce(&mut StepState),
) {
    {
        let mut surfaces = screen.surfaces_mut();
        let st = surfaces
            .steps
            .entry((surface.clone(), id.to_owned()))
            .or_default();
        if st.index > total {
            st.index = total;
        }
        edit(st);
        surfaces.touch(surface, &[id]);
    }
    screen.surface_moved();
}

#[allow(clippy::too_many_arguments)]
fn handle_steps_key(
    screen: &Rc<Screen>,
    doors: &SharedDoors,
    surface: &Path,
    tile: &str,
    from: &str,
    id: &str,
    child_ids: &[String],
    k: &rune::KeyEvent,
    submit: &dyn Fn(),
) -> bool {
    let Some(name) = crate::nodes::key_name(k) else {
        return false;
    };
    let total = child_ids.len();
    match name.as_str() {
        "Left" => {
            step_move(screen, surface, id, total, |st| {
                st.index = st.index.saturating_sub(1);
            });
            true
        }
        "Right" => {
            step_move(screen, surface, id, total, |st| {
                st.index = (st.index + 1).min(total);
            });
            true
        }
        "Enter" => {
            let at_summary = screen
                .surfaces()
                .steps
                .get(&(surface.clone(), id.to_owned()))
                .is_some_and(|st| st.index >= total);
            if at_summary {
                submit();
            } else {
                step_move(screen, surface, id, total, |st| {
                    if let Some(cid) = child_ids.get(st.index) {
                        st.verdicts.insert(cid.clone(), StepVerdict::Kept);
                        st.index = (st.index + 1).min(total);
                    }
                });
            }
            true
        }
        "s" | "S" => {
            step_move(screen, surface, id, total, |st| {
                if let Some(cid) = child_ids.get(st.index) {
                    st.verdicts.insert(cid.clone(), StepVerdict::Skipped);
                    st.index = (st.index + 1).min(total);
                }
            });
            true
        }
        "e" | "E" => {
            let cur_idx = screen
                .surfaces()
                .steps
                .get(&(surface.clone(), id.to_owned()))
                .map_or(0, |st| st.index);
            if let Some(cid) = child_ids.get(cur_idx) {
                let field_id = {
                    let kept = screen.kept();
                    let surfaces = screen.surfaces();
                    first_kind_under(&kept, &surfaces, surface, cid, "field")
                };
                if let Some(fid) = field_id {
                    doors.borrow_mut().focus = Some((format!("{tile}/{from}/{fid}"), false));
                    screen.surface_moved();
                    return true;
                }
            }
            false
        }
        other if other.len() == 1 => {
            let Some(d) = other.chars().next().and_then(|c| c.to_digit(10)) else {
                return false;
            };
            if d < 1 {
                return false;
            }
            let cur_idx = screen
                .surfaces()
                .steps
                .get(&(surface.clone(), id.to_owned()))
                .map_or(0, |st| st.index);
            let Some(cid) = child_ids.get(cur_idx) else {
                return false;
            };
            pick_digit_in_subtree(screen, doors, surface, from, tile, cid, Some(id), d)
        }
        _ => false,
    }
}

#[allow(clippy::too_many_arguments)]
fn pick_digit_in_subtree(
    screen: &Rc<Screen>,
    doors: &SharedDoors,
    surface: &Path,
    from: &str,
    tile: &str,
    subtree_id: &str,
    extra_touch: Option<&str>,
    digit: u32,
) -> bool {
    let picked = {
        let kept = screen.kept();
        let surfaces = screen.surfaces();
        let Some(choice_id) = first_kind_under(&kept, &surfaces, surface, subtree_id, "choice")
        else {
            return false;
        };
        if surfaces.busy(surface, &choice_id) {
            return false;
        }
        let mut path = surface.clone();
        path.push("nodes".to_owned());
        path.push(choice_id.clone());
        let (multiple, initial, change_action, opt) = match kept.get(&path) {
            Some(Data::Map(node)) => match node.get("p") {
                Some(Data::Map(p)) => {
                    let m = matches!(p.get("multiple"), Some(Data::Bool(true)));
                    let init = p.get("value").and_then(Data::as_str).map(str::to_owned);
                    let change = p
                        .get("actions")
                        .and_then(|a| match a {
                            Data::Map(am) => am.get("change").and_then(Data::as_str),
                            _ => None,
                        })
                        .map(str::to_owned);
                    let o = match p.get("options") {
                        Some(Data::List(opts)) => opts
                            .get((digit - 1) as usize)
                            .and_then(Data::as_str)
                            .map(str::to_owned),
                        _ => None,
                    };
                    (m, init, change, o)
                }
                _ => (false, None, None, None),
            },
            _ => (false, None, None, None),
        };
        opt.map(|o| (choice_id, multiple, initial, change_action, o))
    };
    if let Some((choice_id, multiple, initial, change_action, opt)) = picked {
        let next = {
            let mut surfaces = screen.surfaces_mut();
            let entry = surfaces
                .choices
                .entry((surface.clone(), choice_id.clone()))
                .or_insert_with(|| initial.into_iter().collect());
            if multiple {
                if let Some(pos) = entry.iter().position(|v| v == &opt) {
                    entry.remove(pos);
                } else {
                    entry.push(opt);
                }
            } else {
                *entry = vec![opt];
            }
            let next = entry.clone();
            if let Some(extra) = extra_touch {
                surfaces.touch(surface, &[&choice_id, extra]);
            } else {
                surfaces.touch(surface, &[&choice_id]);
            }
            next
        };
        screen.surface_moved();
        if let Some(action) = change_action {
            let payload = if multiple {
                vec![(
                    "values",
                    Data::List(next.into_iter().map(Data::from).collect()),
                )]
            } else {
                vec![(
                    "value",
                    Data::from(next.into_iter().next().unwrap_or_default()),
                )]
            };
            dispatch_action(
                screen, doors, surface, from, tile, &choice_id, &action, "change", false, None,
                payload,
            );
        }
        return true;
    }
    false
}

/// Sends a synthetic key event (from `attn surface press`) into the surface drawn on `screen`.
pub(crate) fn press_key(screen: &Rc<Screen>, doors: &SharedDoors, ev: &rune::KeyEvent) -> bool {
    let tile = doors.borrow().name.clone();
    let surface_paths: Vec<Path> = screen.surfaces().trees.keys().cloned().collect();
    for surface in surface_paths {
        let from = surface.join(".");
        let steps_info = {
            let kept = screen.kept();
            let surfaces = screen.surfaces();
            let Some(tree) = surfaces.trees.get(&surface) else {
                continue;
            };
            first_kind_under(&kept, &surfaces, &surface, ROOT, "steps").map(|id| {
                let mut path = tree.nodes.clone();
                path.push(id.clone());
                let action = kept
                    .get(&path)
                    .and_then(|n| match n {
                        Data::Map(m) => m.get("p"),
                        _ => None,
                    })
                    .and_then(|p| match p {
                        Data::Map(m) => m.get("actions"),
                        _ => None,
                    })
                    .and_then(|a| match a {
                        Data::Map(m) => m.get("submit"),
                        _ => None,
                    })
                    .and_then(Data::as_str)
                    .unwrap_or("submit")
                    .to_owned();
                let kids: Vec<String> = tree.children(&id).map(str::to_owned).collect();
                (id, kids, action)
            })
        };
        if let Some((id, child_ids, submit_action)) = steps_info {
            let submit = || {
                let (items, values) = {
                    let kept = screen.kept();
                    let surfaces = screen.surfaces();
                    let doors_ref = doors.borrow();
                    let st = surfaces
                        .steps
                        .get(&(surface.clone(), id.clone()))
                        .cloned()
                        .unwrap_or_default();
                    let mut items = BTreeMap::new();
                    for cid in &child_ids {
                        let verdict = match st.verdicts.get(cid) {
                            Some(StepVerdict::Kept) => "kept",
                            Some(StepVerdict::Skipped) => "skipped",
                            None => "unseen",
                        };
                        let item_vals = collect_values(
                            &kept,
                            &surfaces,
                            &doors_ref.fields,
                            &surface,
                            &from,
                            cid,
                        );
                        items.insert(
                            cid.clone(),
                            Data::Map(BTreeMap::from([
                                ("verdict".to_owned(), Data::from(verdict)),
                                ("values".to_owned(), Data::Map(item_vals)),
                            ])),
                        );
                    }
                    let values =
                        collect_values(&kept, &surfaces, &doors_ref.fields, &surface, &from, &id);
                    (items, values)
                };
                dispatch_action(
                    screen,
                    doors,
                    &surface,
                    &from,
                    &tile,
                    &id,
                    &submit_action,
                    "submit",
                    false,
                    None,
                    vec![("items", Data::Map(items)), ("values", Data::Map(values))],
                );
            };
            if handle_steps_key(
                screen, doors, &surface, &tile, &from, &id, &child_ids, ev, &submit,
            ) {
                return true;
            }
        }
        if let Some(name) = crate::nodes::key_name(ev)
            && name.len() == 1
            && let Some(d) = name.chars().next().and_then(|c| c.to_digit(10))
            && d >= 1
        {
            let roots: Vec<String> = {
                let surfaces = screen.surfaces();
                surfaces
                    .trees
                    .get(&surface)
                    .map(|t| t.children(ROOT).map(str::to_owned).collect())
                    .unwrap_or_default()
            };
            for root_id in roots {
                if pick_digit_in_subtree(screen, doors, &surface, &from, &tile, &root_id, None, d) {
                    return true;
                }
            }
        }
        if let Some(name) = crate::nodes::key_name(ev) {
            let bound = {
                let kept = screen.kept();
                let surfaces = screen.surfaces();
                let Some(tree) = surfaces.trees.get(&surface) else {
                    continue;
                };
                tree.at.keys().find_map(|id| {
                    let mut path = tree.nodes.clone();
                    path.push(id.clone());
                    let Some(Data::Map(node)) = kept.get(&path) else {
                        return None;
                    };
                    let Some(Data::Map(props)) = node.get("p") else {
                        return None;
                    };
                    let Some(Data::Map(keys)) = props.get("keys") else {
                        return None;
                    };
                    keys.iter()
                        .find(|(k, _)| k.eq_ignore_ascii_case(&name))
                        .and_then(|(k, action)| {
                            Some((id.clone(), k.clone(), action.as_str()?.to_owned()))
                        })
                })
            };
            if let Some((id, key_label, action)) = bound {
                dispatch_action(
                    screen,
                    doors,
                    &surface,
                    &from,
                    &tile,
                    &id,
                    &action,
                    "key",
                    false,
                    None,
                    vec![("key", Data::from(key_label))],
                );
                return true;
            }
        }
    }
    false
}

#[allow(clippy::too_many_arguments)]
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
    if !screen.shows_surfaces() || screen.surfaces().busy(surface, id) {
        return;
    }
    let dragged = field_text(&fields, "dragged");
    if let Some(dragged) = &dragged
        && !screen.surfaces().takes_drop(surface, id, dragged)
    {
        return;
    }
    let held = match event {
        "change" => fields
            .iter()
            .find(|(name, _)| *name == "checked")
            .map_or(Held::Nothing, |(_, checked)| {
                Held::Checked(matches!(checked, Data::Bool(true)))
            }),
        "drop" => Held::Moved {
            dragged: dragged.unwrap_or_default(),
            before: field_text(&fields, "before"),
        },
        _ => Held::Nothing,
    };
    let (owner, data) = from.split_once('.').unwrap_or(("", from));
    let mut args = BTreeMap::from([
        ("surface".to_owned(), Data::from(data)),
        ("id".to_owned(), Data::from(id)),
    ]);
    args.extend(
        fields
            .into_iter()
            .map(|(name, value)| (name.to_owned(), value)),
    );
    screen
        .surfaces_mut()
        .set_run(surface, id, Some(Run::Busy(held)));
    screen.surface_moved();
    let (screen, doors_done, surface, id, tile, from) = (
        screen.clone(),
        doors.clone(),
        surface.clone(),
        id.to_owned(),
        tile.to_owned(),
        from.to_owned(),
    );
    let done = Done::Surface(Box::new(move |outcome: &str, reason: Option<String>| {
        let run =
            (outcome != "ok").then(|| Run::Refused(reason.unwrap_or_else(|| outcome.to_owned())));
        screen.surfaces_mut().set_run(&surface, &id, run);
        if clears && outcome == "ok" {
            doors_done
                .borrow_mut()
                .cleared
                .push((tile, format!("{from}/{id}")));
        }
        if let Some(keyed) = keyed.filter(|_| outcome == "ok") {
            doors_done.borrow_mut().focus = Some((keyed, true));
        }
        screen.surface_moved();
    }));
    doors.borrow_mut().calls.push(Call {
        owner: Some(owner.to_owned()),
        command: action.to_owned(),
        args: Data::Map(args),
        done,
    });
}

fn first_kind_under(
    kept: &Kept,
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
        if let Some(Data::Map(node)) = kept.get(&path)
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

fn collect_values(
    kept: &Kept,
    surfaces: &Surfaces,
    typed_fields: &BTreeMap<String, Field>,
    surface: &Path,
    from: &str,
    root_id: &str,
) -> BTreeMap<String, Data> {
    let mut out = BTreeMap::new();
    let Some(tree) = surfaces.trees.get(surface) else {
        return out;
    };
    let mut stack = vec![root_id.to_owned()];
    while let Some(id) = stack.pop() {
        let mut path = tree.nodes.clone();
        path.push(id.clone());
        if let Some(Data::Map(node)) = kept.get(&path) {
            let kind = node.get("k").and_then(Data::as_str).unwrap_or_default();
            let props = match node.get("p") {
                Some(Data::Map(p)) => Some(p),
                _ => None,
            };
            match kind {
                "field" => {
                    let fkey = format!("{from}/{id}");
                    let val = typed_fields
                        .get(&fkey)
                        .map(|f| f.edit.text.clone())
                        .or_else(|| {
                            props
                                .and_then(|p| p.get("value"))
                                .and_then(Data::as_str)
                                .map(str::to_owned)
                        })
                        .unwrap_or_default();
                    out.insert(id.clone(), Data::from(val));
                }
                "choice" => {
                    let multiple =
                        props.is_some_and(|p| matches!(p.get("multiple"), Some(Data::Bool(true))));
                    let picked = surfaces
                        .choices
                        .get(&(surface.clone(), id.clone()))
                        .cloned()
                        .unwrap_or_else(|| {
                            props
                                .and_then(|p| p.get("value"))
                                .and_then(Data::as_str)
                                .map(|s| vec![s.to_owned()])
                                .unwrap_or_default()
                        });
                    if multiple {
                        out.insert(
                            id.clone(),
                            Data::List(picked.into_iter().map(Data::from).collect()),
                        );
                    } else if let Some(first) = picked.into_iter().next() {
                        out.insert(id.clone(), Data::from(first));
                    }
                }
                "check" => {
                    let checked = surfaces
                        .checks
                        .get(&(surface.clone(), id.clone()))
                        .copied()
                        .unwrap_or_else(|| {
                            props
                                .is_some_and(|p| matches!(p.get("checked"), Some(Data::Bool(true))))
                        });
                    out.insert(id.clone(), Data::Bool(checked));
                }
                _ => {}
            }
        }
        let kids: Vec<String> = tree.children(&id).map(str::to_owned).collect();
        for cid in kids.into_iter().rev() {
            stack.push(cid);
        }
    }
    out
}

fn field_text(fields: &[(&'static str, Data)], name: &str) -> Option<String> {
    fields
        .iter()
        .find(|(n, _)| *n == name)
        .and_then(|(_, v)| v.as_str())
        .map(str::to_owned)
}

/// The surface at `from` as `screen` draws it.
fn draw<S: 'static>(
    screen: &Rc<Screen>,
    doors: &SharedDoors,
    fields: Option<FieldsOf<S>>,
    from: &str,
    dark: bool,
) -> El {
    let surface: Path = from.split('.').map(str::to_owned).collect();
    let tile = doors.borrow().name.clone();
    {
        let kept = screen.kept();
        let mut surfaces = screen.surfaces_mut();
        if !surfaces.trees.contains_key(&surface) {
            surfaces
                .trees
                .insert(surface.clone(), Tree::new(&surface, &kept));
        }
        let typed = doors.borrow().fields.clone();
        surfaces.note_typed(&surface, &format!("{from}/"), &typed);
        if let Some(tree) = surfaces.trees.get(&surface) {
            screen.reading(tree.nodes.clone());
        }
    }
    let place = Rc::new(Place {
        screen: screen.clone(),
        doors: doors.clone(),
        fields,
        surface,
        from: from.to_owned(),
        carried: format!("{tile}/{from}").into(),
        tile,
        dark,
    });
    let drawn = place.walk(|walk| {
        let version = drawn(walk.tree.version(ROOT), dark);
        rune::memo::memo_with_hash(place.key(ROOT), version, || {
            col().children(walk.children(ROOT).iter().map(|id| walk.node(id)))
        })
    });
    col()
        .key(format!("{}/{from}", place.tile))
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .grow(1.0)
        .children(drawn)
}

/// `ui.surface({ from = "<data>" })`: the surface a module keeps under the data name `from`.
pub(crate) fn node<S: 'static>(
    screen: Rc<Screen>,
    doors: SharedDoors,
    fields: Option<FieldsOf<S>>,
) -> HostNode {
    HostNode::new("surface", move |args| {
        let from = args
            .string("from")
            .ok_or("ui.surface needs from = the data name of a surface, such as \"kanban.board\"")?
            .to_owned();
        if !screen.shows_surfaces() {
            return Ok(col());
        }
        Ok(draw::<S>(&screen, &doors, fields, &from, args.dark()))
    })
    .props(|n| n == "from")
}
