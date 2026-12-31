use crate::wire::mac;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use attn_app::Action;
use attn_protocol::{
    Desktop, DesktopPane, FsChangedMessage, InitialStateMessage, Profile,
    ProfileArrangementChangedMessage, ProfileID, Session,
};
use attn_testkit::tree::{pane, row};
use attn_testkit::{Answer, Daemon, Target, World};
use serde_json::{Value, json};

mod agent;
mod attndoc;
mod boards;
mod links;
mod live;
mod long_lines;
mod mode;
mod new_note;
mod note_picker;
mod profile_switch;
mod refine;
mod review;
mod saves;

/// The next-review key, which moves to the next edit or suggestion waiting in a note.
fn next_review() -> &'static str {
    if crate::wire::mac() {
        "alt+n"
    } else {
        "mod+alt+."
    }
}

pub(super) const NOTEBOOK: &str = "/home/me/attn-notebook";
const DESKTOP: &str = "work/desktop_1";

/// The notebook folder the daemon serves: files by root-relative path, and the live documents
/// editors hold open on them.
#[derive(Clone, Default)]
pub(super) struct Disk(Arc<Mutex<BTreeMap<String, String>>>, Arc<Mutex<LiveDocs>>);

/// The daemon's live documents, as far as the app sees them: each open is a client of its file's
/// document; an op made against the current rev applies at once and is confirmed to every client,
/// and the file holds every applied op, as the daemon's write-out does a moment later. An op made
/// against an older rev is refused: a test that types against another writer holds the app's op
/// and confirms it as the daemon would have transformed it.
#[derive(Default)]
struct LiveDocs {
    revs: BTreeMap<String, i64>,
    applied_ops: BTreeMap<String, BTreeMap<String, Value>>,
    clients: BTreeMap<String, Vec<String>>,
    opened: u64,
    sent: u64,
    hold: bool,
    held: Vec<Value>,
    refusing: usize,
    /// The splices each edit's revert makes, by edit id, as the daemon's kernel works them out.
    reverts: BTreeMap<String, Value>,
    /// Each document's suggestions, by id, as the daemon holds them.
    suggestions: BTreeMap<String, BTreeMap<String, Value>>,
    /// Whether `doc_collab_get` reports an active Collab session so live-doc suites attach on open.
    collab: bool,
    /// The next refinements the daemon refuses, as one past the running-calls limit.
    refusing_refines: usize,
}

fn doc_of(path: &str) -> String {
    format!("doc:{path}")
}

fn spliced(text: &str, splices: &[Value]) -> String {
    let mut text = text.to_owned();
    for s in splices {
        let at = s["at"].as_u64().unwrap_or(0) as usize;
        let del = s["del"].as_u64().unwrap_or(0) as usize;
        text.replace_range(at..at + del, s["ins"].as_str().unwrap_or(""));
    }
    text
}

fn hash(content: &str) -> String {
    let sum = content
        .bytes()
        .fold(7u64, |h, b| h.wrapping_mul(31).wrapping_add(b.into()));
    format!("h{sum:x}")
}

impl Disk {
    pub(super) fn with(files: &[(&str, &str)]) -> Disk {
        let disk = Disk::default();
        for (path, content) in files {
            disk.put(path, content);
        }
        disk
    }

    fn enable_collab(&self) {
        self.1.lock().unwrap().collab = true;
    }

    fn normalize_live_path(raw: &str) -> String {
        raw.strip_prefix(&format!("{NOTEBOOK}/"))
            .unwrap_or(raw)
            .to_owned()
    }

    fn put(&self, path: &str, content: &str) {
        self.0.lock().unwrap().insert(path.into(), content.into());
    }

    pub(super) fn get(&self, path: &str) -> Option<String> {
        self.0.lock().unwrap().get(path).cloned()
    }

    /// Applies `op` to the live document at `path` as its next rev, made `by` an edit or by the
    /// user, and answers the `live_doc_ops` each of its clients gets.
    fn sequence(&self, path: &str, op: Value, by: Option<Value>) -> Vec<Value> {
        let mut entry = json!({ "kind": "splices", "op": op });
        if let Some(by) = by {
            entry["edit"] = by;
        }
        self.sequence_entry(path, entry)
    }

    /// Takes `entry` as the live document's next rev, applying its op's splices to the file,
    /// and answers the `live_doc_ops` each of its clients gets.
    fn sequence_entry(&self, path: &str, mut entry: Value) -> Vec<Value> {
        let text = spliced(
            &self.get(path).unwrap_or_default(),
            entry["op"]["splices"]
                .as_array()
                .map_or(&[][..], Vec::as_slice),
        );
        self.put(path, &text);
        let mut live = self.1.lock().unwrap();
        let rev = live.revs.entry(path.to_owned()).or_default();
        *rev += 1;
        entry["rev"] = json!(*rev);
        if let Some(op_id) = entry
            .get("op")
            .and_then(|op| op.get("id"))
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty())
        {
            live.applied_ops
                .entry(path.to_owned())
                .or_default()
                .insert(op_id.to_owned(), entry.clone());
        }
        live.clients
            .get(path)
            .into_iter()
            .flatten()
            .map(|client| json!({ "event": "live_doc_ops", "doc": doc_of(path), "client": client, "entries": [entry] }))
            .collect()
    }

    /// Another writer's splices on the live document at `path`: an agent's edit, sent to every
    /// client of the document.
    fn write_as_agent(&self, world: &mut World, path: &str, splices: Value) {
        let id = {
            let mut live = self.1.lock().unwrap();
            live.sent += 1;
            live.sent
        };
        let base = self.1.lock().unwrap().revs.get(path).copied().unwrap_or(0);
        let op = json!({ "id": format!("agent-{id}"), "base": base, "client": "attn", "splices": splices });
        let edit = json!({ "id": format!("e-{id}"), "author": { "kind": "agent", "session_id": "s-a", "name": "Agent a" },
            "activity": "File write", "at": "2026-12-05T20:00:00Z" });
        for ops in self.sequence(path, op, Some(edit)) {
            world.daemon.emit(ops);
        }
        world.settle();
    }

    /// Holds the ops the app sends until `confirm_held` answers each.
    fn hold_ops(&self) {
        self.1.lock().unwrap().hold = true;
    }

    /// Confirms the oldest op the app sent while held, applied as `splices`: the op as the
    /// daemon transformed it over what landed since its base.
    fn confirm_held(&self, world: &mut World, path: &str, splices: Value) {
        let held = self.1.lock().unwrap().held.remove(0);
        let base = self.1.lock().unwrap().revs.get(path).copied().unwrap_or(0);
        let op = json!({ "id": held["op"]["id"], "base": base, "client": held["client"], "splices": splices });
        for ops in self.sequence(path, op, None) {
            world.daemon.emit(ops);
        }
        world.settle();
    }

    /// The ops the app sent that wait for `confirm_held`.
    fn held(&self) -> Vec<Value> {
        self.1.lock().unwrap().held.clone()
    }

    fn serve_live(&self, daemon: &Daemon) {
        let disk = self.clone();
        daemon.on("doc_collab_get", move |req| {
            let raw = req["path"].as_str().unwrap_or("");
            let active = disk.1.lock().unwrap().collab;
            let host = req.get("host").and_then(Value::as_str).filter(|h| !h.is_empty());
            let mut reply = json!({
                "event": "doc_collab_result",
                "ok": true,
                "path": raw,
                "collab": if active {
                    json!({
                        "active": true,
                        "profile_id": "work",
                        "policy": "suggest_on_yours",
                        "collaborators": [{ "kind": "agent", "session_id": "s-a", "name": "Agent a" }]
                    })
                } else {
                    json!({ "active": false })
                }
            });
            if let Some(h) = host {
                reply["host"] = json!(h);
            }
            reply
        });
        let disk = self.clone();
        daemon.on("live_doc_open", move |req| {
            let path = Self::normalize_live_path(req["path"].as_str().unwrap_or(""));
            let Some(text) = disk.get(&path) else {
                return json!({ "event": "live_doc_snapshot", "success": false, "error": format!("{path} does not exist") });
            };
            let mut live = disk.1.lock().unwrap();
            live.opened += 1;
            let client = format!("c{}", live.opened);
            live.clients.entry(path.clone()).or_default().push(client.clone());
            let rev = live.revs.get(&path).copied().unwrap_or(0);
            let mut document = json!({ "text": text });
            if live.collab {
                document["collab"] = json!({
                    "active": true,
                    "profile_id": "work",
                    "policy": "suggest_on_yours",
                    "collaborators": [{ "kind": "agent", "session_id": "s-a", "name": "Agent a" }]
                });
            }
            let mut snap = json!({ "event": "live_doc_snapshot", "success": true, "doc": doc_of(&path), "path": path,
                "client": client, "rev": rev, "document": document });
            if let Some(pending_id) = req
                .get("pending_op_id")
                .and_then(Value::as_str)
                .filter(|id| !id.is_empty())
            {
                let applied = live
                    .applied_ops
                    .get(&path)
                    .is_some_and(|ops| ops.contains_key(pending_id));
                snap["pending_op_applied"] = json!(applied);
            }
            snap
        });
        let disk = self.clone();
        daemon.on("live_doc_op", move |req| {
            let path = req["doc"].as_str().unwrap_or("").trim_start_matches("doc:").to_owned();
            let client = req["client"].as_str().unwrap_or("").to_owned();
            {
                let mut live = disk.1.lock().unwrap();
                if live.refusing > 0 {
                    live.refusing -= 1;
                    return vec![json!({ "event": "live_doc_refused", "doc": doc_of(&path), "client": client,
                        "op_id": req["op"]["id"], "error": "the daemon could not keep it: disk full" })];
                }
                if live.hold {
                    live.held.push(req.clone());
                    return Vec::new();
                }
                if let Some(op_id) = req["op"]["id"].as_str()
                    && let Some(existing) = live.applied_ops.get(&path).and_then(|ops| ops.get(op_id)).cloned()
                {
                    return vec![json!({ "event": "live_doc_ops", "doc": doc_of(&path), "client": client, "entries": [existing] })];
                }
                let rev = live.revs.get(&path).copied().unwrap_or(0);
                if req["op"]["base"].as_i64() != Some(rev) {
                    return vec![json!({ "event": "live_doc_refused", "doc": doc_of(&path), "client": client,
                        "op_id": req["op"]["id"], "error": format!("base {} is behind rev {rev}", req["op"]["base"]) })];
                }
            }
            let mut op = req["op"].clone();
            op["client"] = json!(client);
            disk.sequence(&path, op, None)
        });
        let disk = self.clone();
        daemon.on("live_doc_review", move |req| {
            let path = req["doc"]
                .as_str()
                .unwrap_or("")
                .trim_start_matches("doc:")
                .to_owned();
            req["edits"]
                .as_array()
                .into_iter()
                .flatten()
                .flat_map(|edit| {
                    disk.sequence_entry(&path, json!({ "kind": "review", "edit_id": edit }))
                })
                .collect::<Vec<Value>>()
        });
        let disk = self.clone();
        daemon.on("live_doc_revert", move |req| {
            let path = req["doc"].as_str().unwrap_or("").trim_start_matches("doc:").to_owned();
            let edit = req["edit"].as_str().unwrap_or("").to_owned();
            let Some(splices) = disk.1.lock().unwrap().reverts.remove(&edit) else {
                return vec![json!({ "event": "live_doc_refused", "doc": doc_of(&path), "client": req["client"],
                    "error": format!("revert {edit}: edit {edit} is reviewed") })];
            };
            let base = disk.1.lock().unwrap().revs.get(&path).copied().unwrap_or(0);
            let op = json!({ "id": format!("revert-{edit}"), "base": base, "client": req["client"], "splices": splices });
            disk.sequence_entry(&path, json!({ "kind": "revert", "edit_id": edit, "op": op }))
        });
        let disk = self.clone();
        daemon.on("live_doc_close", move |req| {
            let path = req["doc"]
                .as_str()
                .unwrap_or("")
                .trim_start_matches("doc:")
                .to_owned();
            if let Some(clients) = disk.1.lock().unwrap().clients.get_mut(&path) {
                clients.retain(|c| req["client"] != json!(c));
            }
        });
    }

    /// The clients each live document has open.
    fn live_clients(&self, path: &str) -> usize {
        self.1.lock().unwrap().clients.get(path).map_or(0, Vec::len)
    }

    pub(super) fn serve(&self, daemon: &Daemon) {
        let disk = self.clone();
        daemon.on("fs_list", move |req| {
            let folder = req["path"].as_str().unwrap_or("");
            let prefix = if folder.is_empty() { String::new() } else { format!("{folder}/") };
            let mut entries = BTreeMap::new();
            for path in disk.0.lock().unwrap().keys() {
                let Some(rest) = path.strip_prefix(&prefix) else { continue };
                let (name, is_dir) = match rest.split_once('/') {
                    Some((dir, _)) => (dir, true),
                    None => (rest, false),
                };
                entries.insert(name.to_owned(), json!({
                    "path": format!("{prefix}{name}"), "name": name, "is_dir": is_dir, "size": 1,
                }));
            }
            json!({ "event": "fs_list_result", "success": true, "entries": entries.into_values().collect::<Vec<_>>() })
        });
        let disk = self.clone();
        daemon.on("fs_read", move |req| {
            let path = req["path"].as_str().unwrap_or("");
            match disk.get(path) {
                Some(content) => json!({ "event": "fs_read_result", "success": true,
                    "result": { "path": path, "content": content, "hash": hash(&content) } }),
                None => json!({ "event": "fs_read_result", "success": false,
                    "error": format!("fsdoc: {path} not found") }),
            }
        });
        let disk = self.clone();
        daemon.on("fs_write", move |req| {
            let path = req["path"].as_str().unwrap_or("").to_owned();
            let content = req["content"].as_str().unwrap_or("").to_owned();
            let current = disk.get(&path).map(|c| hash(&c));
            if req.get("base_hash").and_then(Value::as_str).map(str::to_owned) != current {
                return json!({ "event": "fs_write_result", "success": true,
                    "result": { "path": path, "conflict": true, "current_hash": current.unwrap_or_default() } });
            }
            disk.put(&path, &content);
            json!({ "event": "fs_write_result", "success": true,
                "result": { "path": path, "conflict": false, "hash": hash(&content) } })
        });
        self.serve_live(daemon);
        self.serve_refine(daemon);
        daemon.on("notebook_backlinks", |req| {
            let entries = if req["path"] == "knowledge/index.md" {
                json!([{ "path": "journal/2026-11-14.md", "title": "Friday", "size": 10 }])
            } else {
                json!([])
            };
            json!({ "event": "notebook_backlinks_result", "success": true, "entries": entries })
        });
    }
}

fn start(disk: &Disk) -> World {
    start_with(disk, None)
}

/// The window the app runs in: its size, and the text size the `uiScale` setting asks for.
#[derive(Clone, Copy)]
struct Window {
    size: (f32, f32),
    text: f32,
}

const WIDE: Window = Window {
    size: (1600.0, 900.0),
    text: 1.0,
};

/// The smallest window a person works in, with the largest text the app offers.
const SMALLEST: Window = Window {
    size: (800.0, 600.0),
    text: 1.5,
};

pub(super) fn start_with(disk: &Disk, tree: Option<Value>) -> World {
    start_in(disk, tree, WIDE)
}

fn start_in(disk: &Disk, tree: Option<Value>, window: Window) -> World {
    let mut settings = BTreeMap::new();
    settings.insert("notebook.root.effective".to_owned(), NOTEBOOK.to_owned());
    settings.insert("uiScale".to_owned(), window.text.to_string());
    let daemon = Daemon::scripted().state(InitialStateMessage {
        selected_profile_id: Some(ProfileID::new("work")),
        profiles: Some(vec![Profile {
            id: ProfileID::new("work"),
            name: "Work".into(),
            current_desktop_id: DESKTOP.into(),
            ..Profile::default()
        }]),
        settings: Some(settings),
        sessions: Some(vec![Session {
            id: attn_protocol::SessionID::new("s-a"),
            label: "Agent a".into(),
            directory: "/work/a".into(),
            profile_id: ProfileID::new("work"),
            ..Session::default()
        }]),
        desktops: Some(vec![desktop(
            tree.clone().unwrap_or_else(|| row(vec![pane("a")])),
            1,
        )]),
        ..InitialStateMessage::new()
    });
    disk.serve(&daemon);
    daemon.on("fs_watch", |req| {
        let root = req["root"].as_str().unwrap_or("");
        json!({ "event": "fs_watch_result", "success": true, "root": format!("/private{root}") })
    });
    daemon.on(
        "fs_unwatch",
        |req| json!({ "event": "fs_unwatch_result", "success": true, "root": req["root"] }),
    );
    daemon.on(
        "desktop_update_tile",
        |_| json!({ "event": "profile_action_result", "success": true }),
    );
    daemon.on(
        "desktop_dock_tile",
        |_| json!({ "event": "profile_action_result", "success": true }),
    );
    daemon.on("doc_block_open", |_| {
        json!({ "event": "doc_block_snapshot", "success": false, "error": "not a block document" })
    });
    let mut world = World::start_sized(daemon, window.size);
    if tree.is_some() {
        world.open_desktop();
    }
    world
}

fn desktop(tree: Value, revision: i64) -> Desktop {
    Desktop {
        id: DESKTOP.into(),
        profile_id: ProfileID::new("work"),
        name: "Desktop 1".into(),
        shortcut_slot: Some(1),
        order_key: "1".into(),
        tree_json: tree.to_string(),
        active_pane_id: "a".into(),
        panes: vec![DesktopPane {
            desktop_id: DESKTOP.into(),
            pane_id: "a".into(),
            runtime_id: attn_protocol::TerminalID::new("r-a"),
            session_id: attn_protocol::SessionID::new("s-a"),
            kind: attn_protocol::LayoutPaneKind::Agent,
            ..DesktopPane::default()
        }],
        revision,
        ..Desktop::default()
    }
}

fn profile() -> Profile {
    Profile {
        id: ProfileID::new("work"),
        name: "Work".into(),
        current_desktop_id: DESKTOP.into(),
        ..Profile::default()
    }
}

pub(super) fn arrange(world: &mut World, tree: Value, revision: i64) {
    world.daemon.emit(ProfileArrangementChangedMessage {
        profile: profile(),
        desktops: vec![desktop(tree, revision)],
        ..ProfileArrangementChangedMessage::new()
    });
    world.settle();
}

pub(super) fn editor_tile(id: &str, params: &str) -> Value {
    json!({ "type": "tile", "tile_id": id, "tile_kind": "notebook", "tile_params": params })
}

pub(super) fn open_fullscreen(world: &mut World) {
    world
        .automate("run", json!({ "name": "notebook.openFullscreen" }))
        .unwrap();
    world.settle();
}

/// Shows the files pane of the surface keyed `surface`, as the button on its bar does.
fn show_files(world: &mut World, surface: &str) {
    world.gesture(|d| d.click(Target::key(format!("{surface}.fold.tree"))));
}

pub(super) fn type_at_end(world: &mut World, words: &str) {
    world.gesture(|d| {
        d.click(Target::key("notebook.editor"));
        d.press("mod+down");
        d.type_text(words);
    });
}

const INDEX: &str =
    "---\ntype: hub\n---\n# Index\n\n## Areas\n\nSee [Friday](/journal/2026-11-14.md).\n";

#[test]
fn the_notebook_opens_its_index_with_its_kind_outline_and_the_notes_that_link_to_it() {
    let disk = Disk::with(&[
        ("knowledge/index.md", INDEX),
        ("journal/2026-11-14.md", "# Friday\n"),
    ]);
    let mut world = start(&disk);

    open_fullscreen(&mut world);

    let screen = world.screen();
    assert_eq!(
        screen.get(Target::key("notebook.title")).name.as_deref(),
        Some("Notebook")
    );
    assert_eq!(
        screen
            .get(Target::key("notebook.document.title"))
            .name
            .as_deref(),
        Some("index")
    );
    assert_eq!(
        screen
            .get(Target::key("notebook.editor.line.0.fm.0"))
            .name
            .as_deref(),
        Some("type hub"),
        "the note's card names its kind:\n{screen}"
    );
    assert!(
        screen
            .find(Target::role("navigation").name("Notebook files"))
            .is_none(),
        "the files pane waits until it is asked for"
    );
    assert_eq!(
        world.daemon.sent_of("fs_read")[0]["path"],
        "knowledge/index.md"
    );
    assert!(world.daemon.sent_of("fs_read")[0].get("root").is_none());

    show_files(&mut world, "notebook");
    let screen = world.screen();
    let files = screen.get(Target::key("notebook.files"));
    assert_eq!(
        (files.role.as_str(), files.name.as_deref()),
        ("navigation", Some("Notebook files"))
    );
    assert!(
        screen.scrolled(Target::key("notebook.files")).is_some(),
        "the landmark is what scrolls"
    );
    assert!(screen.find(Target::role("button").name("Index")).is_some());
    assert!(screen.find(Target::role("button").name("Areas")).is_some());
    assert!(screen.find(Target::role("button").name("Friday")).is_some());

    show_files(&mut world, "notebook");
    assert!(
        world
            .screen()
            .find(Target::role("navigation").name("Notebook files"))
            .is_none()
    );
    show_files(&mut world, "notebook");
    world.gesture(|d| d.click(Target::role("button").name("Friday")));
    assert_eq!(
        world
            .screen()
            .get(Target::key("notebook.document.title"))
            .name
            .as_deref(),
        Some("2026-11-14")
    );
    world.advance(Duration::from_secs(1));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn an_edit_saves_itself_against_the_version_it_read_and_overwrites_a_changed_file_only_when_asked()
{
    let disk = Disk::with(&[("plan.md", PLAN)]);
    let mut world = start_with(
        &disk,
        Some(row(vec![pane("a"), editor_tile("n", PLAN_ON_A_FOLDER)])),
    );
    let status = |world: &World| {
        world
            .screen()
            .find(Target::key("notebook.tile.n.status"))
            .and_then(|n| n.name.clone())
    };

    type_at_end_of_tile(&mut world, "Typed in attn.");
    assert_eq!(status(&world).as_deref(), Some("Unsaved…"));
    assert!(world.daemon.sent_of("fs_write").is_empty());
    world.advance(Duration::from_millis(700));
    let writes = world.daemon.sent_of("fs_write");
    assert_eq!(writes.len(), 1);
    assert_eq!(writes[0]["base_hash"], hash(PLAN));
    assert!(
        disk.get("plan.md").unwrap().contains("Typed in attn."),
        "{:?}",
        disk.get("plan.md")
    );
    assert_eq!(status(&world).as_deref(), Some("Saved"));
    world.advance(Duration::from_millis(2500));
    assert_eq!(status(&world), None);

    disk.put("plan.md", "changed elsewhere\n");
    type_at_end_of_tile(&mut world, " More.");
    world.advance(Duration::from_millis(700));
    let screen = world.screen();
    assert!(
        screen
            .find(Target::role("alert").name("This file changed on disk since you opened it."))
            .is_some()
            || screen
                .find(Target::key("notebook.tile.n.document.conflict"))
                .is_some()
    );
    assert_eq!(disk.get("plan.md").as_deref(), Some("changed elsewhere\n"));

    world.gesture(|d| d.click(Target::role("button").name("Overwrite anyway")));
    let last = world.daemon.sent_of("fs_write").pop().unwrap();
    assert_eq!(last["base_hash"], hash("changed elsewhere\n"));
    let saved = disk.get("plan.md").unwrap();
    assert!(
        saved.contains("Typed in attn.") && saved.contains(" More."),
        "{saved}"
    );
    assert!(
        world
            .screen()
            .find(Target::key("notebook.tile.n.document.conflict"))
            .is_none()
    );
    world.advance(Duration::from_millis(2500));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn an_editor_tile_on_a_folder_follows_the_disk_but_keeps_an_unsaved_edit() {
    let disk = Disk::with(&[("knowledge/index.md", INDEX)]);
    let params = r#"{"root":"/work/a","path":"knowledge/index.md"}"#;
    let mut world = start_with(&disk, Some(row(vec![pane("a"), editor_tile("n", params)])));
    show_files(&mut world, "notebook.tile.n");
    world.gesture(|d| d.click(Target::key("notebook.tile.n.file.knowledge")));
    let lists = |world: &World, folder: &str| {
        world
            .daemon
            .sent_of("fs_list")
            .iter()
            .filter(|r| r["path"].as_str().unwrap_or("") == folder)
            .count()
    };
    let (reads, roots, folders) = (
        world.daemon.sent_of("fs_read").len(),
        lists(&world, ""),
        lists(&world, "knowledge"),
    );

    disk.put(
        "knowledge/index.md",
        &format!("{INDEX}appended while open\n"),
    );
    disk.put("knowledge/new.md", "# New\n");
    world.daemon.emit(FsChangedMessage {
        paths: vec!["knowledge/index.md".into()],
        origin: "agent".into(),
        root: "/private/work/a".into(),
        ..FsChangedMessage::new()
    });
    world.settle();
    assert_eq!(world.daemon.sent_of("fs_read").len(), reads + 1);
    assert_eq!(
        (lists(&world, ""), lists(&world, "knowledge")),
        (roots + 1, folders + 1),
        "the root and the open folder list again"
    );
    assert!(
        world
            .screen()
            .find(Target::key("notebook.tile.n.file.knowledge/new.md"))
            .is_some()
    );
    assert!(editor_text(&world, "notebook.tile.n.editor").contains("appended while open"));

    type_at_end_of_tile(&mut world, "mine");
    disk.put("knowledge/index.md", "someone else\n");
    world.daemon.emit(FsChangedMessage {
        paths: vec![],
        origin: "agent".into(),
        root: "/private/work/a".into(),
        ..FsChangedMessage::new()
    });
    world.settle();
    assert_eq!(
        world.daemon.sent_of("fs_read").len(),
        reads + 1,
        "an unsaved edit is never read over"
    );

    let (lists_before, reads_before) = (
        world.daemon.sent_of("fs_list").len(),
        world.daemon.sent_of("fs_read").len(),
    );
    world.daemon.emit(FsChangedMessage {
        paths: vec![],
        origin: "agent".into(),
        root: "/somewhere/else".into(),
        ..FsChangedMessage::new()
    });
    world.settle();
    assert_eq!(
        (
            world.daemon.sent_of("fs_list").len(),
            world.daemon.sent_of("fs_read").len()
        ),
        (lists_before, reads_before),
        "a change under another root is not ours"
    );
    world.advance(Duration::from_millis(700));
    world.advance(Duration::from_millis(2500));
    assert!(world.runtime_is_at_rest());
}

const PLAN: &str = "# Plan\n\nShip it.\n";
const PLAN_ON_A_FOLDER: &str = r#"{"root":"/work/a","path":"plan.md"}"#;

fn type_at_end_of_tile(world: &mut World, words: &str) {
    world.gesture(|d| {
        d.click(Target::key("notebook.tile.n.editor"));
        d.press("mod+down");
        d.type_text(words);
    });
}

#[test]
fn an_editor_tile_docks_beside_the_agent_on_its_folder_unless_that_is_the_notebook_or_nothing() {
    let disk = Disk::default();
    let mut world = start_with(&disk, Some(row(vec![pane("a")])));
    for (directory, params) in [
        ("/work/a", Some(r#"{"root":"/work/a"}"#)),
        ("  /work/b  ", Some(r#"{"root":"/work/b"}"#)),
        (NOTEBOOK, None),
        ("", None),
    ] {
        world.daemon.emit(attn_protocol::SessionsUpdatedMessage {
            sessions: Some(vec![Session {
                id: attn_protocol::SessionID::new("s-a"),
                label: "Agent a".into(),
                directory: directory.into(),
                profile_id: ProfileID::new("work"),
                ..Session::default()
            }]),
            ..attn_protocol::SessionsUpdatedMessage::new()
        });
        world.settle();
        world
            .automate("run", json!({ "name": "notebook.openTile" }))
            .unwrap();
        world.settle();
        let dock = world.daemon.sent_of("desktop_dock_tile").pop().unwrap();
        assert_eq!(dock["tile_kind"], "notebook");
        assert_eq!(dock["edge"], "right");
        assert_eq!(dock["tile_share"], 0.4);
        assert!(
            dock["tile_id"]
                .as_str()
                .unwrap()
                .starts_with("notebook-tile-")
        );
        assert_eq!(
            dock.get("tile_params").and_then(Value::as_str),
            params,
            "{directory:?}"
        );
    }
    assert!(world.runtime_is_at_rest());
}

#[test]
fn an_editor_tile_opened_from_home_is_shown_and_types_into_its_finder_when_the_arrangement_comes_first()
 {
    let disk = Disk::default();
    let mut world = start_with(&disk, Some(row(vec![pane("a")])));
    world.daemon.on(
        "desktop_show_leaf",
        |_| json!({ "event": "profile_action_result", "success": true }),
    );
    world.gesture(|d| d.click(Target::key("sidebar.home")));
    assert!(world.screen().find(Target::key("home")).is_some());
    world
        .daemon
        .answer_in_turn("desktop_dock_tile", [Answer::Hold]);
    world
        .automate("run", json!({ "name": "notebook.openTile" }))
        .unwrap();
    world.settle();
    let dock = world.daemon.sent_of("desktop_dock_tile").pop().unwrap();
    let tile = dock["tile_id"].as_str().unwrap().to_owned();
    let params = dock["tile_params"].as_str().unwrap_or("").to_owned();
    let docked = || row(vec![pane("a"), editor_tile(&tile, &params)]);
    arrange(&mut world, docked(), 2);
    world.daemon.reply_to(
        &dock,
        json!({ "event": "profile_action_result", "success": true }),
    );
    arrange(&mut world, docked(), 3);

    let shown = world.daemon.sent_of("desktop_show_leaf").pop().unwrap();
    assert_eq!(shown["desktop_id"], dock["desktop_id"]);
    assert_eq!(shown["leaf_id"], dock["tile_id"]);
    assert!(world.screen().find(Target::key("home")).is_none());
    assert_eq!(
        world.screen().focused().and_then(|n| n.key).as_deref(),
        Some("notebook.finder.field")
    );
    world.gesture(|d| d.press("escape"));
    assert!(
        world
            .screen()
            .find(Target::key("notebook.finder.field"))
            .is_none(),
        "Escape closes the finder"
    );
}

#[test]
fn an_editor_tile_on_a_folder_watches_it_reads_through_it_and_lists_no_backlinks() {
    let disk = Disk::with(&[("plan.md", PLAN), ("notes.md", "# Notes\n")]);
    let params = r#"{"root":"/work/a","path":"plan.md"}"#;
    let mut world = start_with(&disk, Some(row(vec![pane("a"), editor_tile("n", params)])));

    let watches = world.daemon.sent_of("fs_watch");
    assert_eq!(watches.len(), 1);
    assert_eq!(watches[0]["root"], "/work/a");
    let read = world.daemon.sent_of("fs_read").pop().unwrap();
    assert_eq!(read["path"], "plan.md");
    let screen = world.screen();
    assert_eq!(
        screen
            .get(Target::key("notebook.tile.n.document.title"))
            .name
            .as_deref(),
        Some("plan")
    );
    assert!(world.daemon.sent_of("notebook_backlinks").is_empty());

    show_files(&mut world, "notebook.tile.n");
    assert!(
        world
            .screen()
            .find(Target::key("notebook.tile.n.backlinks"))
            .is_none()
    );
    world.gesture(|d| d.click(Target::key("notebook.tile.n.file.notes.md")));
    let read = world.daemon.sent_of("fs_read").pop().unwrap();
    assert_eq!(read["root"], "/private/work/a");
    let update = world.daemon.sent_of("desktop_update_tile").pop().unwrap();
    assert_eq!(update["tile_id"], "n");
    assert_eq!(
        update["tile_params"],
        r#"{"path":"notes.md","root":"/work/a"}"#
    );

    arrange(&mut world, row(vec![pane("a")]), 2);
    let unwatch = world.daemon.sent_of("fs_unwatch");
    assert_eq!(unwatch.len(), 1);
    assert_eq!(unwatch[0]["root"], "/private/work/a");
    world.advance(Duration::from_secs(1));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn an_edit_made_just_before_an_editor_tile_on_a_folder_leaves_the_screen_is_saved_or_comes_back_with_its_conflict()
 {
    let disk = Disk::with(&[("plan.md", PLAN)]);
    let tile = || editor_tile("n", PLAN_ON_A_FOLDER);
    let mut world = start_with(&disk, Some(row(vec![pane("a"), tile()])));
    world.gesture(|d| {
        d.click(Target::key("notebook.tile.n.editor"));
        d.type_text("Typed before leaving. ");
    });

    arrange(&mut world, row(vec![pane("a")]), 2);
    assert!(
        disk.get("plan.md")
            .unwrap()
            .contains("Typed before leaving.")
    );

    arrange(&mut world, row(vec![pane("a"), tile()]), 3);
    let editor = world.screen().get(Target::key("notebook.tile.n.editor"));
    assert!(
        editor
            .value
            .as_deref()
            .unwrap_or("")
            .contains("Typed before leaving."),
        "{editor:?}"
    );

    world.gesture(|d| {
        d.click(Target::key("notebook.tile.n.editor"));
        d.type_text("Again. ");
    });
    disk.put("plan.md", "changed on disk\n");
    arrange(&mut world, row(vec![pane("a")]), 4);
    assert_eq!(disk.get("plan.md").as_deref(), Some("changed on disk\n"));
    assert_eq!(
        world
            .screen()
            .find(Target::key("notice.text"))
            .and_then(|n| n.name)
            .as_deref(),
        Some("Could not save plan.md: it changed on disk")
    );
    arrange(&mut world, row(vec![pane("a"), tile()]), 5);
    let screen = world.screen();
    assert!(
        screen
            .find(Target::key("notebook.tile.n.document.conflict"))
            .is_some()
    );
    let editor = screen.get(Target::key("notebook.tile.n.editor"));
    assert!(
        editor.value.as_deref().unwrap_or("").contains("Again."),
        "{editor:?}"
    );

    world.gesture(|d| d.click(Target::key("notebook.tile.n.document.overwrite")));
    assert!(disk.get("plan.md").unwrap().contains("Again."));
    world.advance(Duration::from_secs(6));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_screen_reader_reads_the_note_as_an_editable_text_area_that_follows_the_caret() {
    let disk = Disk::with(&[("knowledge/index.md", "# Plan\nFirst line\nSecond line")]);
    let mut world = start(&disk);
    open_fullscreen(&mut world);
    world.listen_as_screen_reader();
    world.gesture(|d| {
        d.click(Target::key("notebook.editor"));
        d.press("mod+up");
    });

    let editor = world.screen().focused().expect("the editor has focus");
    assert_eq!(editor.key.as_deref(), Some("notebook.editor.read"));
    assert_eq!(editor.role, "multiline-text-input");
    assert_eq!(editor.name.as_deref(), Some("Note"));
    assert_eq!(
        editor.value.as_deref(),
        Some("# Plan\nFirst line\nSecond line")
    );
    assert_eq!(editor.selection, Some([(0, 0), (0, 0)]));

    world.gesture(|d| d.press("down"));
    let caret = |world: &World| {
        world
            .screen()
            .get(Target::key("notebook.editor.read"))
            .selection
    };
    assert_eq!(caret(&world), Some([(1, 0), (1, 0)]));
    world.gesture(|d| d.press("down"));
    assert_eq!(caret(&world), Some([(2, 0), (2, 0)]));
    world.gesture(|d| d.press(&word("shift+right")));
    assert_eq!(caret(&world), Some([(2, 0), (2, 6)]));

    world.gesture(|d| {
        d.press("mod+down");
        d.type_text("!");
    });
    let editor = world.screen().get(Target::key("notebook.editor.read"));
    assert_eq!(
        editor.value.as_deref(),
        Some("# Plan\nFirst line\nSecond line!")
    );
    assert_eq!(editor.selection, Some([(2, 12), (2, 12)]));
}

#[test]
fn the_caret_up_and_down_and_a_screen_reader_follow_the_drawn_lines_of_a_wrapped_front_matter_line()
{
    let property = concat!(
        "summary: a property that runs on long enough to wrap across the column several times over, ",
        "drawn in the mono face, so its lines match the row",
    );
    let disk = Disk::with(&[(
        "knowledge/index.md",
        &format!("---\n{property}\n---\n\nBody."),
    )]);
    let mut world = start(&disk);
    open_fullscreen(&mut world);
    world.listen_as_screen_reader();
    world.gesture(|d| {
        d.click(Target::key("notebook.editor"));
        d.press("mod+up");
        d.press("down");
    });
    let rect = |world: &World, key: &str| {
        world
            .runtime()
            .elements()
            .iter()
            .find(|e| e.key.as_deref() == Some(key))
            .unwrap_or_else(|| panic!("{key} is drawn"))
            .rect
    };
    let row = world
        .runtime()
        .elements()
        .iter()
        .find(|e| {
            e.key
                .as_deref()
                .is_some_and(|k| k.starts_with("notebook.editor.line."))
                && e.rect[1] <= rect(&world, "notebook.editor.caret")[1]
                && rect(&world, "notebook.editor.caret")[1] < e.rect[1] + e.rect[3]
        })
        .expect("the property's row")
        .rect;
    let drawn_lines =
        (row[3] / attn_ui::system::Reading::Code.written().line_px()).round() as usize;
    assert!(drawn_lines > 1, "the property wraps: {row:?}");
    let starts = |lines: &[String]| -> Vec<usize> {
        let lengths = lines.iter().map(|l| l.chars().count());
        lengths
            .scan(0, |at, n| Some(std::mem::replace(at, *at + n)))
            .collect()
    };
    let read_lines = {
        let property_bytes = 4..4 + property.len();
        let (lines, _) = world.read_lines();
        (starts(&lines).iter())
            .filter(|start| property_bytes.contains(start))
            .count()
    };
    assert_eq!(
        read_lines, drawn_lines,
        "a screen reader reads the lines the row draws"
    );
    let drawn_line = |world: &World| {
        let (lines, (line, column)) = world.read_lines();
        (starts(&lines)[line], column)
    };
    let (first, column) = drawn_line(&world);
    assert_eq!((first, column), (4, 0));
    let line_start = rect(&world, "notebook.editor.caret");

    world.gesture(|d| {
        for _ in 0..10 {
            d.press("right");
        }
    });
    let ten = rect(&world, "notebook.editor.caret");
    world.gesture(|d| d.press("down"));
    let (second, column) = drawn_line(&world);
    assert!(
        second > first,
        "Down moves to the property's second drawn line"
    );
    assert_eq!(column, 10, "Down keeps the caret's column in the mono face");
    let below = rect(&world, "notebook.editor.caret");
    assert!(
        (below[0] - ten[0]).abs() < 0.5,
        "the caret stays at the same x: {ten:?} then {below:?}"
    );
    let line_height = below[1] - ten[1];
    assert!(
        line_height > 0.0 && (row[3] / line_height).round() > 1.0,
        "the caret moves down one drawn line: {ten:?} then {below:?} in {row:?}"
    );

    world.gesture(|d| d.press("home"));
    assert_eq!(drawn_line(&world), (second, 0));
    let home = rect(&world, "notebook.editor.caret");
    assert!(
        (home[0] - line_start[0]).abs() < 0.5 && (home[1] - below[1]).abs() < 0.5,
        "Home puts the caret at the start of its drawn line: {home:?} vs start {line_start:?}"
    );

    world.gesture(|d| d.press("up"));
    assert_eq!(drawn_line(&world), (first, 0));
}

fn root_trigger(tile: &str) -> String {
    format!("notebook.tile.{tile}.root-trigger")
}

fn root_options(world: &mut World, tile: &str) -> Vec<String> {
    world
        .automate("press", json!({ "target": { "key": root_trigger(tile) } }))
        .unwrap();
    world
        .automate(
            "wait",
            json!({ "target": { "role": "list-box-option", "name": "Notebook" } }),
        )
        .unwrap();
    ["Notebook", "Desktop — a", "Desktop — b", "x", "Browse…"]
        .into_iter()
        .filter(|name| shows_option(world, name))
        .map(str::to_owned)
        .collect()
}

fn shows_option(world: &mut World, name: &str) -> bool {
    world
        .automate(
            "find",
            json!({ "target": { "role": "list-box-option", "name": name } }),
        )
        .is_ok_and(|found| !found.is_null())
}

fn choose_root(world: &mut World, tile: &str, option: &str) {
    if !shows_option(world, option) {
        world
            .automate("press", json!({ "target": { "key": root_trigger(tile) } }))
            .unwrap();
    }
    world
        .automate(
            "press",
            json!({ "target": { "role": "list-box-option", "name": option } }),
        )
        .unwrap();
    world.settle();
}

fn last_params(world: &World) -> Option<Value> {
    world
        .daemon
        .sent_of("desktop_update_tile")
        .pop()
        .map(|u| u["tile_params"].clone())
}

fn names_of_tile_n(world: &World) -> [String; 2] {
    let screen = world.screen();
    [
        screen.get(Target::key("tile.n")).name.unwrap_or_default(),
        screen
            .get(Target::key(format!("sidebar.tile.{DESKTOP}.n")))
            .name
            .unwrap_or_default(),
    ]
}

#[test]
fn an_editor_tile_is_named_by_its_open_file_and_its_root_picker_offers_the_notebook_the_agent_s_folder_and_its_own()
 {
    let disk = Disk::with(&[("plan.md", PLAN), ("notes/plan.md", PLAN)]);
    let mut world = start_with(&disk, Some(row(vec![pane("a"), editor_tile("n", "")])));
    world.gesture(|d| d.press("escape"));
    assert_eq!(names_of_tile_n(&world), ["Editor", "Open Editor"]);
    assert_eq!(
        root_options(&mut world, "n"),
        ["Notebook", "Desktop — a", "Browse…"]
    );
    world.gesture(|d| d.press("escape"));

    arrange(
        &mut world,
        row(vec![pane("a"), editor_tile("n", r#"{"root":"/other/x"}"#)]),
        2,
    );
    world.gesture(|d| d.press("escape"));
    assert_eq!(names_of_tile_n(&world), ["Editor", "Open Editor"]);
    assert_eq!(
        root_options(&mut world, "n"),
        ["Notebook", "Desktop — a", "x", "Browse…"]
    );
    world.gesture(|d| d.press("escape"));

    world.daemon.emit(attn_protocol::SessionsUpdatedMessage {
        sessions: Some(vec![Session {
            id: attn_protocol::SessionID::new("s-a"),
            label: "Agent a".into(),
            profile_id: ProfileID::new("work"),
            ..Session::default()
        }]),
        ..attn_protocol::SessionsUpdatedMessage::new()
    });
    world.settle();
    assert_eq!(root_options(&mut world, "n"), ["Notebook", "x", "Browse…"]);
    world.gesture(|d| d.press("escape"));

    arrange(
        &mut world,
        row(vec![
            pane("a"),
            editor_tile("n", r#"{"root":"/work/a","path":"notes/plan.md"}"#),
        ]),
        3,
    );
    assert_eq!(names_of_tile_n(&world), ["plan.md", "Open plan.md"]);
    assert!(world.runtime_is_at_rest());
}

#[test]
fn choosing_or_browsing_to_a_root_writes_it_without_the_open_file_and_a_cancelled_browse_writes_nothing()
 {
    let disk = Disk::with(&[("plan.md", PLAN)]);
    let mut world = start_with(
        &disk,
        Some(row(vec![
            pane("a"),
            editor_tile("n", r#"{"root":"/other/x","path":"plan.md"}"#),
        ])),
    );

    choose_root(&mut world, "n", "Desktop — a");
    assert_eq!(last_params(&world), Some(json!(r#"{"root":"/work/a"}"#)));
    choose_root(&mut world, "n", "Notebook");
    assert_eq!(last_params(&world), Some(json!("")));

    let updates = world.daemon.sent_of("desktop_update_tile").len();
    choose_root(&mut world, "n", "Browse…");
    world.answer_file_dialog(None);
    world.settle();
    assert_eq!(world.daemon.sent_of("desktop_update_tile").len(), updates);
    choose_root(&mut world, "n", "Browse…");
    world.answer_file_dialog(Some("/chosen/folder"));
    world.settle();
    assert_eq!(
        last_params(&world),
        Some(json!(r#"{"root":"/chosen/folder"}"#))
    );
    assert!(
        world.daemon.sent_of("fs_write").is_empty(),
        "nothing unsaved, nothing written"
    );
    world.advance(Duration::from_secs(1));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn switching_the_root_saves_the_edit_first_and_stays_when_that_save_conflicts() {
    let disk = Disk::with(&[("plan.md", PLAN)]);
    let mut world = start_with(
        &disk,
        Some(row(vec![
            pane("a"),
            editor_tile("n", r#"{"path":"plan.md","root":"/other/x"}"#),
        ])),
    );
    world.gesture(|d| {
        d.click(Target::key("notebook.tile.n.editor"));
        d.type_text("Kept. ");
    });
    choose_root(&mut world, "n", "Desktop — a");
    assert!(disk.get("plan.md").unwrap().contains("Kept."));
    assert_eq!(last_params(&world), Some(json!(r#"{"root":"/work/a"}"#)));

    let mut world = start_with(
        &disk,
        Some(row(vec![
            pane("a"),
            editor_tile("n", r#"{"path":"plan.md","root":"/other/x"}"#),
        ])),
    );
    world.gesture(|d| {
        d.click(Target::key("notebook.tile.n.editor"));
        d.type_text("Mine. ");
    });
    disk.put("plan.md", "theirs\n");
    choose_root(&mut world, "n", "Desktop — a");
    assert_eq!(last_params(&world), None);
    assert!(
        world
            .screen()
            .find(Target::key("notebook.tile.n.document.conflict"))
            .is_some()
    );
    world.advance(Duration::from_secs(3));
    assert!(world.runtime_is_at_rest());
}

fn serve_index(world: &World) {
    world.daemon.on("fs_index", |req| {
        json!({ "event": "fs_index_result", "success": true, "root": req["root"].as_str().unwrap_or(NOTEBOOK),
            "files": ["journal/2026-11-14.md", "knowledge/index.md", "knowledge/rust-notes.md"], "truncated": false })
    });
}

#[test]
fn the_finder_opens_a_note_by_name_inside_the_notebook_and_the_opener_once_it_closes() {
    let disk = Disk::with(&[
        ("knowledge/index.md", INDEX),
        ("knowledge/rust-notes.md", "# Rust\n"),
    ]);
    let mut world = start(&disk);
    serve_index(&world);
    open_fullscreen(&mut world);

    world
        .automate("run", json!({ "name": "file.open" }))
        .unwrap();
    world.settle();
    assert!(
        world
            .screen()
            .find(Target::role("dialog").name("Find a note"))
            .is_some()
    );
    assert!(world.screen().find(Target::key("opener")).is_none());
    let index = world.daemon.sent_of("fs_index");
    assert_eq!(index.len(), 1);
    assert!(index[0].get("root").is_none());

    world.gesture(|d| d.type_text("rust"));
    assert_eq!(
        world
            .screen()
            .active_option()
            .and_then(|n| n.key)
            .as_deref(),
        Some("notebook.finder.row.knowledge/rust-notes.md"),
        "the field names the note Enter opens"
    );
    world.gesture(|d| d.press("enter"));
    assert!(
        world
            .screen()
            .find(Target::role("dialog").name("Find a note"))
            .is_none()
    );
    assert_eq!(
        world
            .screen()
            .get(Target::key("notebook.document.title"))
            .name
            .as_deref(),
        Some("rust-notes")
    );

    world.gesture(|d| d.press("escape"));
    world
        .automate("run", json!({ "name": "file.open" }))
        .unwrap();
    world.settle();
    assert!(
        world
            .screen()
            .find(Target::role("dialog").name("Find a note"))
            .is_none()
    );
    world.advance(Duration::from_secs(1));
    assert!(world.runtime_is_at_rest());
}

/// Thirty notes, `n01.md` to `n30.md`, each titled by its name.
fn thirty_notes() -> Vec<(String, String)> {
    (1..=30)
        .map(|i| (format!("n{i:02}.md"), format!("# n{i:02}\n")))
        .collect()
}

#[test]
fn a_shorter_index_answer_after_reopening_leaves_the_arrows_and_enter_on_its_rows() {
    let disk = Disk::with(&[("n01.md", "# n01\n")]);
    let mut world = start_in(&disk, None, SMALLEST);
    world
        .daemon
        .answer_in_turn("fs_index", [Answer::Hold, Answer::Hold]);
    open_fullscreen(&mut world);
    let open = |world: &mut World| {
        world
            .automate("run", json!({ "name": "file.open" }))
            .unwrap();
        world.settle();
    };
    open(&mut world);
    world.gesture(|d| d.press("escape"));
    open(&mut world);
    let asks = world.daemon.sent_of("fs_index");
    assert_eq!(asks.len(), 2);
    let answer = |files: Vec<String>| {
        json!({ "event": "fs_index_result", "success": true, "root": NOTEBOOK,
            "files": files, "truncated": false })
    };
    let notes = thirty_notes();
    for (path, body) in &notes {
        disk.put(path, body);
    }
    world.daemon.reply_to(
        &asks[1],
        answer(notes.iter().map(|(p, _)| p.clone()).collect()),
    );
    world.settle();
    for _ in 0..8 {
        world.gesture(|d| d.press("down"));
    }
    let active = |world: &World| world.screen().active_option().and_then(|n| n.key);
    assert_eq!(
        active(&world).as_deref(),
        Some("notebook.finder.row.n09.md")
    );
    world
        .daemon
        .reply_to(&asks[0], answer(vec!["n01.md".to_owned()]));
    world.settle();
    world.gesture(|d| d.press("up"));
    assert_eq!(
        active(&world).as_deref(),
        Some("notebook.finder.row.n01.md")
    );
    world.gesture(|d| d.press("enter"));
    assert_eq!(
        world
            .screen()
            .get(Target::key("notebook.document.title"))
            .name
            .as_deref(),
        Some("n01")
    );
}

fn find_in_the_active_editor_tile(world: &mut World, tiles: Value) {
    let mut active = desktop(tiles, 2);
    active.active_pane_id = "n".into();
    world.daemon.emit(ProfileArrangementChangedMessage {
        profile: Profile {
            id: ProfileID::new("work"),
            name: "Work".into(),
            current_desktop_id: DESKTOP.into(),
            ..Profile::default()
        },
        desktops: vec![active],
        ..ProfileArrangementChangedMessage::new()
    });
    world.settle();

    world
        .automate("run", json!({ "name": "file.open" }))
        .unwrap();
    world.settle();
}

#[test]
fn a_press_outside_the_finder_closes_it_and_the_editor_tile_opens_it_again() {
    let disk = Disk::with(&[("knowledge/rust-notes.md", "# Rust\n")]);
    let tiles = || row(vec![editor_tile("n", "{}"), editor_tile("m", "{}")]);
    let mut world = start_with(&disk, Some(tiles()));
    serve_index(&world);
    find_in_the_active_editor_tile(&mut world, tiles());
    let finder = || Target::role("dialog").name("Find a note");
    let [x, y, w, h] = world.screen().bounds(finder()).unwrap();

    world.gesture(|app| app.click_at((x + w / 2.0, y + h + 40.0)));
    assert!(world.screen().find(finder()).is_none());

    world
        .automate("run", json!({ "name": "file.open" }))
        .unwrap();
    world.settle();
    world.gesture(|app| {
        app.type_text("rust");
        app.press("enter");
    });
    assert_eq!(
        world
            .screen()
            .get(Target::key("notebook.tile.n.document.title"))
            .name
            .as_deref(),
        Some("rust-notes")
    );
}

#[test]
fn the_finder_says_why_a_folder_may_not_be_indexed() {
    let disk = Disk::with(&[("plan.md", PLAN)]);
    let tiles = || {
        row(vec![
            editor_tile("n", r#"{"root":"/work/a","path":"plan.md"}"#),
            editor_tile("m", r#"{"root":"/work/m","path":"plan.md"}"#),
        ])
    };
    let mut world = start_with(&disk, Some(tiles()));
    let refusal = "/work/a is in another profile's Notebook";
    world.daemon.on("fs_index", move |req| {
        json!({ "event": "fs_index_result", "success": false, "error": refusal,
            "root": req["root"], "files": [], "truncated": false })
    });
    find_in_the_active_editor_tile(&mut world, tiles());
    assert_eq!(
        world
            .screen()
            .get(Target::key("notebook.finder.empty"))
            .name
            .as_deref(),
        Some(refusal)
    );
}

#[test]
fn the_finder_of_the_active_editor_tile_lists_what_its_folder_indexed_even_cut_short() {
    let disk = Disk::with(&[("plan.md", PLAN), ("README.md", "# Read me\n")]);
    let tiles = || {
        row(vec![
            editor_tile("n", r#"{"root":"/work/a","path":"plan.md"}"#),
            editor_tile("m", r#"{"root":"/work/m","path":"plan.md"}"#),
        ])
    };
    let mut world = start_with(&disk, Some(tiles()));
    world.daemon.on("fs_index", |req| {
        json!({ "event": "fs_index_result", "success": true, "root": req["root"],
            "files": ["README.md", "plan.md"], "truncated": true })
    });
    find_in_the_active_editor_tile(&mut world, tiles());
    let index = world.daemon.sent_of("fs_index");
    assert_eq!(index.len(), 1);
    assert_eq!(index[0]["root"], "/private/work/a");
    assert!(
        world
            .screen()
            .find(Target::role("dialog").name("Find a note"))
            .is_some()
    );
    assert!(shows_option(&mut world, "README.md README.md"));
    assert!(shows_option(&mut world, "plan.md plan.md"));

    world.gesture(|d| {
        d.type_text("read");
        d.press("enter");
    });
    let title = |world: &World, tile: &str| {
        world
            .screen()
            .get(Target::key(format!("notebook.tile.{tile}.document.title")))
            .name
    };
    assert_eq!(title(&world, "n").as_deref(), Some("README"));
    assert_eq!(title(&world, "m").as_deref(), Some("plan"));
    world.advance(Duration::from_secs(1));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn the_tree_lists_a_folder_once_however_often_it_folds_marks_the_open_file_and_says_why_a_folder_cannot_be_listed()
 {
    let disk = Disk::with(&[
        ("knowledge/index.md", INDEX),
        ("knowledge/areas/home.md", "# Home\n"),
        ("journal/2026-11-14.md", "# Friday\n"),
    ]);
    let mut world = start(&disk);
    world
        .daemon
        .on("fs_list", |req| match req["path"].as_str() {
            Some("journal") => {
                json!({ "event": "fs_list_result", "success": false, "error": "permission denied" })
            }
            Some("knowledge") => json!({ "event": "fs_list_result", "success": true, "entries": [
            { "path": "knowledge/areas", "name": "areas", "is_dir": true, "size": 0 },
            { "path": "knowledge/index.md", "name": "index.md", "is_dir": false, "size": 1 }] }),
            _ => json!({ "event": "fs_list_result", "success": true, "entries": [
            { "path": "journal", "name": "journal", "is_dir": true, "size": 0 },
            { "path": "knowledge", "name": "knowledge", "is_dir": true, "size": 0 }] }),
        });
    open_fullscreen(&mut world);
    show_files(&mut world, "notebook");
    let lists = |world: &World, folder: &str| {
        world
            .daemon
            .sent_of("fs_list")
            .iter()
            .filter(|r| r["path"].as_str().unwrap_or("") == folder)
            .count()
    };
    assert_eq!(lists(&world, ""), 1);

    for _ in 0..3 {
        world.gesture(|d| d.click(Target::key("notebook.file.knowledge")));
    }
    assert_eq!(lists(&world, "knowledge"), 1);
    let open = world
        .screen()
        .get(Target::key("notebook.file.knowledge/index.md"));
    assert_eq!(open.value.as_deref(), Some("open"));

    world.gesture(|d| d.click(Target::key("notebook.file.journal")));
    assert!(
        world
            .screen()
            .find(Target::role("list-item").name("permission denied"))
            .is_some()
    );
    world.advance(Duration::from_secs(1));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_file_the_notebook_cannot_show_opens_as_a_placeholder_without_a_read() {
    let disk = Disk::with(&[("knowledge/index.md", INDEX), ("clip.MP4", "binary")]);
    let mut world = start(&disk);
    open_fullscreen(&mut world);
    show_files(&mut world, "notebook");
    let reads = world.daemon.sent_of("fs_read").len();

    world.gesture(|d| d.click(Target::key("notebook.file.clip.MP4")));
    assert_eq!(world.daemon.sent_of("fs_read").len(), reads);
    let screen = world.screen();
    assert!(
        screen
            .find(Target::role("heading").name("Preview not available"))
            .is_some()
    );
    assert!(
        screen
            .find(Target::role("label").name("clip.MP4 can't be opened here yet."))
            .is_some()
    );
    world.advance(Duration::from_secs(1));
    assert!(world.runtime_is_at_rest());
}

fn exists_many(req: &Value, exists: impl Fn(&str) -> bool) -> Value {
    let results: Vec<Value> = req["paths"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| json!({ "path": p, "exists": exists(p.as_str().unwrap()) }))
        .collect();
    json!({ "event": "fs_exists_many_result", "success": true, "results": results })
}

fn editor_text(world: &World, key: &str) -> String {
    world
        .screen()
        .get(Target::key(key))
        .value
        .unwrap_or_default()
}

/// The marks the caret's line hangs before it in editor `editor`, while it hangs any.
fn hung_marks(world: &World, editor: &str) -> Option<String> {
    world
        .screen()
        .find(Target::key(format!("{editor}.marks")))
        .and_then(|n| n.name)
}

/// Whether a line reads `words` as a screen reader hears it, which passes over the controls that
/// set the direction of text.
fn shows_line(world: &World, words: &str) -> bool {
    let heard = |name: &str| -> String {
        name.chars()
            .filter(|c| !matches!(c, '\u{200E}' | '\u{200F}' | '\u{2066}'..='\u{2069}'))
            .collect()
    };
    world
        .screen()
        .all(Target::role("label"))
        .iter()
        .any(|n| n.name.as_deref().map(heard).as_deref() == Some(words))
}

/// `# Plan`, then `## Steps` on line 2 and again on line 63, each followed by sixty lines.
fn twice_titled_note() -> String {
    let filler: String = (0..60).map(|i| format!("Step detail {i}.\n")).collect();
    format!("# Plan\n\n## Steps\n{filler}## Steps\n{filler}")
}

fn top_of(world: &World, key: &str) -> f32 {
    world
        .screen()
        .bounds(Target::key(key))
        .unwrap_or_else(|| panic!("{key} is not on screen"))[1]
}

#[test]
fn command_z_undoes_typing_in_the_editor_and_shift_command_z_redoes_it() {
    let disk = Disk::with(&[("knowledge/index.md", INDEX)]);
    let mut world = start(&disk);
    open_fullscreen(&mut world);
    type_at_end(&mut world, "Typed in attn.");
    world.advance(Duration::from_millis(700));
    assert!(
        disk.get("knowledge/index.md")
            .unwrap()
            .contains("Typed in attn.")
    );

    world.gesture(|d| d.press("mod+z"));
    assert!(!editor_text(&world, "notebook.editor").contains("Typed in attn."));
    world.advance(Duration::from_millis(700));
    assert_eq!(disk.get("knowledge/index.md").as_deref(), Some(INDEX));

    world.gesture(|d| d.press("mod+shift+z"));
    assert!(editor_text(&world, "notebook.editor").contains("Typed in attn."));
    world.advance(Duration::from_millis(700));
    assert!(
        disk.get("knowledge/index.md")
            .unwrap()
            .contains("Typed in attn.")
    );
    world.advance(Duration::from_secs(3));
    assert!(world.runtime_is_at_rest());
}

/// Line `line` of the note `content` after a press on it, End, then `keys`, with `|` typed where
/// the caret stands.
fn typed_after(content: &str, line: usize, keys: &[&str]) -> String {
    let disk = Disk::with(&[("knowledge/index.md", content)]);
    let mut world = start(&disk);
    open_fullscreen(&mut world);
    world.gesture(|d| {
        d.click(Target::key(format!("notebook.editor.line.{line}")));
        d.press("end");
    });
    for key in keys {
        world.gesture(|d| d.press(key));
    }
    world.gesture(|d| d.type_text("|"));
    let text = editor_text(&world, "notebook.editor");
    text.lines().nth(line).unwrap_or_default().to_owned()
}

/// Notes whose first line hangs its marks while the caret is on it: a heading, a list item, a
/// task and a quote.
const HUNG_NOTES: [&str; 4] = [
    "## Title words\n",
    "- item words\n",
    "- [ ] todo words\n",
    "> quoted words\n",
];

#[test]
fn word_motion_crosses_a_hung_line_s_marks_as_one_word() {
    let cases = [
        (
            &["## Title |words", "## |Title words", "|## Title words"][..],
            &["## |Title words", "## Title| words"][..],
        ),
        (
            &["- item |words", "- |item words", "|- item words"][..],
            &["- |item words", "- item| words"][..],
        ),
        (
            &[
                "- [ ] todo |words",
                "- [ ] |todo words",
                "|- [ ] todo words",
            ][..],
            &["- [ ] |todo words", "- [ ] todo| words"][..],
        ),
        (
            &["> quoted |words", "> |quoted words", "|> quoted words"][..],
            &["> |quoted words", "> quoted| words"][..],
        ),
    ];
    let (left, right) = (word("left"), word("right"));
    for (content, (back, forward)) in HUNG_NOTES.into_iter().zip(cases) {
        for (n, want) in back.iter().enumerate() {
            let keys = vec![left.as_str(); n + 1];
            assert_eq!(typed_after(content, 0, &keys), *want, "{content:?}");
        }
        for (n, want) in forward.iter().enumerate() {
            let keys: Vec<&str> = ["home"]
                .into_iter()
                .chain(vec![right.as_str(); n + 1])
                .collect();
            assert_eq!(typed_after(content, 0, &keys), *want, "{content:?}");
        }
    }
}

#[test]
fn up_and_down_keep_the_caret_s_x_through_a_shorter_line() {
    let line = "a long line of several words";
    let content = format!("{line}\nab\n{line}\n");
    let disk = Disk::with(&[("knowledge/index.md", content.as_str())]);
    let mut world = start(&disk);
    open_fullscreen(&mut world);
    world.gesture(|d| {
        d.click(Target::key("notebook.editor.line.0"));
        d.press("end");
        d.press("down");
        d.press("down");
        d.type_text("|");
    });
    assert_eq!(
        editor_text(&world, "notebook.editor"),
        format!("{line}\nab\n{line}|\n")
    );
    world.gesture(|d| {
        d.press("up");
        d.press("up");
        d.type_text("|");
    });
    assert_eq!(
        editor_text(&world, "notebook.editor"),
        format!("{line}|\nab\n{line}|\n")
    );

    let below = world.rect("notebook.editor.line.2");
    let first_word = ((below[0] + 2.0) as f32, (below[1] + below[3] / 2.0) as f32);
    world.gesture(|d| {
        d.click_at(first_word);
        d.click_at(first_word);
        d.press("up");
        d.type_text("|");
    });
    assert_eq!(
        editor_text(&world, "notebook.editor"),
        format!("{line}|\na|b\n{line}|\n"),
        "a word selected by a double press moves up from its own x"
    );
}

#[test]
fn word_motion_in_right_to_left_text_moves_the_way_the_arrow_points() {
    let disk = Disk::with(&[("knowledge/index.md", "אבג דהו\nאבג דהו זחט\n## אבג דהו\n")]);
    let mut world = start(&disk);
    open_fullscreen(&mut world);
    world.listen_as_screen_reader();
    let (left, right) = (word("left"), word("right"));
    let caret_after = |world: &mut World, key: &str| {
        world.gesture(|d| d.press(key));
        world
            .screen()
            .get(Target::key("notebook.editor.read"))
            .selection
            .expect("the editor's selection")
    };
    world.gesture(|d| {
        d.click(Target::key("notebook.editor.line.1"));
        d.press("home");
    });
    for col in [3, 7, 11, 11] {
        assert_eq!(
            caret_after(&mut world, &left),
            [(1, col), (1, col)],
            "a word left from the start of a right-to-left line moves into it"
        );
    }
    for col in [8, 4, 0, 0] {
        assert_eq!(caret_after(&mut world, &right), [(1, col), (1, col)]);
    }
    caret_after(&mut world, &word("shift+left"));
    assert_eq!(
        caret_after(&mut world, &word("shift+left")),
        [(1, 0), (1, 7)]
    );

    world.gesture(|d| d.click(Target::key("notebook.editor.line.2")));
    world.gesture(|d| d.press("end"));
    for col in [7, 3] {
        assert_eq!(caret_after(&mut world, &right), [(2, col), (2, col)]);
    }
    for _ in 0..2 {
        assert_eq!(
            caret_after(&mut world, &right),
            [(2, 0), (2, 0)],
            "a right-to-left heading hangs its marks after its start, as one word"
        );
    }
    assert_eq!(caret_after(&mut world, &left), [(2, 3), (2, 3)]);

    world.gesture(|d| {
        d.click(Target::key("notebook.editor.line.1"));
        d.press("end");
        d.press(&word("backspace"));
    });
    assert_eq!(
        editor_text(&world, "notebook.editor.read"),
        "אבג דהו\nאבג דהו \n## אבג דהו\n",
        "a word deletion takes the word before the caret in the text"
    );
}

#[test]
fn a_word_deletion_takes_one_word_in_the_text_where_the_direction_changes() {
    let cases = [
        ("abc אבג", None, "backspace", "abc "),
        ("אבג abc", None, "backspace", "אבג "),
        ("abc def אבג", None, "backspace", "abc def "),
        ("- [ ] אבג דהו abc", None, "backspace", "- [ ] אבג דהו "),
        ("abc אבג def", Some(7), "backspace", "abc  def"),
        ("abc אבג", Some(0), "delete", " אבג"),
        ("אבג abc", Some(0), "delete", " abc"),
        ("abc אבג def", Some(4), "delete", "abc  def"),
        ("- [ ] אבג abc", Some(6), "delete", "- [ ]  abc"),
        ("- [ ] אבג abc", Some(10), "delete", "- [ ] אבג "),
    ];
    let text: String = cases.iter().map(|c| format!("{}\n", c.0)).collect();
    let want: String = cases.iter().map(|c| format!("{}\n", c.3)).collect();
    let disk = Disk::with(&[("knowledge/index.md", &text)]);
    let mut world = start(&disk);
    open_fullscreen(&mut world);
    for (i, (_, chars_in, key, _)) in cases.iter().enumerate() {
        world.gesture(|d| {
            d.click(Target::key(format!("notebook.editor.line.{i}")));
            match chars_in {
                Some(n) => {
                    d.press("home");
                    for _ in 0..*n {
                        d.press("right");
                    }
                }
                None => d.press("end"),
            }
            d.press(&word(key));
        });
    }
    assert_eq!(editor_text(&world, "notebook.editor"), want);
    world.advance(Duration::from_millis(700));
    assert_eq!(
        disk.get("knowledge/index.md").as_deref(),
        Some(want.as_str())
    );
    world.advance(Duration::from_secs(3));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn an_input_method_composes_at_the_caret_and_only_its_commit_is_saved() {
    let disk = Disk::with(&[("knowledge/index.md", "# Index\n")]);
    let mut world = start(&disk);
    open_fullscreen(&mut world);
    world.gesture(|d| {
        d.click(Target::key("notebook.editor.line.0"));
        d.press("mod+down");
    });
    world.gesture(|d| {
        d.runtime
            .ime(rune::Ime::Preedit("にほん".into(), None, Vec::new()))
    });
    assert!(!editor_text(&world, "notebook.editor").contains("にほん"));
    world.gesture(|d| d.runtime.ime(rune::Ime::Commit("日本".into())));
    assert!(editor_text(&world, "notebook.editor").contains("日本"));
    world.advance(Duration::from_millis(700));
    assert!(disk.get("knowledge/index.md").unwrap().contains("日本"));
    assert!(!disk.get("knowledge/index.md").unwrap().contains("にほん"));
    world.advance(Duration::from_secs(3));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_paste_goes_into_the_editor_that_has_the_keyboard() {
    let disk = Disk::with(&[("knowledge/index.md", "# Index\n")]);
    let mut world = start(&disk);
    open_fullscreen(&mut world);
    world.gesture(|d| {
        d.click(Target::key("notebook.editor.line.0"));
        d.press("mod+down");
        d.runtime.paste("- pasted\n- lines".to_owned());
    });
    let text = editor_text(&world, "notebook.editor");
    assert!(text.contains("- pasted\n- lines"), "{text}");
    world.advance(Duration::from_millis(700));
    assert!(
        disk.get("knowledge/index.md")
            .unwrap()
            .contains("- pasted\n- lines")
    );
    world.advance(Duration::from_secs(3));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn find_shows_every_match_and_moves_the_selection_to_the_next_and_the_previous() {
    let disk = Disk::with(&[(
        "knowledge/index.md",
        "# Index\n\na lantern\n\nno match\n\nanother Lantern\n",
    )]);
    let mut world = start(&disk);
    open_fullscreen(&mut world);
    world.gesture(|d| {
        d.click(Target::key("notebook.editor.line.0"));
        d.press("mod+f");
    });
    assert!(
        world
            .screen()
            .find(Target::role("search").name("Find in note"))
            .is_some()
    );
    world.gesture(|d| d.type_text("lantern"));
    assert_eq!(
        world
            .screen()
            .get(Target::key("notebook.editor.findcount"))
            .name
            .as_deref(),
        Some("2 matches")
    );

    world.gesture(|d| d.press("enter"));
    let selection = |world: &World| {
        world
            .screen()
            .find(Target::role("label").name("a lantern"))
            .is_some()
    };
    assert!(selection(&world));
    world.gesture(|d| d.press("escape"));
    assert!(
        world
            .screen()
            .find(Target::role("search").name("Find in note"))
            .is_none()
    );
    world.gesture(|d| d.type_text("X"));
    assert!(
        editor_text(&world, "notebook.editor").contains("a X\n")
            || editor_text(&world, "notebook.editor").contains("another X"),
        "typing replaces the found match: {}",
        editor_text(&world, "notebook.editor")
    );
    world.advance(Duration::from_millis(700));
    world.advance(Duration::from_secs(3));
    assert!(world.runtime_is_at_rest());
}

fn word(key: &str) -> String {
    let word = if mac() { "alt" } else { "ctrl" };
    format!("{word}+{key}")
}

#[test]
fn word_motion_and_word_deletion_cross_line_breaks_and_a_join_undoes_in_one_step() {
    let text = "# Index\n\nfirst words\nsecond line\n";
    let disk = Disk::with(&[("knowledge/index.md", text)]);
    let mut world = start(&disk);
    open_fullscreen(&mut world);
    world.gesture(|d| {
        d.click(Target::key("notebook.editor.line.3"));
        d.press("home");
    });
    world.gesture(|d| d.press(&word("backspace")));
    assert_eq!(
        editor_text(&world, "notebook.editor"),
        "# Index\n\nfirst wordssecond line\n"
    );
    world.gesture(|d| d.press("mod+z"));
    assert_eq!(editor_text(&world, "notebook.editor"), text);

    world.gesture(|d| {
        d.press("mod+up");
        d.press("down");
        d.press("down");
        d.press("end");
    });
    world.gesture(|d| d.press(&word("delete")));
    assert_eq!(
        editor_text(&world, "notebook.editor"),
        "# Index\n\nfirst wordssecond line\n"
    );
    world.gesture(|d| d.press("mod+z"));
    assert_eq!(editor_text(&world, "notebook.editor"), text);

    world.gesture(|d| {
        d.press("mod+up");
        d.press("down");
        d.press("down");
        d.press("down");
    });
    world.gesture(|d| {
        d.press(&word("left"));
        d.type_text("<");
    });
    assert!(editor_text(&world, "notebook.editor").contains("first words<\nsecond"));

    world.gesture(|d| {
        d.press(&word("right"));
        d.type_text(">");
    });
    assert!(editor_text(&world, "notebook.editor").contains("first words<\n>second"));

    world.gesture(|d| d.press("home"));
    world.gesture(|d| {
        d.press(&word("shift+left"));
        d.type_text("|");
    });
    assert!(
        editor_text(&world, "notebook.editor").contains("first words<|>second"),
        "{}",
        editor_text(&world, "notebook.editor")
    );
    world.advance(Duration::from_millis(700));
    world.advance(Duration::from_secs(3));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn undoing_a_deletion_an_ended_list_or_a_bold_word_puts_the_caret_back_without_selecting_the_restored_text()
 {
    let text = "# Index\n\nfirst words\nsecond line\n\n- \nbold me\n";
    let disk = Disk::with(&[("knowledge/index.md", text)]);
    let mut world = start(&disk);
    open_fullscreen(&mut world);
    let cases = [
        ("end", "backspace".to_owned(), "first words|\nsecond line"),
        ("home", "delete".to_owned(), "|first words\nsecond line"),
        ("end", word("backspace"), "first words|\nsecond line"),
        ("end", word("delete"), "first words|\nsecond line"),
    ];
    for (edge, delete, caret_at) in cases {
        world.gesture(|d| {
            d.click(Target::key("notebook.editor.line.2"));
            d.press(edge);
        });
        world.gesture(|d| d.press(&delete));
        assert_ne!(editor_text(&world, "notebook.editor"), text, "{delete}");
        world.gesture(|d| d.press("mod+z"));
        world.gesture(|d| d.type_text("|"));
        assert!(
            editor_text(&world, "notebook.editor").contains(caret_at),
            "{delete}: {}",
            editor_text(&world, "notebook.editor")
        );
        world.gesture(|d| d.press("mod+z"));
        assert_eq!(editor_text(&world, "notebook.editor"), text, "{delete}");
    }

    world.gesture(|d| d.press("end"));
    for _ in 0..3 {
        world.gesture(|d| d.press("backspace"));
    }
    world.gesture(|d| d.press("mod+z"));
    world.gesture(|d| d.type_text("|"));
    assert!(
        editor_text(&world, "notebook.editor").contains("first words|\nsecond line"),
        "{}",
        editor_text(&world, "notebook.editor")
    );
    world.gesture(|d| d.press("mod+z"));

    world.gesture(|d| {
        d.press("down");
        d.press("home");
    });
    world.gesture(|d| d.press(&word("backspace")));
    world.gesture(|d| d.press("mod+z"));
    world.gesture(|d| d.type_text("|"));
    assert!(
        editor_text(&world, "notebook.editor").contains("first words\n|second line"),
        "{}",
        editor_text(&world, "notebook.editor")
    );
    world.gesture(|d| d.press("mod+z"));

    world.gesture(|d| {
        d.press("mod+up");
        for _ in 0..5 {
            d.press("down");
        }
        d.press("end");
    });
    world.gesture(|d| d.press("return"));
    assert_eq!(
        editor_text(&world, "notebook.editor"),
        "# Index\n\nfirst words\nsecond line\n\n\nbold me\n"
    );
    world.gesture(|d| d.press("mod+z"));
    world.gesture(|d| d.type_text("|"));
    assert_eq!(
        editor_text(&world, "notebook.editor"),
        "# Index\n\nfirst words\nsecond line\n\n- |\nbold me\n"
    );
    world.gesture(|d| d.press("mod+z"));

    world.gesture(|d| {
        d.press("down");
        d.press("home");
        d.press("right");
        d.press("right");
    });
    world.gesture(|d| d.press("mod+b"));
    assert!(editor_text(&world, "notebook.editor").contains("**bold** me"));
    world.gesture(|d| d.press("mod+z"));
    world.gesture(|d| d.type_text("|"));
    assert!(
        editor_text(&world, "notebook.editor").contains("\nbo|ld me\n"),
        "{}",
        editor_text(&world, "notebook.editor")
    );
    world.advance(Duration::from_millis(700));
    world.advance(Duration::from_secs(3));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn pressing_a_task_box_checks_it_without_moving_the_caret() {
    let disk = Disk::with(&[("knowledge/index.md", "- [ ] todo\n- [x] done\n")]);
    let mut world = start(&disk);
    open_fullscreen(&mut world);
    assert!(
        !world
            .screen()
            .get(Target::role("check-box").name("todo"))
            .is("checked")
    );

    world
        .automate(
            "press",
            json!({ "target": { "key": "notebook.editor.line.0" }, "at": [0.004, 0.5] }),
        )
        .unwrap();
    world.settle();
    assert!(
        editor_text(&world, "notebook.editor").starts_with("- [x] todo"),
        "{}",
        editor_text(&world, "notebook.editor")
    );
    assert!(
        world
            .screen()
            .get(Target::role("check-box").name("todo"))
            .is("checked")
    );
    world.advance(Duration::from_millis(700));
    assert!(
        disk.get("knowledge/index.md")
            .unwrap()
            .starts_with("- [x] todo")
    );
    world.advance(Duration::from_secs(3));
    assert!(world.runtime_is_at_rest());
}

fn written(path: &str, content: &str) -> Value {
    json!({ "event": "fs_write_result", "success": true,
        "result": { "path": path, "conflict": false, "hash": hash(content) } })
}

fn popped_out(mut tile: Value) -> Value {
    tile["window"] = json!({"x": 60.0, "y": 60.0, "width": 900.0, "height": 700.0});
    tile
}

fn tile_window_editor(world: &World, window: &str) -> String {
    world
        .tile_screen(window)
        .find(Target::key("notebook.tile.n.editor"))
        .and_then(|n| n.value.clone())
        .unwrap_or_default()
}

#[test]
fn a_popped_out_editor_tile_opens_its_note_saves_while_the_window_shows_another_desktop_and_comes_back_with_its_edit()
 {
    let disk = Disk::with(&[("plan.md", PLAN)]);
    let tile = || editor_tile("n", "plan.md");
    let mut world = start_with(&disk, Some(row(vec![pane("a"), tile()])));
    world.gesture(|d| {
        d.click(Target::key("notebook.tile.n.editor"));
        d.type_text("Typed before popping out. ");
    });

    arrange(&mut world, row(vec![pane("a"), popped_out(tile())]), 2);
    let windows = world.tile_windows();
    assert_eq!(windows.len(), 1, "{windows:?}");
    let window = windows[0].key.clone();
    assert!(
        disk.get("plan.md")
            .unwrap()
            .contains("Typed before popping out.")
    );
    assert!(
        tile_window_editor(&world, &window).contains("Typed before popping out."),
        "{}",
        world.tile_screen(&window)
    );

    let mut away = desktop(row(vec![pane("a")]), 1);
    away.id = "work/desktop_2".into();
    away.name = "Desktop 2".into();
    away.shortcut_slot = Some(2);
    away.order_key = "2".into();
    world.daemon.emit(ProfileArrangementChangedMessage {
        profile: Profile {
            id: ProfileID::new("work"),
            name: "Work".into(),
            current_desktop_id: away.id.clone(),
            ..Profile::default()
        },
        desktops: vec![desktop(row(vec![pane("a"), popped_out(tile())]), 3), away],
        ..ProfileArrangementChangedMessage::new()
    });
    world.settle();

    world.tile_gesture(&window, |d| {
        d.click(Target::key("notebook.tile.n.editor"));
        d.press("mod+down");
        d.type_text("Typed in its own window.");
    });
    world.advance(Duration::from_secs(1));
    assert!(
        disk.get("plan.md")
            .unwrap()
            .contains("Typed in its own window."),
        "{:?}",
        disk.get("plan.md")
    );
    assert!(tile_window_editor(&world, &window).contains("Typed in its own window."));

    world.tile_gesture(&window, |d| {
        d.click(Target::key("notebook.tile.n.editor"));
        d.press("mod+down");
        d.type_text(" Typed just before coming back.");
    });
    arrange(&mut world, row(vec![pane("a"), tile()]), 4);
    assert!(
        disk.get("plan.md")
            .unwrap()
            .contains("Typed just before coming back."),
        "{:?}",
        disk.get("plan.md")
    );
    let editor = world.screen().get(Target::key("notebook.tile.n.editor"));
    assert!(
        editor
            .value
            .as_deref()
            .unwrap_or("")
            .contains("Typed just before coming back."),
        "{editor:?}"
    );
    world.advance(Duration::from_secs(3));
    assert!(world.runtime_is_at_rest() && world.tile_windows_are_at_rest());
}

#[test]
fn a_link_to_a_missing_note_is_marked_and_each_note_is_asked_about_once_in_one_request() {
    let disk = Disk::with(&[(
        "knowledge/index.md",
        "[here](/journal/2026-11-14.md) [gone](gone.md) [again](gone.md) [web](https://example.com)\n",
    )]);
    let mut world = start(&disk);
    world.daemon.on("fs_exists_many", |req| {
        exists_many(req, |p| p != "knowledge/gone.md")
    });
    open_fullscreen(&mut world);
    let asked = world.daemon.sent_of("fs_exists_many");
    assert_eq!(asked.len(), 1);
    assert_eq!(
        asked[0]["paths"],
        json!(["journal/2026-11-14.md", "knowledge/gone.md"])
    );
    let row = world.screen().get(Target::key("notebook.editor.line.0"));
    assert_eq!(
        row.description.as_deref(),
        Some("Link target not found in the notebook")
    );
    world.advance(Duration::from_secs(1));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn an_image_that_names_a_video_says_so_and_is_never_downloaded_when_its_note_opens_or_its_folder_changes()
 {
    let disk = Disk::with(&[("knowledge/index.md", "# Demo\n\n![the demo](demo.mp4)\n")]);
    let mut world = start(&disk);
    world
        .daemon
        .on_file_open(|_| Ok(include_bytes!("../../assets/icon.png").to_vec()));
    open_fullscreen(&mut world);
    let unreadable = |world: &World| {
        (world.screen())
            .find(Target::role("image").name("the demo (not found)"))
            .is_some()
    };
    assert!(unreadable(&world), "{}", world.screen());
    world.daemon.emit(FsChangedMessage {
        paths: vec!["knowledge/demo.mp4".into()],
        origin: "agent".into(),
        root: NOTEBOOK.into(),
        ..FsChangedMessage::new()
    });
    world.settle();
    assert!(unreadable(&world), "{}", world.screen());
    assert_eq!(world.daemon.sent_of("file_open").len(), 2);
    assert_eq!(world.daemon.downloads(), 0);
}

#[test]
fn an_image_on_its_own_line_shows_the_picture_and_one_that_cannot_be_read_says_so_until_its_folder_changes()
 {
    let disk = Disk::with(&[(
        "knowledge/index.md",
        "# Pictures\n\n![a cat](img/cat.png)\n\n![gone](missing.png)\n\n![badge](https://example.com/b.png)\n",
    )]);
    let mut world = start(&disk);
    let written = Arc::new(Mutex::new(false));
    let there = written.clone();
    world
        .daemon
        .on_file_open(move |at| match at["notebook_file"]["path"].as_str() {
            Some("knowledge/img/cat.png") => Ok(include_bytes!("../../assets/icon.png").to_vec()),
            Some("knowledge/missing.png") if *there.lock().unwrap() => {
                Ok(include_bytes!("../../assets/icon.png").to_vec())
            }
            _ => Err("fsdoc: not found".to_owned()),
        });
    open_fullscreen(&mut world);
    world.advance(Duration::from_millis(100));
    let asked = |world: &World| {
        let mut asked: Vec<String> = (world.daemon.sent_of("file_open").iter())
            .map(|r| {
                r["address"]["notebook_file"]["path"]
                    .as_str()
                    .unwrap()
                    .to_owned()
            })
            .collect();
        asked.sort();
        asked
    };
    assert_eq!(
        asked(&world),
        ["knowledge/img/cat.png", "knowledge/missing.png"]
    );
    assert!(
        world
            .screen()
            .find(Target::role("image").name("gone (not found)"))
            .is_some()
    );
    let badge = world
        .screen()
        .bounds(Target::role("image").name("badge (not found)"))
        .unwrap();
    assert!(
        (badge[3] - 220.0).abs() > 1.0,
        "a remote image holds no room forever: {badge:?}"
    );
    let cat = world
        .screen()
        .bounds(Target::role("image").name("a cat"))
        .unwrap();
    assert!(
        (cat[3] - 220.0).abs() > 1.0,
        "the picture, not the room held for it: {cat:?}"
    );

    *written.lock().unwrap() = true;
    world.daemon.emit(FsChangedMessage {
        paths: vec!["knowledge/missing.png".into()],
        origin: "agent".into(),
        root: NOTEBOOK.into(),
        ..FsChangedMessage::new()
    });
    world.settle();
    world.advance(Duration::from_millis(100));
    assert!(
        world
            .screen()
            .find(Target::role("image").name("gone (not found)"))
            .is_none(),
        "an image written after the note opened shows once its folder changes"
    );
    let missing = |path: &&String| *path == "knowledge/missing.png";
    assert_eq!(asked(&world).iter().filter(missing).count(), 2);
    world.advance(Duration::from_secs(1));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn the_files_action_takes_the_keyboard_to_the_note_s_headings_and_back_to_the_note() {
    let disk = Disk::with(&[("knowledge/index.md", &twice_titled_note())]);
    let mut world = start(&disk);
    open_fullscreen(&mut world);
    let viewport = top_of(&world, "notebook.scroll");
    let focused = |world: &World| world.screen().focused().and_then(|n| n.key);
    let files = |world: &World| world.screen().find(Target::key("notebook.files")).is_some();
    let toggle = |world: &mut World| super::keys::press(world, &Action::NotebookToggleFiles);
    world.gesture(|d| d.click(Target::key("notebook.editor.line.3")));

    toggle(&mut world);
    assert!(files(&world));
    assert_eq!(focused(&world).as_deref(), Some("notebook.outline.0"));
    world.gesture(|d| {
        d.press("down");
        d.press("down");
        d.press("enter");
    });
    assert_eq!(top_of(&world, "notebook.editor.line.63"), viewport);
    assert_eq!(focused(&world).as_deref(), Some("notebook.editor"));
    assert!(files(&world), "choosing a heading leaves the pane open");

    toggle(&mut world);
    assert_eq!(focused(&world).as_deref(), Some("notebook.outline.0"));
    toggle(&mut world);
    assert!(!files(&world));
    assert_eq!(focused(&world).as_deref(), Some("notebook.editor"));
    assert_eq!(
        top_of(&world, "notebook.editor.line.63"),
        viewport,
        "the note stays where it was"
    );
    assert_eq!(
        hung_marks(&world, "notebook.editor").as_deref(),
        Some("## "),
        "the caret's heading shows its marks again"
    );
    assert!(
        world
            .screen()
            .find(Target::key("notebook.editor.caret"))
            .is_some()
    );
    assert_eq!(
        editor_text(&world, "notebook.editor"),
        twice_titled_note(),
        "no key went into the note"
    );
    world.advance(Duration::from_secs(1));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_broken_mark_stays_while_a_disk_change_asks_again_and_clears_when_the_note_appears() {
    let disk = Disk::with(&[(
        "knowledge/index.md",
        "[here](/journal/2026-11-14.md) [gone](gone.md)\n",
    )]);
    let mut world = start(&disk);
    world.daemon.answer_in_turn(
        "fs_exists_many",
        [
            Answer::Reply(exists_many(
                &json!({ "paths": ["journal/2026-11-14.md", "knowledge/gone.md"] }),
                |p| p != "knowledge/gone.md",
            )),
            Answer::Hold,
        ],
    );
    open_fullscreen(&mut world);
    let broken = |world: &World| {
        world
            .screen()
            .get(Target::key("notebook.editor.line.0"))
            .description
            .as_deref()
            == Some("Link target not found in the notebook")
    };
    assert!(broken(&world));

    world.daemon.emit(FsChangedMessage {
        paths: vec!["knowledge/gone.md".into()],
        origin: "agent".into(),
        root: NOTEBOOK.into(),
        ..FsChangedMessage::new()
    });
    world.settle();
    let asked = world.daemon.sent_of("fs_exists_many");
    assert_eq!(
        asked.len(),
        2,
        "every linked note is asked about again, at once"
    );
    assert_eq!(
        asked[1]["paths"],
        json!(["journal/2026-11-14.md", "knowledge/gone.md"])
    );
    assert!(
        broken(&world),
        "the mark stays while the answer is on its way"
    );

    world
        .daemon
        .reply_to(&asked[1], exists_many(&asked[1], |_| true));
    world.settle();
    assert!(!broken(&world), "the note now exists");
    world.advance(Duration::from_secs(1));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_link_asked_about_when_files_change_is_asked_again_and_marked_missing() {
    let disk = Disk::with(&[("knowledge/index.md", "[gone](gone.md)\n")]);
    let mut world = start(&disk);
    world
        .daemon
        .answer_in_turn("fs_exists_many", [Answer::Hold, Answer::Hold]);
    open_fullscreen(&mut world);
    world.daemon.emit(FsChangedMessage {
        paths: vec!["knowledge/other.md".into()],
        origin: "agent".into(),
        root: NOTEBOOK.into(),
        ..FsChangedMessage::new()
    });
    world.settle();
    let asked = world.daemon.sent_of("fs_exists_many");
    assert_eq!(
        asked.len(),
        2,
        "an answer asked before the change is not trusted, so the note is asked about again"
    );
    let missing = exists_many(&asked[0], |_| false);
    world.daemon.reply_to(&asked[0], missing.clone());
    world.daemon.reply_to(&asked[1], missing);
    world.settle();
    assert_eq!(
        world
            .screen()
            .get(Target::key("notebook.editor.line.0"))
            .description
            .as_deref(),
        Some("Link target not found in the notebook")
    );
    world.advance(Duration::from_secs(1));
    assert!(world.runtime_is_at_rest());
}

/// Pops editor tile n out into its own window, on plan.md, and returns the window's key.
fn popped_out_editor(disk: &Disk) -> (World, String) {
    let mut world = start_with(
        disk,
        Some(row(vec![pane("a"), editor_tile("n", "plan.md")])),
    );
    arrange(
        &mut world,
        row(vec![pane("a"), popped_out(editor_tile("n", "plan.md"))]),
        2,
    );
    let window = world.tile_windows()[0].key.clone();
    (world, window)
}

fn type_in_tile_window(world: &mut World, window: &str, words: &str) {
    world.tile_gesture(window, |d| {
        d.click(Target::key("notebook.tile.n.editor"));
        d.press("mod+down");
        d.type_text(words);
    });
}

fn main_tile_editor(world: &World) -> String {
    world
        .screen()
        .get(Target::key("notebook.tile.n.editor"))
        .value
        .clone()
        .unwrap_or_default()
}

#[test]
fn attndoc_opens_when_flag_is_off_and_surfaces_repair_notices_for_malformed_conflicts_and_duplicate_ids()
 {
    let valid = "{\"v\":1,\"blocks\":[\n  {\"id\":\"b_01\",\"t\":\"h1\",\"c\":[\"Plan\"]}\n]}\n";
    let invalid = "{\"v\":1,\"blocks\":[{\"id\":\"b_01\",\"t\":\"p\",\"c\":[\"truncated";
    let conflict = "{\"v\":1,\"blocks\":[\n<<<<<<< HEAD\n  {\"id\":\"b_01\",\"t\":\"p\",\"c\":[\"Local\"]}\n=======\n  {\"id\":\"b_01\",\"t\":\"p\",\"c\":[\"Remote\"]}\n>>>>>>> main\n]}\n";
    let dup_ids = "{\"v\":1,\"blocks\":[\n  {\"id\":\"b_01\",\"t\":\"p\",\"c\":[\"First\"]},\n  {\"id\":\"b_01\",\"t\":\"p\",\"c\":[\"Second\"]}\n]}\n";

    let disk = Disk::with(&[("plan.attndoc", valid)]);
    let mut world = start_with(
        &disk,
        Some(row(vec![pane("a"), editor_tile("n", "plan.attndoc")])),
    );
    assert_eq!(
        world
            .screen()
            .get(Target::key("notebook.tile.n.editor.block.b_01.input"))
            .value
            .as_deref(),
        Some("Plan")
    );
    assert!(
        world
            .screen()
            .find(Target::key("notebook.tile.n.attndoc.notice"))
            .is_none(),
        "valid .attndoc should show no repair notice"
    );
    world.advance(Duration::from_secs(1));
    assert!(world.runtime_is_at_rest());

    let notice_text = |world: &World| -> String {
        let screen = world.screen();
        let target = Target::key("notebook.tile.n.attndoc.notice");
        let node = screen.get(target.clone());
        let mut parts: Vec<String> = node.name.into_iter().collect();
        for desc in screen.descendants(target) {
            if let Some(name) = desc.name {
                parts.push(name);
            }
        }
        parts.join(" ")
    };

    let disk = Disk::with(&[("broken.attndoc", invalid)]);
    let mut world = start_with(
        &disk,
        Some(row(vec![pane("a"), editor_tile("n", "broken.attndoc")])),
    );
    assert_eq!(main_tile_editor(&world), invalid);
    let text = notice_text(&world);
    assert!(
        text.contains("invalid JSON"),
        "expected invalid JSON notice, got {text:?}"
    );
    let (open, close) = ("{\"id\":\"b\",\"t\":\"quote\",\"kids\":[", "]}");
    let deep = format!(
        "{{\"v\":1,\"blocks\":[{}{}]}}\n",
        open.repeat(4_000),
        close.repeat(4_000)
    );
    let disk = Disk::with(&[("deep.attndoc", deep.as_str())]);
    let too_deep = start_with(
        &disk,
        Some(row(vec![pane("a"), editor_tile("n", "deep.attndoc")])),
    );
    assert_eq!(main_tile_editor(&too_deep), deep);
    world.gesture(|d| {
        d.click(Target::key("notebook.tile.n.editor"));
        d.press("mod+a");
        d.type_text(valid);
    });
    assert!(
        world
            .screen()
            .find(Target::key("notebook.tile.n.attndoc.notice"))
            .is_none(),
        "repairing the raw JSON should clear the notice"
    );

    let disk = Disk::with(&[("conflict.attndoc", conflict)]);
    let world = start_with(
        &disk,
        Some(row(vec![pane("a"), editor_tile("n", "conflict.attndoc")])),
    );
    assert_eq!(main_tile_editor(&world), conflict);
    let text = notice_text(&world);
    assert!(
        text.contains("git conflict markers"),
        "expected git conflict markers notice, got {text:?}"
    );

    let disk = Disk::with(&[("dups.attndoc", dup_ids)]);
    let world = start_with(
        &disk,
        Some(row(vec![pane("a"), editor_tile("n", "dups.attndoc")])),
    );
    assert_eq!(
        world
            .screen()
            .get(Target::key("notebook.tile.n.editor.block.b_01.input"))
            .value
            .as_deref(),
        Some("First")
    );
    assert_eq!(
        world
            .screen()
            .get(Target::key("notebook.tile.n.editor.block.b_01_dup2.input"))
            .value
            .as_deref(),
        Some("Second")
    );
    let text = notice_text(&world);
    assert!(
        text.contains("Repaired 1 duplicate or missing block ID(s)"),
        "expected duplicate ID repair notice, got {text:?}"
    );
}
