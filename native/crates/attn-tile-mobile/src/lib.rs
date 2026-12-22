//! One scripted tile in a native view of the phone app: each view owns a
//! `rune::embed::LayerHost` that runs the tile host with that view's tile alone. iOS drives a
//! [`View`] through the C functions in `ios.rs`, Android through the JNI methods in `android.rs`.
//! The tests drive one on any machine, over the host without a surface in `headless.rs`.

#![cfg(any(target_os = "ios", target_os = "android", test))]

use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;

use attn_protocol::ViewPartScript;
use attn_tile::store::Change;
use attn_tile::{Ask, Called, Data, Given, Keep, Kept, Saved, Scripts};
use attn_ui::colors::scheme_for;
#[cfg(any(target_os = "ios", target_os = "android"))]
use rune::embed::{EmbedFrame, LayerHost};
use rune::{AppSpec, Cx, El, Key, KeyEvent, Mods, TouchPhase, Tx, Waker, col};
use serde_json::{Value, json};

#[cfg(not(any(target_os = "ios", target_os = "android")))]
use headless::{EmbedFrame, LayerHost};

#[cfg(target_os = "android")]
mod android;
#[cfg(not(any(target_os = "ios", target_os = "android")))]
mod headless;
#[cfg(target_os = "ios")]
mod ios;
#[cfg(all(test, not(any(target_os = "ios", target_os = "android"))))]
mod tests;

const TILE: &str = "phone";
const OPEN_AGENT: &str = "agent.open";
/// What `mobile/app/src/ModuleScreen.ts` opens an agent on.
const PHONE_OPENS: &str = "open";

/// A module's screen: the module name and the script that starts it among the module's files.
struct Module {
    name: String,
    entry: String,
    files: Arc<BTreeMap<String, String>>,
}

pub struct Phone {
    scripts: Scripts<Phone, ()>,
    script: Option<ViewPartScript>,
    module: Option<Module>,
    fed: HashSet<Vec<String>>,
    now: String,
    given: Given,
    given_version: u64,
    shown: bool,
    update_ms: f64,
    asked: Vec<Ask>,
    saves: Vec<Saved>,
}

impl Phone {
    fn new(dark: bool) -> Phone {
        Phone {
            scripts: Scripts::default(),
            script: None,
            module: None,
            fed: HashSet::new(),
            now: String::new(),
            given: Given {
                dark,
                ..Given::default()
            },
            given_version: 0,
            shown: false,
            update_ms: 0.0,
            asked: Vec::new(),
            saves: Vec::new(),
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
        (self.scripts).hear(&(), self.given_version, || self.given.values.clone());
        let follow = self.scripts.follow(&shown, now, self.update_ms, tx);
        self.asked
            .extend(follow.asked.into_iter().map(|asked| asked.ask));
        self.saves.extend(follow.saved);
        for called in follow.called {
            self.carry_out(called);
        }
        for report in self.scripts.reports() {
            if let Some(problem) = report.problem {
                log(&format!("{TILE}: {problem}"));
            }
        }
        follow.changed
    }

    #[allow(clippy::disallowed_methods)]
    fn tell_time(&mut self) {
        let ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as i64);
        self.scripts.set_now_ms(ms);
        let now = attn_tile::screen::instant(ms);
        if now != self.now {
            self.scripts.set_now(&now);
            self.now = now;
        }
    }

    /// A screen's `attn.run` or store write: the phone opens an agent through its own navigation,
    /// and does nothing else a screen asks yet.
    fn carry_out(&mut self, called: Called<()>) {
        let Called {
            command,
            args,
            write,
            unprompted,
            outcome,
            ..
        } = called;
        if let Some(change) = write {
            let name = if change.value.is_some() {
                "store.put"
            } else {
                "store.remove"
            };
            return outcome.refused(format!(
                "{name}: on the phone a screen writes only data with in = \"window\" or \"machine\"; the home's data is written on the desktop"
            ));
        }
        if unprompted && command == OPEN_AGENT {
            return outcome.needs_press(&command);
        }
        let id = match &args {
            Data::Map(fields) => fields.get("id").and_then(Data::as_str).map(str::to_owned),
            _ => None,
        };
        match (command.as_str(), id) {
            (OPEN_AGENT, Some(id)) if self.fed.contains(&session_path(&id)) => {
                self.asked.push(Ask::Run {
                    command: PHONE_OPENS.into(),
                    args,
                });
                outcome.ok();
            }
            (OPEN_AGENT, Some(id)) => outcome.refused(format!("No agent {id} on this phone")),
            (OPEN_AGENT, None) => {
                outcome.refused(format!("attn.run(\"{OPEN_AGENT}\") needs id, the agent's id"))
            }
            _ => outcome.refused(format!(
                "attn.run(\"{command}\"): on the phone a screen runs {OPEN_AGENT}; the rest of attn's commands run on the desktop"
            )),
        }
    }

    /// Takes changes to attn's data, `{"reset": bool, "changes": [{"path": [...], "value"?: ...}]}`.
    /// A reset holds every item, and removes what the phone was given before and it lacks.
    fn feed(&mut self, fed: &Value) {
        let mut changes = Vec::new();
        let mut put = HashSet::new();
        for change in fed["changes"].as_array().into_iter().flatten() {
            let path: Vec<String> = (change["path"].as_array().into_iter().flatten())
                .filter_map(|part| part.as_str().map(str::to_owned))
                .collect();
            if path.is_empty() {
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
            let gone: Vec<Vec<String>> = (self.fed.iter())
                .filter(|path| !put.contains(*path))
                .cloned()
                .collect();
            for path in gone {
                self.fed.remove(&path);
                changes.push(Change::remove(path));
            }
        }
        if !changes.is_empty() {
            self.scripts.apply(changes);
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

    fn unused() -> Phone {
        unreachable!("a phone view's state comes from View::new")
    }
}

fn session_path(id: &str) -> Vec<String> {
    ["attn", "sessions", id].map(str::to_owned).to_vec()
}

fn view(phone: &Phone, cx: &mut Cx<Phone>) -> El {
    let body = match (&phone.module, &phone.script) {
        (Some(module), _) => Some(phone.scripts.draw_screen(
            &(),
            TILE,
            &module.name,
            &module.entry,
            &module.files,
            None,
            Given {
                dark: phone.given.dark,
                ..Given::default()
            },
        )),
        (None, Some(script)) => Some(phone.scripts.draw(
            &(),
            TILE,
            script,
            phone.given_version,
            || phone.given.clone(),
        )),
        (None, None) => None,
    };
    let t = scheme_for(None).colors(cx.system_dark()).ui;
    col().w_full().h_full().fill(t.bg_tile).children(body)
}

fn poll(phone: &mut Phone, now: f64, tx: &mut Tx) -> bool {
    phone.follow(now, tx)
}

fn setup(phone: &mut Phone, waker: Waker) {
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
}

pub struct View {
    host: LayerHost<Phone>,
}

impl View {
    fn new(host: LayerHost<Phone>) -> View {
        View { host }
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
        Frame {
            drew,
            animating,
            wake_after: wake_after_secs,
            asked: !phone.asked.is_empty() || !phone.saves.is_empty(),
        }
    }

    pub fn resize(&mut self, w: f32, h: f32, scale: f32) {
        self.host.resize((w, h), scale);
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
            }
        });
    }

    pub fn set_dark(&mut self, dark: bool) {
        let rt = self.host.runtime_mut();
        rt.set_system_dark(dark);
        rt.update(move |phone, _| {
            phone.given.dark = dark;
            phone.given_version += 1;
        });
    }

    pub fn set_script(&mut self, file: &str, source: &str) {
        let script = ViewPartScript {
            file: file.to_owned(),
            source: source.to_owned(),
        };
        self.host
            .runtime_mut()
            .update(move |phone, _| phone.script = Some(script));
    }

    /// A module's screen to run in place of a view's script: `name` is its module, `entry` is the
    /// screen's script among `files`, a JSON object of each file's path and text.
    pub fn set_module(&mut self, name: &str, entry: &str, files: &str) -> Result<(), String> {
        let files: BTreeMap<String, String> =
            serde_json::from_str(files).map_err(|e| e.to_string())?;
        let module = Module {
            name: name.to_owned(),
            entry: entry.to_owned(),
            files: Arc::new(files),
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

    /// Changes to attn's data the screen reads, as [`Phone::feed`] takes them.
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

    /// `{"values": {...}, "answers": {...}, "commands": [...]}`, as the view's doors give them.
    pub fn set_given(&mut self, given: &str) -> Result<(), String> {
        let given: Value = serde_json::from_str(given).map_err(|e| e.to_string())?;
        let map = |name: &str| -> BTreeMap<String, Data> {
            given[name]
                .as_object()
                .map(|fields| fields.iter().map(|(k, v)| (k.clone(), data(v))).collect())
                .unwrap_or_default()
        };
        let (values, answers) = (map("values"), map("answers"));
        let commands: Vec<String> = given["commands"]
            .as_array()
            .map(|names| {
                names
                    .iter()
                    .filter_map(|n| n.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default();
        self.host.runtime_mut().update(move |phone, _| {
            phone.given.values = values;
            phone.given.answers = answers;
            phone.given.commands = commands;
            phone.given_version += 1;
        });
        Ok(())
    }

    /// What the script asked since the last call, as a JSON array, or none when it asked nothing.
    pub fn take_asks(&mut self) -> Option<String> {
        let asked = std::mem::take(&mut self.host.runtime_mut().state.asked);
        (!asked.is_empty()).then(|| {
            Value::Array(
                asked
                    .iter()
                    .map(|ask| match ask {
                        Ask::Answer { name, value } => {
                            json!({ "kind": "answer", "name": name, "value": value.to_json() })
                        }
                        Ask::Run { command, args } => {
                            json!({ "kind": "run", "command": command, "args": args.to_json() })
                        }
                    })
                    .collect(),
            )
            .to_string()
        })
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
