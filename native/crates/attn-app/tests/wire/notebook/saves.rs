use super::*;

fn document_title(world: &World) -> Option<String> {
    world
        .screen()
        .find(Target::key("notebook.tile.n.document.title"))
        .and_then(|n| n.name.clone())
}

/// The write the app sent last, which the script held, put on disk and answered.
fn land_held_write(world: &mut World, disk: &Disk) -> String {
    let held = world.daemon.sent_of("fs_write").pop().unwrap();
    let (path, content) = (
        held["path"].as_str().unwrap(),
        held["content"].as_str().unwrap(),
    );
    disk.put(path, content);
    world.daemon.reply_to(&held, written(path, content));
    world.settle();
    content.to_owned()
}

fn plan_on_a_folder(disk: &Disk) -> World {
    start_with(
        disk,
        Some(row(vec![pane("a"), editor_tile("n", PLAN_ON_A_FOLDER)])),
    )
}

#[test]
fn typing_while_the_save_before_opening_another_note_is_in_flight_is_saved_before_it_opens() {
    let disk = Disk::with(&[("plan.md", PLAN), ("notes.md", "# Notes\n")]);
    let mut world = plan_on_a_folder(&disk);
    super::show_files(&mut world, "notebook.tile.n");
    world
        .daemon
        .answer_in_turn("fs_write", [Answer::Hold, Answer::Hold]);
    type_at_end_of_tile(&mut world, "One.");
    world.gesture(|d| d.click(Target::key("notebook.tile.n.file.notes.md")));
    type_at_end_of_tile(&mut world, " Two.");

    land_held_write(&mut world, &disk);
    assert_eq!(document_title(&world).as_deref(), Some("plan"));
    let second = land_held_write(&mut world, &disk);

    assert!(second.contains("One. Two."), "{second}");
    assert_eq!(document_title(&world).as_deref(), Some("notes"));
    world.advance(Duration::from_secs(3));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn typing_during_an_autosave_then_closing_the_tile_saves_the_newer_text_and_a_restart_shows_it() {
    let disk = Disk::with(&[("plan.md", PLAN)]);
    let mut world = plan_on_a_folder(&disk);
    world
        .daemon
        .answer_in_turn("fs_write", [Answer::Hold, Answer::Hold]);
    world.gesture(|d| {
        d.click(Target::key("notebook.tile.n.editor"));
        d.type_text("First. ");
    });
    world.advance(Duration::from_millis(700));
    world.gesture(|d| d.type_text("Second. "));
    arrange(&mut world, row(vec![pane("a")]), 2);

    land_held_write(&mut world, &disk);
    let second = land_held_write(&mut world, &disk);
    assert!(second.contains("First. Second. "), "{second}");
    world.advance(Duration::from_secs(3));
    assert!(world.runtime_is_at_rest());

    let mut restarted = plan_on_a_folder(&disk);
    let editor = restarted
        .screen()
        .get(Target::key("notebook.tile.n.editor"));
    assert!(
        editor
            .value
            .as_deref()
            .unwrap_or("")
            .contains("First. Second. "),
        "{editor:?}"
    );
    restarted.advance(Duration::from_secs(1));
    assert!(restarted.runtime_is_at_rest());
}

#[test]
fn a_save_that_fails_after_its_tile_left_the_screen_says_so() {
    let disk = Disk::with(&[("plan.md", PLAN)]);
    let mut world = plan_on_a_folder(&disk);
    world.daemon.answer_in_turn("fs_write", [Answer::Hold]);
    world.gesture(|d| {
        d.click(Target::key("notebook.tile.n.editor"));
        d.type_text("Lost? ");
    });
    world.advance(Duration::from_millis(700));
    let held = world.daemon.sent_of("fs_write").pop().unwrap();
    arrange(&mut world, row(vec![pane("a")]), 2);

    world.daemon.reply_to(
        &held,
        json!({ "event": "fs_write_result", "success": false, "error": "disk full" }),
    );
    world.settle();

    let notice = world
        .screen()
        .find(Target::key("notice.text"))
        .and_then(|n| n.name);
    assert_eq!(notice.as_deref(), Some("Could not save plan.md: disk full"));
}

#[test]
fn undoing_back_to_the_file_while_its_save_is_in_flight_saves_the_file_back() {
    let disk = Disk::with(&[("plan.md", PLAN)]);
    let mut world = plan_on_a_folder(&disk);
    world
        .daemon
        .answer_in_turn("fs_write", [Answer::Hold, Answer::Hold]);
    type_at_end_of_tile(&mut world, "Oops.");
    world.advance(Duration::from_millis(700));
    world.gesture(|d| d.press("mod+z"));

    land_held_write(&mut world, &disk);
    world.advance(Duration::from_millis(700));
    let second = land_held_write(&mut world, &disk);

    assert_eq!(second, PLAN);
    world.advance(Duration::from_secs(3));
    assert!(world.runtime_is_at_rest());
}

/// Pops editor tile n on a folder out into its own window, on plan.md, and returns the
/// window's key.
fn popped_out_on_a_folder(disk: &Disk) -> (World, String) {
    let mut world = plan_on_a_folder(disk);
    arrange(
        &mut world,
        row(vec![
            pane("a"),
            popped_out(editor_tile("n", PLAN_ON_A_FOLDER)),
        ]),
        2,
    );
    let window = world.tile_windows()[0].key.clone();
    (world, window)
}

/// Pops editor tile n on a folder out and holds the save of what it types there, brings the
/// tile back, types in the main window's tile until that edit saves and then once more, and
/// answers the held save with the conflict the main window's save made. Every later write is
/// held.
fn conflicted_pop_out_under_an_edited_tile(disk: &Disk) -> World {
    let (mut world, window) = popped_out_on_a_folder(disk);
    world
        .daemon
        .answer_in_turn("fs_write", std::iter::repeat_with(|| Answer::Hold).take(5));
    type_in_tile_window(&mut world, &window, "Popped-out draft.");
    world.advance(Duration::from_millis(700));
    let popped = world.daemon.sent_of("fs_write").pop().unwrap();

    arrange(
        &mut world,
        row(vec![pane("a"), editor_tile("n", PLAN_ON_A_FOLDER)]),
        3,
    );
    type_at_end_of_tile(&mut world, " Main saved.");
    world.advance(Duration::from_millis(700));
    land_held_write(&mut world, disk);
    type_at_end_of_tile(&mut world, " Main unsaved.");
    world.daemon.reply_to(
        &popped,
        json!({ "event": "fs_write_result", "success": true,
            "result": { "path": "plan.md", "conflict": true,
                "current_hash": hash(&disk.get("plan.md").unwrap()) } }),
    );
    world.settle();
    assert!(main_tile_editor(&world).contains("Main unsaved."));
    world
}

fn shows_conflict(world: &World) -> bool {
    world
        .screen()
        .find(Target::key("notebook.tile.n.document.conflict"))
        .is_some()
}

#[test]
fn a_conflicted_pop_out_draft_waiting_under_an_edited_tile_survives_the_tile_leaving_and_shows_when_it_returns()
 {
    let disk = Disk::with(&[("plan.md", PLAN)]);
    let mut world = conflicted_pop_out_under_an_edited_tile(&disk);

    arrange(&mut world, row(vec![pane("a")]), 4);
    assert!(land_held_write(&mut world, &disk).contains("Main unsaved."));
    arrange(
        &mut world,
        row(vec![pane("a"), editor_tile("n", PLAN_ON_A_FOLDER)]),
        5,
    );

    assert!(
        main_tile_editor(&world).contains("Popped-out draft."),
        "{}",
        world.screen()
    );
    assert!(shows_conflict(&world));
    world.gesture(|d| d.click(Target::role("button").name("Overwrite anyway")));
    assert!(land_held_write(&mut world, &disk).contains("Popped-out draft."));
    world.advance(Duration::from_secs(7));
    assert!(world.runtime_is_at_rest() && world.tile_windows_are_at_rest());
}

#[test]
fn a_conflicted_pop_out_draft_waiting_under_an_edited_tile_shows_there_once_that_edit_saves() {
    let disk = Disk::with(&[("plan.md", PLAN)]);
    let mut world = conflicted_pop_out_under_an_edited_tile(&disk);
    assert!(!shows_conflict(&world));

    world.advance(Duration::from_millis(700));
    assert!(land_held_write(&mut world, &disk).contains("Main unsaved."));

    assert!(
        main_tile_editor(&world).contains("Popped-out draft."),
        "{}",
        world.screen()
    );
    assert!(shows_conflict(&world));
    world.advance(Duration::from_secs(7));
    assert!(world.runtime_is_at_rest() && world.tile_windows_are_at_rest());
}

#[test]
fn opening_another_note_while_a_save_is_in_flight_waits_for_it_then_opens() {
    let disk = Disk::with(&[("plan.md", PLAN), ("notes.md", "# Notes\n")]);
    let mut world = plan_on_a_folder(&disk);
    super::show_files(&mut world, "notebook.tile.n");
    world.daemon.answer_in_turn("fs_write", [Answer::Hold]);
    type_at_end_of_tile(&mut world, "Kept.");
    world.advance(Duration::from_millis(700));
    let held = world.daemon.sent_of("fs_write").pop().unwrap();

    world.gesture(|d| d.click(Target::key("notebook.tile.n.file.notes.md")));
    assert_eq!(document_title(&world).as_deref(), Some("plan"));
    world
        .daemon
        .reply_to(&held, written("plan.md", held["content"].as_str().unwrap()));
    world.settle();
    assert_eq!(document_title(&world).as_deref(), Some("notes"));
    world.advance(Duration::from_secs(3));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn an_edit_typed_before_the_daemon_restarts_is_saved_once_it_is_back() {
    let disk = Disk::with(&[("plan.md", PLAN)]);
    let mut world = plan_on_a_folder(&disk);
    world.daemon.on(
        "desktop_show_leaf",
        |_| json!({ "event": "profile_action_result", "success": true }),
    );
    type_at_end_of_tile(&mut world, "Across a restart.");
    world.reconnect();
    assert!(
        main_tile_editor(&world).contains("Across a restart."),
        "the edit stays in the editor"
    );
    world.advance(Duration::from_millis(700));
    assert!(
        disk.get("plan.md").unwrap().contains("Across a restart."),
        "the edit saves once the daemon is back"
    );
    assert_eq!(
        world.daemon.sent_of("fs_write").len(),
        1,
        "the one write the daemon heard came after it was back"
    );
    world.advance(Duration::from_secs(3));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn bringing_a_popped_out_editor_back_while_it_saves_saves_what_was_typed_after_that_save_began() {
    let disk = Disk::with(&[("plan.md", PLAN)]);
    let (mut world, window) = popped_out_on_a_folder(&disk);
    world
        .daemon
        .answer_in_turn("fs_write", [Answer::Hold, Answer::Hold]);
    type_in_tile_window(&mut world, &window, "First.");
    world.advance(Duration::from_millis(700));
    let held = world.daemon.sent_of("fs_write").pop().unwrap();
    type_in_tile_window(&mut world, &window, " Second.");

    arrange(
        &mut world,
        row(vec![pane("a"), editor_tile("n", PLAN_ON_A_FOLDER)]),
        3,
    );
    let land = |world: &mut World, held: &Value| {
        let content = held["content"].as_str().unwrap();
        disk.put("plan.md", content);
        world.daemon.reply_to(held, written("plan.md", content));
        world.settle();
    };
    land(&mut world, &held);
    let again = world.daemon.sent_of("fs_write");
    assert_eq!(again.len(), 2, "{again:?}");
    assert_eq!(
        again[1]["base_hash"],
        hash(held["content"].as_str().unwrap())
    );
    land(&mut world, &again[1]);

    assert!(
        disk.get("plan.md").unwrap().contains("First. Second."),
        "{:?}",
        disk.get("plan.md")
    );
    world.daemon.emit(FsChangedMessage {
        paths: vec!["plan.md".into()],
        origin: "ui".into(),
        root: "/private/work/a".into(),
        ..FsChangedMessage::new()
    });
    world.settle();
    assert!(main_tile_editor(&world).contains("First. Second."));
    world.advance(Duration::from_secs(3));
    assert!(world.runtime_is_at_rest() && world.tile_windows_are_at_rest());
}

#[test]
fn a_popped_out_editor_brought_back_while_its_save_conflicts_shows_the_conflict_and_its_edit_in_the_main_window()
 {
    let disk = Disk::with(&[("plan.md", PLAN)]);
    let (mut world, window) = popped_out_on_a_folder(&disk);
    world.daemon.answer_in_turn("fs_write", [Answer::Hold]);
    type_in_tile_window(&mut world, &window, "Kept through the conflict.");
    world.advance(Duration::from_millis(700));
    let held = world.daemon.sent_of("fs_write").pop().unwrap();

    arrange(
        &mut world,
        row(vec![pane("a"), editor_tile("n", PLAN_ON_A_FOLDER)]),
        3,
    );
    disk.put("plan.md", "changed on disk\n");
    world.daemon.reply_to(
        &held,
        json!({ "event": "fs_write_result", "success": true,
            "result": { "path": "plan.md", "conflict": true, "current_hash": hash("changed on disk\n") } }),
    );
    world.settle();

    assert!(shows_conflict(&world), "{}", world.screen());
    assert!(main_tile_editor(&world).contains("Kept through the conflict."));
    assert_eq!(disk.get("plan.md").as_deref(), Some("changed on disk\n"));
    world.advance(Duration::from_secs(3));
    assert!(world.runtime_is_at_rest() && world.tile_windows_are_at_rest());
}

#[derive(Clone, Copy)]
enum Failure {
    Conflict,
}

const NOTE: &str = "knowledge/index.md";
const TILE: &str = "notebook.tile.n";

/// An editor tile on a folder, alone on its desktop, open on the index.
fn tile(window: Window) -> impl FnOnce(&Disk) -> World {
    move |disk| {
        let note = editor_tile("n", r#"{"root":"/work/a","path":"knowledge/index.md"}"#);
        start_in(disk, Some(row(vec![note])), window)
    }
}

/// The index, a long note, open in the editor tile `world_of` starts, scrolled far down with the
/// caret at the end of the line a third down the view, typed into, and its save held: the line
/// the caret is on.
fn typed_far_down(world_of: impl FnOnce(&Disk) -> World) -> (Disk, World, String) {
    typed_far_down_at(world_of, 1.0 / 3.0)
}

/// [`typed_far_down`] with the caret on the first whole line `down` of the way down the view.
fn typed_far_down_at(world_of: impl FnOnce(&Disk) -> World, down: f32) -> (Disk, World, String) {
    let disk = Disk::with(&[(NOTE, &twice_titled_note())]);
    let mut world = world_of(&disk);
    let scroll = Target::key(format!("{TILE}.scroll"));
    let [x, y, w, h] = world.screen().bounds(scroll.clone()).unwrap();
    world.gesture(|d| d.runtime.wheel(x + w / 2.0, y + h / 2.0, -1400.0));
    let screen = world.screen();
    let line = screen
        .descendants(scroll)
        .into_iter()
        .filter_map(|n| n.key)
        .filter(|key| key.starts_with(&format!("{TILE}.editor.line.")))
        .find(|key| {
            screen
                .bounds(Target::key(key))
                .is_some_and(|[_, top, _, _]| top >= y + h * down)
        })
        .expect("a line that far down the view");
    world
        .daemon
        .answer_in_turn("fs_write", [Answer::Hold, Answer::Hold]);
    world.gesture(|d| {
        d.click(Target::key(&line));
        d.press("end");
        d.type_text(" Far down.");
    });
    world.advance(Duration::from_millis(700));
    (disk, world, line)
}

/// Answers `held`, a save the script held, with `failure`.
fn fail(daemon: &Daemon, held: &Value, disk: &Disk, failure: &Failure) {
    let reply = match failure {
        Failure::Conflict => {
            disk.put(NOTE, "changed elsewhere\n");
            json!({ "event": "fs_write_result", "success": true,
                "result": { "path": NOTE, "conflict": true, "current_hash": hash("changed elsewhere\n") } })
        }
    };
    daemon.reply_to(held, reply);
}

/// What has the keyboard: its key, else its name, else its role.
fn keyboard_at(world: &World) -> String {
    world
        .screen()
        .focused()
        .map(|n| n.key.or(n.name).unwrap_or(n.role))
        .unwrap_or_default()
}

/// The stops Tab passes from Reload from disk to the note's editor.
fn tab_path_from_reload(world: &mut World) -> Vec<String> {
    let reload = format!("{TILE}.document.reload");
    world.gesture(|d| {
        assert!(
            d.runtime
                .accessibility_action(&reload, rune::accesskit::Action::Focus, None)
        );
    });
    let editor = format!("{TILE}.editor");
    let mut path = vec![keyboard_at(world)];
    while path.len() < 20 && path.last() != Some(&editor) {
        world.gesture(|d| d.press("tab"));
        path.push(keyboard_at(world));
    }
    path
}

/// Tab reaches the conflict's recovery after the title line and before Find in note, as it
/// did when the notice stood in the note's header, then the note.
#[test]
fn tab_reaches_a_conflicts_recovery_before_find_in_note_in_an_editor_tile() {
    let (disk, mut world, _) = typed_far_down(tile(WIDE));
    let held = world.daemon.sent_of("fs_write").pop().unwrap();
    fail(&world.daemon, &held, &disk, &Failure::Conflict);
    world.settle();
    let (reload, overwrite, find, editor) = (
        format!("{TILE}.document.reload"),
        format!("{TILE}.document.overwrite"),
        format!("{TILE}.editor.find"),
        format!("{TILE}.editor"),
    );
    assert_eq!(
        tab_path_from_reload(&mut world),
        [reload.as_str(), &overwrite, &editor]
    );
    world.gesture(|d| d.press("mod+f"));
    assert_eq!(keyboard_at(&world), find);
    assert_eq!(
        tab_path_from_reload(&mut world),
        [
            reload.as_str(),
            &overwrite,
            &find,
            "Previous",
            "Next",
            "Close",
            &editor
        ]
    );
}

#[test]
fn a_markdown_note_named_dot_markdown_opens_and_saves_from_the_file() {
    let disk = Disk::with(&[("notes.markdown", "# Notes\n")]);
    let mut world = start_with(
        &disk,
        Some(row(vec![pane("a"), editor_tile("n", "notes.markdown")])),
    );
    assert!(world.daemon.sent_of("live_doc_open").is_empty());
    assert_eq!(main_tile_editor(&world), "# Notes\n");
    world.gesture(|d| {
        d.click(Target::key("notebook.tile.n.editor"));
        d.press("mod+down");
        d.type_text("Saved.");
    });
    world.advance(Duration::from_secs(1));
    assert_eq!(
        disk.get("notes.markdown").as_deref(),
        Some("# Notes\nSaved.")
    );
    world.advance(Duration::from_secs(3));
    assert!(world.runtime_is_at_rest());
}
