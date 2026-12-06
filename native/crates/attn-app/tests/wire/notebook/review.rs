use super::*;

const NOTE_PATH: &str = "knowledge/index.md";
const NOTE: &str = "# Plan\n\n## Why\n\nWe ship on Friday.\n\n## How\n\nOne step at a time.\n";

impl Disk {
    /// The splices the daemon's revert of edit `edit` makes.
    fn revert_as(&self, edit: &str, splices: Value) {
        self.1
            .lock()
            .unwrap()
            .reverts
            .insert(edit.to_owned(), splices);
    }
}

fn to_review(world: &World) -> Option<String> {
    world
        .screen()
        .find(Target::key("notebook.editor.to-review"))
        .and_then(|n| n.name)
}

fn focused(world: &World) -> Option<String> {
    world.screen().focused().and_then(|n| n.key)
}

fn reviews_sent(world: &World) -> Vec<Value> {
    world
        .daemon
        .sent_of("live_doc_review")
        .into_iter()
        .map(|m| m["edits"].clone())
        .collect()
}

#[test]
fn an_agent_edit_waits_for_review_until_the_next_review_key_reaches_its_card_and_r_marks_it() {
    let disk = Disk::with(&[(NOTE_PATH, NOTE)]);
    let mut world = start(&disk);
    open_fullscreen(&mut world);
    assert_eq!(to_review(&world), None, "nobody else wrote in the note");

    let at = NOTE.find("One step").unwrap();
    disk.write_as_agent(
        &mut world,
        NOTE_PATH,
        json!([{ "at": at, "ins": "Agents go first. " }]),
    );
    let waiting = to_review(&world).expect("the status line counts the edit");
    assert_eq!(waiting, "1 to review");
    assert!(
        world
            .screen()
            .find(Target::key("notebook.editor.author.agent:s-a"))
            .is_some(),
        "the status line names the agent beside the count"
    );

    world.gesture(|d| d.press(next_review()));
    assert_eq!(focused(&world).as_deref(), Some("notebook.editor.review"));
    let card = world.screen().get(Target::key("notebook.editor.review"));
    assert_eq!(card.name.as_deref(), Some("Edit by Agent a"));

    world.gesture(|d| d.press("r"));
    assert_eq!(reviews_sent(&world), vec![json!(["e-1"])]);
    assert_eq!(to_review(&world), None, "{}", world.screen());
    assert!(
        world
            .screen()
            .find(Target::key("notebook.editor.review"))
            .is_none()
    );
    assert_eq!(focused(&world).as_deref(), Some("notebook.editor"));
    assert_eq!(
        editor_text(&world, "notebook.editor"),
        NOTE.replace("One step", "Agents go first. One step")
    );
    world.advance(Duration::from_secs(3));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn keys_on_an_edit_s_card_never_reach_the_note_and_tab_and_space_reach_its_buttons() {
    let disk = Disk::with(&[(NOTE_PATH, NOTE)]);
    let mut world = start(&disk);
    open_fullscreen(&mut world);
    let at = NOTE.find("One step").unwrap();
    disk.write_as_agent(
        &mut world,
        NOTE_PATH,
        json!([{ "at": at, "ins": "First. " }]),
    );
    let written = editor_text(&world, "notebook.editor");

    world.gesture(|d| d.press(next_review()));
    world.gesture(|d| {
        d.type_text("x");
        d.press("enter");
        d.press("tab");
    });
    assert_eq!(editor_text(&world, "notebook.editor"), written);
    assert!(world.daemon.sent_of("live_doc_op").is_empty());
    assert_eq!(
        focused(&world).as_deref(),
        Some("notebook.editor.review.reviewed")
    );

    world.gesture(|d| d.press("space"));
    assert_eq!(reviews_sent(&world), vec![json!(["e-1"])]);
    assert_eq!(editor_text(&world, "notebook.editor"), written);
}

#[test]
fn esc_on_an_edit_s_card_closes_it_until_the_caret_moves() {
    let disk = Disk::with(&[(NOTE_PATH, NOTE)]);
    let mut world = start(&disk);
    open_fullscreen(&mut world);
    let at = NOTE.find(" on Friday").unwrap();
    disk.write_as_agent(
        &mut world,
        NOTE_PATH,
        json!([{ "at": at, "del": " on Friday".len() }]),
    );
    let card = Target::key("notebook.editor.review");

    world.gesture(|d| d.press(next_review()));
    assert!(world.screen().find(card.clone()).is_some());
    world.gesture(|d| d.press("escape"));
    assert!(
        world.screen().find(card.clone()).is_none(),
        "{}",
        world.screen()
    );
    assert_eq!(focused(&world).as_deref(), Some("notebook.editor"));
    assert_eq!(to_review(&world).as_deref(), Some("1 to review"));

    world.gesture(|d| d.press(next_review()));
    assert!(world.screen().find(card).is_some());
}

#[test]
fn after_esc_on_an_edit_s_card_the_next_review_key_moves_on_unless_the_caret_moved() {
    let disk = Disk::with(&[(NOTE_PATH, NOTE)]);
    let mut world = start(&disk);
    open_fullscreen(&mut world);
    let first = NOTE.find("We ship").unwrap();
    disk.write_as_agent(
        &mut world,
        NOTE_PATH,
        json!([{ "at": first, "ins": "Agents say: " }]),
    );
    let second = NOTE.find("One step").unwrap() + "Agents say: ".len();
    disk.write_as_agent(
        &mut world,
        NOTE_PATH,
        json!([{ "at": second, "ins": "First. " }]),
    );
    assert_eq!(to_review(&world).as_deref(), Some("2 to review"));

    world.gesture(|d| {
        d.press(next_review());
        d.press("escape");
        d.press("mod+up");
        d.press(next_review());
        d.press("escape");
        d.press(next_review());
    });
    assert_eq!(focused(&world).as_deref(), Some("notebook.editor.review"));
    world.gesture(|d| d.press("r"));
    assert_eq!(reviews_sent(&world), vec![json!(["e-2"])]);

    world.gesture(|d| d.press(next_review()));
    world.gesture(|d| d.press("r"));
    assert_eq!(reviews_sent(&world), vec![json!(["e-2"]), json!(["e-1"])]);
    assert_eq!(to_review(&world), None, "{}", world.screen());
    world.advance(Duration::from_secs(3));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn revert_on_an_unreviewed_edit_that_removed_text_puts_the_text_back() {
    let disk = Disk::with(&[(NOTE_PATH, NOTE)]);
    let mut world = start(&disk);
    open_fullscreen(&mut world);
    let at = NOTE.find(" on Friday").unwrap();
    disk.write_as_agent(
        &mut world,
        NOTE_PATH,
        json!([{ "at": at, "del": " on Friday".len() }]),
    );
    assert_eq!(
        editor_text(&world, "notebook.editor"),
        NOTE.replace(" on Friday", "")
    );
    disk.revert_as("e-1", json!([{ "at": at, "ins": " on Friday" }]));

    world.gesture(|d| d.press(next_review()));
    world.gesture(|d| d.click(Target::key("notebook.editor.review.revert")));
    let reverts: Vec<Value> = world
        .daemon
        .sent_of("live_doc_revert")
        .into_iter()
        .map(|m| m["edit"].clone())
        .collect();
    assert_eq!(reverts, vec![json!("e-1")]);
    assert_eq!(editor_text(&world, "notebook.editor"), NOTE);
    assert_eq!(disk.get(NOTE_PATH).as_deref(), Some(NOTE));
    assert_eq!(to_review(&world), None, "{}", world.screen());
    world.advance(Duration::from_secs(3));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn typing_inside_an_agent_edit_reviews_it_and_typing_beside_it_does_not() {
    let disk = Disk::with(&[(NOTE_PATH, NOTE)]);
    let mut world = start(&disk);
    open_fullscreen(&mut world);
    disk.write_as_agent(
        &mut world,
        NOTE_PATH,
        json!([{ "at": 0, "ins": "Agents. " }]),
    );

    world.gesture(|d| {
        d.click(Target::key("notebook.editor"));
        d.press("mod+up");
        d.type_text("Me ");
    });
    assert!(reviews_sent(&world).is_empty(), "typed before the edit");
    assert!(to_review(&world).is_some());

    world.gesture(|d| {
        d.press("right");
        d.press("right");
        d.type_text("x");
    });
    assert_eq!(reviews_sent(&world), vec![json!(["e-1"])]);
    assert_eq!(to_review(&world), None, "{}", world.screen());
    world.advance(Duration::from_secs(3));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn open_session_on_an_agent_edit_s_card_leaves_the_notebook_for_the_agent_that_made_it() {
    let disk = Disk::with(&[(NOTE_PATH, NOTE)]);
    let mut world = start(&disk);
    open_fullscreen(&mut world);
    disk.write_as_agent(
        &mut world,
        NOTE_PATH,
        json!([{ "at": 0, "ins": "Agents. " }]),
    );

    world.gesture(|d| d.press(next_review()));
    world.gesture(|d| d.click(Target::key("notebook.editor.review.session")));
    assert!(
        world.screen().find(Target::key("notebook.panel")).is_none(),
        "{}",
        world.screen()
    );
    let window = world.automate("state", json!({ "of": "window" })).unwrap();
    assert_eq!(window["keyboard"]["pane"], json!("a"), "{window}");
}

#[test]
fn the_outline_marks_the_section_holding_an_edit_to_review_until_it_is_reviewed() {
    let disk = Disk::with(&[(NOTE_PATH, NOTE)]);
    let mut world = start(&disk);
    open_fullscreen(&mut world);
    show_files(&mut world, "notebook");
    let at = NOTE.find("One step").unwrap();
    disk.write_as_agent(
        &mut world,
        NOTE_PATH,
        json!([{ "at": at, "ins": "First. " }]),
    );

    let marked = |world: &World| -> Vec<bool> {
        (0..3)
            .map(|i| {
                world
                    .screen()
                    .get(Target::key(format!("notebook.outline.{i}")))
                    .description
                    .is_some_and(|d| d == "Holds an edit to review")
            })
            .collect()
    };
    assert_eq!(marked(&world), vec![false, false, true]);

    world.gesture(|d| d.press(next_review()));
    world.gesture(|d| d.press("r"));
    assert_eq!(marked(&world), vec![false, false, false]);
    world.advance(Duration::from_secs(3));
    assert!(world.runtime_is_at_rest());
}
