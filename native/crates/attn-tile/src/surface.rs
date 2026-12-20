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
use crate::kinds::{self, Edit, FieldParts, Hook, Node, On, Props};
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

/// A tile's surfaces: each one's tree, the actions its nodes run, and the person's text in its
/// fields as last drawn.
#[derive(Default)]
pub(crate) struct Surfaces {
    trees: HashMap<Path, Tree>,
    runs: HashMap<(Path, String), Run>,
    typed: HashMap<(Path, String), u64>,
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
        let on = |event: &str| -> Option<On<S>> {
            let action = actions.get(event)?.as_str()?;
            Some(self.action(id, action, event, clears && event == "submit"))
        };
        let key = self.place.key(id);
        let field = (kind == "field").then(|| self.field(id, text("value").unwrap_or_default()));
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
                if !screen.shows_surfaces() || screen.surfaces().busy(&surface, &id) {
                    return;
                }
                let dragged = field_text(&fields, "dragged");
                if let Some(dragged) = &dragged
                    && !screen.surfaces().takes_drop(&surface, &id, dragged)
                {
                    return;
                }
                let held = match event.as_str() {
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
                let (owner, data) = from.split_once('.').unwrap_or(("", from.as_str()));
                let mut args = BTreeMap::from([
                    ("surface".to_owned(), Data::from(data)),
                    ("id".to_owned(), Data::from(id.clone())),
                ]);
                args.extend(
                    fields
                        .into_iter()
                        .map(|(name, value)| (name.to_owned(), value)),
                );
                screen
                    .surfaces_mut()
                    .set_run(&surface, &id, Some(Run::Busy(held)));
                screen.surface_moved();
                let (screen, doors_done, surface, id, tile, from, keyed) = (
                    screen.clone(),
                    doors.clone(),
                    surface.clone(),
                    id.clone(),
                    tile.clone(),
                    from.clone(),
                    keyed.clone(),
                );
                let done = Done::Surface(Box::new(move |outcome: &str, reason: Option<String>| {
                    let run = (outcome != "ok")
                        .then(|| Run::Refused(reason.unwrap_or_else(|| outcome.to_owned())));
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
                    command: action.clone(),
                    args: Data::Map(args),
                    done,
                });
            },
        )
    }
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
