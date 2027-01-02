//! One scripted tile in a native view of the phone app: each view owns a
//! `rune::embed::LayerHost` that runs the tile host with that view's tile alone. iOS drives a
//! [`View`] through the C functions in `ios.rs`, Android through the JNI methods in `android.rs`.
//! The tests drive one on any machine, over the host without a surface in `headless.rs`.

#![cfg(any(target_os = "ios", target_os = "android", test))]

use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use attn_tile::store::Change;
use attn_tile::{
    AGENT_MESSAGE, AskPart, AsksOf, Called, Data, GardenAsk, Given, MESSAGE_NEEDS_A_PRESS,
    MESSAGE_OUT_OF_VIEW, NoVideos, Outcome, Scripts,
};
use attn_ui::blocks::Stack;
use attn_ui::colors::scheme_for;
use attn_ui::system::{Button, RING_REACH, Type, words};
use base64::Engine;
use base64::prelude::BASE64_STANDARD;
#[cfg(any(target_os = "ios", target_os = "android"))]
use rune::embed::{EmbedFrame, LayerHost};
use rune::{
    AppSpec, Cx, El, Key, KeyEvent, Mods, Pick, SubtreeCaptureOptions, TouchPhase, Tx, Waker, col,
};
use serde_json::{Value, json};

use editor::Editor;
use palms::Palms;
use picture_of_screen::{Due, PictureOfScreen};
use pictures::Pictures;
use references::OnPhone;
use seeds::Seeds;

#[cfg(not(any(target_os = "ios", target_os = "android")))]
use headless::{EmbedFrame, LayerHost};

#[cfg(target_os = "android")]
mod android;
mod editor;
#[cfg(not(any(target_os = "ios", target_os = "android")))]
mod headless;
#[cfg(target_os = "ios")]
mod ios;
mod palms;
mod picture_of_screen;
mod pictures;
mod references;
mod seeds;
#[cfg(test)]
#[cfg(not(any(target_os = "ios", target_os = "android")))]
mod tests;

#[cfg(test)]
mod board_tests;

const TILE: &str = "phone";
const PAGE: &str = "page";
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
    /// What this view has asked the home for of the module's split data.
    wanted: HashSet<Vec<String>>,
    asks: HashMap<String, Asked>,
    asks_moved: u64,
    now: String,
    dark: bool,
    shown: bool,
    update_ms: f64,
    asked: Vec<Value>,
    waiting: HashMap<String, Outcome>,
    fits: bool,
    view_only: bool,
    height: f32,
    pictures: Pictures,
    seeds: Seeds,
    picture: PictureOfScreen,
    /// What the screen is to do once it runs and has its module's data, for its script's `action`.
    act: Option<String>,
    /// The modules whose data arrived, which can be before the screen itself does.
    heard: HashSet<String>,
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
            wanted: HashSet::new(),
            asks: HashMap::new(),
            asks_moved: 0,
            now: String::new(),
            dark,
            shown: false,
            update_ms: 0.0,
            asked: Vec::new(),
            waiting: HashMap::new(),
            fits: false,
            view_only: true,
            height: 0.0,
            pictures: Pictures::new(scale),
            seeds: Seeds::default(),
            picture: PictureOfScreen::default(),
            act: None,
            heard: HashSet::new(),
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
        self.act(tx);
        for called in follow.called {
            self.carry_out(called);
        }
        self.picture_for_messages(now, tx);
        self.refuse_whole_seeds(tx);
        for report in self.scripts.reports() {
            if let Some(problem) = report.problem {
                log(&format!("{TILE}: {problem}"));
            }
        }
        self.pictures.settle() || follow.changed
    }

    fn act(&mut self, tx: &mut Tx) {
        let has_data =
            (self.module.as_ref()).is_some_and(|module| self.heard.contains(&module.name));
        if !(self.shown && has_data && self.scripts.runs(&())) {
            return;
        }
        if let Some(action) = self.act.take() {
            self.scripts
                .act(&(), &action, Data::Map(Default::default()), tx);
            tx.wake_after(Duration::ZERO);
        }
    }

    /// Asks the phone app for what the screen reads of its module's split data,
    /// `{"id", "wants": [["items", "page"]]}`.
    fn want_withheld(&mut self) {
        let missed = self.scripts.take_missed().into_iter();
        let new = missed.filter(|path| self.wanted.insert(path.clone()));
        let wants: Vec<Value> = new.map(|path| json!(path[1..])).collect();
        if !wants.is_empty() {
            self.asked.push(json!({ "id": ask_id(), "wants": wants }));
        }
    }

    fn want_seeds(&mut self) {
        if !self.shown {
            return;
        }
        let wanted = self.scripts.seeds_wanted();
        let wanted = wanted.into_iter().map(|(_, wanted)| wanted).collect();
        self.asked.extend(self.seeds.ask(wanted, ask_id));
    }

    /// Answers each new `read.seed` with an error, because the phone app does not ask the home for one.
    fn refuse_whole_seeds(&mut self, tx: &mut Tx) {
        let lists = [
            "checks",
            "notes",
            "children",
            "parents",
            "related",
            "references",
            "files",
        ];
        let lists = lists.map(|name| (name.to_owned(), Data::List(Vec::new())));
        let rest = [
            ("notes_total".to_owned(), Data::Integer(0)),
            ("error".to_owned(), Data::from("Could not read the seed")),
        ];
        let refused = Data::Map(lists.into_iter().chain(rest).collect());
        let wanted = self.scripts.whole_seeds_wanted();
        let changes: Vec<Change> = (wanted.iter())
            .flat_map(|(_, wanted)| wanted.asked.iter().map(move |ask| (ask, &wanted.given)))
            .filter(|(ask, given)| !given.contains(ask))
            .map(|(ask, _)| Change::put(ask.path(), refused.clone()))
            .collect();
        if !changes.is_empty() {
            self.scripts.apply(changes);
            tx.wake_after(std::time::Duration::ZERO);
        }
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

    /// Pictures the screen for the messages that go with one, once it stands still.
    fn picture_for_messages(&mut self, now: f64, tx: &mut Tx) {
        let writes = self.scripts.fields_mut().focused().is_some();
        let asks = match self.picture.due(now, writes) {
            Due::Nothing => return,
            Due::After(secs) => return tx.wake_after(Duration::from_secs_f64(secs)),
            Due::Now(asks) => asks,
        };
        let sharp = SubtreeCaptureOptions::new().scale(self.picture.scale());
        tx.capture_subtree_with(PAGE, sharp, move |phone: &mut Phone, taken, _| {
            let png = taken.and_then(|pixels| pixels.to_png().map_err(|err| err.to_string()));
            let taken = match png {
                Ok(png) => json!({ "png": BASE64_STANDARD.encode(png) }),
                Err(why) => json!({ "unpictured": why }),
            };
            let pictures = asks.iter().map(|id| json!({ "id": id, "taken": taken }));
            phone.asked.extend(pictures);
        });
    }

    /// A screen's `attn.run` or store write, which the phone app carries out and answers with
    /// [`Phone::answer`]. A command with a dot in its name is attn's own.
    fn carry_out(&mut self, called: Called<()>) {
        let Called {
            command,
            args,
            write,
            pressed,
            mut outcome,
            ..
        } = called;
        let is_message = write.is_none() && command == AGENT_MESSAGE;
        if is_message && !pressed {
            return outcome.refused(MESSAGE_NEEDS_A_PRESS);
        }
        if is_message && !self.shown {
            return outcome.refused(MESSAGE_OUT_OF_VIEW);
        }
        let id = ask_id();
        let mut ask = json!({ "id": id });
        if let Some(change) = write {
            ask["path"] = json!(change.path);
            if let Some(value) = &change.value {
                ask["value"] = value.to_json();
            }
        } else {
            let attns = command.contains('.');
            if !attns {
                outcome.run(&id);
            }
            ask["command"] = json!(command);
            ask["args"] = args.to_json();
        }
        if is_message && ask["args"]["picture"] == true && !self.view_only {
            ask["awaits_picture"] = json!(true);
            self.picture.wait_for(id.clone());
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
        if let Some(change) = self.seeds.answer(answer) {
            self.scripts.apply(vec![change]);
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
    /// `"garden": true` says that seeds changed, so what the screen read of them is asked for again.
    fn feed(&mut self, fed: &Value) {
        if fed["garden"] == true || (fed["reset"] == true && fed["module"] == "attn") {
            self.seeds.garden_changed();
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
            if change["withheld"] == true {
                put.insert(path.clone());
                self.fed.insert(path.clone());
                changes.push(Change::withhold(path));
                continue;
            }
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
            for path in &gone {
                self.fed.remove(path);
                self.hear_ask(path, None);
            }
            changes.splice(0..0, gone.into_iter().map(Change::remove));
        }
        changes.retain(|change| change.path.get(1).is_none_or(|slice| slice != ANSWERED));
        if !changes.is_empty() {
            self.scripts.apply(changes);
        }
        self.heard.extend(fed["module"].as_str().map(str::to_owned));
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

#[expect(
    clippy::disallowed_methods,
    reason = "the phone's library does not link attn-app, whose reads give an answer this clock"
)]
fn topmost_under(
    tx: &mut Tx,
    at: [f32; 2],
    answer: impl FnOnce(&mut Phone, Option<rune::Picked>, &mut Tx) + 'static,
) {
    let asked = tx.clock;
    tx.element_at(at[0], at[1], move |phone: &mut Phone, touched, tx| {
        tx.clock = asked;
        answer(phone, touched, tx);
    });
}

#[expect(
    clippy::disallowed_methods,
    reason = "the phone's library reads the wall clock itself: it does not link attn-client"
)]
fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

/// A screen's `ui.ask`: what the ask is about, and a button that opens it on the phone's own page.
fn ask_link(phone: &Phone, part: &AskPart<()>) -> Option<El> {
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
                "id": ask_id(), "command": SHOW_ASK, "args": { "id": ask },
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
            .child(open),
    )
}

/// What the phone shows has no frame of its own: it draws on the page of the phone's chat, `page`
/// in `mobile/app/src/ui.ts`, as a card on the desktop draws on the chat's.
#[expect(
    clippy::disallowed_methods,
    reason = "matches mobile/app/src/ui.ts chat page background directly"
)]
fn on_page(shown: El, dark: bool) -> El {
    let page = rune::color::hex(if dark { "#121211" } else { "#f6f6f4" });
    let page = page.unwrap_or_else(|| scheme_for(None).colors(dark).ui.bg_tile);
    shown.key(PAGE).w_full().h_full().fill(page)
}

/// The app lets the view reach [`RING_REACH`] outside the card, so the ring of a focused field is
/// not cut.
#[expect(
    clippy::disallowed_methods,
    reason = "reserves outer padding for focus rings outside the card"
)]
fn with_room_for_rings(card: El) -> El {
    col().padding(RING_REACH).child(card)
}

fn view(phone: &Phone, cx: &mut Cx<Phone>) -> El {
    cx.labelled_buttons_keep_text();
    let ink = scheme_for(None).colors(phone.dark).ui.text_primary;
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
                fills_window: None,
                view_only: phone.view_only,
                body_held: None,
                hugs: false,
                references: Some(Rc::new(OnPhone { ink })),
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
        return on_page(with_room_for_rings(card), phone.dark).children(popovers);
    }
    on_page(col().children(body), phone.dark).children(popovers)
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

/// A finger or a pen on the screen, as the phone says it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Contact {
    pub id: u64,
    /// 0 as it lands, 1 as it moves, 2 as it lifts and 3 as the phone takes it away.
    pub phase: i32,
    pub x: f32,
    pub y: f32,
    pub time: f64,
    pub pen: bool,
    /// How wide it is in points, or 0 when the phone does not say.
    pub size: f32,
}

pub struct View {
    host: LayerHost<Phone>,
    editor: Option<Editor>,
    palms: Palms,
}

impl View {
    fn new(host: LayerHost<Phone>) -> View {
        View {
            host,
            editor: None,
            palms: Palms::default(),
        }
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
        phone.want_seeds();
        phone.want_withheld();
        let editor = phone.scripts.fields_mut().focused().map(Editor::of);
        let edited = editor != self.editor;
        self.editor = editor;
        Frame {
            drew,
            animating,
            wake_after: wake_after_secs,
            asked: !phone.asked.is_empty(),
            edited,
            height: phone.wanted_height(),
        }
    }

    pub fn resize(&mut self, w: f32, h: f32, scale: f32) {
        self.host.resize((w, h), scale);
        self.host.runtime_mut().update(move |phone, _| {
            phone.pictures.scale = scale;
            phone.picture.resized((w, h), scale);
        });
    }

    /// A finger or pen that landed, moved or lifted, unless it is the palm of a hand that writes.
    pub fn contact(&mut self, contact: Contact) {
        let surface = contact.phase == 0
            && (self.host.runtime())
                .element_at_with(contact.x, contact.y, Pick::new().interactive(true))
                .is_some_and(|picked| attn_tile::touches(&picked));
        for heard in self.palms.sort(contact, surface) {
            let id = heard.id & !attn_tile::PEN | if heard.pen { attn_tile::PEN } else { 0 };
            self.touch(id, heard.phase, heard.x, heard.y, heard.time);
        }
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
    /// `view_only` tells the screen that it may change nothing, as a bot's details are drawn.
    pub fn set_fits(&mut self, fits: bool, view_only: bool) {
        self.host.runtime_mut().update(move |phone, _| {
            phone.fits = fits;
            phone.view_only = view_only;
        });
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
                phone.pictures.let_go();
                phone.picture.let_go();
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

    /// Has the screen's script do `action` once, when it runs and has its module's data.
    pub fn act(&mut self, action: &str) {
        let action = action.to_owned();
        self.host
            .runtime_mut()
            .update(move |phone, _| phone.act = Some(action));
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
    /// `{"id", "command", "args"}` and of writes to the module's data at the home
    /// `{"id", "path", "value"?}`, with no value to remove what is there. Each waits for
    /// [`View::answer`]. A message that `awaits_picture` is followed by `{"id", "taken"}` with its
    /// picture, unless the person leaves the screen before it is taken. A person's tap or hold on a
    /// word that may name a seed or a session is `{"id", "named", "held", "at"}`, which no script
    /// can ask and which waits for nothing.
    pub fn take_asks(&mut self) -> Option<String> {
        let asked = std::mem::take(&mut self.host.runtime_mut().state.asked);
        (!asked.is_empty()).then(|| Value::Array(asked).to_string())
    }

    /// Only the writes of [`View::take_asks`], for a hidden view, whose other asks wait until it
    /// shows again.
    pub fn take_writes(&mut self) -> Option<String> {
        let asked = &mut self.host.runtime_mut().state.asked;
        let writes: Vec<Value> = (asked.extract_if(.., |ask| ask.get("path").is_some())).collect();
        (!writes.is_empty()).then(|| Value::Array(writes).to_string())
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
