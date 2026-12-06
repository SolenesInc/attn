use super::*;

const PATH: &str = "writing-inbox/launch-post.md";
const NOTE: &str = "# Launch post\n\nWe ship the new launcher next week.\n";
const PASSAGE: &str = "We ship the new launcher next week.";

/// The annotation drafts the daemon keeps: each save's marks, and each send's reply.
fn serve_annotations(world: &World) -> Arc<Mutex<Vec<Value>>> {
    let kept = Arc::new(Mutex::new(Vec::<Value>::new()));
    let draft = |marks: &[Value], r: &Value, event: &str| {
        json!({ "event": event, "request_id": r["request_id"], "document_uri": r["document_uri"],
            "source_kind": r["source_kind"], "success": true, "annotations": marks, "generation": marks.len() })
    };
    let read = kept.clone();
    world.daemon.on("markdown_annotations_get", move |r| {
        draft(&read.lock().unwrap(), r, "markdown_annotations_get_result")
    });
    let written = kept.clone();
    world.daemon.on("markdown_annotations_save", move |r| {
        let mut marks = written.lock().unwrap();
        for gone in r["removed_ids"].as_array().into_iter().flatten() {
            marks.retain(|m| &m["id"] != gone);
        }
        for upsert in r["upserts"].as_array().into_iter().flatten() {
            marks.retain(|m| m["id"] != upsert["id"]);
            marks.push(upsert.clone());
        }
        draft(&marks, r, "markdown_annotations_save_result")
    });
    let marks = kept.clone();
    world.daemon.on("markdown_annotations_submit", move |r| {
        let mut marks = kept.lock().unwrap();
        if r["only_ids"].as_array().is_some_and(|ids| !ids.is_empty()) {
            let mut refused = draft(&marks, r, "markdown_annotations_submit_result");
            refused["success"] = json!(false);
            refused["error"] = json!("only_ids names questions, and a comment is no question");
            return refused;
        }
        marks.clear();
        let mut reply = draft(&marks, r, "markdown_annotations_submit_result");
        reply["status"] = json!("delivered");
        reply["target_session_id"] = r["target_session_id"].clone();
        reply
    });
    marks
}

fn with_sessions(world: &mut World) {
    world.daemon.emit(attn_protocol::SessionsUpdatedMessage {
        sessions: Some(
            ["a", "b"]
                .map(|agent| Session {
                    id: format!("s-{agent}"),
                    label: format!("Agent {agent}"),
                    directory: format!("/work/{agent}"),
                    profile_id: "work".into(),
                    ..Session::default()
                })
                .to_vec(),
        ),
        ..attn_protocol::SessionsUpdatedMessage::new()
    });
    world.settle();
}

fn note_tile(bound: Option<&str>) -> Value {
    let mut tile = editor_tile("n", PATH);
    if let Some(session) = bound {
        tile["tile_session_id"] = json!(session);
    }
    tile
}

fn note_beside(bound: Option<&str>) -> (Disk, World) {
    let disk = Disk::with(&[(PATH, NOTE)]);
    let mut world = start_with(&disk, Some(row(vec![pane("a"), note_tile(bound)])));
    serve_annotations(&world);
    with_sessions(&mut world);
    (disk, world)
}

fn choose_agent() -> &'static str {
    if crate::wire::mac() {
        "mod+alt+t"
    } else {
        "mod+alt+shift+t"
    }
}

fn chip(world: &World) -> Option<String> {
    world
        .screen()
        .find(Target::key("notebook.tile.n.agent"))
        .and_then(|n| n.name)
}

/// Selects the note's sentence and writes `said` in the comment bar the comment key opens.
fn comment_on_the_sentence(world: &mut World, said: &str) {
    world.gesture(|d| {
        d.click(Target::key("notebook.tile.n.editor"));
        d.press("mod+up");
        d.press("down");
        d.press("down");
        d.press("shift+end");
        d.press("mod+alt+/");
    });
    world.settle();
    world.gesture(|d| {
        d.type_text(said);
        d.press("enter");
    });
    world.settle();
}

fn sent_to(world: &World) -> Vec<(Option<String>, Vec<Value>)> {
    world
        .daemon
        .sent_of("markdown_annotations_submit")
        .into_iter()
        .map(|m| {
            let only: Vec<Value> = m["only_ids"].as_array().cloned().unwrap_or_default();
            (m["target_session_id"].as_str().map(str::to_owned), only)
        })
        .collect()
}

fn status(world: &World) -> Option<String> {
    world
        .screen()
        .find(Target::key("notebook.tile.n.agent.sent"))
        .and_then(|n| n.name)
}

fn marks_saved(world: &World) -> std::collections::BTreeSet<String> {
    world
        .daemon
        .sent_of("markdown_annotations_save")
        .into_iter()
        .flat_map(|m| m["upserts"].as_array().cloned().unwrap_or_default())
        .filter_map(|u| u["id"].as_str().map(str::to_owned))
        .collect()
}

fn saved_comments(world: &World) -> Vec<(String, String)> {
    world
        .daemon
        .sent_of("markdown_annotations_save")
        .into_iter()
        .flat_map(|m| m["upserts"].as_array().cloned().unwrap_or_default())
        .map(|u| {
            (
                u["text"].as_str().unwrap_or_default().to_owned(),
                u["anchor"]["exact"].as_str().unwrap_or_default().to_owned(),
            )
        })
        .collect()
}

#[test]
fn a_comment_on_a_selection_goes_to_the_agent_the_note_opened_beside_and_then_to_the_one_picked() {
    let (_disk, mut world) = note_beside(Some("s-a"));
    assert_eq!(chip(&world).as_deref(), Some("Agent: Agent a"));

    comment_on_the_sentence(&mut world, "Say which launcher.");
    assert_eq!(
        saved_comments(&world),
        vec![("Say which launcher.".to_owned(), PASSAGE.to_owned())]
    );
    let sent = sent_to(&world);
    assert_eq!(sent.len(), 1, "one message per comment");
    assert_eq!(sent[0].0.as_deref(), Some("s-a"));
    assert_eq!(status(&world).as_deref(), Some("Sent ✓"));
    let submit = world
        .daemon
        .sent_of("markdown_annotations_submit")
        .remove(0);
    assert_eq!(submit["path"], json!(format!("{NOTEBOOK}/{PATH}")));

    world.gesture(|d| d.press(choose_agent()));
    world.settle();
    world.gesture(|d| d.click(Target::key("notebook.tile.n.agent.session.s-b")));
    world.settle();
    let rebound = world.daemon.sent_of("desktop_update_tile");
    assert_eq!(rebound.last().unwrap()["tile_id"], json!("n"));
    assert_eq!(rebound.last().unwrap()["tile_session_id"], json!("s-b"));
    assert_eq!(chip(&world).as_deref(), Some("Agent: Agent b"));

    comment_on_the_sentence(&mut world, "And when.");
    let sent = sent_to(&world);
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[1].0.as_deref(), Some("s-b"));
    world.advance(Duration::from_secs(5));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_note_with_no_agent_asks_for_one_on_its_first_comment_and_sends_it_there() {
    let (_disk, mut world) = note_beside(None);
    assert_eq!(chip(&world).as_deref(), Some("Agent: none"));

    comment_on_the_sentence(&mut world, "Shorter, please.");
    assert!(sent_to(&world).is_empty());
    assert!(
        world
            .screen()
            .find(Target::key("notebook.tile.n.agent.menu-menu"))
            .is_some(),
        "{}",
        world.screen()
    );
    world.gesture(|d| d.click(Target::key("notebook.tile.n.agent.session.s-a")));
    world.settle();
    let sent = sent_to(&world);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].0.as_deref(), Some("s-a"));
    assert_eq!(
        saved_comments(&world),
        vec![("Shorter, please.".to_owned(), PASSAGE.to_owned())]
    );
    assert_eq!(chip(&world).as_deref(), Some("Agent: Agent a"));
}

#[test]
fn a_comment_held_while_the_agent_waits_on_an_approval_stays_in_the_bar_to_send_again() {
    let (_disk, mut world) = note_beside(Some("s-a"));
    world.daemon.on("markdown_annotations_submit", |r| {
        json!({ "event": "markdown_annotations_submit_result", "request_id": r["request_id"],
            "document_uri": r["document_uri"], "source_kind": r["source_kind"],
            "success": false, "status": "skipped_pending_approval" })
    });

    comment_on_the_sentence(&mut world, "Say which launcher.");
    assert_eq!(sent_to(&world).len(), 1);
    let screen = world.screen();
    let field = screen
        .find(Target::key("notebook.tile.n.comment.field"))
        .unwrap_or_else(|| panic!("the comment bar stays: {screen}"));
    assert_eq!(field.value.as_deref(), Some("Say which launcher."));

    serve_annotations(&world);
    world.gesture(|d| {
        d.click(Target::key("notebook.tile.n.comment.field"));
        d.press("enter");
    });
    world.settle();
    let sent = sent_to(&world);
    assert_eq!(sent.len(), 2, "the same comment goes again");
    assert_eq!(sent[1].0.as_deref(), Some("s-a"));
    assert_eq!(
        marks_saved(&world).len(),
        1,
        "sending again replaces the held mark"
    );
    assert_eq!(status(&world).as_deref(), Some("Sent ✓"));
}

#[test]
fn the_fullscreen_notebook_names_the_agent_behind_it_and_sends_a_comment_there() {
    let disk = Disk::with(&[("knowledge/index.md", NOTE)]);
    let mut world = start_with(&disk, Some(row(vec![pane("a")])));
    serve_annotations(&world);
    with_sessions(&mut world);
    open_fullscreen(&mut world);
    let chip = world
        .screen()
        .find(Target::key("notebook.agent"))
        .and_then(|n| n.name);
    assert_eq!(chip.as_deref(), Some("Agent: Agent a"));

    world.gesture(|d| {
        d.click(Target::key("notebook.editor"));
        d.press("mod+up");
        d.press("down");
        d.press("down");
        d.press("shift+end");
        d.press("mod+alt+/");
    });
    world.settle();
    world.gesture(|d| {
        d.type_text("Which launcher?");
        d.press("enter");
    });
    world.settle();
    let sent = sent_to(&world);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].0.as_deref(), Some("s-a"));
    assert_eq!(
        saved_comments(&world),
        vec![("Which launcher?".to_owned(), PASSAGE.to_owned())]
    );
}

/// Writes "First thought." on the sentence while its agent holds every send, leaves that bar
/// with `leave`, then writes "Second thought." and answers what that send delivered.
fn after_a_held_comment(leave: impl FnOnce(&mut World)) -> Vec<String> {
    let (_disk, mut world) = note_beside(Some("s-a"));
    let kept = serve_annotations(&world);
    let draft = kept.clone();
    world.daemon.on("markdown_annotations_submit", move |r| {
        let marks = draft.lock().unwrap();
        json!({ "event": "markdown_annotations_submit_result", "request_id": r["request_id"],
            "document_uri": r["document_uri"], "source_kind": r["source_kind"],
            "success": false, "status": "skipped_pending_approval", "annotations": *marks })
    });
    comment_on_the_sentence(&mut world, "First thought.");
    assert!(
        world
            .screen()
            .find(Target::key("notebook.tile.n.comment.field"))
            .is_some()
    );
    leave(&mut world);

    let delivered = Arc::new(Mutex::new(Vec::<String>::new()));
    let (draft, seen) = (kept.clone(), delivered.clone());
    world.daemon.on("markdown_annotations_submit", move |r| {
        let mut marks = draft.lock().unwrap();
        *seen.lock().unwrap() = marks
            .iter()
            .filter_map(|m| m["text"].as_str().map(str::to_owned))
            .collect();
        marks.clear();
        json!({ "event": "markdown_annotations_submit_result", "request_id": r["request_id"],
            "document_uri": r["document_uri"], "source_kind": r["source_kind"],
            "success": true, "status": "delivered", "annotations": [],
            "target_session_id": r["target_session_id"] })
    });
    comment_on_the_sentence(&mut world, "Second thought.");
    delivered.lock().unwrap().clone()
}

#[test]
fn a_held_comment_dropped_with_escape_does_not_go_out_with_the_next_one() {
    let delivered = after_a_held_comment(|world| {
        world.gesture(|d| {
            d.click(Target::key("notebook.tile.n.comment.field"));
            d.press("escape");
        });
        world.settle();
        assert!(
            world
                .screen()
                .find(Target::key("notebook.tile.n.comment.field"))
                .is_none()
        );
    });
    assert_eq!(delivered, vec!["Second thought.".to_owned()]);
}

#[test]
fn a_held_comment_replaced_by_a_new_one_does_not_go_out_with_it() {
    let delivered = after_a_held_comment(|_| {});
    assert_eq!(delivered, vec!["Second thought.".to_owned()]);
}

#[test]
fn a_held_comment_whose_tile_left_the_desktop_does_not_go_out_with_the_next_one() {
    let delivered = after_a_held_comment(|world| {
        arrange(world, row(vec![pane("a")]), 2);
        arrange(world, row(vec![pane("a"), note_tile(Some("s-a"))]), 3);
    });
    assert_eq!(delivered, vec!["Second thought.".to_owned()]);
}
