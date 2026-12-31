use super::*;
use attn_protocol::{ProfileID, SettingsUpdatedMessage};

const SIDE_NOTEBOOK: &str = "/home/me/attn-notebook-side";
const FAR_COPY: &str = "/far/notebook-copy/work";

/// The files of the profiles Work and Side, answered as the daemon does: a save is for the profile
/// it names, or else for the one shown, and a file in the other profile's Notebook, or in its copy
/// on the outpost, is refused.
#[derive(Clone)]
struct TwoProfiles {
    shown: Arc<Mutex<&'static str>>,
    /// Leaves the next save without an answer.
    holds: Arc<Mutex<bool>>,
    work: Disk,
    side: Disk,
}

impl TwoProfiles {
    fn new() -> TwoProfiles {
        TwoProfiles {
            shown: Arc::new(Mutex::new("work")),
            holds: Arc::default(),
            work: Disk::with(&[("knowledge/index.md", INDEX), ("plan.md", PLAN)]),
            side: Disk::with(&[("knowledge/index.md", "# Side index\n")]),
        }
    }

    fn save(&self, req: &Value) -> Value {
        let shown = *self.shown.lock().unwrap();
        let profile = req["profile_id"].as_str().unwrap_or(shown);
        let (own, disk, others) = match profile {
            "work" => (NOTEBOOK, &self.work, SIDE_NOTEBOOK),
            _ => (SIDE_NOTEBOOK, &self.side, NOTEBOOK),
        };
        let far = req["cmd"] == "tile_document_write";
        let event = if far {
            "tile_document_write_result"
        } else {
            "fs_write_result"
        };
        let path = req["path"].as_str().unwrap();
        let root = req["root"].as_str().unwrap_or(own);
        if root == others || (path.starts_with(FAR_COPY) && profile != "work") {
            return json!({ "event": event, "success": false,
                "error": format!("{path} is in another profile's Notebook") });
        }
        let name = path.strip_prefix(&format!("{FAR_COPY}/")).unwrap_or(path);
        let content = req["content"].as_str().unwrap();
        let current = disk.get(name).map(|c| hash(&c));
        let conflict = req["base_hash"].as_str().map(str::to_owned) != current;
        if !conflict {
            disk.put(name, content);
        }
        let result = json!({ "path": path, "conflict": conflict,
            "current_hash": current, "hash": hash(content) });
        if far {
            let mut reply = result;
            reply["event"] = json!(event);
            reply["success"] = json!(true);
            return reply;
        }
        json!({ "event": event, "success": true, "result": result })
    }

    fn serve_saves(&self, world: &World) {
        for cmd in ["fs_write", "tile_document_write"] {
            let files = self.clone();
            world.daemon.on(cmd, move |req| {
                let held = std::mem::take(&mut *files.holds.lock().unwrap());
                (!held).then(|| files.save(req))
            });
        }
    }

    fn start(&self, tree: Option<Value>) -> World {
        let world = start_with(&self.work, tree);
        self.serve_saves(&world);
        let files = self.clone();
        world.daemon.on("tile_document_read", move |req| {
            let name = req["path"]
                .as_str()
                .unwrap()
                .strip_prefix(&format!("{FAR_COPY}/"));
            let content = files.work.get(name.unwrap()).unwrap();
            json!({ "event": "tile_document_read_result", "success": true,
                "content": content, "hash": hash(&content) })
        });
        world
    }

    fn switch_to_side(&self, world: &mut World) {
        self.switch_to_side_in(world, SIDE_NOTEBOOK);
    }

    fn switch_to_side_in(&self, world: &mut World, notebook: &str) {
        *self.shown.lock().unwrap() = "side";
        self.side.serve(&world.daemon);
        self.serve_saves(world);
        let side = Profile {
            id: ProfileID::new("side"),
            name: "Side".into(),
            current_desktop_id: "side/desktop_1".into(),
            ..Profile::default()
        };
        let mut shown = desktop(row(vec![pane("a")]), 1);
        shown.id = "side/desktop_1".into();
        shown.profile_id = ProfileID::new("side");
        world.daemon.emit(ProfileArrangementChangedMessage {
            profile: side,
            desktops: vec![shown],
            ..ProfileArrangementChangedMessage::new()
        });
        world.daemon.emit(SettingsUpdatedMessage {
            profile_id: Some(ProfileID::new("side")),
            settings: Some(BTreeMap::from([(
                "notebook.root.effective".to_owned(),
                notebook.to_owned(),
            )])),
            ..SettingsUpdatedMessage::new()
        });
        world.settle();
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Edited {
    Tile,
    MarkdownTile,
    OutpostTile,
    OwnWindow,
    Fullscreen,
}

impl Edited {
    fn tree(self) -> Option<Value> {
        let markdown = |params: Value| {
            json!({ "type": "tile", "tile_id": "n", "tile_kind": "markdown",
                "tile_params": params.to_string() })
        };
        let tile = match self {
            Edited::Tile | Edited::OwnWindow => editor_tile("n", "plan.md"),
            Edited::MarkdownTile => markdown(json!({ "path": format!("{NOTEBOOK}/plan.md") })),
            Edited::OutpostTile => {
                markdown(json!({ "path": format!("{FAR_COPY}/plan.md"), "host": "far" }))
            }
            Edited::Fullscreen => return None,
        };
        Some(row(vec![pane("a"), tile]))
    }

    fn file(self) -> &'static str {
        match self {
            Edited::Fullscreen => "knowledge/index.md",
            _ => "plan.md",
        }
    }

    fn save(self) -> &'static str {
        match self {
            Edited::OutpostTile => "tile_document_write",
            _ => "fs_write",
        }
    }

    fn open(self, files: &TwoProfiles) -> World {
        let mut world = files.start(self.tree());
        let (path, host) = match self {
            Edited::OutpostTile => (format!("{FAR_COPY}/plan.md"), Some("far".to_owned())),
            _ => (format!("{NOTEBOOK}/plan.md"), None),
        };
        match self {
            Edited::MarkdownTile | Edited::OutpostTile => {
                world.daemon.emit(attn_protocol::DesktopTileContentMessage {
                    desktop_id: DESKTOP.into(),
                    tile_id: "n".into(),
                    tile_kind: "markdown".into(),
                    path,
                    host,
                    content: PLAN.into(),
                    hash: Some(hash(PLAN)),
                    ..attn_protocol::DesktopTileContentMessage::new()
                });
                world.settle();
            }
            Edited::Fullscreen => open_fullscreen(&mut world),
            Edited::OwnWindow => arrange(
                &mut world,
                row(vec![pane("a"), popped_out(editor_tile("n", "plan.md"))]),
                2,
            ),
            Edited::Tile => {}
        }
        world
    }

    fn type_words(self, world: &mut World, words: &str) {
        match self {
            Edited::Fullscreen => type_at_end(world, words),
            Edited::OwnWindow => {
                let window = world.tile_windows()[0].key.clone();
                type_in_tile_window(world, &window, words);
            }
            _ => type_at_end_of_tile(world, words),
        }
    }
}

/// What a switch left wrong for the edit `words`, which belongs in Work's file alone.
fn faults(world: &World, files: &TwoProfiles, edited: Edited, words: &str) -> Vec<String> {
    let mut faults = Vec::new();
    let text = files.work.get(edited.file()).unwrap();
    if !text.contains(words) {
        faults.push(format!("{edited:?}: Work's file holds {text:?}"));
    }
    if files.side.0.lock().unwrap().len() != 1
        || files.side.get("knowledge/index.md").as_deref() != Some("# Side index\n")
    {
        faults.push(format!("{edited:?}: a file of Side's changed"));
    }
    if let Some(notice) = world.screen().find(Target::key("notice.text")) {
        faults.push(format!("{edited:?}: the window says {:?}", notice.name));
    }
    if edited == Edited::Fullscreen {
        let shown = editor_text(world, "notebook.editor");
        if !shown.contains("Side index") {
            faults.push(format!(
                "{edited:?}: the fullscreen Notebook shows {shown:?}"
            ));
        }
    }
    faults
}

fn switched_within_the_autosave_delay(edited: Edited) {
    let files = TwoProfiles::new();
    let mut world = edited.open(&files);
    edited.type_words(&mut world, "Typed in Work.");
    assert!(
        world.daemon.sent_of(edited.save()).is_empty(),
        "{edited:?} saved before the switch"
    );

    files.switch_to_side(&mut world);

    let wrong = faults(&world, &files, edited, "Typed in Work.");
    assert!(wrong.is_empty(), "{wrong:#?}");
}

fn switched_with_a_save_in_flight(edited: Edited) {
    let files = TwoProfiles::new();
    let mut world = edited.open(&files);
    *files.holds.lock().unwrap() = true;
    edited.type_words(&mut world, "First.");
    world.advance(Duration::from_millis(700));
    let held = world.daemon.sent_of(edited.save()).pop().unwrap();
    let first = files.save(&held);
    edited.type_words(&mut world, " Second.");

    files.switch_to_side(&mut world);
    world.daemon.reply_to(&held, first);
    world.settle();

    let wrong = faults(&world, &files, edited, "First. Second.");
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn an_editor_tile_saves_an_edit_typed_just_before_a_profile_switch_to_the_profile_it_was_typed_in()
{
    switched_within_the_autosave_delay(Edited::Tile);
}

#[test]
fn an_editor_tile_saves_an_edit_typed_while_a_save_is_in_flight_after_a_profile_switch() {
    switched_with_a_save_in_flight(Edited::Tile);
}

#[test]
fn a_markdown_tile_saves_an_edit_typed_just_before_a_profile_switch_to_the_profile_it_was_typed_in()
{
    switched_within_the_autosave_delay(Edited::MarkdownTile);
}

#[test]
fn a_markdown_tile_saves_an_edit_typed_while_a_save_is_in_flight_after_a_profile_switch() {
    switched_with_a_save_in_flight(Edited::MarkdownTile);
}

#[test]
fn a_tile_of_an_outposts_file_saves_an_edit_typed_just_before_a_profile_switch_to_the_profile_it_was_typed_in()
 {
    switched_within_the_autosave_delay(Edited::OutpostTile);
}

#[test]
fn a_tile_of_an_outposts_file_saves_an_edit_typed_while_a_save_is_in_flight_after_a_profile_switch()
{
    switched_with_a_save_in_flight(Edited::OutpostTile);
}

#[test]
fn a_window_of_its_own_saves_an_edit_typed_just_before_a_profile_switch_to_the_profile_it_was_typed_in()
 {
    switched_within_the_autosave_delay(Edited::OwnWindow);
}

#[test]
fn a_window_of_its_own_saves_an_edit_typed_while_a_save_is_in_flight_after_a_profile_switch() {
    switched_with_a_save_in_flight(Edited::OwnWindow);
}

#[test]
fn the_fullscreen_notebook_saves_an_edit_typed_just_before_a_profile_switch_to_the_profile_it_was_typed_in()
 {
    switched_within_the_autosave_delay(Edited::Fullscreen);
}

#[test]
fn the_fullscreen_notebook_saves_an_edit_typed_while_a_save_is_in_flight_after_a_profile_switch() {
    switched_with_a_save_in_flight(Edited::Fullscreen);
}

#[test]
fn a_new_note_is_written_to_the_profile_the_app_shows_when_the_daemon_has_already_switched() {
    let files = TwoProfiles::new();
    let mut world = files.start(Some(row(vec![pane("a")])));
    world.daemon.on("fs_index", |_| {
        json!({ "event": "fs_index_result", "success": true, "root": NOTEBOOK,
            "files": ["plan.md"], "truncated": false })
    });
    world
        .automate("run", json!({ "name": "session.new" }))
        .unwrap();
    world.settle();
    world.gesture(|d| d.press("alt+n"));
    world.settle();

    *files.shown.lock().unwrap() = "side";
    world.gesture(|d| {
        d.type_text("Launch post");
        d.press("enter");
    });
    world.settle();

    assert_eq!(
        files.work.get("writing-inbox/launch-post.md").as_deref(),
        Some("# Launch post\n\n")
    );
    assert_eq!(files.side.get("writing-inbox/launch-post.md"), None);
}

#[test]
fn the_fullscreen_notebook_leaves_a_collab_document_of_the_other_profile_when_both_share_a_folder()
{
    let files = TwoProfiles::new();
    files.work.enable_collab();
    let mut world = files.start(None);
    open_fullscreen(&mut world);
    type_at_end(&mut world, "Typed in Work.");
    let typed = world.daemon.sent_of("live_doc_op").pop().unwrap();

    files.switch_to_side_in(&mut world, NOTEBOOK);

    let left = world.daemon.sent_of("live_doc_close");
    assert!(
        left.iter()
            .any(|c| c["doc"] == typed["doc"] && c["client"] == typed["client"]),
        "the app closed {left:?}, want the document Work typed in: {typed:?}"
    );
    let text = files.work.get("knowledge/index.md").unwrap();
    assert!(text.contains("Typed in Work."), "{text}");
}

const BLOCKS: &str = r#"{"v":1,"blocks":[
  {"id":"b_01","t":"p","c":["Hello"]}
]}
"#;

/// Work's block document `live.attndoc`, answered as the daemon does: each op is written to the
/// file until the app closes the document, whichever profile it shows, and refused after that.
#[derive(Clone, Default)]
struct Blocks {
    typed: Arc<Mutex<Vec<String>>>,
    /// Leaves each op without an answer.
    holds: Arc<Mutex<bool>>,
    closed: Arc<Mutex<bool>>,
}

impl Blocks {
    fn serve(&self, world: &World, files: &TwoProfiles) {
        let (blocks, work) = (self.clone(), files.work.clone());
        world.daemon.on("doc_block_open", move |_| {
            json!({ "event": "doc_block_snapshot", "success": true, "doc": "bd", "client": "c",
                "path": "live.attndoc", "rev": blocks.typed.lock().unwrap().len(), "stamp": "s",
                "doc_json": work.get("live.attndoc").unwrap(), "sidecar_json": "{}" })
        });
        let closed = self.closed.clone();
        world.daemon.on("doc_block_close", move |_| {
            *closed.lock().unwrap() = true;
            None::<Value>
        });
        let (blocks, files) = (self.clone(), files.clone());
        world.daemon.on("doc_block_op", move |req| {
            let holds = *blocks.holds.lock().unwrap();
            (!holds).then(|| blocks.write(&files, req))
        });
    }

    fn write(&self, files: &TwoProfiles, req: &Value) -> Value {
        if *self.closed.lock().unwrap() {
            return json!({ "event": "doc_block_refused", "doc": "bd", "client": "c",
                "op_id": req["op_id"], "error": "this client has not opened the document" });
        }
        let ops: Value = serde_json::from_str(req["ops_json"].as_str().unwrap()).unwrap();
        let added = ops
            .as_array()
            .unwrap()
            .iter()
            .map(|o| o["ins"].as_str().unwrap());
        let mut typed = self.typed.lock().unwrap();
        typed.push(added.collect());
        let content = BLOCKS.replace("Hello", &format!("Hello{}", typed.concat()));
        files.work.put("live.attndoc", &content);
        json!({ "event": "doc_block_ops", "doc": "bd", "client": "c", "op_id": req["op_id"],
            "rev": typed.len(), "stamp": "s", "ops_json": req["ops_json"], "sidecar_json": "{}" })
    }
}

/// Shows `live.attndoc` in a tile or the fullscreen Notebook. Gives back the key of its text.
fn show_live_document(world: &mut World, fullscreen: bool) -> &'static str {
    if fullscreen {
        world.daemon.on("fs_index", |_| {
            json!({ "event": "fs_index_result", "success": true, "root": NOTEBOOK,
                "files": ["live.attndoc"], "truncated": false })
        });
        open_fullscreen(world);
        world
            .automate("run", json!({ "name": "file.open" }))
            .unwrap();
        world.settle();
        world.gesture(|d| {
            d.type_text("live");
            d.press("enter");
        });
        world.settle();
        "notebook.editor.block.b_01.input"
    } else {
        let tree = row(vec![pane("a"), editor_tile("n", "live.attndoc")]);
        arrange(world, tree, 2);
        "notebook.tile.n.editor.block.b_01.input"
    }
}

/// Opens `live.attndoc` with one change on its way to the daemon and " more" typed after it, and
/// switches to Side. Gives back the change.
fn switched_with_a_block_change_in_flight(
    files: &TwoProfiles,
    blocks: &Blocks,
    fullscreen: bool,
) -> (World, Value) {
    files.work.put("live.attndoc", BLOCKS);
    let mut world = files.start(Some(row(vec![pane("a")])));
    blocks.serve(&world, files);
    let input = show_live_document(&mut world, fullscreen);
    *blocks.holds.lock().unwrap() = true;
    world.gesture(|d| {
        d.click(Target::key(input));
        d.press("end");
        d.type_text("!");
    });
    world.gesture(|d| d.type_text(" more"));
    let held = world.daemon.sent_of("doc_block_op");
    assert_eq!(held.len(), 1, "one change is on its way: {held:?}");
    files.switch_to_side(&mut world);
    *blocks.holds.lock().unwrap() = false;
    (world, held[0].clone())
}

fn block_document_keeps_what_was_typed(fullscreen: bool) {
    let (files, blocks) = (TwoProfiles::new(), Blocks::default());
    let (mut world, held) = switched_with_a_block_change_in_flight(&files, &blocks, fullscreen);

    world.daemon.reply_to(&held, blocks.write(&files, &held));
    world.settle();

    assert_eq!(
        files.work.get("live.attndoc").unwrap(),
        BLOCKS.replace("Hello", "Hello! more")
    );
    assert_eq!(world.daemon.sent_of("doc_block_close").len(), 1);
    assert!(world.daemon.sent_of("fs_write").is_empty());
    let notice = world.screen().find(Target::key("notice.text"));
    assert!(notice.is_none(), "the window says {notice:?}");
}

#[test]
fn an_editor_tile_sends_the_block_changes_still_unsent_at_a_profile_switch() {
    block_document_keeps_what_was_typed(false);
}

#[test]
fn the_fullscreen_notebook_sends_the_block_changes_still_unsent_at_a_profile_switch() {
    block_document_keeps_what_was_typed(true);
}

#[test]
fn a_block_change_refused_after_a_profile_switch_is_said_and_the_document_closed() {
    let (files, blocks) = (TwoProfiles::new(), Blocks::default());
    let (mut world, held) = switched_with_a_block_change_in_flight(&files, &blocks, false);

    world.daemon.reply_to(
        &held,
        json!({ "event": "doc_block_refused", "doc": "bd", "client": "c",
            "op_id": held["op_id"], "error": "the disk is full" }),
    );
    world.settle();
    world.daemon.emit(SettingsUpdatedMessage {
        profile_id: Some(ProfileID::new("side")),
        settings: Some(BTreeMap::from([
            (
                "notebook.root.effective".to_owned(),
                SIDE_NOTEBOOK.to_owned(),
            ),
            ("uiScale".to_owned(), "1.1".to_owned()),
        ])),
        ..SettingsUpdatedMessage::new()
    });
    world.settle();

    let notice = world.screen().find(Target::key("notice.text"));
    let said = notice.and_then(|n| n.name).unwrap_or_default();
    assert!(
        said.contains("Could not keep your edit of live.attndoc: the disk is full"),
        "the window says {said:?}"
    );
    assert_eq!(world.daemon.sent_of("doc_block_close").len(), 1);
}

/// Opens `live.attndoc` and types " typed" before the daemon answers the open. Gives
/// back the open and its answer.
fn typed_while_the_document_opens(
    files: &TwoProfiles,
    blocks: &Blocks,
    fullscreen: bool,
) -> (World, Value, Value) {
    files.work.put("live.attndoc", BLOCKS);
    let mut world = files.start(Some(row(vec![pane("a")])));
    blocks.serve(&world, files);
    world.daemon.on("doc_block_open", |_| None::<Value>);
    let input = show_live_document(&mut world, fullscreen);
    world.gesture(|d| {
        d.click(Target::key(input));
        d.press("end");
        d.type_text(" typed");
    });
    let open = world.daemon.sent_of("doc_block_open")[0].clone();
    let answer = json!({ "event": "doc_block_snapshot", "success": true, "doc": "bd",
        "client": "c", "path": "live.attndoc", "rev": 0, "stamp": "s", "doc_json": BLOCKS,
        "sidecar_json": "{}" });
    (world, open, answer)
}

#[test]
fn what_is_typed_while_a_block_document_opens_reaches_the_file() {
    let (files, blocks) = (TwoProfiles::new(), Blocks::default());
    let (mut world, open, answer) = typed_while_the_document_opens(&files, &blocks, false);

    world.daemon.reply_to(&open, answer);
    world.settle();

    assert_eq!(
        files.work.get("live.attndoc").unwrap(),
        BLOCKS.replace("Hello", "Hello typed")
    );
}

#[test]
fn what_is_typed_past_the_autosave_delay_while_a_block_document_opens_reaches_the_file() {
    let (files, blocks) = (TwoProfiles::new(), Blocks::default());
    let (mut world, open, answer) = typed_while_the_document_opens(&files, &blocks, false);
    world.advance(Duration::from_secs(2));
    world.gesture(|d| d.type_text(" more"));

    world.daemon.reply_to(&open, answer);
    world.settle();

    assert_eq!(
        files.work.get("live.attndoc").unwrap(),
        BLOCKS.replace("Hello", "Hello typed more")
    );
}

#[test]
fn what_is_typed_while_the_daemon_refuses_to_open_a_block_document_is_saved_to_the_file() {
    let (files, blocks) = (TwoProfiles::new(), Blocks::default());
    let (mut world, open, _) = typed_while_the_document_opens(&files, &blocks, false);

    let refusal = json!({ "event": "doc_block_snapshot", "success": false, "error": "no" });
    world.daemon.reply_to(&open, refusal);
    world.settle();
    world.advance(Duration::from_secs(2));

    assert_eq!(
        files.work.get("live.attndoc").unwrap(),
        BLOCKS.replace("Hello", "Hello typed")
    );
}

#[test]
fn leaving_a_block_document_that_is_still_opening_writes_what_was_typed_once() {
    let (files, blocks) = (TwoProfiles::new(), Blocks::default());
    let (mut world, open, answer) = typed_while_the_document_opens(&files, &blocks, true);
    world.daemon.on("fs_write", |_| None::<Value>);

    world.gesture(|d| d.click(Target::key("notebook.close")));
    world.daemon.reply_to(&open, answer);
    world.settle();

    let writes = world.daemon.sent_of("fs_write");
    assert_eq!(writes.len(), 1);
    assert_eq!(writes[0]["content"], BLOCKS.replace("Hello", "Hello typed"));
    assert!(world.daemon.sent_of("doc_block_op").is_empty());
    assert_eq!(world.daemon.sent_of("doc_block_close").len(), 1);
}

#[test]
fn the_fullscreen_notebook_opens_again_where_its_note_was_left() {
    const VIEW: &str = "notebook.scroll";
    let long: String = (0..200).map(|n| format!("Detail {n}.\n\n")).collect();
    let disk = Disk::with(&[("knowledge/index.md", &format!("# Index\n\n{long}"))]);
    let mut world = start_with(&disk, Some(row(vec![pane("a")])));
    open_fullscreen(&mut world);
    world.gesture(|d| {
        d.update(|_, tx| {
            tx.instant();
            tx.scroll_to_y(VIEW, 1200.0);
        })
    });
    world.settle();
    let at = |world: &World| world.screen().scrolled(Target::key(VIEW));
    assert_eq!(at(&world), Some(1200.0));
    world.gesture(|d| d.press("escape"));
    world.settle();
    if at(&world).is_some() {
        world.gesture(|d| d.press("escape"));
        world.settle();
    }
    assert_eq!(at(&world), None);
    open_fullscreen(&mut world);
    assert_eq!(at(&world), Some(1200.0));
}

impl TwoProfiles {
    fn come_back(&self, world: &mut World, kind: Edited, gap: bool) {
        *self.shown.lock().unwrap() = "work";
        self.work.serve(&world.daemon);
        self.serve_saves(world);
        world.daemon.emit(ProfileArrangementChangedMessage {
            profile: profile(),
            desktops: vec![desktop(kind.tree().unwrap(), 1)],
            ..ProfileArrangementChangedMessage::new()
        });
        if kind == Edited::MarkdownTile {
            world.daemon.emit(attn_protocol::DesktopTileContentMessage {
                desktop_id: DESKTOP.into(),
                tile_id: "n".into(),
                tile_kind: "markdown".into(),
                path: format!("{NOTEBOOK}/plan.md"),
                content: PLAN.into(),
                hash: Some(hash(PLAN)),
                ..attn_protocol::DesktopTileContentMessage::new()
            });
        }
        if gap {
            world.settle();
        }
        world.daemon.emit(SettingsUpdatedMessage {
            profile_id: Some(ProfileID::new("work")),
            settings: Some(BTreeMap::from([(
                "notebook.root.effective".to_owned(),
                NOTEBOOK.to_owned(),
            )])),
            ..SettingsUpdatedMessage::new()
        });
        world.settle();
    }
}

fn half_written(world: &World) -> Option<String> {
    let field = world
        .screen()
        .find(Target::key("notebook.tile.n.comment.field"));
    field.and_then(|field| field.value)
}

fn write_half_a_comment(world: &mut World) {
    world.gesture(|d| {
        d.click(Target::key("notebook.tile.n.editor.line.0"));
        d.press("home");
        d.press("shift+end");
    });
    world.gesture(|d| d.click(Target::key("notebook.tile.n.editor.comment-chip")));
    world.gesture(|d| d.type_text("half written"));
    assert_eq!(half_written(world).as_deref(), Some("half written"));
}

#[test]
fn a_half_written_comment_on_a_notebook_file_comes_back_when_its_profile_s_settings_come_late() {
    for kind in [Edited::Tile, Edited::MarkdownTile] {
        for gap in [false, true] {
            let files = TwoProfiles::new();
            let mut world = kind.open(&files);
            write_half_a_comment(&mut world);
            files.switch_to_side(&mut world);
            assert_eq!(half_written(&world), None, "{kind:?}");
            files.come_back(&mut world, kind, gap);
            let back = half_written(&world);
            assert_eq!(back.as_deref(), Some("half written"), "{kind:?}, {gap}");
        }
    }
}

#[test]
fn a_half_written_comment_outlasts_a_visit_too_short_to_read_its_note() {
    let files = TwoProfiles::new();
    let mut world = Edited::Tile.open(&files);
    write_half_a_comment(&mut world);
    files.switch_to_side(&mut world);

    *files.shown.lock().unwrap() = "work";
    world.daemon.on("fs_read", |_| None::<Value>);
    world.daemon.emit(ProfileArrangementChangedMessage {
        profile: profile(),
        desktops: vec![desktop(Edited::Tile.tree().unwrap(), 1)],
        ..ProfileArrangementChangedMessage::new()
    });
    world.daemon.emit(SettingsUpdatedMessage {
        profile_id: Some(ProfileID::new("work")),
        settings: Some(BTreeMap::from([(
            "notebook.root.effective".to_owned(),
            NOTEBOOK.to_owned(),
        )])),
        ..SettingsUpdatedMessage::new()
    });
    world.settle();
    assert_eq!(half_written(&world), None);
    files.switch_to_side(&mut world);
    files.come_back(&mut world, Edited::Tile, false);
    assert_eq!(half_written(&world).as_deref(), Some("half written"));
}
