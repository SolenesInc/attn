//! The launcher's list that opens a note of the Notebook or makes a new one.

use super::new_note::{run, serve_index};
use super::*;
use attn_protocol::ProfileID;

/// Answers with `used`, the newest first, in another order, as the daemon ranks files by how
/// much they are used too.
fn serve_recents(world: &World, used: &[&str]) {
    world.daemon.on("recent_files", recents(used));
}

fn recents(used: &[&str]) -> impl Fn(&attn_testkit::Request) -> Value + Send + 'static {
    let files: Vec<Value> = (used.iter().enumerate())
        .map(|(i, path)| {
            json!({"path": format!("{NOTEBOOK}/{path}"), "source": "opened", "count": 1,
                "last_at": format!("2026-12-{:02}T10:00:00Z", 28 - i)})
        })
        .rev()
        .collect();
    move |r| {
        json!({"event": "recent_files_result", "request_id": r["request_id"],
            "success": true, "files": files})
    }
}

fn several() -> Disk {
    Disk::with(&[
        ("journal/index.md", "# Journal\n"),
        ("knowledge/index.md", "# Index\n"),
        ("knowledge/costs.md", "# Costs\n"),
        ("writing-inbox/launch-post.md", "# Launch post\n"),
        ("writing-inbox/plan.md", "# Plan\n"),
    ])
}

fn picker(disk: &Disk, used: &[&str]) -> World {
    let world = start_with(disk, Some(row(vec![pane("a")])));
    serve_index(&world, disk);
    serve_recents(&world, used);
    world
}

fn open(world: &mut World) {
    run(world, "session.goToDashboard");
    world.open_desktop();
    let chord = super::super::keys::chord(&attn_app::Action::NoteOpen);
    world.gesture(|d| d.key(chord));
    world.settle();
}

fn keys(world: &mut World, chord: &str) {
    world.gesture(|d| d.press(chord));
    world.settle();
}

fn types(world: &mut World, words: &str) {
    world.gesture(|d| d.type_text(words));
    world.settle();
}

/// The rows of the list, with the one that Enter takes in brackets.
fn listed(world: &World) -> Vec<String> {
    (world
        .screen()
        .all(Target::role("list-box-option"))
        .into_iter())
    .map(|row| {
        let taken = row.is("selected");
        let name = row.name.unwrap_or_default();
        if taken { format!("[{name}]") } else { name }
    })
    .collect()
}

fn opened(world: &World) -> Option<String> {
    let path = world.daemon.sent_of("open_markdown").pop()?["path"].clone();
    let path = path.as_str()?.strip_prefix(&format!("{NOTEBOOK}/"))?;
    Some(path.to_owned())
}

fn written(world: &World) -> Vec<Value> {
    (world.daemon.sent_of("fs_write").into_iter())
        .map(|write| write["path"].clone())
        .collect()
}

fn is_open(world: &World) -> bool {
    world.screen().find(Target::key("new-session")).is_some()
}

#[test]
fn the_picker_lists_notes_by_last_use_and_opens_the_one_that_is_typed() {
    let disk = several();
    let mut world = picker(
        &disk,
        &["writing-inbox/plan.md", "gone.md", "knowledge/costs.md"],
    );
    open(&mut world);
    let all = ["New note", "Open the Notebook", "[plan]", "costs"];
    assert_eq!(listed(&world), all);
    types(&mut world, "zzz");
    assert_eq!(listed(&world), ["[New note “zzz”]"]);
    keys(&mut world, "escape");
    assert_eq!(listed(&world), all);
    types(&mut world, "cos");
    assert_eq!(listed(&world), ["New note “cos”", "[costs]"]);
    keys(&mut world, "escape");
    assert_eq!(listed(&world), all);
    keys(&mut world, "up");
    keys(&mut world, "up");
    assert_eq!(listed(&world)[0], "[New note]");

    types(&mut world, "cos");
    assert_eq!(listed(&world), ["New note “cos”", "[costs]"]);
    keys(&mut world, "enter");
    assert_eq!(opened(&world).as_deref(), Some("knowledge/costs.md"));
    assert!(!is_open(&world));

    open(&mut world);
    types(&mut world, "launch po");
    assert_eq!(listed(&world), ["New note “launch po”", "[launch-post]"]);
    keys(&mut world, "enter");
    assert_eq!(
        opened(&world).as_deref(),
        Some("writing-inbox/launch-post.md")
    );
    assert!(written(&world).is_empty());
}

#[test]
fn enter_makes_a_note_only_when_no_note_matches_or_when_new_note_is_chosen() {
    let disk = several();
    let mut world = picker(&disk, &["writing-inbox/plan.md"]);
    open(&mut world);
    types(&mut world, "Fresh idea");
    assert_eq!(listed(&world), ["[New note “Fresh idea”]"]);
    keys(&mut world, "enter");
    assert_eq!(written(&world), ["writing-inbox/fresh-idea.md"]);

    open(&mut world);
    types(&mut world, "Plan");
    keys(&mut world, "up");
    assert_eq!(listed(&world), ["[New note “Plan”]", "plan"]);
    keys(&mut world, "enter");
    assert_eq!(written(&world).last().unwrap(), "writing-inbox/plan-2.md");
    assert_eq!(
        disk.get("writing-inbox/plan.md").as_deref(),
        Some("# Plan\n")
    );
}

#[test]
fn a_note_without_a_title_takes_the_next_free_name() {
    let disk = several();
    let mut world = picker(&disk, &[]);
    for path in ["writing-inbox/untitled.md", "writing-inbox/untitled-2.md"] {
        run(&mut world, "note.new");
        assert_eq!(listed(&world)[0], "[New note]");
        keys(&mut world, "enter");
        assert_eq!(opened(&world).as_deref(), Some(path));
        assert_eq!(disk.get(path).as_deref(), Some("# Untitled\n\n"));
    }

    run(&mut world, "note.new");
    disk.put("writing-inbox/untitled-3.md", "Theirs.\n");
    keys(&mut world, "enter");
    let path = "writing-inbox/untitled-4.md";
    assert_eq!(opened(&world).as_deref(), Some(path));
    let theirs = disk.get("writing-inbox/untitled-3.md");
    assert_eq!(theirs.as_deref(), Some("Theirs.\n"));
}

#[test]
fn with_no_notes_enter_makes_the_first_one_and_not_the_notebook() {
    let disk = Disk::with(&[]);
    let mut world = picker(&disk, &[]);
    open(&mut world);
    assert_eq!(listed(&world), ["[New note]", "Open the Notebook"]);
    keys(&mut world, "enter");
    assert_eq!(written(&world), ["writing-inbox/untitled.md"]);
}

#[test]
fn among_very_many_notes_a_title_none_has_makes_a_note_and_the_list_stays_short() {
    let files: Vec<(String, &str)> = (0..200)
        .map(|n| (format!("journal/launch-of-ports-{n}.md"), "# Day\n"))
        .collect();
    let files: Vec<(&str, &str)> = files.iter().map(|(p, c)| (p.as_str(), *c)).collect();
    let disk = Disk::with(&files);
    let used: Vec<&str> = files.iter().take(3).map(|(path, _)| *path).collect();
    let mut world = picker(&disk, &used);
    open(&mut world);
    assert_eq!(listed(&world).len(), 5);
    types(&mut world, "ports");
    assert_eq!(listed(&world).len(), 51);
    assert_eq!(listed(&world)[1], "[launch-of-ports-0]");
    for _ in 0..40 {
        keys(&mut world, "down");
    }
    let highlighted = world.screen().bounds(Target::key("new-session.note.41"));
    let list = world.screen().bounds(Target::key("new-session.notes"));
    let ([_, y, _, h], [_, top, _, tall]) = (highlighted.unwrap(), list.unwrap());
    assert!(y >= top && y + h <= top + tall, "the row is in view");
    keys(&mut world, "mod+a");
    types(&mut world, "Launch post");
    assert_eq!(listed(&world), ["[New note “Launch post”]"]);
    world.advance(Duration::from_secs(1));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn an_enter_before_the_notes_arrive_waits_for_them() {
    let disk = several();
    let mut world = picker(&disk, &[]);
    world
        .daemon
        .answer_in_turn("recent_files", [attn_testkit::Answer::Hold]);
    open(&mut world);
    keys(&mut world, "enter");
    assert!(written(&world).is_empty() && opened(&world).is_none());
    let request = world.daemon.sent_of("recent_files").pop().unwrap();
    let answer = recents(&["knowledge/costs.md"])(&request);
    world.daemon.reply_to(&request, answer);
    world.settle();
    assert_eq!(opened(&world).as_deref(), Some("knowledge/costs.md"));
    assert!(written(&world).is_empty());

    let mut world = picker(&disk, &[]);
    world
        .daemon
        .answer_in_turn("fs_index", [attn_testkit::Answer::Hold]);
    run(&mut world, "note.new");
    types(&mut world, "Costs");
    keys(&mut world, "enter");
    assert!(written(&world).is_empty());
    let request = world.daemon.sent_of("fs_index").pop().unwrap();
    let answer = json!({"event": "fs_index_result", "success": true, "root": NOTEBOOK,
        "files": ["knowledge/costs.md"], "truncated": false});
    world.daemon.reply_to(&request, answer);
    world.settle();
    assert_eq!(opened(&world).as_deref(), Some("knowledge/costs.md"));
    assert!(written(&world).is_empty());

    let mut world = picker(&disk, &[]);
    world
        .daemon
        .answer_in_turn("fs_index", [attn_testkit::Answer::Hold]);
    run(&mut world, "note.new");
    types(&mut world, "Costs");
    keys(&mut world, "enter");
    keys(&mut world, "escape");
    let request = world.daemon.sent_of("fs_index").pop().unwrap();
    let answer = json!({"event": "fs_index_result", "success": true, "root": NOTEBOOK,
        "files": ["knowledge/costs.md"], "truncated": false});
    world.daemon.reply_to(&request, answer);
    world.settle();
    assert!(is_open(&world));
    assert!(written(&world).is_empty() && opened(&world).is_none());
    assert_eq!(listed(&world), ["[New note]", "Open the Notebook"]);
}

#[test]
fn keys_in_the_list_of_notes_never_reach_the_places_behind_it() {
    let disk = several();
    let mut world = picker(&disk, &["writing-inbox/plan.md"]);
    open(&mut world);
    types(&mut world, "cos");
    keys(&mut world, "mod+enter");
    assert_eq!(opened(&world).as_deref(), Some("knowledge/costs.md"));
    assert!(world.daemon.sent_of("spawn_session").is_empty());
}

#[test]
fn open_the_notebook_in_the_list_docks_the_editor_tile_that_the_palette_opens() {
    let disk = several();
    let mut world = picker(&disk, &["writing-inbox/plan.md"]);
    run(&mut world, "notebook.openTile");
    open(&mut world);
    keys(&mut world, "up");
    assert_eq!(listed(&world)[1], "[Open the Notebook]");
    keys(&mut world, "enter");
    assert!(!is_open(&world));
    let docked = world.daemon.sent_of("desktop_dock_tile");
    assert_eq!(docked.len(), 2);
    for field in ["tile_kind", "tile_params", "edge"] {
        assert_eq!(docked[0][field], docked[1][field]);
    }
}

#[test]
fn an_empty_desktops_launcher_lists_notes_and_opens_one() {
    let disk = several();
    let mut world = picker(&disk, &["writing-inbox/plan.md"]);
    world.daemon.emit(ProfileArrangementChangedMessage {
        profile: Profile {
            id: ProfileID::new("work"),
            name: "Work".into(),
            current_desktop_id: DESKTOP.into(),
            ..Profile::default()
        },
        desktops: vec![Desktop {
            tree_json: String::new(),
            panes: vec![],
            active_pane_id: String::new(),
            ..desktop(row(vec![pane("a")]), 2)
        }],
        ..ProfileArrangementChangedMessage::new()
    });
    world.settle();
    world
        .daemon
        .answer_in_turn("recent_files", [attn_testkit::Answer::Hold]);
    open(&mut world);
    assert!(!is_open(&world));
    keys(&mut world, "enter");
    keys(&mut world, "escape");
    let request = world.daemon.sent_of("recent_files").pop().unwrap();
    world
        .daemon
        .reply_to(&request, recents(&["writing-inbox/plan.md"])(&request));
    world.settle();
    assert!(written(&world).is_empty() && opened(&world).is_none());
    assert_eq!(listed(&world)[2], "[plan]");
    types(&mut world, "zzz");
    assert_eq!(listed(&world), ["[New note “zzz”]"]);
    keys(&mut world, "escape");
    assert_eq!(listed(&world)[2], "[plan]");
    keys(&mut world, "enter");
    assert_eq!(opened(&world).as_deref(), Some("writing-inbox/plan.md"));
}
