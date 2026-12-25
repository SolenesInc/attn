//! One scripted tile in a native view of the phone app: each view owns a
//! `rune::embed::LayerHost` that runs the tile host with that view's tile alone. iOS drives a
//! [`View`] through the C functions in `ios.rs`, Android through the JNI methods in `android.rs`.
//! The tests drive one on any machine, over the host without a surface in `headless.rs`.

#![cfg(any(target_os = "ios", target_os = "android", test))]

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use attn_tile::store::Change;
use attn_tile::{
    AskPart, AsksOf, Called, Data, Given, HostDrawn, Keep, Kept, NoVideos, Outcome, Saved, Scripts,
};
use attn_ui::blocks::Stack;
use attn_ui::colors::scheme_for;
use attn_ui::system::{Button, RING_REACH, Type, words};
#[cfg(any(target_os = "ios", target_os = "android"))]
use rune::embed::{EmbedFrame, LayerHost};
use rune::{AppSpec, Cx, El, Key, KeyEvent, Mods, TouchPhase, Tx, Waker, col};
use serde_json::{Value, json};

use editor::Editor;
use pictures::Pictures;

#[cfg(not(any(target_os = "ios", target_os = "android")))]
use headless::{EmbedFrame, LayerHost};

#[cfg(target_os = "android")]
mod android;
mod editor;
#[cfg(not(any(target_os = "ios", target_os = "android")))]
mod headless;
#[cfg(target_os = "ios")]
mod ios;
mod pictures;
#[cfg(all(test, not(any(target_os = "ios", target_os = "android"))))]
mod tests;

const TILE: &str = "phone";
const SHOW_ASK: &str = "asks.show";
/// Where the home puts the answered asks that shown cards are about, which only `ui.ask` draws.
const ANSWERED: &str = "asks_answered";
/// What a card grows by while it shows a menu or popover, which draws inside the card's view.
/// attn's menu of how long to snooze an agent is 331 points tall, plus 8 points either side.
const POPOVER_ROOM: f32 = 350.0;

/// A module's screen: the module name and the script that starts it among the module's files.
struct Module {
    name: String,
    entry: String,
    files: Arc<BTreeMap<String, String>>,
    subject: Data,
}

/// What the phone knows of an ask that a screen draws.
struct Asked {
    subject: String,
    answered: bool,
}

pub struct Phone {
    scripts: Scripts<Phone, ()>,
    module: Option<Module>,
    fed: HashSet<Vec<String>>,
    asks: HashMap<String, Asked>,
    asks_moved: u64,
    now: String,
    dark: bool,
    shown: bool,
    update_ms: f64,
    asked: Vec<Value>,
    waiting: HashMap<String, Outcome>,
    saves: Vec<Saved>,
    fits: bool,
    height: f32,
    pictures: Pictures,
}

impl Phone {
    fn new(dark: bool, scale: f32) -> Phone {
        let mut scripts = Scripts::default();
        scripts.keep_fields(|phone: &mut Phone| phone.scripts.fields_mut());
        scripts.draw_asks(AsksOf {
            draw: ask_link,
            reads: |phone| phone.asks_moved,
        });
        scripts.play_no_videos(Some(NoVideos {
            said: "attn plays video on the Mac",
            opens_elsewhere: false,
        }));
        Phone {
            scripts,
            module: None,
            fed: HashSet::new(),
            asks: HashMap::new(),
            asks_moved: 0,
            now: String::new(),
            dark,
            shown: false,
            update_ms: 0.0,
            asked: Vec::new(),
            waiting: HashMap::new(),
            saves: Vec::new(),
            fits: false,
            height: 0.0,
            pictures: Pictures::new(scale),
        }
    }

    fn follow(&mut self, now: f64, tx: &mut Tx) -> bool {
        let shown: HashSet<()> = match self.shown {
            true => HashSet::from([()]),
            false => HashSet::new(),
        };
        if self.module.is_some() {
            self.tell_time();
        }
        let follow = self.scripts.follow(&shown, now, self.update_ms, tx);
        self.saves.extend(follow.saved);
        for called in follow.called {
            self.carry_out(called);
        }
        for report in self.scripts.reports() {
            if let Some(problem) = report.problem {
                log(&format!("{TILE}: {problem}"));
            }
        }
        self.pictures.settle() || follow.changed
    }

    /// Asks the phone app for the pictures the screen came to draw, `{"id", "picture"}`, which it
    /// answers with the `file` it saved each in.
    fn want_pictures(&mut self) {
        if !self.shown {
            return;
        }
        let turn = self.scripts.pictures_drawn();
        for src in (self.pictures).follow(turn, || self.scripts.pictures(&())) {
            let id = ask_id();
            self.pictures.ask(&id, &src);
            self.asked.push(json!({ "id": id, "picture": src }));
        }
    }

    fn tell_time(&mut self) {
        let ms = now_ms();
        self.scripts.set_now_ms(ms);
        let now = attn_tile::screen::instant(ms);
        if now != self.now {
            self.scripts.set_now(&now);
            self.now = now;
        }
    }

    /// A screen's `attn.run` or store write, which the phone app carries out and answers with
    /// [`Phone::answer`]. A command with a dot in its name is attn's own.
    fn carry_out(&mut self, called: Called<()>) {
        let Called {
            command,
            args,
            write,
            by,
            mut outcome,
            ..
        } = called;
        let id = ask_id();
        let mut ask = json!({ "id": id });
        if let Some(change) = write {
            ask["path"] = json!(change.path);
            if let Some(value) = &change.value {
                ask["value"] = value.to_json();
            }
        } else {
            let attns = command.contains('.');
            if attns && !by.pressed() {
                return outcome.needs_press(&command);
            }
            if !attns {
                outcome.run(&id);
            }
            ask["command"] = json!(command);
            ask["args"] = args.to_json();
            ask["unprompted"] = json!(!by.pressed());
        }
        self.asked.push(ask);
        self.waiting.insert(id, outcome);
    }

    /// Takes how what a screen asked ended, `{"id", "outcome", "reason"?, "result"?, "file"?}`.
    fn answer(&mut self, answer: &Value) {
        let away = answer["outcome"].as_str() == Some("unknown");
        let id = answer["id"].as_str().unwrap_or_default();
        if (self.pictures).answer(id, answer["file"].as_str(), away) {
            return;
        }
        let Some(outcome) = (answer["id"].as_str()).and_then(|id| self.waiting.remove(id)) else {
            return;
        };
        let reason = answer["reason"].as_str().map(str::to_owned);
        match answer["outcome"].as_str() {
            Some("ok") => match answer.get("result") {
                Some(result) if !result.is_null() => outcome.answered(data(result)),
                _ => outcome.ok(),
            },
            Some("refused") => outcome.refused(reason.unwrap_or_default()),
            _ => outcome.unknown(reason),
        }
    }

    /// Takes changes to the data of a module, or of attn under the name `attn`,
    /// `{"module", "reset": bool, "changes": [{"path": [...], "value"?: ...}]}`. A reset holds
    /// every item, and removes what the phone was given of that module before and it lacks.
    /// `{"saves": [...]}`, as [`View::take_saves`] gives them, is what another card on this phone
    /// saved of the data they both keep.
    fn feed(&mut self, fed: &Value) {
        if let Some(saves) = fed["saves"].as_array() {
            let text = |save: &Value, field| save[field].as_str().unwrap_or_default().to_owned();
            let saved = saves.iter().map(|save| Saved {
                profile: String::new(),
                module: text(save, "module"),
                name: text(save, "name"),
                value: save.get("value").map(data),
            });
            return self.scripts.hear_saved(saved.collect());
        }
        let mut changes = Vec::new();
        let mut put = HashSet::new();
        for change in fed["changes"].as_array().into_iter().flatten() {
            let path: Vec<String> = (change["path"].as_array().into_iter().flatten())
                .filter_map(|part| part.as_str().map(str::to_owned))
                .collect();
            if path.is_empty() {
                continue;
            }
            self.hear_ask(&path, change["value"]["subject"].as_str());
            match change.get("value") {
                Some(value) if !value.is_null() => {
                    put.insert(path.clone());
                    self.fed.insert(path.clone());
                    changes.push(Change::put(path, data(value)));
                }
                _ => {
                    self.fed.remove(&path);
                    changes.push(Change::remove(path));
                }
            }
        }
        if fed["reset"].as_bool() == Some(true) {
            self.pictures.ask_again();
            let gone: Vec<Vec<String>> = (self.fed.iter())
                .filter(|path| path.first().map(String::as_str) == fed["module"].as_str())
                .filter(|path| !put.contains(*path))
                .cloned()
                .collect();
            for path in gone {
                self.fed.remove(&path);
                self.hear_ask(&path, None);
                changes.push(Change::remove(path));
            }
        }
        changes.retain(|change| change.path.get(1).is_none_or(|slice| slice != ANSWERED));
        if !changes.is_empty() {
            self.scripts.apply(changes);
        }
    }

    /// Takes the subject of an ask that came to be open or answered, or none once it is not.
    fn hear_ask(&mut self, path: &[String], subject: Option<&str>) {
        let [_, slice, id] = path else { return };
        let answered = slice == ANSWERED;
        if !answered && slice != "asks" {
            return;
        }
        self.asks_moved += 1;
        if let Some(subject) = subject {
            let subject = subject.to_owned();
            self.asks.insert(id.clone(), Asked { subject, answered });
        } else if (self.asks.get(id)).is_some_and(|ask| ask.answered == answered) {
            self.asks.remove(id);
        }
    }

    /// Takes which data names of a module the phone keeps, and what it saved of them,
    /// `{"module": name, "names": {name: "window" | "machine"}, "saved": {name: value}}`.
    fn keep(&mut self, kept: &Value) {
        let module = kept["module"].as_str().unwrap_or_default().to_owned();
        let names = (kept["names"].as_object().into_iter().flatten())
            .filter_map(|(name, place)| {
                let keep = match place.as_str()? {
                    "window" => Keep::Window,
                    "machine" => Keep::Machine,
                    _ => return None,
                };
                Some((name.clone(), keep))
            })
            .collect();
        let unsaved = (self.scripts).keep("", Kept::from([(module, names)]), |_, name| {
            kept["saved"].get(name).map(data)
        });
        self.saves.extend(unsaved);
    }

    fn wanted_height(&self) -> f32 {
        if self.height == 0.0 || self.scripts.returned_nil(&()) {
            return 0.0;
        }
        let drawn = self.height + 2.0 * RING_REACH;
        match self.scripts.popovers(&()).is_empty() {
            true => drawn,
            false => drawn + POPOVER_ROOM,
        }
    }

    fn unused() -> Phone {
        unreachable!("a phone view's state comes from View::new")
    }
}

/// Names one thing a screen asked, among all that this app's screens ask: it is also the id of the
/// run on the home when the module's own command runs.
fn ask_id() -> String {
    static ASKED: AtomicU64 = AtomicU64::new(0);
    let asked = ASKED.fetch_add(1, Ordering::Relaxed);
    format!("card-{:x}-{asked}", now_ms())
}

#[allow(clippy::disallowed_methods)]
fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

/// A screen's `ui.ask`: what the ask is about, and a button that opens it on the phone's own page.
fn ask_link(phone: &Phone, part: &AskPart<()>) -> Option<HostDrawn> {
    let Asked { subject, answered } = phone.asks.get(part.ask)?;
    let t = scheme_for(None).colors(part.dark).ui;
    let ask = part.ask.to_owned();
    let label = if *answered {
        "See the answer"
    } else {
        "Answer"
    };
    let open: El = Button::new(label)
        .on_press(move |phone: &mut Phone, _: &mut Tx| {
            phone.asked.push(json!({
                "id": ask_id(), "command": SHOW_ASK, "args": { "id": ask }, "unprompted": false,
            }));
        })
        .build(&t)
        .key(format!("{}.open", part.key))
        .into();
    Some(
        Stack::apart()
            .key(part.key.to_owned())
            .w_full()
            .items_start()
            .child(
                words(subject.clone(), Type::Body, t.text_primary)
                    .w_full()
                    .wrap(),
            )
            .child(open)
            .into(),
    )
}

/// A card has no frame of its own: it draws on the page of the phone's chat, `page` in
/// `mobile/app/src/ui.ts`, as a card on the desktop draws on the chat's. The app lets the view
/// reach [`RING_REACH`] outside the card, so the ring of a focused field is not cut.
#[allow(clippy::disallowed_methods)]
fn on_page(card: El, dark: bool) -> El {
    let page = rune::color::hex(if dark { "#121211" } else { "#f6f6f4" });
    let around = col().w_full().h_full().padding(RING_REACH).child(card);
    match page {
        Some(page) => around.fill(page),
        None => around,
    }
}

fn view(phone: &Phone, cx: &mut Cx<Phone>) -> El {
    cx.labelled_buttons_keep_text();
    let body = phone.module.as_ref().map(|module| {
        phone.scripts.draw_screen(
            phone,
            &(),
            TILE,
            &module.name,
            &module.entry,
            &module.files,
            Some(phone.pictures.given()),
            Given {
                dark: phone.dark,
                subject: module.subject.clone(),
                reaches_out: phone.fits,
                bar_step: None,
            },
        )
    });
    let popovers = phone.scripts.popovers(&());
    if phone.fits {
        let card = col()
            .w_full()
            .on_layout_tx(|phone: &mut Phone, [_, _, _, h], tx: &mut Tx| {
                phone.height = h;
                tx.live_only();
            })
            .children(body);
        return on_page(card, phone.dark).children(popovers);
    }
    let t = scheme_for(None).colors(cx.system_dark()).ui;
    let tile = col().w_full().h_full().fill(t.bg_tile);
    tile.children(body).children(popovers)
}

fn poll(phone: &mut Phone, now: f64, tx: &mut Tx) -> bool {
    phone.follow(now, tx)
}

fn setup(phone: &mut Phone, waker: Waker) {
    phone.pictures.start(waker.clone());
    phone.scripts.set_waker(waker);
}

fn spec() -> AppSpec<Phone> {
    AppSpec {
        poll: Some(poll),
        setup: Some(setup),
        fonts: attn_ui::INTERFACE_FONTS,
        families: attn_ui::FAMILIES,
        ..AppSpec::new("attn-tile", (1.0, 1.0), Phone::unused, view)
    }
}

pub struct Frame {
    pub drew: bool,
    pub animating: bool,
    pub wake_after: Option<f64>,
    pub asked: bool,
    pub edited: bool,
    /// How tall the screen is, or 0 while its render returns nil.
    pub height: f32,
}

pub struct View {
    host: LayerHost<Phone>,
    editor: Option<Editor>,
}

impl View {
    fn new(host: LayerHost<Phone>) -> View {
        View { host, editor: None }
    }

    pub fn frame(&mut self) -> Frame {
        let EmbedFrame {
            drew,
            animating,
            wake_after_secs,
            cpu_us,
        } = self.host.frame();
        let phone = &mut self.host.runtime_mut().state;
        if drew {
            phone.update_ms = cpu_us as f64 / 1000.0;
        }
        phone.want_pictures();
        let editor = phone.scripts.fields_mut().focused().map(Editor::of);
        let edited = editor != self.editor;
        self.editor = editor;
        Frame {
            drew,
            animating,
            wake_after: wake_after_secs,
            asked: !phone.asked.is_empty() || !phone.saves.is_empty(),
            edited,
            height: phone.wanted_height(),
        }
    }

    pub fn resize(&mut self, w: f32, h: f32, scale: f32) {
        self.host.resize((w, h), scale);
        self.host
            .runtime_mut()
            .update(move |phone, _| phone.pictures.scale = scale);
    }

    pub fn touch(&mut self, id: u64, phase: i32, x: f32, y: f32, time: f64) {
        let phase = match phase {
            0 => TouchPhase::Started,
            1 => TouchPhase::Moved,
            2 => TouchPhase::Ended,
            _ => TouchPhase::Cancelled,
        };
        self.host.runtime_mut().touch(id, phase, x, y, time);
    }

    pub fn key(&mut self, name: &str, down: bool, shift: bool) {
        let Some(key) = key_named(name) else { return };
        let event = KeyEvent {
            key,
            mods: Mods {
                shift,
                ..Mods::default()
            },
        };
        let rt = self.host.runtime_mut();
        match down {
            true => rt.key(event),
            false => {
                rt.key_up(event);
            }
        }
    }

    /// Draws the screen at its own height, which each [`Frame`] reports, whatever the view's is.
    pub fn set_fits(&mut self, fits: bool) {
        self.host
            .runtime_mut()
            .update(move |phone, _| phone.fits = fits);
    }

    #[cfg(target_os = "android")]
    pub fn height(&self) -> f32 {
        self.host.runtime().state.wanted_height()
    }

    /// What the hidden native field shows once a frame says `edited`, as JSON
    /// `{"text", "start", "end"}`, or none while no field has the keyboard.
    pub fn editor(&self) -> Option<String> {
        self.editor.as_ref().map(Editor::json)
    }

    /// The person changed the hidden native field to `text`, with `start..end` selected.
    pub fn typed(&mut self, text: &str, start: usize, end: usize) {
        let now = Editor::new(text, start, end);
        if let Some(was) = self.editor.replace(now.clone()) {
            editor::change(self.host.runtime_mut(), &was, &now);
        } else {
            self.editor = None;
        }
    }

    pub fn leave_field(&mut self) {
        self.host.runtime_mut().update(|_, tx| tx.blur());
    }

    /// Where the caret of the field that has the keyboard is, `[x, y, w, h]`.
    pub fn caret(&self) -> Option<[f32; 4]> {
        self.host.runtime().ime_area
    }

    pub fn drags(&self, x: f32, y: f32) -> bool {
        self.host
            .runtime()
            .element_at(x, y)
            .is_some_and(|picked| attn_tile::drags(&picked))
    }

    pub fn shown(&mut self, shown: bool) {
        self.host.runtime_mut().update(move |phone, tx| {
            phone.shown = shown;
            if !shown {
                phone.follow(tx.clock(), tx);
                phone.saves.extend(phone.scripts.take_unsaved());
                phone.pictures.let_go();
            }
        });
    }

    pub fn set_dark(&mut self, dark: bool) {
        let rt = self.host.runtime_mut();
        rt.set_system_dark(dark);
        rt.update(move |phone, _| {
            phone.dark = dark;
        });
    }

    /// A module's screen to run: `name` is its module, `entry` is the
    /// screen's script among `files`, a JSON object of each file's path and text, and `subject`
    /// is the JSON of what the screen is about, or empty.
    pub fn set_module(
        &mut self,
        name: &str,
        entry: &str,
        files: &str,
        subject: &str,
    ) -> Result<(), String> {
        let files: BTreeMap<String, String> =
            serde_json::from_str(files).map_err(|e| e.to_string())?;
        let subject = match subject {
            "" => Data::Nil,
            subject => data(&serde_json::from_str(subject).map_err(|e| e.to_string())?),
        };
        let module = Module {
            name: name.to_owned(),
            entry: entry.to_owned(),
            files: Arc::new(files),
            subject,
        };
        self.host
            .runtime_mut()
            .update(move |phone, _| phone.module = Some(module));
        Ok(())
    }

    /// The module data the phone keeps, as [`Phone::keep`] takes it.
    pub fn set_kept(&mut self, kept: &str) -> Result<(), String> {
        let kept: Value = serde_json::from_str(kept).map_err(|e| e.to_string())?;
        self.host
            .runtime_mut()
            .update(move |phone, _| phone.keep(&kept));
        Ok(())
    }

    /// How something the screen asked ended, as [`Phone::answer`] takes it.
    pub fn answer(&mut self, answer: &str) -> Result<(), String> {
        let answer: Value = serde_json::from_str(answer).map_err(|e| e.to_string())?;
        self.host
            .runtime_mut()
            .update(move |phone, _| phone.answer(&answer));
        Ok(())
    }

    /// Changes to the data the screen reads, as [`Phone::feed`] takes them.
    pub fn feed(&mut self, fed: &str) -> Result<(), String> {
        let fed: Value = serde_json::from_str(fed).map_err(|e| e.to_string())?;
        self.host
            .runtime_mut()
            .update(move |phone, _| phone.feed(&fed));
        Ok(())
    }

    /// Module code's time per change since the view started, as markdown headed by `machine`.
    pub fn change_times(&self, machine: &str) -> String {
        let s = self.host.runtime().state.scripts.change_times();
        format!(
            "# attn module timing from real use\n\n{machine}\n\nModule code per change to attn's data: applying it, placing the agents it touched, and building the rows that moved, in milliseconds of the drawing thread.\n\n| Samples | Changes | Median ms | p99 ms | Worst ms |\n|---|---|---|---|---|\n| {} | {} | {:.3} | {:.3} | {:.3} |\n",
            s.samples, s.changes, s.median_ms, s.p99_ms, s.worst_ms
        )
    }

    /// What the script asked since the last call, or none: a JSON array of commands
    /// `{"id", "command", "args", "unprompted"}` and of writes to the module's data at the home
    /// `{"id", "path", "value"?}`, with no value to remove what is there. Each waits for
    /// [`View::answer`].
    pub fn take_asks(&mut self) -> Option<String> {
        let asked = std::mem::take(&mut self.host.runtime_mut().state.asked);
        (!asked.is_empty()).then(|| Value::Array(asked).to_string())
    }

    /// The data for the phone app to save since the last call, as a JSON array of
    /// `{"module", "name", "value"?}` with no value for a name that was removed, or none.
    pub fn take_saves(&mut self) -> Option<String> {
        let saves = std::mem::take(&mut self.host.runtime_mut().state.saves);
        (!saves.is_empty()).then(|| {
            Value::Array(
                (saves.into_iter())
                    .map(|saved| {
                        let mut save = json!({ "module": saved.module, "name": saved.name });
                        if let Some(value) = saved.value {
                            save["value"] = value.to_json();
                        }
                        save
                    })
                    .collect(),
            )
            .to_string()
        })
    }

    #[cfg(target_os = "android")]
    fn host_mut(&mut self) -> &mut LayerHost<Phone> {
        &mut self.host
    }
}

fn data(value: &Value) -> Data {
    match value {
        Value::Null => Data::Nil,
        Value::Bool(b) => Data::Bool(*b),
        Value::Number(n) => n.as_i64().map_or_else(
            || Data::Number(n.as_f64().unwrap_or_default()),
            Data::Integer,
        ),
        Value::String(s) => Data::String(s.clone()),
        Value::Array(items) => Data::List(items.iter().map(data).collect()),
        Value::Object(fields) => {
            Data::Map(fields.iter().map(|(k, v)| (k.clone(), data(v))).collect())
        }
    }
}

fn key_named(name: &str) -> Option<Key> {
    Some(match name {
        "Up" => Key::Up,
        "Down" => Key::Down,
        "Left" => Key::Left,
        "Right" => Key::Right,
        "Enter" => Key::Enter,
        "Escape" => Key::Escape,
        "Home" => Key::Home,
        "End" => Key::End,
        "PageUp" => Key::PageUp,
        "PageDown" => Key::PageDown,
        "Backspace" => Key::Backspace,
        "Delete" => Key::Delete,
        "Tab" => Key::Tab,
        "Space" => Key::Text(" ".to_owned()),
        text if text.chars().count() == 1 => Key::Text(text.to_owned()),
        _ => return None,
    })
}

pub(crate) fn log(line: &str) {
    #[cfg(target_os = "android")]
    android::logcat(line);
    #[cfg(not(target_os = "android"))]
    eprintln!("attn-tile {line}");
}
