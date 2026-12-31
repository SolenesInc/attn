use super::*;
use attn_protocol::ProfileID;

fn start(disk: &Disk) -> World {
    disk.enable_collab();
    super::start(disk)
}

fn start_with(disk: &Disk, tree: Option<Value>) -> World {
    disk.enable_collab();
    super::start_with(disk, tree)
}

fn popped_out_editor(disk: &Disk) -> (World, String) {
    disk.enable_collab();
    super::popped_out_editor(disk)
}

impl Disk {
    /// Refuses the next `n` ops the app sends, as a daemon that could not keep them.
    fn refuse_ops(&self, n: usize) {
        self.1.lock().unwrap().refusing = n;
    }

    /// Lets the ops the app sends apply at once again.
    fn pass_ops(&self) {
        self.1.lock().unwrap().hold = false;
    }

    /// Forgets the oldest op the app sent while held, as a daemon that never received it.
    fn drop_held(&self) {
        self.1.lock().unwrap().held.remove(0);
    }

    /// Applies the oldest held op as `splices` without telling any client, as a daemon whose
    /// confirmation was lost with the connection.
    fn apply_held_unheard(&self, path: &str, splices: Value) {
        let held = self.1.lock().unwrap().held.remove(0);
        let base = self.1.lock().unwrap().revs.get(path).copied().unwrap_or(0);
        let op = json!({ "id": held["op"]["id"], "base": base, "client": held["client"], "splices": splices });
        self.sequence(path, op, None);
    }
}

#[test]
fn typing_while_an_agent_writes_the_note_keeps_both_and_undo_takes_back_only_the_typing() {
    let disk = Disk::with(&[("knowledge/index.md", INDEX)]);
    let mut world = start(&disk);
    open_fullscreen(&mut world);
    disk.hold_ops();

    type_at_end(&mut world, "Mine.");
    assert_eq!(disk.held().len(), 1, "one op in flight");
    disk.write_as_agent(
        &mut world,
        "knowledge/index.md",
        json!([{ "at": 0, "ins": "Agent. " }]),
    );
    type_at_end(&mut world, " More.");
    assert_eq!(disk.held().len(), 1, "the rest waits for the op in flight");
    assert_eq!(
        editor_text(&world, "notebook.editor"),
        format!("Agent. {INDEX}Mine. More.")
    );

    let end = "Agent. ".len() + INDEX.len();
    disk.confirm_held(
        &mut world,
        "knowledge/index.md",
        json!([{ "at": end, "ins": "Mine." }]),
    );
    assert_eq!(
        disk.held().len(),
        1,
        "the rest goes once the first is confirmed"
    );
    assert_eq!(disk.held()[0]["op"]["base"], 2);
    disk.confirm_held(
        &mut world,
        "knowledge/index.md",
        json!([{ "at": end + 5, "ins": " More." }]),
    );
    let typed = format!("Agent. {INDEX}Mine. More.");
    assert_eq!(
        disk.get("knowledge/index.md").as_deref(),
        Some(typed.as_str())
    );
    assert_eq!(editor_text(&world, "notebook.editor"), typed);

    disk.pass_ops();
    world.gesture(|d| d.press("mod+z"));
    let untyped = format!("Agent. {INDEX}");
    assert_eq!(editor_text(&world, "notebook.editor"), untyped);
    assert_eq!(
        disk.get("knowledge/index.md").as_deref(),
        Some(untyped.as_str())
    );
    assert!(
        world.screen().find(Target::key("notice.text")).is_none(),
        "{}",
        world.screen()
    );
    world.advance(Duration::from_secs(3));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn an_op_the_daemon_applied_before_the_connection_dropped_is_not_sent_again() {
    let disk = Disk::with(&[("knowledge/index.md", INDEX)]);
    let mut world = start(&disk);
    open_fullscreen(&mut world);
    disk.hold_ops();
    type_at_end(&mut world, "Once.");
    disk.apply_held_unheard(
        "knowledge/index.md",
        json!([{ "at": INDEX.len(), "ins": "Once." }]),
    );
    disk.pass_ops();

    world.reconnect();
    world.settle();
    let once = format!("{INDEX}Once.");
    assert_eq!(
        disk.get("knowledge/index.md").as_deref(),
        Some(once.as_str())
    );
    assert_eq!(editor_text(&world, "notebook.editor"), once);
    assert_eq!(world.daemon.sent_of("live_doc_op").len(), 1);

    type_at_end(&mut world, " Then.");
    let then = format!("{INDEX}Once. Then.");
    assert_eq!(
        disk.get("knowledge/index.md").as_deref(),
        Some(then.as_str())
    );
    world.advance(Duration::from_secs(3));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn an_op_the_daemon_never_heard_before_the_connection_dropped_is_sent_again_with_what_followed() {
    let disk = Disk::with(&[("knowledge/index.md", INDEX)]);
    let mut world = start(&disk);
    open_fullscreen(&mut world);
    disk.hold_ops();
    type_at_end(&mut world, "Lost.");
    type_at_end(&mut world, " Kept.");
    disk.drop_held();
    disk.pass_ops();

    world.reconnect();
    world.settle();
    let both = format!("{INDEX}Lost. Kept.");
    assert_eq!(
        disk.get("knowledge/index.md").as_deref(),
        Some(both.as_str())
    );
    assert_eq!(editor_text(&world, "notebook.editor"), both);
    world.advance(Duration::from_secs(3));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_note_changed_while_the_connection_was_down_keeps_the_typing_and_the_other_change() {
    let disk = Disk::with(&[("knowledge/index.md", INDEX)]);
    let mut world = start(&disk);
    open_fullscreen(&mut world);
    disk.hold_ops();
    type_at_end(&mut world, "Mine.");
    disk.drop_held();
    disk.pass_ops();
    disk.put("knowledge/index.md", &format!("Elsewhere.\n{INDEX}"));

    world.reconnect();
    world.settle();
    let both = format!("Elsewhere.\n{INDEX}Mine.");
    assert_eq!(
        disk.get("knowledge/index.md").as_deref(),
        Some(both.as_str())
    );
    assert_eq!(editor_text(&world, "notebook.editor"), both);
    world.advance(Duration::from_secs(3));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_word_deleted_while_disconnected_stays_deleted_when_another_writer_changed_the_same_line() {
    for (note, deleted, theirs, both) in [
        ("red blue green", "blue ", "red blue GREEN", "red GREEN"),
        ("alpha b gamma", "b ", "ALPHA b GAMMA", "ALPHA GAMMA"),
    ] {
        let disk = Disk::with(&[("knowledge/index.md", note)]);
        let mut world = start(&disk);
        open_fullscreen(&mut world);
        let before = world.daemon.connections();
        world.daemon.disconnect();
        world.settle();
        let after = &note[note.find(deleted).unwrap() + deleted.len()..];
        world.gesture(|d| {
            d.click(Target::key("notebook.editor"));
            d.press("mod+down");
            for _ in after.chars() {
                d.press("left");
            }
            for _ in deleted.chars() {
                d.press("backspace");
            }
        });
        assert_eq!(
            editor_text(&world, "notebook.editor"),
            note.replacen(deleted, "", 1)
        );
        disk.put("knowledge/index.md", theirs);

        world.wait_for_reconnect(before);
        world.settle();
        assert_eq!(
            disk.get("knowledge/index.md").as_deref(),
            Some(both),
            "{note:?}"
        );
        assert_eq!(editor_text(&world, "notebook.editor"), both);
        world.advance(Duration::from_secs(3));
        assert!(world.runtime_is_at_rest());
    }
}

#[test]
fn an_op_the_daemon_applied_is_not_sent_again_when_another_writer_also_wrote_before_the_reconnect()
{
    let index_after = format!("Theirs.\n{INDEX}Mine. More.");
    for (note, from_end, first, more, theirs, after) in [
        (
            INDEX,
            "",
            "Mine.",
            " More.",
            "Theirs.\n",
            index_after.as_str(),
        ),
        (
            "Hello brave world today",
            " world today",
            " new",
            ",",
            "",
            "HELLO brave new, world today",
        ),
    ] {
        let disk = Disk::with(&[("knowledge/index.md", note)]);
        let mut world = start(&disk);
        open_fullscreen(&mut world);
        disk.hold_ops();
        world.gesture(|d| {
            d.click(Target::key("notebook.editor"));
            d.press("mod+down");
            for _ in from_end.chars() {
                d.press("left");
            }
            d.type_text(first);
        });
        world.gesture(|d| d.type_text(more));
        let at = note.len() - from_end.len();
        disk.apply_held_unheard("knowledge/index.md", json!([{ "at": at, "ins": first }]));
        let applied = disk.get("knowledge/index.md").unwrap();
        let written = format!("{theirs}{applied}").replacen("Hello", "HELLO", 1);
        disk.put("knowledge/index.md", &written);
        disk.pass_ops();

        world.reconnect();
        world.settle();
        assert_eq!(
            disk.get("knowledge/index.md").as_deref(),
            Some(after),
            "{note:?}"
        );
        assert_eq!(editor_text(&world, "notebook.editor"), after);
        let sent_after: Vec<String> = world.daemon.sent_of("live_doc_op")[1..]
            .iter()
            .flat_map(|op| op["op"]["splices"].as_array().cloned().unwrap_or_default())
            .map(|s| s["ins"].as_str().unwrap_or("").to_owned())
            .collect();
        assert_eq!(sent_after.concat(), more);
        world.advance(Duration::from_secs(3));
        assert!(world.runtime_is_at_rest());
    }
}

#[test]
fn typing_after_another_writer_replaced_the_text_before_the_caret_lands_after_the_replacement() {
    let disk = Disk::with(&[("knowledge/index.md", "old\nnext")]);
    let mut world = start(&disk);
    open_fullscreen(&mut world);
    world.gesture(|d| {
        d.click(Target::key("notebook.editor"));
        d.press("mod+down");
        for _ in 0.."next".len() {
            d.press("left");
        }
    });
    disk.write_as_agent(
        &mut world,
        "knowledge/index.md",
        json!([{ "at": 0, "del": 4, "ins": "NEW\n" }]),
    );
    world.gesture(|d| d.type_text(">"));
    assert_eq!(editor_text(&world, "notebook.editor"), "NEW\n>next");

    disk.write_as_agent(
        &mut world,
        "knowledge/index.md",
        json!([{ "at": "NEW\n>".len(), "ins": "+" }]),
    );
    world.gesture(|d| d.type_text("<"));
    assert_eq!(editor_text(&world, "notebook.editor"), "NEW\n><+next");
    assert_eq!(
        disk.get("knowledge/index.md").as_deref(),
        Some("NEW\n><+next")
    );
    world.advance(Duration::from_secs(3));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn undo_after_another_writer_replaced_the_text_before_the_step_puts_the_caret_after_the_replacement()
 {
    let disk = Disk::with(&[("knowledge/index.md", "old\nnext")]);
    let mut world = start(&disk);
    open_fullscreen(&mut world);
    world.gesture(|d| {
        d.click(Target::key("notebook.editor"));
        d.press("mod+down");
        for _ in 0.."next".len() {
            d.press("left");
        }
        d.type_text(">");
    });
    disk.write_as_agent(
        &mut world,
        "knowledge/index.md",
        json!([{ "at": 0, "del": 4, "ins": "NEW\n" }]),
    );
    world.gesture(|d| {
        d.press("mod+z");
        d.type_text("|");
    });
    assert_eq!(editor_text(&world, "notebook.editor"), "NEW\n|next");
    assert_eq!(
        disk.get("knowledge/index.md").as_deref(),
        Some("NEW\n|next")
    );
    world.advance(Duration::from_secs(3));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn typing_after_a_replacement_before_the_caret_lands_after_it_while_earlier_typing_is_in_flight() {
    let disk = Disk::with(&[("knowledge/index.md", "old\nnext")]);
    let mut world = start(&disk);
    open_fullscreen(&mut world);
    disk.hold_ops();
    type_at_end(&mut world, "!");
    world.gesture(|d| {
        for _ in 0.."next!".len() {
            d.press("left");
        }
    });
    disk.write_as_agent(
        &mut world,
        "knowledge/index.md",
        json!([{ "at": 0, "del": 4, "ins": "NEW\n" }]),
    );
    world.gesture(|d| d.type_text(">"));
    assert_eq!(editor_text(&world, "notebook.editor"), "NEW\n>next!");

    disk.pass_ops();
    disk.confirm_held(
        &mut world,
        "knowledge/index.md",
        json!([{ "at": "NEW\nnext".len(), "ins": "!" }]),
    );
    assert_eq!(
        disk.get("knowledge/index.md").as_deref(),
        Some("NEW\n>next!")
    );
    world.advance(Duration::from_secs(3));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_tile_that_leaves_while_its_typing_is_in_flight_closes_once_the_daemon_confirms_it() {
    let disk = Disk::with(&[("plan.md", PLAN)]);
    let tile = || editor_tile("n", "plan.md");
    let mut world = start_with(&disk, Some(row(vec![pane("a"), tile()])));
    disk.hold_ops();
    world.gesture(|d| {
        d.click(Target::key("notebook.tile.n.editor"));
        d.type_text("First. ");
    });
    arrange(&mut world, row(vec![pane("a")]), 2);
    assert!(world.daemon.sent_of("live_doc_close").is_empty());

    let held = disk.held()[0].clone();
    let splices = held["op"]["splices"].clone();
    disk.pass_ops();
    disk.confirm_held(&mut world, "plan.md", splices);
    assert_eq!(world.daemon.sent_of("live_doc_close").len(), 1);
    assert_eq!(disk.live_clients("plan.md"), 0);

    arrange(&mut world, row(vec![pane("a"), tile()]), 3);
    assert!(main_tile_editor(&world).contains("First. "));
    world.advance(Duration::from_secs(3));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn the_notebook_and_a_tile_on_the_same_note_type_into_one_document_and_close_apart() {
    let disk = Disk::with(&[("knowledge/index.md", INDEX)]);
    let params = r#"{"path":"knowledge/index.md"}"#;
    let mut world = start_with(&disk, Some(row(vec![pane("a"), editor_tile("n", params)])));
    world.gesture(|d| {
        d.click(Target::key("notebook.tile.n.editor"));
        d.press("mod+down");
        d.type_text("From the tile.");
    });
    open_fullscreen(&mut world);
    assert_eq!(disk.live_clients("knowledge/index.md"), 2);
    type_at_end(&mut world, " From the notebook.");
    let typed = format!("{INDEX}From the tile. From the notebook.");
    assert_eq!(
        disk.get("knowledge/index.md").as_deref(),
        Some(typed.as_str())
    );
    assert_eq!(editor_text(&world, "notebook.editor"), typed);

    world.gesture(|d| d.press("escape"));
    assert!(
        world
            .screen()
            .find(Target::key("notebook.editor"))
            .is_none()
    );
    assert_eq!(world.daemon.sent_of("live_doc_close").len(), 1);
    assert_eq!(disk.live_clients("knowledge/index.md"), 1);
    assert_eq!(main_tile_editor(&world), typed);
    world.advance(Duration::from_secs(3));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_renamed_note_keeps_its_editor_and_takes_its_new_name() {
    let disk = Disk::with(&[("knowledge/index.md", INDEX)]);
    let mut world = start(&disk);
    open_fullscreen(&mut world);
    type_at_end(&mut world, "Kept.");
    let open = world.daemon.sent_of("live_doc_open").pop().unwrap();
    let client = world.daemon.sent_of("live_doc_op").pop().unwrap()["client"].clone();
    world.daemon.emit(
        json!({ "event": "live_doc_snapshot", "doc": "doc:knowledge/index.md",
        "client": client, "path": "knowledge/home.md", "rev": 1, "document": { "text": "" } }),
    );
    world.settle();
    assert_eq!(open["path"], format!("{NOTEBOOK}/knowledge/index.md"));
    assert_eq!(
        world
            .screen()
            .get(Target::key("notebook.document.title"))
            .name
            .as_deref(),
        Some("home")
    );
    assert!(editor_text(&world, "notebook.editor").ends_with("Kept."));
    world.advance(Duration::from_secs(3));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_popped_out_editor_brought_back_while_its_typing_is_in_flight_sends_the_rest_and_closes() {
    let disk = Disk::with(&[("plan.md", PLAN)]);
    let (mut world, window) = popped_out_editor(&disk);
    disk.hold_ops();
    type_in_tile_window(&mut world, &window, "First.");
    type_in_tile_window(&mut world, &window, " Second.");
    assert_eq!(disk.held().len(), 1);

    arrange(
        &mut world,
        row(vec![pane("a"), editor_tile("n", "plan.md")]),
        3,
    );
    let held = disk.held()[0].clone();
    disk.pass_ops();
    disk.confirm_held(&mut world, "plan.md", held["op"]["splices"].clone());

    let typed = format!("{PLAN}First. Second.");
    assert_eq!(disk.get("plan.md").as_deref(), Some(typed.as_str()));
    assert_eq!(main_tile_editor(&world), typed);
    assert_eq!(
        disk.live_clients("plan.md"),
        1,
        "{:?}",
        world.daemon.sent_of("live_doc_close")
    );
    world.advance(Duration::from_secs(3));
    assert!(world.runtime_is_at_rest() && world.tile_windows_are_at_rest());
}

#[test]
fn closing_a_popped_out_editor_while_its_typing_is_in_flight_still_sends_the_rest() {
    let disk = Disk::with(&[("plan.md", PLAN)]);
    let (mut world, window) = popped_out_editor(&disk);
    disk.hold_ops();
    type_in_tile_window(&mut world, &window, "First.");
    type_in_tile_window(&mut world, &window, " Second.");

    world.close_tile_window(&window);
    arrange(
        &mut world,
        row(vec![pane("a"), editor_tile("n", "plan.md")]),
        3,
    );
    let held = disk.held()[0].clone();
    disk.pass_ops();
    disk.confirm_held(&mut world, "plan.md", held["op"]["splices"].clone());

    let typed = format!("{PLAN}First. Second.");
    assert_eq!(disk.get("plan.md").as_deref(), Some(typed.as_str()));
    assert_eq!(main_tile_editor(&world), typed);
    assert_eq!(disk.live_clients("plan.md"), 1);
    world.advance(Duration::from_secs(3));
    assert!(world.runtime_is_at_rest() && world.tile_windows_are_at_rest());
}

#[test]
fn typing_the_daemon_refuses_once_goes_again_and_twice_in_a_row_stops_going_out_and_says_why() {
    let disk = Disk::with(&[("knowledge/index.md", INDEX)]);
    let mut world = start(&disk);
    open_fullscreen(&mut world);
    disk.refuse_ops(1);
    type_at_end(&mut world, "Once.");
    world.settle();

    let once = format!("{INDEX}Once.");
    assert_eq!(
        disk.get("knowledge/index.md").as_deref(),
        Some(once.as_str())
    );
    assert_eq!(world.daemon.sent_of("live_doc_close").len(), 1);
    assert_eq!(world.daemon.sent_of("live_doc_open").len(), 2);
    assert_eq!(disk.live_clients("knowledge/index.md"), 1);
    world.advance(Duration::from_secs(3));
    assert!(world.runtime_is_at_rest());

    let sent = world.daemon.sent_of("live_doc_op").len();
    disk.refuse_ops(2);
    type_at_end(&mut world, " Kept here.");
    world.settle();
    world.advance(Duration::from_secs(3));

    assert_eq!(world.daemon.sent_of("live_doc_op").len() - sent, 2);
    assert_eq!(
        disk.get("knowledge/index.md").as_deref(),
        Some(once.as_str())
    );
    assert_eq!(disk.live_clients("knowledge/index.md"), 0);
    assert!(editor_text(&world, "notebook.editor").ends_with("Kept here."));
    let notice = world.screen().get(Target::key("notebook.save-error"));
    assert!(
        notice.name.as_deref().unwrap_or("").contains("disk full"),
        "{notice:?}"
    );
    assert!(world.runtime_is_at_rest());
}

/// The window's notebook is now `root`, as a daemon that came back with the profile on another
/// folder answers the app's next hello.
fn notebook_moves_to(world: &mut World, root: &str) {
    world.daemon.answer_hello_with(InitialStateMessage {
        selected_profile_id: Some(ProfileID::new("work")),
        profiles: Some(vec![Profile {
            id: ProfileID::new("work"),
            name: "Work".into(),
            current_desktop_id: DESKTOP.into(),
            ..Profile::default()
        }]),
        desktops: Some(vec![desktop(row(vec![pane("a")]), 1)]),
        settings: Some(BTreeMap::from([(
            "notebook.root.effective".into(),
            root.into(),
        )])),
        ..InitialStateMessage::new()
    });
}

#[test]
fn a_note_renamed_while_the_connection_was_down_keeps_the_typing_in_its_editor_and_says_why() {
    let disk = Disk::with(&[("knowledge/index.md", INDEX)]);
    let mut world = start(&disk);
    open_fullscreen(&mut world);
    disk.hold_ops();
    type_at_end(&mut world, "Not sent yet.");
    disk.drop_held();
    disk.pass_ops();
    disk.0.lock().unwrap().remove("knowledge/index.md");
    disk.put("knowledge/renamed.md", INDEX);

    world.reconnect();
    world.settle();
    world.advance(Duration::from_secs(3));
    assert_eq!(
        editor_text(&world, "notebook.editor"),
        format!("{INDEX}Not sent yet.")
    );
    let notice = world.screen().get(Target::key("notebook.save-error"));
    assert!(
        notice
            .name
            .as_deref()
            .unwrap_or("")
            .contains("knowledge/index.md does not exist"),
        "{notice:?}"
    );
    assert_eq!(disk.get("knowledge/renamed.md").as_deref(), Some(INDEX));
    assert_eq!(world.daemon.sent_of("live_doc_op").len(), 1);
    assert!(world.runtime_is_at_rest());
}

#[test]
fn typing_from_a_notebook_the_window_left_never_reaches_the_same_named_note_of_the_new_one() {
    let path = "knowledge/index.md";
    let old = Disk::with(&[(path, INDEX)]);
    let new = Disk::with(&[(path, INDEX)]);
    let mut world = start(&old);
    open_fullscreen(&mut world);
    old.hold_ops();
    type_at_end(&mut world, "Only for the first notebook.");
    old.drop_held();
    new.serve(&world.daemon);
    notebook_moves_to(&mut world, "/home/me/other-notebook");

    world.reconnect();
    world.settle();
    world.advance(Duration::from_secs(3));
    assert_eq!(new.get(path).as_deref(), Some(INDEX));
    assert_eq!(world.daemon.sent_of("live_doc_op").len(), 1);
    assert_eq!(
        editor_text(&world, "notebook.editor"),
        format!("{INDEX}Only for the first notebook.")
    );
    let notice = world.screen().get(Target::key("notebook.save-error"));
    assert!(
        notice
            .name
            .as_deref()
            .unwrap_or("")
            .contains("the Notebook is now another folder"),
        "{notice:?}"
    );
    assert!(world.runtime_is_at_rest());
}

/// Opens `path` from the fullscreen Notebook's files pane, opening its folder first.
fn open_from_tree(world: &mut World, path: &str) {
    let file = format!("notebook.file.{path}");
    if world.screen().find(Target::key(&file)).is_none() {
        let (folder, _) = path.rsplit_once('/').unwrap();
        world.gesture(|d| d.click(Target::key(format!("notebook.file.{folder}"))));
    }
    world.gesture(|d| d.click(Target::key(&file)));
}

fn offer(world: &World) -> Option<String> {
    let screen = world.screen();
    Some(
        screen
            .find(Target::key("notice.offer"))?
            .name
            .clone()
            .unwrap_or_default(),
    )
}

#[test]
fn typing_refused_twice_after_its_note_left_the_screen_is_told_and_shown_when_asked() {
    let path = "knowledge/index.md";
    let friday = "journal/2026-11-14.md";
    let disk = Disk::with(&[(path, INDEX), (friday, "# Friday\n")]);
    let mut world = start(&disk);
    open_fullscreen(&mut world);
    show_files(&mut world, "notebook");
    disk.hold_ops();
    type_at_end(&mut world, "Not kept.");
    let held = disk.held()[0].clone();
    disk.drop_held();
    open_from_tree(&mut world, friday);
    disk.pass_ops();
    disk.refuse_ops(1);
    world.daemon.emit(json!({
        "event": "live_doc_refused", "doc": held["doc"], "client": held["client"],
        "op_id": held["op"]["id"], "error": "the daemon could not keep it: disk full"
    }));
    world.settle();

    assert_eq!(world.daemon.sent_of("live_doc_op").len(), 2);
    assert_eq!(disk.get(path).as_deref(), Some(INDEX));
    let told = offer(&world).unwrap_or_default();
    assert!(
        told.contains("Could not keep your edit of knowledge/index.md")
            && told.contains("disk full"),
        "{told}"
    );

    world.advance(Duration::from_secs(11));
    assert_eq!(offer(&world), None);
    open_from_tree(&mut world, path);
    assert_eq!(editor_text(&world, "notebook.editor"), INDEX);
    assert!(offer(&world).is_some_and(|o| o.contains("disk full")));

    world.gesture(|d| d.click(Target::key("notice.offer")));
    assert_eq!(
        editor_text(&world, "notebook.editor"),
        format!("{INDEX}Not kept.")
    );
    let notice = world.screen().get(Target::key("notebook.save-error"));
    assert!(
        notice.name.as_deref().unwrap_or("").contains("disk full"),
        "{notice:?}"
    );

    open_from_tree(&mut world, friday);
    world.advance(Duration::from_secs(11));
    open_from_tree(&mut world, path);
    assert_eq!(editor_text(&world, "notebook.editor"), INDEX);
    assert_eq!(offer(&world), None);
    assert_eq!(world.daemon.sent_of("live_doc_op").len(), 2);
    world.advance(Duration::from_secs(3));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn typing_a_closed_pop_out_could_not_send_is_told_and_shown_in_the_main_window() {
    let disk = Disk::with(&[("plan.md", PLAN)]);
    let (mut world, window) = popped_out_editor(&disk);
    disk.hold_ops();
    type_in_tile_window(&mut world, &window, "Not sent.");
    disk.drop_held();
    world.close_tile_window(&window);
    disk.pass_ops();
    disk.0.lock().unwrap().remove("plan.md");
    disk.put("plan-renamed.md", PLAN);

    world.reconnect();
    world.settle();
    let told = offer(&world).unwrap_or_default();
    assert!(
        told.contains("Could not keep your edit of plan.md")
            && told.contains("plan.md does not exist"),
        "{told}"
    );
    world.gesture(|d| d.click(Target::key("notice.offer")));
    assert_eq!(
        editor_text(&world, "notebook.editor"),
        format!("{PLAN}Not sent.")
    );
    assert_eq!(disk.get("plan-renamed.md").as_deref(), Some(PLAN));
    assert_eq!(world.daemon.sent_of("live_doc_op").len(), 1);
    world.advance(Duration::from_secs(11));
    assert!(world.runtime_is_at_rest() && world.tile_windows_are_at_rest());
}

#[test]
fn identical_text_inserted_by_another_writer_while_unapplied_op_is_in_flight_is_not_dropped() {
    let disk = Disk::with(&[("knowledge/index.md", "aaa")]);
    let mut world = start(&disk);
    open_fullscreen(&mut world);
    disk.hold_ops();
    world.gesture(|d| {
        d.click(Target::key("notebook.editor"));
        d.press("mod+down");
        d.type_text("a");
    });
    disk.drop_held();
    disk.put("knowledge/index.md", "aaaa");
    disk.pass_ops();

    world.reconnect();
    world.settle();
    assert_eq!(
        disk.get("knowledge/index.md").as_deref(),
        Some("aaaaa"),
        "unapplied identical edit must not be dropped by diff heuristics"
    );
    assert_eq!(editor_text(&world, "notebook.editor"), "aaaaa");
    world.advance(Duration::from_secs(3));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn reconnecting_with_since_entries_keeps_pre_reconnect_client_tie_breaker() {
    let disk = Disk::with(&[("knowledge/index.md", "")]);
    let mut world = start(&disk);
    let opens = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let first_op_id = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
    let opens_c = opens.clone();
    let op_id_open = first_op_id.clone();
    let collab = json!({
        "active": true,
        "profile_id": "work",
        "policy": "suggest_on_yours",
        "collaborators": [{ "kind": "agent", "session_id": "s-a", "name": "Agent a" }]
    });
    world.daemon.on("live_doc_open", move |req| {
        let idx = opens_c.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        if idx == 0 {
            json!({
                "event": "live_doc_snapshot",
                "request_id": req["request_id"],
                "success": true,
                "doc": "ld-tie",
                "path": req["path"],
                "client": "c1",
                "rev": 0,
                "document": { "text": "", "collab": collab }
            })
        } else {
            let applied_id = op_id_open.lock().unwrap().clone();
            assert_eq!(req["since_rev"], 0);
            assert_eq!(req["pending_op_id"], applied_id);
            json!({
                "event": "live_doc_snapshot",
                "request_id": req["request_id"],
                "success": true,
                "doc": "ld-tie",
                "path": req["path"],
                "client": "c3",
                "rev": 2,
                "pending_op_applied": true,
                "document": { "text": "AB", "collab": collab },
                "since_entries": [
                    {
                        "rev": 1,
                        "kind": "splices",
                        "op": {
                            "id": "op-peer",
                            "base": 0,
                            "client": "c2",
                            "splices": [{ "at": 0, "del": 0, "ins": "B" }]
                        }
                    },
                    {
                        "rev": 2,
                        "kind": "splices",
                        "op": {
                            "id": applied_id,
                            "base": 0,
                            "client": "c1",
                            "splices": [{ "at": 0, "del": 0, "ins": "A" }]
                        }
                    }
                ]
            })
        }
    });
    let op_calls = std::sync::atomic::AtomicUsize::new(0);
    let op_id_seen = first_op_id.clone();
    world.daemon.on("live_doc_op", move |req| {
        let n = op_calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        if n == 0 {
            *op_id_seen.lock().unwrap() = req["op"]["id"].as_str().unwrap_or_default().to_owned();
            None
        } else {
            Some(json!({
                "event": "live_doc_entry",
                "doc": "ld-tie",
                "entry": {
                    "rev": 3,
                    "kind": "splices",
                    "author": { "kind": "human", "id": "user" },
                    "op": req["op"]
                }
            }))
        }
    });

    open_fullscreen(&mut world);
    world.gesture(|d| {
        d.click(Target::key("notebook.editor"));
        d.type_text("A");
    });
    world.settle();
    world.gesture(|d| d.type_text("!"));
    world.settle();
    world.reconnect();
    world.settle();

    assert_eq!(editor_text(&world, "notebook.editor"), "A!B");
    let ops = world.daemon.sent_of("live_doc_op");
    assert_eq!(
        ops.len(),
        2,
        "only the queued '!' op should be sent after reconnect: {ops:?}"
    );
    assert_eq!(ops[1]["op"]["base"], 2);
    assert_eq!(ops[1]["op"]["splices"][0]["at"], 1);
    assert_eq!(ops[1]["op"]["splices"][0]["ins"], "!");
}

#[test]
fn a_thread_inside_a_closed_diagram_shows_on_its_drawing() {
    let note = "Before.\n\n```mermaid\nflowchart LR\n  A[Start] --> B[End]\n```\n\nAfter.\n";
    let at = note.find("A[Start]").unwrap();
    let marked = |threads: Value| {
        let disk = Disk::with(&[("knowledge/index.md", note)]);
        let mut world = start(&disk);
        world.daemon.on("live_doc_open", move |req| {
            json!({
                "event": "live_doc_snapshot",
                "success": true,
                "doc": "ld-plan",
                "path": req["path"],
                "client": "c1",
                "rev": 1,
                "document": { "text": note, "suggestions": [], "threads": threads,
                    "collab": { "active": true, "profile_id": "work", "policy": "suggest_all",
                        "collaborators": [] } }
            })
        });
        open_fullscreen(&mut world);
        world.settle();
        assert!(!world.daemon.sent_of("live_doc_open").is_empty());
        let elements = world.runtime().elements();
        elements
            .iter()
            .any(|e| e.key.as_deref() == Some("notebook.editor.line.2.marked"))
    };
    assert!(marked(json!([{
        "id": "t-1", "start": at, "end": at + 8, "quote": "A[Start]", "kind": "comment",
        "messages": [{ "id": "m-1", "author": { "kind": "user" }, "text": "Say why.",
            "created_at": "2026-12-09T12:00:00Z" }]
    }])));
    assert!(!marked(json!([])));
}
