use super::*;

const PATH: &str = "writing-inbox/launch-post.md";
const NOTE: &str = "# Launch post\n\nWe ship the new launcher next week.\n";
const PASSAGE: &str = "We ship the new launcher next week.";

pub(super) struct DraftServer {
    pub(super) state: Arc<Mutex<(Vec<Value>, i64, bool)>>,
}

/// The annotation drafts the daemon keeps: monotonic generation, delete support, and optional approval hold.
pub(super) fn serve_annotations_with(world: &World, initial: Vec<Value>) -> DraftServer {
    let generation = if initial.is_empty() { 0 } else { 1 };
    let state = Arc::new(Mutex::new((initial, generation, false)));
    let draft = |marks: &[Value], generation: i64, r: &Value, event: &str| {
        json!({ "event": event, "request_id": r["request_id"], "document_uri": r["document_uri"],
            "source_kind": r["source_kind"], "success": true, "annotations": marks, "generation": generation })
    };
    let read = state.clone();
    world.daemon.on("markdown_annotations_get", move |r| {
        let (marks, generation, _) = &*read.lock().unwrap();
        draft(marks, *generation, r, "markdown_annotations_get_result")
    });
    let written = state.clone();
    world.daemon.on("markdown_annotations_save", move |r| {
        let mut guard = written.lock().unwrap();
        for id in r["removed_ids"].as_array().into_iter().flatten() {
            guard.0.retain(|m| &m["id"] != id);
        }
        for upsert in r["upserts"].as_array().into_iter().flatten() {
            guard.0.retain(|m| m["id"] != upsert["id"]);
            guard.0.push(upsert.clone());
        }
        guard.1 += 1;
        draft(&guard.0, guard.1, r, "markdown_annotations_save_result")
    });
    let submit = state.clone();
    world.daemon.on("markdown_annotations_submit", move |r| {
        let mut guard = submit.lock().unwrap();
        if guard.2 {
            return json!({ "event": "markdown_annotations_submit_result", "request_id": r["request_id"],
                "document_uri": r["document_uri"], "source_kind": r["source_kind"],
                "success": false, "status": "skipped_pending_approval" });
        }
        if r["only_ids"].as_array().is_some_and(|ids| !ids.is_empty()) {
            let mut refused = draft(&guard.0, guard.1, r, "markdown_annotations_submit_result");
            refused["success"] = json!(false);
            refused["error"] = json!("only_ids names questions, and a comment is no question");
            return refused;
        }
        guard.0.clear();
        guard.1 += 1;
        let mut reply = draft(&guard.0, guard.1, r, "markdown_annotations_submit_result");
        reply["status"] = json!("delivered");
        reply["target_session_id"] = r["target_session_id"].clone();
        reply
    });
    DraftServer { state }
}

fn serve_annotations(world: &World) -> DraftServer {
    serve_annotations_with(world, Vec::new())
}

fn with_sessions(world: &mut World) {
    world.daemon.emit(attn_protocol::SessionsUpdatedMessage {
        sessions: Some(vec![
            Session {
                id: "s-a".into(),
                label: "Agent a".into(),
                directory: "/work/a".into(),
                profile_id: "work".into(),
                ..Session::default()
            },
            Session {
                id: "s-b".into(),
                label: "Agent b".into(),
                directory: "/work/b".into(),
                profile_id: "work".into(),
                ..Session::default()
            },
            Session {
                id: "s-other-profile".into(),
                label: "Other profile".into(),
                directory: "/work/other".into(),
                profile_id: "personal".into(),
                ..Session::default()
            },
        ]),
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

fn send_shortcut() -> &'static str {
    if crate::wire::mac() {
        "mod+enter"
    } else {
        "mod+shift+enter"
    }
}

fn chip(world: &World) -> Option<String> {
    world
        .screen()
        .find(Target::key("notebook.tile.n.agent"))
        .and_then(|n| n.name)
}

/// Selects the note's sentence and writes `said` in the comment bar, queuing it in the draft.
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
fn comments_queue_into_a_batch_draft_and_send_to_the_chosen_profile_session() {
    let (_disk, mut world) = note_beside(Some("s-a"));
    assert_eq!(chip(&world).as_deref(), Some("Agent: Agent a"));

    comment_on_the_sentence(&mut world, "Say which launcher.");
    assert!(
        sent_to(&world).is_empty(),
        "Enter queues the comment instead of sending immediately"
    );
    comment_on_the_sentence(&mut world, "And include the date.");
    assert!(sent_to(&world).is_empty());
    assert_eq!(
        saved_comments(&world),
        vec![
            ("Say which launcher.".to_owned(), PASSAGE.to_owned()),
            ("And include the date.".to_owned(), PASSAGE.to_owned()),
        ]
    );
    assert_eq!(
        world
            .screen()
            .find(Target::key("notebook.tile.n.send"))
            .and_then(|n| n.name)
            .as_deref(),
        Some("Send 2 to Agent a")
    );

    world.gesture(|d| d.click(Target::key("notebook.tile.n.send")));
    world.settle();
    let sent = sent_to(&world);
    assert_eq!(sent.len(), 1, "both queued comments go as one batch");
    assert_eq!(sent[0].0.as_deref(), Some("s-a"));
    assert_eq!(status(&world).as_deref(), Some("Sent ✓"));
    assert!(
        world
            .screen()
            .find(Target::key("notebook.tile.n.send"))
            .is_none(),
        "send button disappears once the monotonic generation clears the draft"
    );
    let submit = world
        .daemon
        .sent_of("markdown_annotations_submit")
        .remove(0);
    assert_eq!(submit["path"], json!(format!("{NOTEBOOK}/{PATH}")));

    world.gesture(|d| d.press(choose_agent()));
    world.settle();
    assert!(
        world
            .screen()
            .find(Target::key("notebook.tile.n.agent.session.s-other-profile"))
            .is_none(),
        "sessions from other profiles never leak into the agent picker"
    );
    world.gesture(|d| d.click(Target::key("notebook.tile.n.agent.session.s-b")));
    world.settle();
    let rebound = world.daemon.sent_of("desktop_update_tile");
    assert_eq!(rebound.last().unwrap()["tile_id"], json!("n"));
    assert_eq!(rebound.last().unwrap()["tile_session_id"], json!("s-b"));
    assert_eq!(chip(&world).as_deref(), Some("Agent: Agent b"));

    comment_on_the_sentence(&mut world, "And when.");
    world.gesture(|d| d.press(send_shortcut()));
    world.settle();
    let sent = sent_to(&world);
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[1].0.as_deref(), Some("s-b"));
    assert!(
        world
            .screen()
            .find(Target::key("notebook.tile.n.send"))
            .is_none()
    );
    world.advance(Duration::from_secs(5));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_note_with_no_agent_queues_comments_and_asks_for_an_agent_on_send() {
    let (_disk, mut world) = note_beside(None);
    assert_eq!(chip(&world).as_deref(), Some("Agent: none"));

    comment_on_the_sentence(&mut world, "Shorter, please.");
    assert!(sent_to(&world).is_empty());
    assert!(
        world
            .screen()
            .find(Target::key("notebook.tile.n.agent.menu-menu"))
            .is_none(),
        "queuing a comment does not block on choosing an agent"
    );

    world.gesture(|d| d.click(Target::key("notebook.tile.n.send")));
    world.settle();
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
    assert!(
        world
            .screen()
            .find(Target::key("notebook.tile.n.send"))
            .is_none()
    );
    assert_eq!(chip(&world).as_deref(), Some("Agent: Agent a"));
    world.advance(Duration::from_secs(5));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_send_held_while_the_agent_waits_on_an_approval_keeps_the_draft_to_retry() {
    let disk = Disk::with(&[(PATH, NOTE)]);
    let mut tile = editor_tile("n", PATH);
    tile["tile_session_id"] = json!("s-a");
    let mut world = start_with(&disk, Some(row(vec![pane("a"), tile])));
    let drafts = serve_annotations(&world);
    with_sessions(&mut world);
    comment_on_the_sentence(&mut world, "Say which launcher.");
    drafts.state.lock().unwrap().2 = true;

    world.gesture(|d| d.click(Target::key("notebook.tile.n.send")));
    world.settle();
    assert_eq!(sent_to(&world).len(), 1);
    assert_eq!(drafts.state.lock().unwrap().0.len(), 1);
    assert_eq!(
        status(&world).as_deref(),
        Some("Waiting for approval — not sent")
    );
    assert_eq!(
        world
            .screen()
            .find(Target::key("notebook.tile.n.send"))
            .and_then(|n| n.name)
            .as_deref(),
        Some("Send 1 to Agent a")
    );

    drafts.state.lock().unwrap().2 = false;
    world.gesture(|d| d.click(Target::key("notebook.tile.n.send")));
    world.settle();
    let sent = sent_to(&world);
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[1].0.as_deref(), Some("s-a"));
    assert_eq!(saved_comments(&world).len(), 1);
    assert!(drafts.state.lock().unwrap().0.is_empty());
    assert!(
        world
            .screen()
            .find(Target::key("notebook.tile.n.send"))
            .is_none()
    );
    assert_eq!(status(&world).as_deref(), Some("Sent ✓"));
    world.advance(Duration::from_secs(5));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn the_fullscreen_notebook_names_the_agent_behind_it_and_sends_its_queued_draft() {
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
    assert!(sent_to(&world).is_empty());
    assert_eq!(
        world
            .screen()
            .find(Target::key("notebook.notes"))
            .and_then(|n| n.name)
            .as_deref(),
        Some("Notes 1")
    );
    world.gesture(|d| d.click(Target::key("notebook.notes")));
    world.settle();
    assert!(
        world
            .screen()
            .find(Target::key("notebook.notes.clear"))
            .is_some(),
        "fullscreen Notebook exposes a menu to inspect or clear queued notes"
    );
    world.gesture(|d| d.press("escape"));
    world.settle();
    world.gesture(|d| d.click(Target::key("notebook.send")));
    world.settle();
    let sent = sent_to(&world);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].0.as_deref(), Some("s-a"));
    assert!(
        world.screen().find(Target::key("notebook.send")).is_none(),
        "fullscreen send button clears once delivered"
    );
    assert_eq!(
        saved_comments(&world),
        vec![("Which launcher?".to_owned(), PASSAGE.to_owned())]
    );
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
        d.type_text("Drop this one.");
        d.press("enter");
    });
    world.settle();
    world.gesture(|d| d.click(Target::key("notebook.notes")));
    world.settle();
    world.gesture(|d| d.click(Target::key("notebook.notes.clear")));
    world.settle();
    assert!(
        world.screen().find(Target::key("notebook.send")).is_none(),
        "clearing queued notes removes them without sending"
    );
    assert_eq!(sent_to(&world).len(), 1);
    world.advance(Duration::from_secs(5));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn an_unsaved_comment_dropped_with_escape_never_enters_the_draft() {
    let (_disk, mut world) = note_beside(Some("s-a"));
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
        d.type_text("First thought.");
        d.press("escape");
    });
    world.settle();
    assert!(
        world
            .screen()
            .find(Target::key("notebook.tile.n.comment.field"))
            .is_none()
    );
    assert!(
        world
            .screen()
            .find(Target::key("notebook.tile.n.send"))
            .is_none()
    );
    comment_on_the_sentence(&mut world, "Second thought.");
    assert_eq!(
        saved_comments(&world),
        vec![("Second thought.".to_owned(), PASSAGE.to_owned())]
    );
    world.advance(Duration::from_secs(5));
    assert!(world.runtime_is_at_rest());
}
