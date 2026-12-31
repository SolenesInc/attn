use super::*;
use attn_protocol::ProfileID;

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
                id: attn_protocol::SessionID::new("s-a"),
                label: "Agent a".into(),
                directory: "/work/a".into(),
                profile_id: ProfileID::new("work"),
                ..Session::default()
            },
            Session {
                id: attn_protocol::SessionID::new("s-b"),
                label: "Agent b".into(),
                directory: "/work/b".into(),
                profile_id: ProfileID::new("work"),
                ..Session::default()
            },
            Session {
                id: attn_protocol::SessionID::new("s-other-profile"),
                label: "Other profile".into(),
                directory: "/work/other".into(),
                profile_id: ProfileID::new("personal"),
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

struct Drawn {
    name: &'static str,
    source: &'static str,
    downs: usize,
    words: &'static str,
    lines: (i64, i64),
}

const DRAWN: [Drawn; 8] = [
    Drawn {
        name: "diagram",
        source: "```mermaid\nflowchart LR\n  A[Start] --> B[End]\n```",
        downs: 1,
        words: "A[Start] --> B[End]",
        lines: (5, 5),
    },
    Drawn {
        name: "code",
        source: "```rust\nfn main() {}\nlet a = 1;\n```",
        downs: 1,
        words: "fn main() {}",
        lines: (3, 6),
    },
    Drawn {
        name: "details",
        source: "<details>\n<summary>Sum</summary>\n\nFolded words\n\n</details>",
        downs: 3,
        words: "Folded words",
        lines: (3, 8),
    },
    Drawn {
        name: "image",
        source: "![Harbour](shots/harbour.png)",
        downs: 0,
        words: "Harbour",
        lines: (3, 3),
    },
    Drawn {
        name: "table",
        source: "| Part | Does |\n|---|---|\n| Glass | shines |",
        downs: 0,
        words: "Part",
        lines: (3, 5),
    },
    Drawn {
        name: "rule",
        source: "---",
        downs: 0,
        words: "---",
        lines: (3, 3),
    },
    Drawn {
        name: "callout",
        source: "> [!NOTE]\n> Callout words",
        downs: 0,
        words: "> [!NOTE]",
        lines: (3, 3),
    },
    Drawn {
        name: "front matter",
        source: "---\ntitle: Hello\ntags: a\n---",
        downs: 0,
        words: "title: Hello",
        lines: (2, 2),
    },
];

impl Drawn {
    fn note(&self) -> String {
        match self.name {
            "front matter" => format!("{}\n\nBefore.\n\nAfter.\n", self.source),
            _ => format!("Before.\n\n{}\n\nAfter.\n", self.source),
        }
    }

    fn open(&self) -> World {
        let note = self.note();
        let disk = Disk::with(&[(PATH, note.as_str())]);
        let mut world = start_with(&disk, Some(row(vec![pane("a"), note_tile(Some("s-a"))])));
        serve_annotations(&world);
        with_sessions(&mut world);
        world
    }

    fn select_words(&self, world: &mut World) {
        if self.name == "front matter" {
            world.gesture(|d| d.click(Target::key(FRONT_MATTER)));
        } else {
            world.gesture(|d| {
                d.click(Target::key(FIRST_LINE));
                d.press("mod+up");
                d.press("down");
                d.press("down");
                if self.name != "code" {
                    d.press("enter");
                }
            });
        }
        world.settle();
        world.gesture(|d| {
            for _ in 0..self.downs {
                d.press("down");
            }
            d.press("home");
            d.press("shift+end");
        });
        world.settle();
    }
}

const FIRST_LINE: &str = "notebook.tile.n.editor.line.0";
const FRONT_MATTER: &str = "notebook.tile.n.editor.line.0.fm";
const COMMENT_CHIP: &str = "notebook.tile.n.editor.comment-chip";
const FIELD: &str = "notebook.tile.n.comment.field";

fn saved_lines(world: &World) -> Vec<(i64, i64)> {
    let saves = world.daemon.sent_of("markdown_annotations_save");
    let marks = saves.iter().flat_map(|m| m["upserts"].as_array().unwrap());
    marks
        .map(|u| {
            let line = |of: &str| u["anchor"][of].as_i64().unwrap();
            (line("start_line"), line("end_line"))
        })
        .collect()
}

#[test]
fn words_in_the_source_of_a_drawn_block_take_a_comment() {
    for block in DRAWN {
        for by_icon in [false, true] {
            if by_icon && block.name != "diagram" {
                continue;
            }
            let case = format!("{}, by icon: {by_icon}", block.name);
            let mut world = block.open();
            block.select_words(&mut world);
            let chip = world.screen().bounds(Target::key(COMMENT_CHIP));
            assert!(chip.is_some(), "{case}: {}", world.screen());
            let selecting = world.screen().to_string();
            let shown = |world: &World| {
                let elements = world.runtime().elements();
                let rows = elements.iter().filter_map(|e| {
                    let key = e.key.as_deref()?;
                    (key.starts_with("notebook.tile.n.editor.line.") && e.rect[3] > 0.0)
                        .then(|| (key.to_owned(), e.rect[3].round() as i64))
                });
                rows.collect::<Vec<_>>()
            };
            let rows = shown(&world);
            if by_icon {
                world.gesture(|d| d.click(Target::key(COMMENT_CHIP)));
            } else {
                world.gesture(|d| d.press("mod+alt+/"));
            }
            world.settle();
            assert_eq!(
                world.screen().focused().and_then(|n| n.key).as_deref(),
                Some(FIELD),
                "{case}: {selecting}"
            );
            world.gesture(|d| d.type_text("Say why."));
            world.settle();
            assert_eq!(shown(&world), rows, "{case}: the source stays open");
            world.gesture(|d| d.press("enter"));
            world.settle();
            assert_eq!(
                saved_comments(&world),
                vec![("Say why.".to_owned(), block.words.to_owned())],
                "{case}"
            );
            assert_eq!(saved_lines(&world), vec![block.lines], "{case}");
            world.advance(Duration::from_secs(1));
            assert!(world.runtime_is_at_rest(), "{case}");
        }
    }
}

const MARKED: &str = "notebook.tile.n.editor.line.2.marked";

fn marked(world: &World) -> bool {
    let elements = world.runtime().elements();
    elements.iter().any(|e| e.key.as_deref() == Some(MARKED))
}

fn diagram_shown(world: &World) -> bool {
    let diagram = Target::role("figure").name("Flowchart");
    world.screen().find(diagram).is_some()
}

#[test]
fn a_comment_inside_a_diagram_shows_on_the_drawing_and_opens_at_its_words() {
    let mut world = DRAWN[0].open();
    DRAWN[0].select_words(&mut world);
    world.gesture(|d| d.click(Target::key(COMMENT_CHIP)));
    world.settle();
    world.gesture(|d| {
        d.type_text("Say why.");
        d.press("enter");
    });
    world.settle();
    world.gesture(|d| d.press("mod+down"));
    world.settle();
    assert!(diagram_shown(&world), "{}", world.screen());
    assert!(marked(&world));

    world.gesture(|d| d.click(Target::role("figure").name("Flowchart")));
    world.settle();
    assert!(!diagram_shown(&world));
    let card = Target::role("region").name("Comment");
    assert!(
        world.screen().find(card).is_some(),
        "the caret lands on the commented words: {}",
        world.screen()
    );
    world.gesture(|d| d.click(Target::key("notebook.tile.n.editor.mark-card.remove")));
    world.settle();
    world.gesture(|d| d.press("mod+down"));
    world.settle();
    assert!(diagram_shown(&world));
    assert!(!marked(&world));
    world.advance(Duration::from_secs(1));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn words_inside_a_diagram_take_a_deletion_and_a_quick_label() {
    for (press, kind) in [
        ("delete-chip", "deletion"),
        ("label.clarify-this", "comment"),
    ] {
        let mut world = DRAWN[0].open();
        DRAWN[0].select_words(&mut world);
        let press = format!("notebook.tile.n.editor.{press}");
        world.gesture(|d| d.click(Target::key(press.as_str())));
        world.settle();
        let saves = world.daemon.sent_of("markdown_annotations_save");
        let mark = &saves.first().expect(kind)["upserts"][0];
        assert_eq!(mark["type"], json!(kind));
        assert_eq!(mark["anchor"]["exact"], json!(DRAWN[0].words));
    }
}

#[test]
fn a_whole_diagram_takes_a_comment_from_its_drawing_without_opening_its_source() {
    const COMMENT_DIAGRAM: &str = "notebook.tile.n.editor.line.2.comment";
    for by_button in [true, false] {
        let mut world = DRAWN[0].open();
        if by_button {
            world.gesture(|d| d.click(Target::key(COMMENT_DIAGRAM)));
        } else {
            world.gesture(|d| {
                d.click(Target::key(FIRST_LINE));
                d.press("mod+up");
                d.press("down");
                d.press("down");
                d.press("mod+alt+/");
            });
        }
        world.settle();
        world.gesture(|d| d.type_text("Turn it round."));
        world.settle();
        assert!(diagram_shown(&world), "by button: {by_button}");
        world.gesture(|d| d.press("enter"));
        world.settle();
        assert!(diagram_shown(&world), "by button: {by_button}");
        assert!(marked(&world), "by button: {by_button}");
        assert_eq!(
            saved_comments(&world),
            vec![("Turn it round.".to_owned(), DRAWN[0].source.to_owned())]
        );
        assert_eq!(saved_lines(&world), vec![(3, 6)]);
        world.advance(Duration::from_secs(1));
        assert!(world.runtime_is_at_rest());
    }
}

#[test]
fn commenting_on_a_diagram_keeps_the_half_written_comment_already_open() {
    let mut world = DRAWN[0].open();
    world.gesture(|d| {
        d.click(Target::key(FIRST_LINE));
        d.press("home");
        d.press("shift+end");
        d.press("mod+alt+/");
    });
    world.settle();
    world.gesture(|d| d.type_text("half written"));
    world.gesture(|d| d.click(Target::key("notebook.tile.n.editor.line.2.comment")));
    world.settle();
    let field = world.screen().find(Target::key(FIELD));
    assert_eq!(field.and_then(|n| n.value).as_deref(), Some("half written"));
}

#[test]
fn a_comment_on_all_of_a_diagram_s_source_keeps_the_source_open() {
    let mut world = DRAWN[0].open();
    DRAWN[0].select_words(&mut world);
    world.gesture(|d| {
        d.press("up");
        d.press("up");
        d.press("home");
        for _ in 0..3 {
            d.press("shift+down");
        }
        d.press("shift+end");
        d.press("mod+alt+/");
    });
    world.settle();
    world.gesture(|d| d.type_text("Turn it round."));
    world.settle();
    assert!(!diagram_shown(&world), "{}", world.screen());
    world.gesture(|d| d.press("enter"));
    world.settle();
    assert_eq!(
        saved_comments(&world),
        vec![("Turn it round.".to_owned(), DRAWN[0].source.to_owned())]
    );
}

#[test]
fn a_diagram_s_comment_button_leaves_the_words_selected_in_a_table_cell() {
    let note = format!("{}\n\n{}\n", DRAWN[0].source, DRAWN[4].source);
    let disk = Disk::with(&[(PATH, note.as_str())]);
    let mut world = start_with(&disk, Some(row(vec![pane("a"), note_tile(Some("s-a"))])));
    serve_annotations(&world);
    with_sessions(&mut world);
    world.gesture(|d| d.click(Target::key("notebook.tile.n.editor.line.5")));
    world.settle();
    world.gesture(|d| d.press("mod+a"));
    world.settle();
    assert!(world.screen().bounds(Target::key(COMMENT_CHIP)).is_some());
    world.gesture(|d| d.click(Target::key("notebook.tile.n.editor.line.0.comment")));
    world.settle();
    world.gesture(|d| {
        d.type_text("Turn it round.");
        d.press("enter");
    });
    world.settle();
    assert_eq!(
        saved_comments(&world),
        vec![("Turn it round.".to_owned(), DRAWN[0].source.to_owned())]
    );
}
