use super::*;

const NOTE: &str = "# Plan\n\nWe will probably ship it next week.\n";
const PASSAGE: &str = "We will probably ship it next week.";
const PATH: &str = "knowledge/index.md";

impl Disk {
    /// Puts `suggestion` on the live document at `path` as its next rev, and answers the
    /// `live_doc_ops` each client gets.
    fn suggest(&self, path: &str, suggestion: Value) -> Vec<Value> {
        let mut live = self.1.lock().unwrap();
        let id = suggestion["id"].as_str().unwrap_or("").to_owned();
        live.suggestions
            .entry(path.to_owned())
            .or_default()
            .insert(id, suggestion.clone());
        Self::entry(
            &mut live,
            path,
            json!({ "kind": "suggest", "suggestion": suggestion }),
        )
    }

    fn entry(live: &mut LiveDocs, path: &str, mut entry: Value) -> Vec<Value> {
        let rev = live.revs.entry(path.to_owned()).or_default();
        *rev += 1;
        entry["rev"] = json!(*rev);
        live.clients
            .get(path)
            .into_iter()
            .flatten()
            .map(|client| json!({ "event": "live_doc_ops", "doc": doc_of(path), "client": client, "entries": [entry.clone()] }))
            .collect()
    }

    fn suggestion(&self, path: &str, id: &str) -> Option<Value> {
        self.1
            .lock()
            .unwrap()
            .suggestions
            .get(path)?
            .get(id)
            .cloned()
    }

    /// The model answers refinement `id` of `path` with `alternatives`.
    fn answer(&self, world: &mut World, path: &str, id: &str, alternatives: &[&str]) {
        let mut s = self.suggestion(path, id).expect("the refinement is held");
        s["state"] = json!("ready");
        s["alternatives"] = json!(alternatives);
        s["author"] = json!({ "kind": "refine", "harness": "claude", "name": "haiku" });
        for ops in self.suggest(path, s) {
            world.daemon.emit(ops);
        }
        world.settle();
    }

    /// Refuses the next `n` refinements the app asks for.
    fn refuse_refines(&self, n: usize) {
        self.1.lock().unwrap().refusing_refines = n;
    }

    pub(super) fn serve_refine(&self, daemon: &Daemon) {
        let disk = self.clone();
        daemon.on("live_doc_refine", move |req| {
            let path = req["doc"].as_str().unwrap_or("").trim_start_matches("doc:").to_owned();
            let id = req["suggestion"].as_str().unwrap_or("").to_owned();
            {
                let mut live = disk.1.lock().unwrap();
                if live.refusing_refines > 0 {
                    live.refusing_refines -= 1;
                    return vec![json!({ "event": "live_doc_refused", "doc": doc_of(&path), "client": req["client"],
                        "suggestion": id, "error": "8 model calls are already running, attn's limit; retry when one answers" })];
                }
            }
            let text = disk.get(&path).unwrap_or_default();
            let (start, end) = (req["start"].as_u64().unwrap_or(0) as usize, req["end"].as_u64().unwrap_or(0) as usize);
            let mode = if req["action"] == "diagram" { "insert-after" } else { "replace" };
            let mut s = json!({ "id": id, "edit": format!("e-{id}"), "author": { "kind": "refine" },
                "action": req["action"], "start": start, "end": end,
                "asked": text.get(start..end).unwrap_or(""), "state": "pending", "mode": mode });
            if let Some(ask) = req["ask"].as_str() {
                s["ask"] = json!(ask);
            }
            disk.suggest(&path, s)
        });
        let disk = self.clone();
        daemon.on("live_doc_suggestion", move |req| {
            let path = req["doc"].as_str().unwrap_or("").trim_start_matches("doc:").to_owned();
            let id = req["suggestion"].as_str().unwrap_or("");
            let Some(s) = disk.suggestion(&path, id) else {
                return vec![json!({ "event": "live_doc_refused", "doc": doc_of(&path), "client": req["client"],
                    "suggestion": id, "error": format!("no suggestion {id}") })];
            };
            if req["act"] == "retry" {
                let mut again = s.clone();
                again["state"] = json!("pending");
                again["alternatives"] = json!([]);
                if let Some(ask) = req["ask"].as_str() {
                    again["action"] = json!("ask");
                    again["ask"] = json!(ask);
                }
                return disk.suggest(&path, again);
            }
            disk.1.lock().unwrap().suggestions.get_mut(&path).unwrap().remove(id);
            match req["act"].as_str() {
                Some("accept") => {
                    let alternative = &s["alternatives"][req["alternative"].as_u64().unwrap_or(0) as usize];
                    let (start, end) = (s["start"].as_u64().unwrap(), s["end"].as_u64().unwrap());
                    let base = disk.1.lock().unwrap().revs.get(&path).copied().unwrap_or(0);
                    let op = json!({ "id": format!("refine-{id}"), "base": base, "client": "attn",
                        "splices": [{ "at": start, "del": end - start, "ins": alternative }] });
                    let edit = json!({ "id": s["edit"], "author": s["author"], "activity": "Tighten",
                        "at": "2026-12-05T20:00:00Z", "reviewed": true });
                    disk.sequence(&path, op, Some(edit))
                }
                _ => {
                    let mut live = disk.1.lock().unwrap();
                    Self::entry(&mut live, &path, json!({ "kind": "dismiss", "suggestion_id": id }))
                }
            }
        });
    }
}

/// Selects the note's passage in the fullscreen Notebook and asks for `item` from the refine
/// menu; answers the refinement's id.
fn refine_passage(world: &mut World, item: &str) -> String {
    world.gesture(|d| {
        d.click(Target::key("notebook.editor"));
        d.press("mod+up");
        d.press("down");
        d.press("down");
        d.press("shift+end");
        d.press("mod+k");
    });
    world.settle();
    assert!(
        world
            .screen()
            .find(Target::key("notebook.editor.refine.menu-menu"))
            .is_some(),
        "{}",
        world.screen()
    );
    world.gesture(|d| d.click(Target::key(format!("notebook.editor.refine.{item}"))));
    world.settle();
    let sent = world
        .daemon
        .sent_of("live_doc_refine")
        .pop()
        .expect("a refinement is asked for");
    sent["suggestion"].as_str().unwrap().to_owned()
}

fn card(id: &str) -> String {
    format!("notebook.editor.suggestion.{id}")
}

fn shows(world: &World, key: &str) -> bool {
    world.screen().find(Target::key(key)).is_some()
}

fn shows_text(world: &World, said: &str) -> bool {
    world
        .screen()
        .descendants(Target::key("notebook.editor"))
        .iter()
        .any(|n| n.name.as_deref() == Some(said))
}

#[test]
fn a_refinement_works_in_its_card_while_typing_goes_on_and_tab_on_the_focused_card_accepts_it() {
    let disk = Disk::with(&[(PATH, NOTE)]);
    let mut world = start(&disk);
    open_fullscreen(&mut world);

    let id = refine_passage(&mut world, "tighten");
    let sent = world.daemon.sent_of("live_doc_refine").pop().unwrap();
    let start = NOTE.find(PASSAGE).unwrap();
    assert_eq!(sent["action"], "tighten");
    assert_eq!(sent["start"], start);
    assert_eq!(sent["end"], start + PASSAGE.len());
    assert_eq!(sent["base"], 0);
    assert!(
        shows(&world, &format!("{}.working", card(&id))),
        "{}",
        world.screen()
    );

    type_at_end(&mut world, "Then we rest.");
    assert!(editor_text(&world, "notebook.editor").ends_with("Then we rest."));
    assert!(shows(&world, &format!("{}.working", card(&id))));

    disk.answer(
        &mut world,
        PATH,
        &id,
        &["We ship next week.", "Next week, we ship."],
    );
    assert!(!shows(&world, &format!("{}.working", card(&id))));
    assert_eq!(
        world
            .screen()
            .get(Target::key(format!("{}.alternative", card(&id))))
            .name
            .as_deref(),
        Some("We ship next week.")
    );

    world.gesture(|d| d.click(Target::key(format!("{}.alternative", card(&id)))));
    world.gesture(|d| d.press("right"));
    assert_eq!(
        world
            .screen()
            .get(Target::key(format!("{}.alternative", card(&id))))
            .name
            .as_deref(),
        Some("Next week, we ship.")
    );
    assert!(
        shows_text(&world, "WeNext willweek, probablywe ship it next week."),
        "the focused card's words show in its passage, each after those it replaces: {}",
        world.screen()
    );
    world.gesture(|d| d.press("tab"));
    world.settle();
    let accept = world
        .daemon
        .sent_of("live_doc_suggestion")
        .pop()
        .expect("the card accepts");
    assert_eq!(accept["act"], "accept");
    assert_eq!(accept["alternative"], 1);
    let edited = "# Plan\n\nNext week, we ship.\nThen we rest.".to_string();
    assert_eq!(editor_text(&world, "notebook.editor"), edited);
    assert_eq!(disk.get(PATH).as_deref(), Some(edited.as_str()));
    assert!(!shows(&world, &card(&id)));
    let focused = world
        .screen()
        .focused()
        .map(|n| n.key.clone().unwrap_or_default());
    assert_eq!(focused.as_deref(), Some("notebook.editor"));
    world.advance(Duration::from_secs(3));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn the_next_review_key_gives_each_suggestion_card_the_keyboard_in_turn_and_tab_accepts_from_there()
{
    let disk = Disk::with(&[(PATH, NOTE)]);
    let mut world = start(&disk);
    open_fullscreen(&mut world);
    let tightened = refine_passage(&mut world, "tighten");
    disk.answer(&mut world, PATH, &tightened, &["We ship next week."]);
    let clarified = refine_passage(&mut world, "clarify");
    disk.answer(
        &mut world,
        PATH,
        &clarified,
        &["We plan to ship next week."],
    );

    world.gesture(|d| {
        d.click(Target::key("notebook.editor"));
        d.press(next_review());
    });
    world.settle();
    let first = world.screen().focused().and_then(|n| n.key);
    assert!(
        first == Some(card(&tightened)) || first == Some(card(&clarified)),
        "{}",
        world.screen()
    );
    world.gesture(|d| d.press(next_review()));
    world.settle();
    let second = world.screen().focused().and_then(|n| n.key);
    assert!(
        second.is_some() && second != first,
        "the key moves on to the other card: {}",
        world.screen()
    );
    world.gesture(|d| d.press("tab"));
    world.settle();
    let accept = world
        .daemon
        .sent_of("live_doc_suggestion")
        .pop()
        .expect("the card accepts");
    assert_eq!(accept["act"], "accept");
    assert_eq!(Some(card(accept["suggestion"].as_str().unwrap())), second);
    world.advance(Duration::from_secs(3));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn tab_on_a_card_still_working_neither_accepts_nor_reaches_the_note() {
    let disk = Disk::with(&[(PATH, NOTE)]);
    let mut world = start(&disk);
    open_fullscreen(&mut world);
    let id = refine_passage(&mut world, "tighten");
    world.gesture(|d| {
        d.click(Target::key("notebook.editor"));
        d.press(next_review());
    });
    world.settle();
    assert_eq!(
        world.screen().focused().and_then(|n| n.key),
        Some(card(&id))
    );
    world.gesture(|d| {
        d.press("tab");
        d.press("enter");
        d.press("backspace");
    });
    world.settle();
    assert_eq!(editor_text(&world, "notebook.editor"), NOTE);
    assert!(world.daemon.sent_of("live_doc_suggestion").is_empty());
    assert_eq!(
        world.screen().focused().and_then(|n| n.key),
        Some(card(&id))
    );
    disk.answer(&mut world, PATH, &id, &["We ship next week."]);
    world.advance(Duration::from_secs(3));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn an_agent_s_suggestion_card_names_the_agent_offers_no_retry_and_keeps_typed_keys_out_of_the_note()
{
    let disk = Disk::with(&[(PATH, NOTE)]);
    let mut world = start(&disk);
    open_fullscreen(&mut world);
    let start = NOTE.find(PASSAGE).unwrap();
    let suggestion = json!({ "id": "s-agent", "edit": "e-agent",
        "author": { "kind": "agent", "session_id": "session-1", "harness": "claude", "name": "Plan writer" },
        "start": start, "end": start + PASSAGE.len(), "asked": PASSAGE, "state": "ready",
        "alternatives": ["We ship next week."], "mode": "replace" });
    for ops in disk.suggest(PATH, suggestion) {
        world.daemon.emit(ops);
    }
    world.settle();
    let agents = card("s-agent");
    assert_eq!(
        world.screen().get(Target::key(&agents)).name.as_deref(),
        Some("Suggestion: Plan writer")
    );
    assert!(!shows(&world, &format!("{agents}.retry")));
    assert!(!shows(&world, &format!("{agents}.change")));

    world.gesture(|d| {
        d.click(Target::key("notebook.editor"));
        d.press(next_review());
    });
    world.settle();
    assert_eq!(
        world.screen().focused().and_then(|n| n.key),
        Some(agents.clone())
    );
    world.gesture(|d| d.type_text("zz"));
    world.settle();
    assert_eq!(
        editor_text(&world, "notebook.editor"),
        NOTE,
        "keys typed on a card stay out of the note"
    );
    world.gesture(|d| d.press("tab"));
    world.settle();
    assert_eq!(
        editor_text(&world, "notebook.editor"),
        NOTE.replace(PASSAGE, "We ship next week.")
    );
    world.advance(Duration::from_secs(3));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn esc_on_a_focused_card_drops_it_and_its_outline_dot_and_a_refused_refinement_says_why_and_leaves_no_card()
 {
    let disk = Disk::with(&[(PATH, NOTE)]);
    let mut world = start(&disk);
    open_fullscreen(&mut world);

    show_files(&mut world, "notebook");
    let outline_says = |world: &World| {
        world
            .screen()
            .get(Target::key("notebook.outline.0"))
            .description
    };
    assert_eq!(outline_says(&world), None);

    let id = refine_passage(&mut world, "clarify");
    disk.answer(&mut world, PATH, &id, &["Clearer.", "Plainer."]);
    assert_eq!(outline_says(&world).as_deref(), Some("Holds a suggestion"));
    world.gesture(|d| d.click(Target::key(card(&id))));
    world.settle();
    assert_eq!(
        world.screen().focused().and_then(|n| n.key).as_deref(),
        Some(card(&id).as_str()),
        "{}",
        world.screen()
    );
    world.gesture(|d| d.press("escape"));
    world.settle();
    assert!(
        shows(&world, "notebook.panel"),
        "Esc on the card leaves the notebook open"
    );
    let dropped = world
        .daemon
        .sent_of("live_doc_suggestion")
        .pop()
        .expect("the card drops");
    assert_eq!(dropped["act"], "dismiss");
    assert!(!shows(&world, &card(&id)));
    assert_eq!(editor_text(&world, "notebook.editor"), NOTE);
    assert!(
        shows_text(&world, PASSAGE),
        "a dropped card's words leave the passage: {}",
        world.screen()
    );
    assert_eq!(outline_says(&world), None);

    disk.refuse_refines(1);
    let refused = refine_passage(&mut world, "list");
    assert!(!shows(&world, &card(&refused)), "{}", world.screen());
    assert_eq!(
        world
            .screen()
            .find(Target::key("notice.text"))
            .and_then(|n| n.name)
            .as_deref(),
        Some(
            "Could not refine this passage: 8 model calls are already running, attn's limit; retry when one answers"
        )
    );
    world.advance(Duration::from_secs(30));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn in_a_tile_too_narrow_for_the_margin_the_card_sits_under_its_passage() {
    let disk = Disk::with(&[(PATH, NOTE)]);
    let params = r#"{"path":"knowledge/index.md"}"#;
    let mut world = start_with(&disk, Some(row(vec![pane("a"), editor_tile("n", params)])));
    world.gesture(|d| {
        d.click(Target::key("notebook.tile.n.editor"));
        d.press("mod+up");
        d.press("down");
        d.press("down");
        d.press("shift+end");
        d.press("mod+k");
    });
    world.settle();
    world.gesture(|d| d.click(Target::key("notebook.tile.n.editor.refine.tighten")));
    world.settle();
    let id = world.daemon.sent_of("live_doc_refine").pop().unwrap()["suggestion"]
        .as_str()
        .unwrap()
        .to_owned();

    let elements = world.runtime().elements();
    let rect = |key: &str| {
        elements
            .iter()
            .find(|e| e.key.as_deref() == Some(key))
            .map(|e| e.rect)
    };
    let card = rect(&format!("notebook.tile.n.editor.suggestion.{id}")).expect("the card shows");
    let editor = rect("notebook.tile.n.editor").expect("the editor shows");
    let passage = elements
        .iter()
        .find(|e| {
            e.key.as_deref().is_some_and(|k| {
                k.starts_with("notebook.tile.n.editor.line.") && k.ends_with(".text")
            })
        })
        .expect("the passage's row, which holds the card under it")
        .rect;
    assert!(
        card[1] >= passage[1] + passage[3] - 0.5,
        "under its passage: {card:?} {passage:?}"
    );
    assert!(
        card[0] + card[2] <= editor[0] + editor[2] + 0.5,
        "inside the editor: {card:?} {editor:?}"
    );
    disk.answer(&mut world, PATH, &id, &["We ship next week."]);
    world.advance(Duration::from_secs(3));
    assert!(world.runtime_is_at_rest());
}

const TWO_LINES: &str = "# Plan\n\nWe will probably ship it next week.\nThen we rest.\n";

#[test]
fn refining_whole_lines_keeps_the_line_break_after_them() {
    let disk = Disk::with(&[(PATH, TWO_LINES)]);
    let mut world = start(&disk);
    open_fullscreen(&mut world);
    world.gesture(|d| {
        d.click(Target::key("notebook.editor"));
        d.press("mod+up");
        d.press("down");
        d.press("down");
        d.press("home");
        d.press("shift+down");
        d.press("mod+k");
    });
    world.settle();
    world.gesture(|d| d.click(Target::key("notebook.editor.refine.tighten")));
    world.settle();
    let sent = world.daemon.sent_of("live_doc_refine").pop().unwrap();
    let (s, e) = (
        sent["start"].as_u64().unwrap() as usize,
        sent["end"].as_u64().unwrap() as usize,
    );
    assert_eq!(&TWO_LINES[s..e], PASSAGE);
    let id = sent["suggestion"].as_str().unwrap().to_owned();
    disk.answer(&mut world, PATH, &id, &["We ship next week."]);
    world.gesture(|d| {
        d.click(Target::key("notebook.editor"));
        d.press(next_review());
    });
    world.gesture(|d| d.press("tab"));
    world.settle();
    assert_eq!(
        disk.get(PATH).as_deref(),
        Some("# Plan\n\nWe ship next week.\nThen we rest.\n")
    );
}

#[test]
fn a_typed_ask_goes_for_the_words_it_was_opened_on_after_an_agent_writes_above_them() {
    let disk = Disk::with(&[(PATH, NOTE)]);
    let mut world = start(&disk);
    open_fullscreen(&mut world);
    world.gesture(|d| {
        d.click(Target::key("notebook.editor"));
        d.press("mod+up");
        d.press("down");
        d.press("down");
        d.press("home");
        d.press("shift+end");
        d.press("mod+k");
    });
    world.settle();
    world.gesture(|d| d.click(Target::key("notebook.editor.refine.ask-item")));
    world.settle();
    disk.write_as_agent(
        &mut world,
        PATH,
        json!([{ "at": 0, "ins": "Agent line.\n\n" }]),
    );
    world.gesture(|d| {
        d.type_text("shorter");
        d.press("enter");
    });
    world.settle();
    let sent = world
        .daemon
        .sent_of("live_doc_refine")
        .pop()
        .expect("the ask is sent");
    let now = disk.get(PATH).unwrap();
    let (s, e) = (
        sent["start"].as_u64().unwrap() as usize,
        sent["end"].as_u64().unwrap() as usize,
    );
    assert_eq!(now.get(s..e), Some(PASSAGE));
}

#[test]
fn enter_on_a_changed_ask_keeps_the_keyboard_on_its_card() {
    let disk = Disk::with(&[(PATH, NOTE)]);
    let mut world = start(&disk);
    open_fullscreen(&mut world);
    let id = refine_passage(&mut world, "tighten");
    disk.answer(&mut world, PATH, &id, &["We ship next week."]);
    world.gesture(|d| d.click(Target::key(format!("{}.change", card(&id)))));
    world.gesture(|d| {
        d.type_text("formal");
        d.press("enter");
    });
    world.settle();
    let retry = world.daemon.sent_of("live_doc_suggestion").pop().unwrap();
    assert_eq!(retry["act"], "retry");
    assert_eq!(
        world.screen().focused().and_then(|n| n.key),
        Some(card(&id))
    );
    world.gesture(|d| d.type_text("zz"));
    world.settle();
    assert_eq!(editor_text(&world, "notebook.editor"), NOTE);
}

#[test]
fn the_page_scrolls_to_a_card_beside_the_last_line_of_a_long_note() {
    let note = format!(
        "# Plan\n\n{}{PASSAGE}",
        "filler line of the note.\n\n".repeat(60)
    );
    let last = "notebook.editor.line.122";
    let disk = Disk::with(&[(PATH, note.as_str())]);
    let mut world = start(&disk);
    open_fullscreen(&mut world);
    let wheel = |world: &mut World, dy: f32| {
        let [x, y, w, h] = world
            .screen()
            .bounds(Target::key("notebook.scroll"))
            .unwrap();
        world.gesture(|app| {
            app.runtime.wheel(x + w / 2.0, y + h / 2.0, dy);
        });
        world.settle();
        world.advance(Duration::from_secs(1));
    };
    let mut to_the_end = -100_000.0;
    wheel(&mut world, to_the_end);
    if world.screen().find(Target::key(last)).is_none() {
        to_the_end = -to_the_end;
        wheel(&mut world, to_the_end);
    }
    world.gesture(|d| {
        d.click(Target::key(last));
        d.press("home");
        d.press("shift+end");
        d.press("mod+k");
    });
    world.settle();
    world.gesture(|d| d.click(Target::key("notebook.editor.refine.tighten")));
    world.settle();
    let id = world.daemon.sent_of("live_doc_refine").pop().unwrap()["suggestion"]
        .as_str()
        .unwrap()
        .to_owned();
    disk.answer(&mut world, PATH, &id, &["We ship next week.", "Short."]);
    world.advance(Duration::from_secs(1));
    wheel(&mut world, to_the_end);
    let screen = world.screen();
    let [_, top, _, height] = screen.bounds(Target::key("notebook.scroll")).unwrap();
    let [_, y, _, h] = screen
        .bounds(Target::key(format!("{}.change", card(&id))))
        .expect("the card's last button shows");
    assert!(
        y + h <= top + height,
        "the card's last button ends at {} inside a page ending at {}",
        y + h,
        top + height
    );
}

#[test]
fn the_next_review_key_reaches_each_of_two_cards_on_one_passage() {
    let disk = Disk::with(&[(PATH, NOTE)]);
    let mut world = start(&disk);
    open_fullscreen(&mut world);
    let at = NOTE.find(PASSAGE).unwrap();
    for (id, start) in [("g-a", at), ("g-b", at), ("g-c", at + 8)] {
        let end = at + PASSAGE.len();
        let suggestion = json!({ "id": id, "edit": format!("e-{id}"), "author": { "kind": "refine" },
            "action": "tighten", "start": start, "end": end, "asked": &NOTE[start..end],
            "state": "ready", "mode": "replace", "alternatives": ["X."] });
        for ops in disk.suggest(PATH, suggestion) {
            world.daemon.emit(ops);
        }
    }
    world.settle();
    world.gesture(|d| {
        d.click(Target::key("notebook.editor"));
        d.press("mod+up");
    });
    let mut seen = Vec::new();
    for _ in 0..3 {
        world.gesture(|d| d.press(next_review()));
        world.settle();
        seen.push(
            world
                .screen()
                .focused()
                .and_then(|n| n.key)
                .unwrap_or_default(),
        );
    }
    seen.sort();
    assert_eq!(seen, vec![card("g-a"), card("g-b"), card("g-c")]);
}
