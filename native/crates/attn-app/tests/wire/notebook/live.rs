use super::*;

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
    assert_eq!(open["path"], "knowledge/index.md");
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
fn an_agents_write_shows_in_an_editor_tile_as_it_lands() {
    let disk = Disk::with(&[("plan.md", PLAN)]);
    let mut world = start_with(
        &disk,
        Some(row(vec![pane("a"), editor_tile("n", "plan.md")])),
    );
    disk.write_as_agent(
        &mut world,
        "plan.md",
        json!([{ "at": 0, "ins": "Agent. " }]),
    );
    assert_eq!(main_tile_editor(&world), format!("Agent. {PLAN}"));
    world.advance(Duration::from_secs(3));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_refused_op_closes_its_client_and_goes_again_on_a_fresh_open() {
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
}

#[test]
fn typing_the_daemon_refuses_twice_in_a_row_stops_going_out_and_says_why() {
    let disk = Disk::with(&[("knowledge/index.md", INDEX)]);
    let mut world = start(&disk);
    open_fullscreen(&mut world);
    disk.refuse_ops(2);
    type_at_end(&mut world, "Kept here.");
    world.settle();
    world.advance(Duration::from_secs(3));

    assert_eq!(world.daemon.sent_of("live_doc_op").len(), 2);
    assert_eq!(disk.get("knowledge/index.md").as_deref(), Some(INDEX));
    assert_eq!(disk.live_clients("knowledge/index.md"), 0);
    assert!(editor_text(&world, "notebook.editor").ends_with("Kept here."));
    let notice = world.screen().get(Target::key("notebook.save-error"));
    assert!(
        notice.name.as_deref().unwrap_or("").contains("disk full"),
        "{notice:?}"
    );
    assert!(world.runtime_is_at_rest());
}

#[test]
fn opening_another_note_while_typing_is_in_flight_opens_it_at_once_and_the_typing_still_lands() {
    let disk = Disk::with(&[
        ("knowledge/index.md", INDEX),
        ("journal/2026-11-14.md", "# Friday\n"),
    ]);
    let mut world = start(&disk);
    open_fullscreen(&mut world);
    show_files(&mut world, "notebook");
    disk.hold_ops();
    type_at_end(&mut world, "Kept.");

    world.gesture(|d| d.click(Target::role("button").name("Friday")));
    assert_eq!(
        world
            .screen()
            .get(Target::key("notebook.document.title"))
            .name
            .as_deref(),
        Some("2026-11-14")
    );
    assert!(world.daemon.sent_of("live_doc_close").is_empty());

    let held = disk.held()[0].clone();
    disk.pass_ops();
    disk.confirm_held(
        &mut world,
        "knowledge/index.md",
        held["op"]["splices"].clone(),
    );
    let kept = format!("{INDEX}Kept.");
    assert_eq!(
        disk.get("knowledge/index.md").as_deref(),
        Some(kept.as_str())
    );
    assert_eq!(disk.live_clients("knowledge/index.md"), 0);
    world.advance(Duration::from_secs(3));
    assert!(world.runtime_is_at_rest());
}
