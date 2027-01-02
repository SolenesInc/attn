use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::rc::Rc;

use rune::El;
use rune_luau::mlua;
use rune_luau::{Completer, Data, Host, Row, input_tag};

use crate::canvas::{Canvas, List, Shared};
use crate::controls::{Controls, Entry, Overlay};
use crate::fences;
use crate::give_way::{Asked, BAR_STEPS, Frees, GivesWay};
use crate::inks::Inks;
use crate::references::References;
use crate::screen::Screen;
use crate::store::{Change, Path};

/// What one module screen's script reaches through `@attn/attn`.
#[derive(Default)]
pub(crate) struct Doors {
    pub(crate) size: [f32; 2],
    /// The step the title bar draws at, for a screen in it.
    pub(crate) bar_step: Option<u32>,
    /// Whether the screen fills its window, none where the host lets no screen fill it.
    pub(crate) fills_window: Option<bool>,
    /// Whether the screen may show things but change nothing.
    pub(crate) view_only: bool,
    /// Whether the drawing is as large as what the screen draws.
    pub(crate) hugs: bool,
    /// The body of the dialog that the screen draws, none where it draws no dialog with one.
    pub(crate) body: Option<Shown>,
    /// Whether the script asked to fill the window, or to stop, until the host takes it.
    pub(crate) asks_to_fill: Option<bool>,
    pub(crate) idle: crate::idle::Idle,
    /// How the last render gives way, for a screen in the title bar.
    pub(crate) gives_way: GivesWay,
    pub(crate) rows: rune_luau::Rows,
    pub(crate) dark: bool,
    pub(crate) inks: Rc<Inks>,
    /// What the ids in the screen's words do, none where they are only words.
    pub(crate) references: Option<Rc<dyn References>>,
    /// Whether a handler of the script runs now, before it first waits.
    pub(crate) handling: bool,
    /// Drawn for an agent alone: what the script asks for the keyboard goes unheard.
    pub(crate) unseen: bool,
    /// The id the script's `action` is being called with.
    pub(crate) acting: Option<String>,
    pub(crate) calls: Vec<Call>,
    pub(crate) focus: Option<KeyboardAsk>,
    /// The part that would have the keyboard had the person done what an agent's input did last.
    pub(crate) agents_part: Option<String>,
    pub(crate) reveal: Option<String>,
    /// The menus the last render drew open, by name, and when each opened.
    pub(crate) menus: BTreeMap<String, i64>,
    pub(crate) menus_were: BTreeMap<String, i64>,
    /// The name cards the last render drew, by the key of the field in each.
    pub(crate) name_cards: BTreeMap<String, crate::nodes::DrawnNameCard>,
    pub(crate) name_cards_were: BTreeMap<String, crate::nodes::DrawnNameCard>,
    /// The fields of the name cards submitted since the host last took the screen's calls.
    pub(crate) names_submitted: Vec<String>,
    pub(crate) texts: Vec<(String, rune::TextEdit)>,
    pub(crate) root: Option<String>,
    pub(crate) canvases: BTreeMap<String, Shared>,
    pub(crate) sliders: crate::slider::Sliders,
    pub(crate) videos: crate::video::Videos,
    /// Why the host plays no videos, while it plays none.
    pub(crate) no_videos: Option<crate::video::NoVideos>,
    pub(crate) drawn: Rc<Cell<usize>>,
    pub(crate) animate: bool,
    pub(crate) has_reappear: bool,
    pub(crate) has_disappear: bool,
    pub(crate) held: HashSet<String>,
    pub(crate) keys: Vec<crate::nodes::TileKeys>,
    pub(crate) field_keys: Vec<crate::nodes::FieldEscape>,
    /// Keyed elements built this render that own their own keyboard handling (`ui.list`, `ui.field`,
    /// `ui.editor`, `ui.keys`).
    pub(crate) key_owners: BTreeSet<String>,
    pub(crate) popovers: Vec<Overlay>,
    /// The row or head of a `ui.list` being built, or none while `render` runs.
    pub(crate) entry: Option<Entry>,
    /// The controls of the rows and heads that are mounted, by the key each is drawn under.
    pub(crate) standing: BTreeMap<String, Controls>,
    /// How many menus and popovers rows and heads opened.
    pub(crate) opened: u64,
    /// The `onChange` of each `ui.choice` drawn since the screen started, by its key, kept across
    /// renders as a part a render reuses runs no node.
    pub(crate) changes: BTreeMap<String, rune_luau::Press>,
    /// Each `ui.editor` that the person writes in, by the key of the element that takes the
    /// keyboard, kept across renders as a list row a render reuses runs no node.
    pub(crate) editors: BTreeMap<String, crate::editors::Drawn>,
    /// Each `ui.drop` and `ui.desktopChip` drawn since the screen started, by key, kept across renders as a list row
    /// a render reuses runs no node.
    pub(crate) drops: BTreeMap<String, String>,
    pub(crate) name: String,
    /// What the screen was opened for, as `attn.subject()` gives it: nil when it was opened for
    /// nothing.
    pub(crate) subject: Data,
    /// The screen's fields as its last render got them, and as the person and the script changed
    /// them since.
    pub(crate) fields: BTreeMap<String, crate::fields::Field>,
    pub(crate) drawing: bool,
    pub(crate) building_a_part: bool,
    /// Whether the last render of a module's screen returned nil.
    pub(crate) returned_nil: bool,
    /// What leads the key of each part a module screen draws, so a key names a part within its
    /// own drawing.
    pub(crate) lead: String,
    pub(crate) fence_hits: Vec<String>,
    /// Whether a fence ever cut an entry of this VM short.
    pub(crate) was_cut: bool,
    /// Whether the window laid the drawing out since this VM started.
    pub(crate) laid_out: bool,
    pub(crate) cleared: Vec<(String, String)>,
    pub(crate) settled: Vec<crate::fields::Submitted>,
    pub(crate) error: Option<Failure>,
    pub(crate) warnings: Vec<String>,
    pub(crate) spent_ms: f64,
}

pub(crate) type SharedDoors = Rc<RefCell<Doors>>;

/// What a screen opened over the window beside its part `anchor`, which only the finished render
/// tells the drawn key of.
pub(crate) enum Popover {
    Opened {
        anchor: String,
        beside: Box<dyn FnOnce(String) -> Vec<rune::El>>,
    },
    Placed(Vec<rune::El>),
}

/// An error the script raised, and whether the person closed the notice of it.
#[derive(Clone, Hash)]
pub(crate) struct Failure {
    pub(crate) text: String,
    pub(crate) closed: bool,
}

impl Failure {
    pub(crate) fn new(text: &str) -> Failure {
        Failure {
            text: text.to_owned(),
            closed: false,
        }
    }
}

/// How a dialog's body is shown now.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Shown {
    /// Whether attn checks the person's answer, so that its fields take no typing.
    pub(crate) is_held: bool,
}

/// An attn command a screen ran with `attn.run`, a write a screen ran with `store.put` or
/// `store.remove`, or an action a surface's node ran, and what takes its outcome. A surface's
/// action names the module that owns the surface.
pub(crate) struct Call {
    pub(crate) owner: Option<String>,
    pub(crate) command: String,
    pub(crate) args: Data,
    pub(crate) write: Option<Change>,
    pub(crate) agent: Option<Rc<str>>,
    pub(crate) pressed: bool,
    pub(crate) done: Done,
}

/// Takes a surface action's outcome and the reason given with it.
pub(crate) type SurfaceDone = Box<dyn FnOnce(&str, Option<String>)>;

pub(crate) enum Done {
    Script(Completer),
    Surface(SurfaceDone),
}

/// The part `key` asking for the keyboard, with a `ring` around it or not.
pub(crate) struct KeyboardAsk {
    pub(crate) key: String,
    pub(crate) ring: bool,
    /// Whether an agent's input led to it, which leaves the keyboard where the person types.
    pub(crate) agents: bool,
}

impl Doors {
    pub(crate) fn tokens(&self, dark: bool) -> attn_ui::Tokens {
        self.inks.tokens(dark)
    }

    /// Whether the keyboard is on a control, such as a button, which Space presses: on neither a
    /// field nor a part with keys of its own.
    pub(crate) fn on_a_control(&self, tx: &rune::Tx) -> bool {
        !tx.text_focused()
            && (tx.focused()).is_some_and(|key| {
                !self.key_owners.contains(key)
                    && !self.editors.contains_key(key)
                    && key != crate::host::rendered(&self.name)
                    && !(self.standing.values()).any(|controls| controls.hold(key))
            })
    }

    /// The key the screen's root is drawn under, when `key` is the root's own.
    pub(crate) fn root_drawn_as(&self, key: &str) -> Option<String> {
        (self.root.as_deref() == Some(key)).then(|| crate::host::rendered(&self.name))
    }

    /// The menus and popovers that mounted rows and heads hold open.
    pub(crate) fn standing_overlays(&self) -> impl Iterator<Item = &Overlay> {
        self.standing.values().flat_map(|c| c.overlays.iter())
    }

    pub(crate) fn has_modal(&self) -> bool {
        (self.popovers.iter().chain(self.standing_overlays())).any(|overlay| overlay.modal)
    }

    pub(crate) fn has_popover(&self) -> bool {
        !self.popovers.is_empty() || self.standing_overlays().next().is_some()
    }

    /// When the menu named `menu` opened, when it was open in the drawing before.
    pub(crate) fn menu_opened(&self, menu: &str) -> Option<i64> {
        let in_entries = (self.standing_overlays())
            .filter_map(|overlay| overlay.menu.as_ref())
            .find(|(name, _)| name == menu);
        (self.menus_were.get(menu).copied()).or(in_entries.map(|(_, opened)| *opened))
    }

    /// The element key of a part that the script keyed `key`, which handles keys of its own.
    pub(crate) fn own_keys(&mut self, key: &str) -> String {
        let at = self.part(key);
        self.key_owners.insert(at.clone());
        at
    }

    pub(crate) fn hear_changes(&mut self, choice: &str, change: Option<rune_luau::Press>) {
        match change {
            Some(change) => _ = self.changes.insert(choice.to_owned(), change),
            None => _ = self.changes.remove(choice),
        }
    }

    /// Takes back what the parts in `hidden`, which a render built and does not draw, asked of
    /// the keyboard and opened over the window.
    pub(crate) fn leave_out(&mut self, hidden: &[&El]) {
        let gone = crate::form::keys(hidden);
        let (keys, escapes, overlays) = match &mut self.entry {
            Some(entry) => (&mut entry.keys, &mut entry.escapes, &mut entry.overlays),
            None => (&mut self.keys, &mut self.field_keys, &mut self.popovers),
        };
        keys.retain(|keys| !gone.contains(&*keys.at));
        escapes.retain(|field| !gone.contains(&*field.at));
        overlays.retain(|overlay| !gone.contains(overlay.at.as_str()));
    }

    /// The key of the element of the part the script keyed `key`.
    pub(crate) fn part(&self, key: &str) -> String {
        format!("{}{key}", self.lead)
    }

    /// Keeps where a `ui.keys` drawn as `at` has its `children` among the title bar's rows: under
    /// `at` when it is `drawn_as_child`, its one child under another key, else as a container.
    pub(crate) fn shortcut_scope(&self, at: &str, children: &mut [El], drawn_as_child: bool) {
        let mut rows = self.rows.borrow_mut();
        let Some(rows) = rows.as_mut() else {
            return;
        };
        if drawn_as_child {
            let child = children[0].key_ref();
            if let Some(row) = rows.iter_mut().rfind(|row| Some(&*row.key) == child) {
                row.key = at.to_owned();
            }
            return;
        }
        let parts = (children.iter_mut().enumerate())
            .map(|(i, child)| {
                if child.key_ref().is_none() {
                    child.set_key(format!("{at}~{i}"));
                }
                child.key_ref().unwrap_or_default().to_owned()
            })
            .collect();
        rows.push(Row {
            key: at.to_owned(),
            parts,
        });
    }

    /// The parts of which the furthest right ends the drawing whose root is `root`, looked up
    /// through each shortcut scope that is all another holds.
    pub(crate) fn ends(&self, rows: &[Row], root: &str) -> Option<Vec<String>> {
        let last = |rows: &[Row], key: &str| rows.iter().rposition(|row| row.key == key);
        let mut at = last(rows, root)?;
        while self.key_owners.contains(&rows[at].key)
            && let [part] = &*rows[at].parts
            && self.key_owners.contains(part)
            && let Some(inner) = last(&rows[..at], part)
        {
            at = inner;
        }
        Some(rows[at].parts.clone())
    }

    /// Keeps that `step` frees a part of attn's in the title bar, and says whether the part is
    /// still drawn whole.
    pub(crate) fn before(&mut self, step: u32, frees: Frees) -> bool {
        let Some(taken) = self.bar_step else {
            return true;
        };
        self.gives_way.step(step, frees);
        taken < step
    }

    /// `attn.giveWay`: keeps the screen's own steps, and gives the highest one the title bar took.
    fn give_way(&mut self, asked: Asked) -> u32 {
        let Some(taken) = self.bar_step else {
            self.warn("attn.giveWay gives 0 here: only a screen in the title bar gives way");
            return 0;
        };
        self.gives_way.holds.push(asked.holds);
        for (at, hides) in asked.steps {
            let hidden = hides.map(|keys| {
                (keys.iter())
                    .map(|key| Frees::Part(self.part(key)))
                    .collect::<Vec<_>>()
            });
            (self.gives_way.steps.entry(at).or_default())
                .extend(hidden.unwrap_or_else(|| vec![Frees::Unknown]));
        }
        taken
    }

    pub(crate) fn canvas(&mut self, name: &str) -> Option<Shared> {
        if !self.canvases.contains_key(name) && self.canvases.len() >= fences::CANVASES {
            return None;
        }
        let (dark, drawn, inks) = (self.dark, self.drawn.clone(), self.inks.clone());
        let list = self
            .canvases
            .entry(name.to_owned())
            .or_insert_with(|| Rc::new(RefCell::new(List::new(drawn, inks))))
            .clone();
        list.borrow_mut().dark = dark;
        Some(list)
    }

    pub(crate) fn wipe_canvases(&self) {
        for list in self.canvases.values() {
            list.borrow_mut().clear();
        }
    }

    pub(crate) fn publish_canvases(&self) {
        for list in self.canvases.values() {
            list.borrow_mut().publish();
        }
    }

    /// Forgets the text of each name card that the last render stopped drawing, so it starts empty
    /// when it shows again.
    pub(crate) fn empty_closed_name_cards(&mut self) {
        if self.error.is_some() {
            return;
        }
        for field in std::mem::take(&mut self.name_cards_were).into_keys() {
            if !self.name_cards.contains_key(&field) {
                self.fields.remove(&field);
                self.cleared.push((self.name.clone(), field));
            }
        }
    }

    pub(crate) fn ask_keyboard(&mut self, key: String, ring: bool, agents: bool) {
        self.focus = Some(KeyboardAsk { key, ring, agents });
    }

    /// Answers the dialog that the screen draws with its yes, as its button does.
    pub(crate) fn answer_yes(&mut self) {
        self.calls.push(Call {
            owner: None,
            command: crate::body::ANSWER.to_owned(),
            args: Data::Map(BTreeMap::from([("button".to_owned(), Data::from("yes"))])),
            write: None,
            agent: input_tag::current(),
            pressed: input_tag::persons_press(),
            done: Done::Surface(Box::new(|_, _| {})),
        });
    }

    /// The title of the dialog that the screen draws.
    pub(crate) fn titled(&self) -> Option<String> {
        match &self.subject {
            Data::Map(subject) => subject.get("title")?.as_str().map(str::to_owned),
            _ => None,
        }
    }

    /// Has attn open the link `url` that was pressed in the screen's own text.
    pub(crate) fn open_link(&mut self, url: &str) {
        self.calls.push(Call {
            owner: None,
            command: "link.open".to_owned(),
            args: Data::Map(BTreeMap::from([("url".to_owned(), Data::from(url))])),
            write: None,
            agent: input_tag::current(),
            pressed: input_tag::persons_press(),
            done: Done::Surface(Box::new(|_, _| {})),
        });
    }

    /// Whether the screen asked for something that the host takes in its next poll.
    pub(crate) fn asks(&self) -> bool {
        !self.calls.is_empty()
            || !self.names_submitted.is_empty()
            || self.videos.asks()
            || self.asks_to_fill.is_some()
    }

    /// Forgets why each name card submitted since the last call was refused before, so that a
    /// refusal in the same words shows for the new name. Says whether there was any.
    pub(crate) fn forget_refusals(&mut self) -> bool {
        let submitted = std::mem::take(&mut self.names_submitted);
        for field in &submitted {
            if let Some(drawn) = self.name_cards.get_mut(field) {
                drawn.refused = None;
            }
        }
        !submitted.is_empty()
    }

    /// A field drew that takes the person's text, in the list's row or head being built or outside
    /// one.
    pub(crate) fn takes_text(&mut self, field: crate::nodes::FieldEscape) {
        self.key_owners.insert(field.at.to_string());
        match self.entry.as_mut() {
            Some(entry) => {
                entry.fields.insert(field.key().to_owned());
                entry.escapes.push(field);
            }
            None => self.field_keys.push(field),
        }
    }

    pub(crate) fn warn(&mut self, warning: &str) {
        if self.warnings.len() < fences::WARNINGS && !self.warnings.iter().any(|w| w == warning) {
            self.warnings.push(warning.to_owned());
        }
    }

    pub(crate) fn restart(&mut self) {
        self.videos.restart();
        *self = Doors {
            videos: std::mem::take(&mut self.videos),
            no_videos: self.no_videos.take(),
            size: self.size,
            dark: self.dark,
            fills_window: self.fills_window,
            view_only: self.view_only,
            hugs: self.hugs,
            body: self.body,
            inks: self.inks.clone(),
            references: self.references.clone(),
            unseen: self.unseen,
            name: std::mem::take(&mut self.name),
            subject: std::mem::take(&mut self.subject),
            standing: std::mem::take(&mut self.standing),
            opened: self.opened,
            sliders: std::mem::take(&mut self.sliders),
            ..Doors::default()
        };
    }
}

/// Binds `@attn/attn`: `attn.run(command, args)` runs one of attn's own commands or the module's,
/// and returns its outcome once it is carried out; `attn.now()` is the
/// time as RFC 3339 to the second; `attn.size()` is the size of the screen's drawing, and a render
/// that read it draws again when the size changes; `attn.focus(key)` hands the keyboard to the
/// screen's part keyed `key`, and `attn.scrollIntoView(key)` scrolls that part into view inside the
/// screen's own drawing, each once the handler's change is drawn; `attn.setText(key, text)` puts
/// `text` in the screen's `ui.field` or `ui.editor` keyed `key`, in a field all of it selected, so
/// typing replaces it, and in an editor with the caret at its start, and
/// after the handler waited on `attn.run` or a store write only if the person has not typed in that
/// field since the handler ran; `attn.text(key)` is the text of that field; `attn.subject()` is what the
/// screen was opened for, or nil; `attn.drawing()` names the drawing, the same across versions;
/// `attn.fillWindow(on)` asks the host to let the screen fill its window, which it does for a screen
/// that the person sees, `attn.fillsWindow()` is whether it does, and `attn.screenIdle(seconds)` is whether
/// the person has left the screen alone for that long: a render that reads either draws again when it
/// changes; `attn.dialog(options)` and `attn.confirm(options)` ask the person in a dialog of the
/// window and return the answer.
pub(crate) fn bind(
    host: &Host<'_>,
    doors: SharedDoors,
    screen: Rc<Screen>,
) -> mlua::Result<mlua::Table> {
    let m = host.lua().create_table()?;
    let at = screen.clone();
    m.raw_set(
        "now",
        host.lua().create_function(move |_, ()| Ok(at.now()))?,
    )?;
    let d = doors.clone();
    let boxed = screen.clone();
    m.raw_set(
        "size",
        host.lua().create_function(move |lua, ()| {
            boxed.read_box();
            let [w, h] = d.borrow().size;
            let t = lua.create_table()?;
            t.set("w", w)?;
            t.set("h", h)?;
            Ok(t)
        })?,
    )?;
    let bar_steps = host.lua().create_table_from(BAR_STEPS)?;
    bar_steps.set_readonly(true);
    m.raw_set("barSteps", bar_steps)?;
    let d = doors.clone();
    m.raw_set(
        "giveWay",
        host.lua().create_function(move |_, asked: Data| {
            let asked = Asked::of(&asked)?;
            let mut doors = d.borrow_mut();
            if !doors.drawing {
                return Err(mlua::Error::runtime(
                    "attn.giveWay: a screen calls it from render, while it draws",
                ));
            }
            Ok(doors.give_way(asked))
        })?,
    )?;
    let d = doors.clone();
    m.raw_set(
        "scrollIntoView",
        host.lua().create_function(move |_, key: String| {
            d.borrow_mut().reveal = Some(key);
            Ok(())
        })?,
    )?;
    let d = doors.clone();
    m.raw_set(
        "focus",
        host.lua().create_function(move |_, key: String| {
            let mut doors = d.borrow_mut();
            let part = doors.part(&key);
            doors.ask_keyboard(part, false, input_tag::current().is_some());
            Ok(())
        })?,
    )?;
    let typed_then = host.lua().create_table()?;
    let weak = host.lua().create_table()?;
    weak.raw_set("__mode", "k")?;
    typed_then.set_metatable(Some(weak))?;
    for (name, append) in [("setText", false), ("appendText", true)] {
        let d = doors.clone();
        let waited = typed_then.clone();
        m.raw_set(
            name,
            host.lua()
                .create_function(move |lua, (key, text): (String, String)| {
                    let mut d = d.borrow_mut();
                    if d.drawing {
                        return Err(mlua::Error::runtime(format!(
                            "attn.{name}(\"{key}\"): a screen changes a field from a handler, not while it draws"
                        )));
                    }
                    let typed = d.fields.get(&key).map_or(0, |field| field.typed);
                    let typed_then: Option<mlua::Table> = waited.raw_get(lua.current_thread())?;
                    if let Some(then) = typed_then
                        && then.raw_get::<Option<u64>>(key.as_str())?.unwrap_or(0) != typed
                    {
                        return Ok(false);
                    }
                    let edit = match append {
                        true => {
                            let was = d.fields.get(&key).map(|field| field.text());
                            rune::TextEdit::new(was.unwrap_or_default().into_owned() + &text)
                        }
                        false => {
                            let mut edit = rune::TextEdit::new(text);
                            edit.anchor = 0;
                            edit
                        }
                    };
                    (d.fields.entry(key.clone()).or_default()).put(edit.clone());
                    d.texts.push((key, edit));
                    Ok(true)
                })?,
        )?;
    }
    let d = doors.clone();
    m.raw_set(
        "subject",
        host.lua()
            .create_function(move |_, ()| Ok(d.borrow().subject.clone()))?,
    )?;
    let d = doors.clone();
    m.raw_set(
        "drawing",
        host.lua()
            .create_function(move |_, ()| Ok(d.borrow().name.clone()))?,
    )?;
    let d = doors.clone();
    m.raw_set(
        "text",
        host.lua().create_function(move |_, key: String| {
            let d = d.borrow();
            Ok((d.fields.get(&key)).map_or_else(String::new, |field| field.text().into_owned()))
        })?,
    )?;
    let d = doors.clone();
    m.raw_set(
        "canvas",
        host.lua().create_function(move |_, key: String| {
            if key.is_empty() {
                return Err(mlua::Error::runtime("attn.canvas(key): key is required"));
            }
            let list = d.borrow_mut().canvas(&key);
            list.map(Canvas).ok_or_else(|| {
                crate::canvas::limit(&format!(
                    "a screen draws on at most {} canvases",
                    fences::CANVASES
                ))
            })
        })?,
    )?;
    let d = doors.clone();
    m.raw_set(
        "everyFrame",
        host.lua().create_function(move |_, on: bool| {
            d.borrow_mut().animate = on;
            Ok(())
        })?,
    )?;
    let d = doors.clone();
    m.raw_set(
        "keyHeld",
        host.lua().create_function(move |_, name: String| {
            Ok(d.borrow().held.contains(&name.to_lowercase()))
        })?,
    )?;
    crate::video::bind(host.lua(), &m, doors.clone())?;
    let d = doors.clone();
    m.raw_set(
        "fillWindow",
        host.lua().create_function(move |_, on: bool| {
            let mut d = d.borrow_mut();
            if d.drawing {
                return Err(mlua::Error::runtime(
                    "attn.fillWindow: cannot call while drawing",
                ));
            }
            if d.fills_window.is_none() {
                d.warn("attn.fillWindow: ignored here. Works only in a tile or beside an ask");
                return Ok(());
            }
            d.asks_to_fill = Some(on);
            Ok(())
        })?,
    )?;
    let d = doors.clone();
    m.raw_set(
        "fillsWindow",
        host.lua()
            .create_function(move |_, ()| Ok(d.borrow().fills_window == Some(true)))?,
    )?;
    let d = doors.clone();
    m.raw_set(
        "viewOnly",
        host.lua()
            .create_function(move |_, ()| Ok(d.borrow().view_only))?,
    )?;
    let d = doors.clone();
    m.raw_set(
        "screenIdle",
        host.lua().create_function(move |_, seconds: f64| {
            if seconds.is_nan() || seconds <= 0.0 {
                return Err(mlua::Error::runtime("attn.screenIdle: seconds must be > 0"));
            }
            let mut d = d.borrow_mut();
            Ok(match d.drawing {
                true => d.idle.ask(seconds),
                false => d.idle.has_rested(seconds),
            })
        })?,
    )?;
    let waited = typed_then.clone();
    let run = host.async_function("attn.run", move |lua, args, done| {
        let mut args = args.into_iter();
        let command = match args.next() {
            Some(mlua::Value::String(name)) => name.to_string_lossy(),
            _ => {
                return Err(mlua::Error::runtime(
                    "attn.run(command, args): command is a name",
                ));
            }
        };
        let args = match args.next() {
            Some(table @ mlua::Value::Table(_)) => mlua::FromLua::from_lua(table, lua)?,
            _ => Data::Nil,
        };
        if is_drawing(&screen, &doors) {
            return Err(mlua::Error::runtime(format!(
                "attn.run(\"{command}\"): a screen runs a command from a handler, a timer or frame, not while it draws or orders a list"
            )));
        }
        let mut d = doors.borrow_mut();
        if d.acting.as_deref() == Some(command.as_str()) {
            return Err(mlua::Error::runtime(format!(
                "attn.run(\"{command}\"): a screen's action cannot run the id attn called it with"
            )));
        }
        keep_typed(lua, &waited, &d)?;
        d.calls.push(Call {
            owner: None,
            command,
            args,
            write: None,
            agent: input_tag::current(),
            pressed: input_tag::persons_press(),
            done: Done::Script(done),
        });
        Ok(())
    })?;
    m.raw_set("run", run.clone())?;
    let questions: mlua::Table = (host.lua())
        .load(include_str!("questions.luau"))
        .set_name("=@attn/attn")
        .call(run)?;
    for question in questions.pairs::<String, mlua::Function>() {
        let (name, ask) = question?;
        m.raw_set(name, ask)?;
    }
    m.set_readonly(true);
    host.register_module("@attn/attn", m)?;
    Ok(typed_then)
}

fn is_drawing(screen: &Screen, doors: &SharedDoors) -> bool {
    screen.drawing() || doors.borrow().building_a_part
}

/// Keeps how much the person had typed in each field when the handler that runs now first waits,
/// by which `attn.setText` leaves a field they typed in since.
fn keep_typed(lua: &mlua::Lua, typed_then: &mlua::Table, d: &Doors) -> mlua::Result<()> {
    if !d.handling {
        return Ok(());
    }
    let typed = lua.create_table()?;
    for (key, field) in &d.fields {
        typed.raw_set(key.as_str(), field.typed)?;
    }
    typed_then.raw_set(lua.current_thread(), typed)
}

pub(crate) fn parse_parts(fn_name: &str, values: &[mlua::Value]) -> mlua::Result<Path> {
    if values.is_empty() {
        return Err(mlua::Error::runtime(format!(
            "{fn_name}: path needs at least one part"
        )));
    }
    let mut path = Vec::with_capacity(values.len());
    for (i, value) in values.iter().enumerate() {
        match value {
            mlua::Value::Nil => {
                return Err(mlua::Error::runtime(format!(
                    "{fn_name}: part {} is nil",
                    i + 1
                )));
            }
            mlua::Value::String(text) => {
                let s = text.to_str()?;
                if s.is_empty() {
                    return Err(mlua::Error::runtime(format!(
                        "{fn_name}: part {} is empty",
                        i + 1
                    )));
                }
                path.push(s.to_owned());
            }
            _ => {
                return Err(mlua::Error::runtime(format!(
                    "{fn_name}: part {} is not text",
                    i + 1
                )));
            }
        }
    }
    Ok(path)
}

type ReadChange = fn(&mlua::Lua, mlua::MultiValue) -> mlua::Result<Change>;

/// What `store.put` and `store.remove` run.
pub(crate) fn bind_store_writes(
    host: &Host<'_>,
    screen: &Rc<Screen>,
    doors: SharedDoors,
    typed_then: mlua::Table,
) -> mlua::Result<(mlua::Function, mlua::Function)> {
    let write = |called: &'static str, read: ReadChange| {
        let (screen, doors, typed_then) = (screen.clone(), doors.clone(), typed_then.clone());
        host.async_function(called, move |lua, args, done| {
            let change = read(lua, args)?;
            if is_drawing(&screen, &doors) {
                return Err(mlua::Error::runtime(format!(
                    "{called}: a screen changes its data from a handler, a timer, or a task, not while it draws or orders a list"
                )));
            }
            let mut d = doors.borrow_mut();
            keep_typed(lua, &typed_then, &d)?;
            d.calls.push(Call {
                owner: None,
                command: String::new(),
                args: Data::Nil,
                write: Some(change),
                agent: input_tag::current(),
                pressed: input_tag::persons_press(),
                done: Done::Script(done),
            });
            Ok(())
        })
    };
    Ok((
        write("store.put", put_change)?,
        write("store.remove", remove_change)?,
    ))
}

fn put_change(lua: &mlua::Lua, args: mlua::MultiValue) -> mlua::Result<Change> {
    let mut values: Vec<mlua::Value> = args.into_iter().collect();
    if values.is_empty() {
        return Err(mlua::Error::runtime(
            "store.put: path needs at least one part",
        ));
    }
    if values.len() == 1 {
        let _ = parse_parts("store.put", &values)?;
        return Err(mlua::Error::runtime(
            "store.put: value is nil (use store.remove to clear a path)",
        ));
    }
    let value = values.pop().expect("checked len >= 2");
    let path = parse_parts("store.put", &values)?;
    if matches!(value, mlua::Value::Nil) {
        return Err(mlua::Error::runtime(
            "store.put: value is nil (use store.remove to clear a path)",
        ));
    }
    Ok(Change::put(path, mlua::FromLua::from_lua(value, lua)?))
}

fn remove_change(_: &mlua::Lua, args: mlua::MultiValue) -> mlua::Result<Change> {
    let values: Vec<mlua::Value> = args.into_iter().collect();
    Ok(Change::remove(parse_parts("store.remove", &values)?))
}
