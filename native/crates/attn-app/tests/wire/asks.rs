use std::collections::BTreeMap;
use std::time::Duration;

use attn_app::Action;
use attn_protocol::{
    Ask, AskAnswer, AskAnswerResultMessage, AskChoice, AskDismissResultMessage,
    AskFollowUpResultMessage, AskNumberSpec, AskPart, AskQuestion, AskReference, AskReply,
    AskThread, AskWhen, AsksUpdatedMessage, CrewMember, InitialStateMessage, OutpostInfo,
    ProfileID, Session, SessionStateChangedMessage, TileDocumentReadResultMessage,
};
use attn_protocol::{
    PartyView, Seed, SeedDocument, SeedDocumentGetResultMessage, SeedWaitView, WaitTender,
};
use attn_testkit::{Daemon, Target, World, message};
use rune::{Key, KeyEvent, Mods};

use super::queue::{ago, one_desktop};
use super::sidebar::{chord, session};

fn choice(label: &str) -> AskChoice {
    AskChoice {
        label: label.into(),
        ..AskChoice::default()
    }
}

pub(super) fn question(key: &str, kind: &str, prompt: &str, choices: &[&str]) -> AskPart {
    AskPart {
        question: Some(AskQuestion {
            key: key.into(),
            kind: attn_protocol::AskQuestionKind::from_wire(kind),
            prompt: prompt.into(),
            choices: choices.iter().map(|c| choice(c)).collect(),
            ..AskQuestion::default()
        }),
        ..AskPart::default()
    }
}

pub(super) fn recommending(mut part: AskPart, recommended: &str) -> AskPart {
    part.question.as_mut().unwrap().recommended = Some(recommended.into());
    part
}

pub(super) fn prose(markdown: &str) -> AskPart {
    AskPart {
        markdown: Some(markdown.into()),
        ..AskPart::default()
    }
}

pub(super) fn ask(
    id: &str,
    session: &str,
    subject: &str,
    minutes_ago: i64,
    parts: Vec<AskPart>,
) -> Ask {
    Ask {
        id: id.into(),
        session_id: attn_protocol::SessionID::new(session),
        subject: subject.into(),
        base_dir: format!("/tmp/{session}"),
        created_at: ago(minutes_ago),
        parts,
        ..Ask::default()
    }
}

pub(super) fn cache_store() -> Ask {
    let mut store = question("q1", "one", "Which store should keep the cache?", &[]);
    store.question.as_mut().unwrap().choices = vec![
        AskChoice {
            label: "Postgres".into(),
            description: Some("already deployed".into()),
        },
        choice("Redis"),
    ];
    ask(
        "a-cache1",
        "api",
        "Cache store",
        30,
        vec![
            prose("Deploys empty the cache."),
            recommending(store, "Postgres"),
            question("q2", "text", "What should the banner say?", &[]),
        ],
    )
}

pub(super) fn release_day() -> Ask {
    ask(
        "a-release",
        "web",
        "Release day",
        25,
        vec![question(
            "q1",
            "any",
            "Which platforms?",
            &["macOS", "Linux"],
        )],
    )
}

fn rollout() -> Ask {
    ask(
        "a-rollout",
        "api",
        "Rollout",
        28,
        vec![
            recommending(
                question("q1", "one", "Which region first?", &["eu", "us"]),
                "eu",
            ),
            recommending(
                question("q2", "any", "Which checks?", &["smoke", "load"]),
                "smoke",
            ),
            recommending(question("q3", "text", "Which date?", &[]), "Monday"),
            question("q4", "one", "Who approves?", &["Ana", "Bo"]),
        ],
    )
}

pub(super) fn replied(mut ask: Ask, answers: Vec<AskAnswer>, note: Option<&str>) -> Ask {
    ask.reply = Some(AskReply {
        answers,
        note: note.map(str::to_owned),
        attachments: None,
        dismissed: None,
        answered_at: ago(1),
        answered_by: None,
        reason: None,
    });
    ask
}

fn dismissed(ask: Ask) -> Ask {
    let mut ask = replied(ask, vec![], None);
    ask.reply.as_mut().unwrap().dismissed = Some(true);
    ask
}

fn landed(id: &str, subject: &str, minutes_ago: i64) -> Ask {
    let said = format!("{subject} on main. All four checks passed.");
    ask(id, "api", subject, minutes_ago, vec![prose(&said)])
}

pub(super) fn picked(key: &str, labels: &[&str]) -> AskAnswer {
    AskAnswer {
        key: key.into(),
        picked: labels.iter().map(|l| (*l).to_owned()).collect(),
        ..AskAnswer::default()
    }
}

fn written(key: &str, text: &str) -> AskAnswer {
    AskAnswer {
        key: key.into(),
        text: Some(text.into()),
        ..AskAnswer::default()
    }
}

pub(super) fn api_working() -> Session {
    session("api", "working")
}

pub(super) fn web_waiting() -> Session {
    Session {
        turn_owed: Some(true),
        turn_opened_at: Some(ago(20)),
        ..session("web", "waiting_input")
    }
}

pub(super) fn start(asks: Vec<Ask>, sessions: Vec<Session>) -> World {
    start_with(asks, sessions, &[])
}

fn start_with(asks: Vec<Ask>, sessions: Vec<Session>, settings: &[(&str, &str)]) -> World {
    start_on(one_desktop(sessions), asks, settings)
}

pub(super) fn start_on(
    state: InitialStateMessage,
    asks: Vec<Ask>,
    settings: &[(&str, &str)],
) -> World {
    World::start(daemon_with(state, asks, settings))
}

pub(super) fn daemon_with(
    mut state: InitialStateMessage,
    asks: Vec<Ask>,
    settings: &[(&str, &str)],
) -> Daemon {
    state.asks = Some(asks);
    state.settings = Some(
        settings
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect::<BTreeMap<_, _>>(),
    );
    let daemon = super::palette::daemon(state, vec![]);
    daemon.on("ask_answer", |r| {
        message(AskAnswerResultMessage {
            request_id: r["request_id"].as_str().unwrap().into(),
            ask_id: r["ask_id"].as_str().unwrap().into(),
            success: true,
            ..AskAnswerResultMessage::new()
        })
    });
    daemon.on("ask_dismiss", |r| {
        message(AskDismissResultMessage {
            request_id: r["request_id"].as_str().unwrap().into(),
            ask_id: r["ask_id"].as_str().unwrap().into(),
            success: true,
            ..AskDismissResultMessage::new()
        })
    });
    daemon
}

pub(super) fn open_sheet(world: &mut World) {
    world.gesture(|app| app.key(chord(Action::DockAsks)));
}

fn shown(world: &World) -> Option<String> {
    world
        .screen()
        .find(Target::key("asks.ask"))
        .and_then(|n| n.name)
}

fn rows(world: &World) -> Vec<String> {
    world
        .screen()
        .descendants(Target::key("asks.list"))
        .into_iter()
        .filter_map(|n| n.key?.strip_prefix("asks.row.").map(str::to_owned))
        .filter(|id| !id.contains('.'))
        .collect()
}

const NOTE: &str = "asks.note.field";

fn focused(world: &World) -> Option<String> {
    world.screen().focused().and_then(|n| n.key)
}

pub(super) fn letter(world: &mut World, c: &str) {
    let c = c.to_owned();
    world.gesture(|app| {
        app.key(KeyEvent {
            key: Key::Text(c),
            mods: Mods::default(),
        })
    });
}

fn plain(world: &mut World, key: Key) {
    world.gesture(|app| {
        app.key(KeyEvent {
            key,
            mods: Mods::default(),
        })
    });
}

fn send_key(world: &mut World) {
    world.gesture(|app| app.press("mod+enter"));
}

pub(super) fn click(world: &mut World, key: &str) {
    let key = key.to_owned();
    world.gesture(|app| app.click(Target::key(key)));
}

pub(super) fn add_note(world: &mut World) {
    scroll_to(world, "asks.note.add");
    click(world, "asks.note.add");
}

pub(super) fn type_into(world: &mut World, key: &str, text: &str) {
    scroll_to(world, key);
    click(world, key);
    let text = text.to_owned();
    world.gesture(|app| app.type_text(&text));
}

/// Scrolls the ask the way a person does, with the wheel over it, until `key` is in view.
fn scroll_to(world: &mut World, key: &str) {
    let [x, y, w, h] = world.rect("asks.ask");
    for _ in 0..20 {
        let [_, top, _, height] = world.rect(key);
        if top + height <= y + h {
            return;
        }
        let at = ((x + w / 2.0) as f32, (y + h / 2.0) as f32);
        world.gesture(|app| {
            app.runtime
                .wheel_event(rune::WheelEvent::new(0.0, -60.0).at(at.0, at.1))
        });
    }
    panic!("{key} stays below the ask's view");
}

pub(super) fn checked(world: &World, key: &str) -> bool {
    world
        .screen()
        .get(Target::key(key))
        .states
        .iter()
        .any(|s| s == "checked")
}

pub(super) fn disabled(world: &World, key: &str) -> bool {
    world
        .screen()
        .get(Target::key(key))
        .states
        .iter()
        .any(|s| s == "disabled")
}

pub(super) fn has(world: &World, key: &str) -> bool {
    world.screen().find(Target::key(key)).is_some()
}

pub(super) fn name(world: &World, key: &str) -> String {
    world
        .screen()
        .get(Target::key(key))
        .name
        .unwrap_or_default()
}

fn drawn_text(world: &World, key: &str) -> String {
    world
        .runtime()
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some(key))
        .and_then(|e| e.text)
        .unwrap_or_default()
}

pub(super) fn update_asks(world: &mut World, asks: Vec<Ask>) {
    world.daemon.emit(AsksUpdatedMessage {
        profile_id: ProfileID::new("work"),
        asks,
        ..AsksUpdatedMessage::new()
    });
    world.settle();
}

fn changes(world: &mut World, session: Session) {
    world.daemon.emit(SessionStateChangedMessage {
        session,
        ..SessionStateChangedMessage::new()
    });
    world.settle();
}

pub(super) fn sent_answers(world: &World) -> Vec<serde_json::Value> {
    world
        .daemon
        .sent_of("ask_answer")
        .into_iter()
        .map(|r| {
            let mut r = r.clone();
            let object = r.as_object_mut().unwrap();
            let answer_id = object
                .remove("answer_id")
                .and_then(|v| v.as_str().map(str::to_owned));
            assert!(
                answer_id.as_deref().is_some_and(|s| !s.is_empty()),
                "ask_answer must carry a non-empty answer_id"
            );
            object.remove("request_id");
            object.remove("cmd");
            r
        })
        .collect()
}

#[test]
fn the_sheet_opens_on_the_ask_of_the_agent_waiting_on_you_first_with_the_keyboard_in_its_first_answer()
 {
    let mut world = start(
        vec![cache_store(), release_day()],
        vec![api_working(), web_waiting()],
    );
    open_sheet(&mut world);

    assert_eq!(rows(&world), ["a-release", "a-cache1"]);
    assert_eq!(shown(&world).as_deref(), Some("Release day"));
    assert_eq!(focused(&world).as_deref(), Some("asks.q.q1.choice.0"));

    letter(&mut world, "j");
    assert_eq!(shown(&world).as_deref(), Some("Cache store"));
    assert_eq!(focused(&world).as_deref(), Some("asks.q.q1.choice.0"));
    assert_eq!(name(&world, "asks.q.q1.choice.0"), "Postgres");
    rest_but_for_ages(&mut world);
}

#[test]
fn the_sheet_keeps_the_shown_ask_and_focus_when_another_agent_starts_waiting() {
    let mut world = start(
        vec![cache_store(), release_day()],
        vec![api_working(), session("web", "working")],
    );
    open_sheet(&mut world);
    assert_eq!(shown(&world).as_deref(), Some("Cache store"));

    changes(&mut world, web_waiting());

    assert_eq!(rows(&world), ["a-release", "a-cache1"]);
    assert_eq!(shown(&world).as_deref(), Some("Cache store"));
    assert_eq!(focused(&world).as_deref(), Some("asks.q.q1.choice.0"));
}

/// Drags across the first line of the text keyed `key`, from its start to past its end.
fn drag_across(world: &mut World, key: &str) {
    let [x, y, w, h] = world.rect(key);
    let line = (y + h.min(16.0) / 2.0) as f32;
    let (from, to) = ((x as f32 + 1.0, line), ((x + w) as f32 + 4.0, line));
    world.gesture(|app| {
        app.drag_from(from, to);
        app.release(to);
    });
    world.settle();
}

pub(super) fn copied(world: &mut World) -> Option<String> {
    world.clipboard.set_text("");
    world.gesture(|app| app.press("mod+c"));
    world.clipboard.text().map(|t| t.to_string())
}

fn headings_in(world: &World, key: &str) -> Vec<String> {
    world
        .screen()
        .descendants(Target::key(key))
        .into_iter()
        .filter(|n| n.role == "heading")
        .filter_map(|n| n.name)
        .collect()
}

#[test]
fn an_ask_has_one_title_in_the_sheet_and_on_the_clipboard() {
    for (subject, body, headings, copied_body) in [
        ("Cache", "# Cache", vec!["Cache"], "# Cache"),
        (
            "Cache",
            "# Cache storage\n\n## Options",
            vec!["Cache storage", "Options"],
            "# Cache storage\n\n## Options",
        ),
        (
            "[Cache](plan.md)",
            "# Cache\n\n## Options",
            vec!["Cache", "Options"],
            "# [Cache](plan.md)\n\n## Options",
        ),
        (
            "[Cache](plan.md)",
            "# [Cache](plan.md)",
            vec!["Cache"],
            "# [Cache](plan.md)",
        ),
        (
            "Cache",
            "## Options",
            vec!["Cache", "Options"],
            "# Cache\n\n## Options",
        ),
    ] {
        let mut world = start(
            vec![ask("a-cache", "api", subject, 1, vec![prose(body)])],
            vec![api_working()],
        );
        open_sheet(&mut world);
        assert_eq!(headings_in(&world, "asks.ask"), headings);
        if subject == "[Cache](plan.md)" {
            assert_eq!(seed_links(&world), [("Cache".into(), "plan.md".into())]);
        }
        click(&mut world, "asks.part.0");
        letter(&mut world, "c");
        assert_eq!(
            world.clipboard.text().unwrap().to_string(),
            format!("{copied_body}\n\nAsk a-cache from api\n")
        );
        rest_but_for_ages(&mut world);
    }
}

#[test]
fn a_drag_selects_the_subject_a_part_and_a_choice_and_the_copy_key_copies_it() {
    let mut world = start(vec![cache_store()], vec![api_working()]);
    open_sheet(&mut world);

    drag_across(&mut world, "asks.subject");
    assert_eq!(copied(&mut world).as_deref(), Some("Cache store"));

    drag_from_edge(&mut world, "asks.part.0");
    assert_eq!(
        copied(&mut world).as_deref(),
        Some("Deploys empty the cache.")
    );

    drag_across(&mut world, "asks.q.q1.choice.1.name");
    assert_eq!(copied(&mut world).as_deref(), Some("Redis"));
    assert!(
        !checked(&world, "asks.q.q1.choice.1"),
        "a drag picks nothing"
    );
}

/// Drags across the first line of the text keyed `key`, from the edge of the ask's column to
/// past the text's end.
fn drag_from_edge(world: &mut World, key: &str) {
    let [x, y, w, h] = world.rect(key);
    let edge = world.rect("asks.subject.block")[0];
    let line = (y + h.min(16.0) / 2.0) as f32;
    let (from, to) = ((edge as f32, line), ((x + w) as f32 + 4.0, line));
    world.gesture(|app| {
        app.drag_from(from, to);
        app.release(to);
    });
    world.settle();
}

fn amended(mut ask: Ask, markdown: &str, minutes_ago: i64) -> Ask {
    ask.parts.push(AskPart {
        markdown: Some(markdown.into()),
        amended_at: Some(ago(minutes_ago)),
        ..AskPart::default()
    });
    ask
}

#[test]
fn an_amendment_shows_as_an_update_after_the_questions_and_keeps_the_answer_started() {
    let mut world = start(vec![cache_store()], vec![api_working()]);
    open_sheet(&mut world);
    click(&mut world, "asks.q.q1.choice.1");
    type_into(&mut world, "asks.q.q2.text.field", "Welcome back");

    update_asks(
        &mut world,
        vec![amended(
            cache_store(),
            "Redis already runs in staging.\n",
            2,
        )],
    );

    assert_eq!(name(&world, "asks.part.3.amended"), "Updated 2m ago");
    assert!(has(&world, "asks.part.3"));
    assert_eq!(
        world.rect("asks.part.3.amended")[0],
        world.rect("asks.subject.block")[0],
        "the update's label starts on the ask's column"
    );
    assert!(!has(&world, "asks.part.0.amended"));
    assert!(checked(&world, "asks.q.q1.choice.1"));
    assert_eq!(
        world
            .screen()
            .get(Target::key("asks.q.q2.text.field"))
            .value
            .as_deref(),
        Some("Welcome back")
    );
    rest_but_for_ages(&mut world);

    click(&mut world, "asks.subject");
    world.clipboard.set_text("");
    letter(&mut world, "c");
    let copied = world
        .clipboard
        .text()
        .map(|t| t.to_string())
        .unwrap_or_default();
    assert!(
        copied.ends_with(&format!(
            ":::\n\nUpdated {}:\n\nRedis already runs in staging.\n\nAsk a-cache1 from api\n",
            ago(2)
        )),
        "{copied}"
    );
}

/// At rest but for the next minute an age in the open sheet reads differently.
pub(super) fn rest_but_for_ages(world: &mut World) {
    world.advance(Duration::from_secs(1));
    let now = world.now().as_secs_f64();
    let wake = world.runtime().wake_deadline();
    assert!(wake.is_some_and(|at| at - now >= 15.0), "{wake:?} at {now}");
}

fn typed_into(world: &World) -> Vec<String> {
    world
        .daemon
        .sent_of("pty_input")
        .iter()
        .map(|m| m["id"].as_str().unwrap_or_default().to_owned())
        .collect()
}

#[test]
fn escape_closes_the_sheet_and_gives_the_keyboard_back_to_the_agent() {
    let mut state = one_desktop(vec![api_working(), web_waiting()]);
    let desktops = state.desktops.as_mut().expect("one desktop");
    for pane in desktops.iter_mut().flat_map(|d| &mut d.panes) {
        pane.runtime_id = attn_protocol::TerminalID::new(format!("r-{}", pane.session_id));
    }
    desktops[0].active_pane_id = "p0".into();
    let mut world = start_on(state, vec![cache_store(), release_day()], &[]);
    world.open_desktop();
    world.gesture(|app| app.type_text("x"));
    assert_eq!(typed_into(&world), ["r-api"]);

    open_sheet(&mut world);
    plain(&mut world, Key::Escape);
    world.gesture(|app| app.type_text("x"));

    assert!(!has(&world, "asks.sheet"));
    assert_eq!(typed_into(&world), ["r-api", "r-api"]);
}

#[test]
fn sending_sends_the_picked_answers_and_the_note_then_brings_the_next_ask() {
    let mut world = start(
        vec![cache_store(), release_day()],
        vec![api_working(), web_waiting()],
    );
    world.daemon.on("ask_answer", |r| {
        message(AskAnswerResultMessage {
            request_id: r["request_id"].as_str().unwrap().into(),
            ask_id: r["ask_id"].as_str().unwrap().into(),
            success: true,
            ..AskAnswerResultMessage::new()
        })
    });
    open_sheet(&mut world);
    click(&mut world, "asks.row.a-cache1");

    click(&mut world, "asks.q.q1.choice.0");
    type_into(&mut world, "asks.q.q2.text.field", "Welcome back");
    add_note(&mut world);
    type_into(&mut world, "asks.note.field", "Keep it boring.");
    click(&mut world, "asks.send");
    update_asks(
        &mut world,
        vec![
            release_day(),
            replied(
                cache_store(),
                vec![picked("q1", &["Postgres"]), written("q2", "Welcome back")],
                Some("Keep it boring."),
            ),
        ],
    );

    assert_eq!(
        sent_answers(&world),
        [serde_json::json!({
            "ask_id": "a-cache1",
            "answers": [
                {"key": "q1", "picked": ["Postgres"]},
                {"key": "q2", "picked": [], "text": "Welcome back"},
            ],
            "note": "Keep it boring.",
        })]
    );
    assert_eq!(shown(&world).as_deref(), Some("Release day"));
    world.advance(Duration::from_secs(10));
    assert!(
        !has(&world, "asks.error"),
        "a send the daemon answered said it had not"
    );
    rest_but_for_ages(&mut world);
}

#[test]
fn a_refused_answer_keeps_what_was_written_and_says_why() {
    let mut world = start(vec![release_day()], vec![api_working(), web_waiting()]);
    world.daemon.on("ask_answer", |r| {
        message(AskAnswerResultMessage {
            request_id: r["request_id"].as_str().unwrap().into(),
            ask_id: r["ask_id"].as_str().unwrap().into(),
            success: false,
            error: Some("this ask was already answered or withdrawn".into()),
            ..AskAnswerResultMessage::new()
        })
    });
    open_sheet(&mut world);

    click(&mut world, "asks.q.q1.choice.1");
    type_into(&mut world, "asks.q.q1.other.field", "FreeBSD");
    add_note(&mut world);
    click(&mut world, "asks.note.field");
    send_key(&mut world);

    assert_eq!(
        name(&world, "asks.error"),
        "this ask was already answered or withdrawn"
    );
    assert!(checked(&world, "asks.q.q1.choice.1"));
    assert_eq!(
        sent_answers(&world)[0]["answers"],
        serde_json::json!([{"key": "q1", "picked": ["Linux"], "other": "FreeBSD"}])
    );
}

#[test]
fn an_answer_the_daemon_leaves_unanswered_gives_send_back_to_send_again() {
    let mut world = start(vec![release_day()], vec![api_working(), web_waiting()]);
    world
        .daemon
        .on("ask_answer", |_| Vec::<serde_json::Value>::new());
    open_sheet(&mut world);
    click(&mut world, "asks.q.q1.choice.1");
    click(&mut world, "asks.send");

    world.advance(Duration::from_millis(9_999));
    assert!(
        disabled(&world, "asks.send"),
        "Send came back before the deadline"
    );
    world.advance(Duration::from_millis(1));
    assert_eq!(
        name(&world, "asks.error"),
        "The daemon has not answered yet and may still take this. Try again."
    );
    assert!(!disabled(&world, "asks.send"));
    assert!(checked(&world, "asks.q.q1.choice.1"));

    click(&mut world, "asks.send");
    assert_eq!(sent_answers(&world).len(), 2);
    let attempts = world.daemon.sent_of("ask_answer");
    assert_eq!(
        attempts[0]["answer_id"], attempts[1]["answer_id"],
        "retrying the same answer must keep its stable answer_id"
    );
    let first = attempts[0].clone();
    world.daemon.reply_to(
        &first,
        AskAnswerResultMessage {
            ask_id: "a-release".into(),
            success: true,
            ..AskAnswerResultMessage::new()
        },
    );
    world.settle();
    assert!(
        disabled(&world, "asks.send"),
        "the first send's late reply ended the second"
    );
}

#[test]
fn a_late_reply_that_took_the_answer_takes_the_not_answered_message_away() {
    let mut world = start(vec![release_day()], vec![api_working(), web_waiting()]);
    world
        .daemon
        .on("ask_answer", |_| Vec::<serde_json::Value>::new());
    open_sheet(&mut world);
    click(&mut world, "asks.q.q1.choice.1");
    click(&mut world, "asks.send");
    world.advance(Duration::from_secs(10));
    assert!(has(&world, "asks.error"));

    let sent = world.daemon.sent_of("ask_answer")[0].clone();
    world.daemon.reply_to(
        &sent,
        AskAnswerResultMessage {
            ask_id: "a-release".into(),
            success: true,
            ..AskAnswerResultMessage::new()
        },
    );
    world.settle();

    assert!(!has(&world, "asks.error"), "{}", world.screen());
}

#[test]
fn a_follow_up_the_daemon_takes_after_send_came_back_closes_its_field() {
    let answered = replied(cache_store(), vec![picked("q1", &["Postgres"])], None);
    let mut world = start(vec![answered], vec![api_working()]);
    world.daemon.on("ask_follow_up", |_| ());
    open_sheet(&mut world);
    letter(&mut world, "r");
    letter(&mut world, "f");
    world.gesture(|app| app.type_text("Use Redis."));
    send_key(&mut world);
    world.advance(Duration::from_secs(10));
    assert!(has(&world, "asks.error"));
    assert!(!disabled(&world, "asks.follow-up.send"));

    click(&mut world, "asks.follow-up.send");
    let attempts = world.daemon.sent_of("ask_follow_up");
    assert_eq!(attempts.len(), 2);
    let submission = attempts[0]["follow_up_id"].as_str().unwrap().to_owned();
    assert_eq!(attempts[1]["follow_up_id"], submission);
    let sent = world.daemon.sent_of("ask_follow_up")[0].clone();
    world.daemon.reply_to(
        &sent,
        AskFollowUpResultMessage {
            ask_id: "a-cache1".into(),
            success: true,
            holder: Some(attn_protocol::SessionID::new("api")),
            ..AskFollowUpResultMessage::new()
        },
    );
    world.settle();

    assert!(
        !has(&world, "asks.follow-up.field"),
        "the follow-up stayed to be sent twice"
    );
    assert!(!has(&world, "asks.error"));
    assert_eq!(name(&world, "notice.text"), "Follow-up sent to api");
    letter(&mut world, "f");
    world.gesture(|app| app.type_text("Use Redis."));
    send_key(&mut world);
    let attempts = world.daemon.sent_of("ask_follow_up");
    assert_eq!(attempts.len(), 3);
    assert_ne!(attempts[2]["follow_up_id"], submission);
}

#[test]
fn the_a_key_accepts_every_recommendation_outside_a_text_field() {
    let mut world = start(vec![rollout()], vec![api_working()]);
    open_sheet(&mut world);

    letter(&mut world, "a");

    assert!(checked(&world, "asks.q.q1.choice.0"));
    assert!(checked(&world, "asks.q.q2.choice.0"));
}

#[test]
fn nothing_is_sent_until_a_question_is_answered_or_a_note_written() {
    let mut world = start(vec![release_day()], vec![web_waiting()]);
    open_sheet(&mut world);

    assert!(disabled(&world, "asks.send"));
    add_note(&mut world);
    click(&mut world, "asks.note.field");
    send_key(&mut world);

    assert!(world.daemon.sent_of("ask_answer").is_empty());
}

fn sent_dismissals(world: &World) -> Vec<String> {
    let sent = world.daemon.sent_of("ask_dismiss");
    (sent.iter())
        .map(|r| r["ask_id"].as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn the_send_chord_dismisses_an_ask_without_questions_then_brings_the_next_and_a_held_chord_stops_there()
 {
    let (unit_3, unit_4) = (
        landed("a-unit3", "Unit 3", 9),
        landed("a-unit4", "Unit 4", 8),
    );
    let mut world = start(vec![unit_3.clone(), unit_4.clone()], vec![api_working()]);
    open_sheet(&mut world);
    assert_eq!(shown(&world).as_deref(), Some("Unit 3"));
    assert!(name(&world, "asks.dismiss").starts_with("Dismiss "));
    assert!(!has(&world, "asks.send"));

    send_key(&mut world);
    assert_eq!(sent_dismissals(&world), ["a-unit3"]);
    assert_eq!(shown(&world).as_deref(), Some("Unit 4"));
    let held = KeyEvent {
        key: Key::Enter,
        mods: Mods {
            cmd: true,
            ..Mods::default()
        },
    };
    world.gesture(|app| app.runtime.repeat_key(held));
    assert_eq!(sent_dismissals(&world), ["a-unit3"]);

    click(&mut world, "asks.dismiss");
    assert_eq!(sent_dismissals(&world), ["a-unit3", "a-unit4"]);
    assert!(sent_answers(&world).is_empty());

    update_asks(&mut world, vec![dismissed(unit_3), dismissed(unit_4)]);
    assert!(empty_says(&world).contains(&"All done.".to_owned()));
    letter(&mut world, "r");
    let row = world.screen().get(Target::key("asks.row.a-unit3"));
    assert!(row.name.unwrap().contains("dismissed"));
    assert_eq!(name(&world, "asks.replied-when"), "Dismissed 1m ago");
    assert!(has(&world, "asks.follow-up"));
    world.advance(Duration::from_secs(10));
    assert!(!has(&world, "asks.error"));
    rest_but_for_ages(&mut world);
}

#[test]
fn a_note_on_an_ask_without_questions_turns_dismiss_into_send_until_it_is_empty_again() {
    let mut world = start(vec![landed("a-unit3", "Unit 3", 9)], vec![api_working()]);
    open_sheet(&mut world);

    type_into(&mut world, NOTE, "?");
    assert!(!has(&world, "asks.dismiss"));
    assert!(!disabled(&world, "asks.send"));
    plain(&mut world, Key::Backspace);
    assert!(has(&world, "asks.dismiss"));
    assert!(!has(&world, "asks.send"));

    world.gesture(|app| app.type_text("Which checks?"));
    send_key(&mut world);
    assert_eq!(
        sent_answers(&world),
        [serde_json::json!({"ask_id": "a-unit3", "answers": [], "note": "Which checks?"})]
    );
    assert!(sent_dismissals(&world).is_empty());
}

#[test]
fn a_refused_dismissal_leaves_the_ask_open_and_says_why() {
    let mut world = start(vec![landed("a-unit3", "Unit 3", 9)], vec![api_working()]);
    world.daemon.on("ask_dismiss", |r| {
        message(AskDismissResultMessage {
            request_id: r["request_id"].as_str().unwrap().into(),
            ask_id: r["ask_id"].as_str().unwrap().into(),
            success: false,
            error: Some("this ask was already answered or withdrawn".into()),
            ..AskDismissResultMessage::new()
        })
    });
    open_sheet(&mut world);
    click(&mut world, "asks.dismiss");
    assert_eq!(
        name(&world, "asks.error"),
        "this ask was already answered or withdrawn"
    );
    assert!(!disabled(&world, "asks.dismiss"));
}

fn landing() -> Ask {
    Ask {
        seed_id: Some("s-cache1".into()),
        seed_title: Some("Cache store migration".into()),
        seed_slug: Some("cache-migration".into()),
        ..ask(
            "a-landing",
            "delegate",
            "Landing week",
            20,
            vec![question(
                "q1",
                "text",
                "Which week should the migration land?",
                &[],
            )],
        )
    }
}

fn migration(tender: Option<&str>) -> Seed {
    let mut seed = super::garden::seed("s-cache1", "Cache store migration");
    seed.step_slug = "cache-migration".into();
    seed.tender = tender.map(|id| PartyView {
        name: id.into(),
        r#ref: attn_protocol::PartyRef::new(format!("session:{id}")),
        session_id: Some(attn_protocol::SessionID::new(id)),
    });
    seed
}

fn start_with_seeds(asks: Vec<Ask>, sessions: Vec<Session>, seeds: Vec<Seed>) -> World {
    let mut state = one_desktop(sessions);
    state.seeds = Some(seeds.clone());
    let world = start_on(state, asks, &[]);
    super::terminal_ids::looks_up(&world, seeds);
    world.daemon.on("seed_document_get", |r| {
        message(SeedDocumentGetResultMessage {
            request_id: r["request_id"].as_str().unwrap().into(),
            success: true,
            document: Some(SeedDocument {
                seed: migration(Some("successor")),
                ..SeedDocument::default()
            }),
            ..SeedDocumentGetResultMessage::new()
        })
    });
    world
}

fn seed_words(world: &World) -> Vec<String> {
    world
        .screen()
        .descendants(Target::key("asks.seed"))
        .into_iter()
        .filter_map(|n| n.name)
        .collect()
}

#[test]
fn a_press_on_the_mark_of_an_agents_asks_opens_its_oldest_open_ask_though_the_agent_is_snoozed() {
    let snoozed = Session {
        turn_snoozed_until: Some("2999-01-04T09:00:00Z".into()),
        ..api_working()
    };
    let newer = ask(
        "a-newer",
        "api",
        "Banner words",
        5,
        vec![prose("Say what.")],
    );
    let mut world = start(
        vec![release_day(), newer, cache_store()],
        vec![snoozed, web_waiting()],
    );
    world.open_desktop();
    world.gesture(|app| app.click(Target::key("sidebar.session.api.ask")));
    assert_eq!(shown(&world).as_deref(), Some("Cache store"));
    assert!(
        world.daemon.sent_of("desktop_show_session").is_empty(),
        "the mark's press is not the row's"
    );
}

#[test]
fn an_ask_about_a_seed_marks_and_opens_the_agent_whose_stake_it_is_and_names_the_seed() {
    let successor = Session {
        seed_id: Some("s-cache1".into()),
        ..session("successor", "working")
    };
    let mut world = start(
        vec![cache_store(), landing()],
        vec![api_working(), successor],
    );
    world.open_desktop();

    assert!(has(&world, "sidebar.session.api.ask"));
    assert!(has(&world, "sidebar.session.successor.ask"));
    open_sheet(&mut world);
    letter(&mut world, "j");
    assert_eq!(shown(&world).as_deref(), Some("Landing week"));
    assert_eq!(name(&world, "asks.from"), "successor");
    let seed = seed_words(&world);
    assert!(seed.contains(&"cache-migration".to_owned()));
    assert!(seed.contains(&"Cache store migration".to_owned()));

    click(&mut world, "asks.open-agent");
    let shows = world.daemon.sent_of("desktop_show_session");
    assert_eq!(shows.last().unwrap()["session_id"], "successor");
    assert!(!has(&world, "asks.sheet"));
}

#[test]
fn an_asks_seed_slug_copies_the_seeds_id_and_opens_the_seed_with_the_modifier() {
    use super::copy_ids::{click as copy, click_holding, takes_copied};
    use super::terminal_ids::held_accelerator;
    let mut world = start_with_seeds(
        vec![landing()],
        vec![session("successor", "working")],
        vec![migration(Some("successor"))],
    );
    open_sheet(&mut world);
    copy(&mut world, "s-cache1");
    assert_eq!(takes_copied(&mut world).as_deref(), Some("s-cache1"));
    assert!(!has(&world, "asks.panel.seed.head.title"));

    world.advance(std::time::Duration::from_secs(3));
    click_holding(&mut world, "s-cache1", held_accelerator());
    assert_eq!(
        name(&world, "asks.panel.seed.head.title"),
        "Cache store migration"
    );
}

#[test]
fn an_asks_seed_opens_in_the_panel_beside_the_question_and_reveal_takes_it_to_the_garden() {
    let mut world = start_with_seeds(
        vec![landing()],
        vec![session("successor", "working")],
        vec![migration(Some("successor"))],
    );
    open_sheet(&mut world);

    click(&mut world, "asks.open-seed");
    assert!(has(&world, "asks.sheet"), "Asks stays open");
    assert_eq!(
        name(&world, "asks.panel.seed.head.title"),
        "Cache store migration"
    );
    assert_eq!(garden_heading(&world), None, "the garden stays closed");
    assert!(
        world.daemon.sent_of("open_seed").is_empty(),
        "no tile opens"
    );
    let read = world.daemon.sent_of("seed_document_get");
    assert_eq!(read.last().unwrap()["seed_id"], "s-cache1");

    click(&mut world, "asks.from");
    letter(&mut world, "g");
    assert!(has(&world, "asks.panel.tab.0"));
    assert!(
        !has(&world, "asks.panel.tab.1"),
        "g shows the seed's tab again"
    );

    click(&mut world, "asks.panel.seed.open-garden");
    assert!(!has(&world, "asks.sheet"));
    assert_eq!(
        garden_heading(&world).as_deref(),
        Some("Cache store migration")
    );
}

#[test]
fn a_seeds_markdown_files_open_in_the_panel_beside_the_question() {
    let mut world = start_with_seeds(
        vec![landing()],
        vec![session("successor", "working")],
        vec![migration(Some("successor"))],
    );
    world.daemon.on("seed_document_get", |r| {
        message(SeedDocumentGetResultMessage {
            request_id: r["request_id"].as_str().unwrap().into(),
            success: true,
            document: Some(SeedDocument {
                seed: migration(Some("successor")),
                files: vec![attn_protocol::SeedFile {
                    filename: "review.md".into(),
                    relative_target: "review.md".into(),
                    size: 8,
                    modified_at: "2026-11-13T09:00:00Z".into(),
                }],
                references: vec![attn_protocol::SeedLinkedDocument {
                    kind: "markdown_file".into(),
                    path: Some("/repo/plan.md".into()),
                    ..attn_protocol::SeedLinkedDocument::default()
                }],
                ..SeedDocument::default()
            }),
            ..SeedDocumentGetResultMessage::new()
        })
    });
    open_sheet(&mut world);

    for (file, path) in [
        ("file.review.md", "/notebook/seeds/s-cache1/review.md"),
        ("reference.0", "/repo/plan.md"),
    ] {
        click(&mut world, "asks.open-seed");
        let button = format!("asks.panel.seed.{file}.open");
        click(&mut world, &button);
        assert!(has(&world, "asks.sheet"), "Asks stays open");
        assert!(!has(&world, "asks.panel.seed.head.title"), "{path} shows");
        let read = world.daemon.sent_of("tile_document_read");
        assert_eq!(read.last().unwrap()["path"], path);
    }
    assert!(world.daemon.sent_of("open_markdown").is_empty());
    assert!(world.opened_links().is_empty());
}

#[test]
fn the_sheet_opens_over_the_garden_and_escape_closes_the_sheet_before_the_garden() {
    let mut world = start_with_seeds(
        vec![landing()],
        vec![session("successor", "working")],
        vec![migration(Some("successor"))],
    );
    world.gesture(|app| app.key(chord(Action::BoardOpen)));
    world.gesture(|app| app.key(chord(Action::BoardOpen)));
    assert!(has(&world, "garden.frame"));
    open_sheet(&mut world);
    click(&mut world, "asks.from");
    letter(&mut world, "k");
    assert_eq!(shown(&world).as_deref(), Some("Landing week"));

    plain(&mut world, Key::Escape);
    assert!(!has(&world, "asks.sheet"));
    assert!(has(&world, "garden.frame"));

    plain(&mut world, Key::Escape);
    assert!(!has(&world, "garden.frame"));
}

fn garden_heading(world: &World) -> Option<String> {
    world
        .screen()
        .find(Target::key("garden.head.title"))
        .and_then(|n| n.name)
}

#[test]
fn a_snoozed_agents_ask_waits_under_snoozed_out_of_the_counts_until_the_agent_wakes() {
    let api_snoozed = Session {
        turn_snoozed_until: Some("2999-01-04T09:00:00Z".into()),
        ..api_working()
    };
    let mut world = start(
        vec![cache_store(), release_day()],
        vec![api_snoozed, web_waiting()],
    );
    assert!(name(&world, "titlebar.asks").starts_with("1 open ask ("));

    open_sheet(&mut world);
    assert_eq!(name(&world, "asks.count"), "1 open");
    assert_eq!(rows(&world), ["a-release", "a-cache1"]);
    assert!(
        world
            .screen()
            .descendants(Target::key("asks.list"))
            .iter()
            .any(|n| n.name.as_deref() == Some("Snoozed"))
    );
    assert!(name(&world, "asks.row.a-cache1").contains("until "));

    changes(&mut world, api_working());
    assert_eq!(name(&world, "asks.count"), "2 open");
    assert!(!name(&world, "asks.row.a-cache1").contains("until "));
    plain(&mut world, Key::Escape);
    assert!(name(&world, "titlebar.asks").starts_with("2 open asks ("));
}

#[test]
fn a_hidden_agent_holds_its_ask_so_its_snooze_takes_the_ask_out_of_the_counts() {
    let hidden = Session {
        hidden: Some(true),
        turn_snoozed_until: Some("2999-01-04T09:00:00Z".into()),
        ..api_working()
    };
    let mut state = one_desktop(vec![web_waiting()]);
    state.sessions.as_mut().unwrap().push(hidden);
    state.asks = Some(vec![cache_store(), release_day()]);
    let mut world = World::start(Daemon::scripted().state(state));
    assert!(name(&world, "titlebar.asks").starts_with("1 open ask ("));

    open_sheet(&mut world);
    assert_eq!(rows(&world), ["a-release", "a-cache1"]);
    assert!(name(&world, "asks.row.a-cache1").starts_with("api"));
    click(&mut world, "asks.row.a-cache1");
    assert_eq!(name(&world, "asks.snooze"), "Unsnooze");
}

#[test]
fn the_sheet_snoozes_the_asking_agent_and_wakes_it_again() {
    let mut world = start(vec![cache_store()], vec![api_working()]);
    open_sheet(&mut world);

    letter(&mut world, "s");
    assert_eq!(
        world.screen().get(Target::role("menu")).name.as_deref(),
        Some("Snooze api")
    );
    let first = focused(&world).expect("a snooze choice takes focus");
    click(&mut world, &first);
    let sent = world.daemon.sent_of("snooze_turn");
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["session_id"], "api");
    assert_eq!(focused(&world).as_deref(), Some("asks.q.q1.choice.0"));

    let until = sent[0]["until"].as_str().unwrap().to_owned();
    changes(
        &mut world,
        Session {
            turn_snoozed_until: Some(until),
            ..api_working()
        },
    );
    assert_eq!(name(&world, "asks.snooze"), "Unsnooze");

    letter(&mut world, "s");
    let woke = world.daemon.sent_of("wake_turn");
    assert_eq!(woke.len(), 1);
    assert_eq!(woke[0]["session_id"], "api");
}

#[test]
fn replied_asks_stay_out_of_the_way_until_asked_for_and_show_their_answers() {
    let answered = replied(
        cache_store(),
        vec![picked("q1", &["Postgres"]), written("q2", "Welcome back")],
        Some("Keep it boring."),
    );
    let mut world = start(
        vec![answered, release_day()],
        vec![api_working(), web_waiting()],
    );
    world.open_desktop();
    assert!(!has(&world, "sidebar.session.api.ask"));
    open_sheet(&mut world);
    assert_eq!(rows(&world), ["a-release"]);
    assert!(!checked(&world, "asks.replied"));

    letter(&mut world, "r");
    assert!(checked(&world, "asks.replied"));
    assert_eq!(
        world.screen().get(Target::key("asks.list")).name.as_deref(),
        Some("Open and replied asks")
    );
    assert_eq!(rows(&world), ["a-release", "a-cache1"]);
    plain(&mut world, Key::Text("j".into()));

    assert_eq!(shown(&world).as_deref(), Some("Cache store"));
    assert!(checked(&world, "asks.q.q1.choice.0"));
    assert!(disabled(&world, "asks.q.q1.choice.0"));
    assert_eq!(
        world
            .screen()
            .get(Target::key("asks.q.q2.text"))
            .value
            .as_deref(),
        Some("Welcome back")
    );
    assert_eq!(
        world
            .screen()
            .get(Target::key("asks.note"))
            .value
            .as_deref(),
        Some("Keep it boring.")
    );
    assert!(!has(&world, "asks.send"));
    assert_eq!(name(&world, "asks.replied-when"), "Replied 1m ago");

    letter(&mut world, "k");
    assert_eq!(shown(&world).as_deref(), Some("Release day"));
    click(&mut world, "asks.replied");
    assert_eq!(rows(&world), ["a-release"]);
}

fn empty_says(world: &World) -> Vec<String> {
    world
        .screen()
        .descendants(Target::key("asks.empty"))
        .into_iter()
        .filter_map(|n| n.name)
        .collect()
}

#[test]
fn answering_the_last_open_ask_says_all_done_and_lists_the_replies_dimmed_under_it() {
    let mut world = start(vec![release_day()], vec![web_waiting()]);
    open_sheet(&mut world);
    letter(&mut world, "r");

    click(&mut world, "asks.q.q1.choice.1");
    click(&mut world, "asks.send");
    update_asks(
        &mut world,
        vec![replied(release_day(), vec![picked("q1", &["Linux"])], None)],
    );

    assert_eq!(shown(&world), None);
    assert!(empty_says(&world).contains(&"All done.".to_owned()));
    assert_eq!(rows(&world), ["a-release"]);
    let row = world.screen().get(Target::key("asks.row.a-release"));
    assert!(row.name.unwrap().contains("replied"));
    assert_eq!(focused(&world).as_deref(), Some("asks.sheet"));

    letter(&mut world, "j");
    assert_eq!(shown(&world).as_deref(), Some("Release day"));
    assert!(checked(&world, "asks.q.q1.choice.1"));
    assert!(disabled(&world, "asks.q.q1.choice.1"));

    letter(&mut world, "r");
    assert!(has(&world, "asks.empty"));
    let empty = empty_says(&world);
    assert!(empty.contains(&"All done.".to_owned()));
    assert!(empty.contains(&"r shows the one you closed in the last day".to_owned()));
}

#[test]
fn an_ask_answered_elsewhere_while_shown_gives_way_to_the_next_open_ask_then_to_all_done() {
    let mut world = start(
        vec![release_day(), cache_store()],
        vec![web_waiting(), api_working()],
    );
    open_sheet(&mut world);
    letter(&mut world, "r");
    assert_eq!(shown(&world).as_deref(), Some("Release day"));

    update_asks(
        &mut world,
        vec![
            replied(release_day(), vec![picked("q1", &["Linux"])], None),
            cache_store(),
        ],
    );
    assert_eq!(shown(&world).as_deref(), Some("Cache store"));

    update_asks(
        &mut world,
        vec![
            replied(release_day(), vec![picked("q1", &["Linux"])], None),
            replied(cache_store(), vec![picked("q1", &["Postgres"])], None),
        ],
    );
    assert_eq!(shown(&world), None);
    assert!(empty_says(&world).contains(&"All done.".to_owned()));
}

#[test]
fn the_sheet_takes_the_keyboard_with_no_open_asks_so_r_shows_the_replies_instead_of_reaching_the_agent()
 {
    let answered = replied(cache_store(), vec![picked("q1", &["Postgres"])], None);
    let mut world = start(vec![answered], vec![api_working()]);
    world.open_desktop();
    open_sheet(&mut world);
    assert!(has(&world, "asks.empty"));

    letter(&mut world, "r");

    assert_eq!(shown(&world).as_deref(), Some("Cache store"));
}

#[test]
fn the_asks_follow_the_selected_profile_and_close_when_the_daemon_closes_them() {
    let mut world = start(vec![cache_store()], vec![api_working()]);
    world.open_desktop();
    world.daemon.emit(AsksUpdatedMessage {
        profile_id: ProfileID::new("another-profile"),
        asks: vec![],
        ..AsksUpdatedMessage::new()
    });
    world.settle();
    assert!(has(&world, "sidebar.session.api.ask"));

    update_asks(&mut world, vec![]);

    assert!(!has(&world, "sidebar.session.api.ask"));
    assert!(!has(&world, "tile.p0.ask"));
}

fn run_open_asks(world: &mut World) {
    world.gesture(|app| app.key(chord(Action::UiCommandPalette)));
    world.gesture(|app| app.type_text("open asks"));
    click(world, "palette.row.command:asks");
}

#[test]
fn a_one_choice_questions_other_answer_replaces_its_pick_from_the_first_character() {
    let mut world = start(vec![cache_store()], vec![api_working()]);
    open_sheet(&mut world);
    click(&mut world, "asks.q.q1.choice.0");

    type_into(&mut world, "asks.q.q1.other.field", "S");
    assert!(!checked(&world, "asks.q.q1.choice.0"));
    world.gesture(|app| app.press("backspace"));
    assert!(
        !checked(&world, "asks.q.q1.choice.0"),
        "clearing Other brought the pick back"
    );
    world.gesture(|app| app.type_text("S"));
    send_key(&mut world);

    assert_eq!(
        sent_answers(&world),
        [serde_json::json!({
            "ask_id": "a-cache1",
            "answers": [{"key": "q1", "picked": [], "other": "S"}],
        })]
    );
}

#[test]
fn the_clock_alone_returns_a_woken_askers_ask_to_the_counts_and_moves_the_sheets_ages_on() {
    let api_snoozed = Session {
        turn_snoozed_until: Some(ago(-10)),
        ..api_working()
    };
    let mut world = start(
        vec![cache_store(), release_day()],
        vec![api_snoozed, web_waiting()],
    );
    open_sheet(&mut world);
    assert_eq!(name(&world, "asks.count"), "1 open");
    let release_before = name(&world, "asks.row.a-release");

    world.advance(Duration::from_secs(11 * 60));

    assert_eq!(name(&world, "asks.count"), "2 open");
    assert!(!name(&world, "asks.row.a-cache1").contains("until "));
    assert_ne!(name(&world, "asks.row.a-release"), release_before);
}

#[test]
fn tab_reaches_every_button_of_the_asks_sheet() {
    let mut world = start(vec![cache_store()], vec![api_working()]);
    open_sheet(&mut world);

    assert_eq!(
        super::reach::unreached_by_tab(&mut world),
        Vec::<String>::new()
    );
}

fn seed_links(world: &World) -> Vec<(String, String)> {
    world
        .screen()
        .descendants(Target::key("asks.ask"))
        .into_iter()
        .filter(|n| n.role == "link")
        .map(|n| (n.name.unwrap_or_default(), n.key.unwrap_or_default()))
        .collect()
}

#[test]
fn the_seeds_an_ask_names_by_id_or_slug_open_from_its_words_and_code_and_unknown_ids_stay_text() {
    let mut single_word = super::garden::seed("s-what01", "What it is");
    single_word.step_slug = "what".into();
    single_word.status = "harvested".into();
    let mut mentioning = ask(
        "a-cache1",
        "api",
        "Review s-cache1",
        30,
        vec![
            prose(
                "# Cache plan\n\nBlocked on cache-migration and s-zzzzzz; say what below and run `attn seed show s-cache1`.\n\n\
                 ```\ns-cache1\n```",
            ),
            question(
                "q1",
                "text",
                "Is cache-migration done? Say what changed.",
                &[],
            ),
        ],
    );
    mentioning.base_dir = "/tmp/api".into();
    let mut world = start_with_seeds(
        vec![mentioning],
        vec![api_working()],
        vec![migration(None), single_word],
    );
    open_sheet(&mut world);

    assert_eq!(world.daemon.sent_of("ask_seed_mentions").len(), 0);
    assert!(
        world
            .daemon
            .sent_of("garden_seeds_lookup")
            .iter()
            .any(|r| r["slugs"].to_string().contains("cache-migration")),
        "ask slugs resolve through garden_seeds_lookup"
    );
    let links: Vec<String> = seed_links(&world)
        .into_iter()
        .map(|(name, _)| name)
        .collect();
    assert_eq!(links, ["s-cache1", "cache-migration", "cache-migration"]);
    let words: Vec<String> = world
        .screen()
        .descendants(Target::key("asks.ask"))
        .into_iter()
        .filter_map(|n| n.name)
        .collect();
    assert!(words.iter().any(|w| w.contains("attn seed show s-cache1")));
    assert!(
        !words
            .iter()
            .any(|w| w.contains('[') || w.contains("attn-seed")),
        "code shows as written: {words:?}"
    );

    let in_prose = seed_links(&world)[1].1.clone();
    world.gesture(|app| app.click(Target::key(in_prose)));
    assert!(has(&world, "asks.sheet"));
    assert_eq!(
        name(&world, "asks.panel.seed.head.title"),
        "Cache store migration"
    );
}

const PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAQAAAADCAYAAAC09K7GAAAAEklEQVR4nGP4z8DwHxkzEBQAAGHtF+mRbBMEAAAAAElFTkSuQmCC";

#[test]
fn a_url_that_holds_a_seeds_name_stays_one_link_that_opens_the_whole_url() {
    let url = "https://spotify.com/cache-migration/s-cache1";
    let mut world = start_with_seeds(
        vec![ask(
            "a-url",
            "api",
            "Links",
            30,
            vec![prose(&format!(
                "See {url}, [the notes]({url}) and cache-migration."
            ))],
        )],
        vec![api_working()],
        vec![migration(None)],
    );
    open_sheet(&mut world);

    assert_eq!(
        seed_links(&world),
        [
            (url.to_owned(), url.to_owned()),
            ("the notes".to_owned(), url.to_owned()),
            (
                "cache-migration".to_owned(),
                "attn-seed:s-cache1".to_owned()
            ),
        ]
    );
    world.gesture(|app| app.click(Target::key(url)));
    assert_eq!(world.opened_links(), [url]);
}

#[test]
fn a_prompt_and_its_choices_show_their_inline_markdown_with_links_that_open_and_answer_with_the_label_as_written()
 {
    let device = "https://auth.openai.com/codex/device";
    let guide = "https://example.com/guide";
    let mut sign_in = question(
        "q1",
        "one",
        &format!("Open {device} and enter the code **Z5RI-IDLV2**, then answer here."),
        &[],
    );
    sign_in.question.as_mut().unwrap().choices = vec![
        AskChoice {
            label: "**Signed in**".into(),
            description: Some(format!("see [the guide]({guide})")),
        },
        AskChoice {
            label: "Run `attn retry`".into(),
            description: None,
        },
    ];
    let mut world = start(
        vec![ask(
            "a-sign",
            "api",
            "Sign in to *OpenCode*",
            30,
            vec![sign_in],
        )],
        vec![api_working()],
    );
    assert_eq!(
        drawn_text(&world, "home.ask.a-sign.subject"),
        "Sign in to OpenCode"
    );
    open_sheet(&mut world);

    assert_eq!(name(&world, "asks.subject"), "Sign in to OpenCode");
    assert_eq!(
        name(&world, "asks.q.q1.choice.0"),
        "Signed in",
        "the choice reads without its markup"
    );
    assert_eq!(name(&world, "asks.q.q1.choice.1"), "Run attn retry");
    let links: Vec<(String, String)> = seed_links(&world);
    assert_eq!(
        links,
        [
            (device.to_owned(), device.to_owned()),
            ("the guide".to_owned(), guide.to_owned()),
        ]
    );

    world.gesture(|app| app.click(Target::key(device)));
    world.gesture(|app| app.click(Target::key(guide)));
    assert_eq!(world.opened_links(), [device, guide]);
    assert!(
        !checked(&world, "asks.q.q1.choice.0"),
        "opening a choice's link leaves it unpicked"
    );

    click(&mut world, "asks.q.q1.choice.0");
    click(&mut world, "asks.send");
    assert_eq!(
        sent_answers(&world)[0]["answers"][0]["picked"],
        serde_json::json!(["**Signed in**"])
    );
}

#[test]
fn an_image_in_a_subject_prompt_or_choice_reads_as_its_alt_text_and_only_the_context_shows_a_picture()
 {
    let shot = "![the {name} shot](shots/shot.png)";
    let pictured = |name: &str| shot.replace("{name}", name);
    let mut layout = question(
        "q1",
        "one",
        &format!("Which layout reads easier? {}", pictured("prompt")),
        &[],
    );
    let asked = layout.question.as_mut().unwrap();
    asked.context = Some(format!("Compare: {}", pictured("context")));
    asked.choices = vec![
        AskChoice {
            label: format!("Wide {}", pictured("wide")),
            description: Some(format!("as {} shows", pictured("note"))),
        },
        choice("Narrow"),
    ];
    let mut inline = ask(
        "a-layout",
        "api",
        &format!("Layout {}", pictured("subject")),
        30,
        vec![layout],
    );
    inline.base_dir = "/tmp/api".into();
    let mut world = start(vec![inline], vec![api_working()]);
    world.daemon.on_file_open(|_| {
        use base64::Engine;
        Ok(base64::engine::general_purpose::STANDARD
            .decode(PNG)
            .unwrap())
    });
    assert_eq!(
        drawn_text(&world, "home.ask.a-layout.subject"),
        "Layout the subject shot"
    );
    open_sheet(&mut world);
    world.settle();

    assert_eq!(name(&world, "asks.subject"), "Layout the subject shot");
    let prompt: Vec<String> = world
        .screen()
        .descendants(Target::key("asks.q.q1.prompt"))
        .into_iter()
        .filter_map(|n| n.name.or(n.value))
        .collect();
    assert!(
        prompt
            .iter()
            .any(|t| t == "Which layout reads easier? the prompt shot"),
        "the prompt reads its picture's alt text: {prompt:?}"
    );
    assert_eq!(name(&world, "asks.q.q1.choice.0"), "Wide the wide shot");
    let pictures: Vec<String> = world
        .screen()
        .descendants(Target::key("asks.ask"))
        .into_iter()
        .filter(|n| n.role == "image")
        .filter_map(|n| n.name)
        .collect();
    assert_eq!(
        pictures,
        ["the context shot"],
        "only the context draws its picture"
    );

    scroll_to(&mut world, "asks.q.q1.choice.0");
    click(&mut world, "asks.q.q1.choice.0");
    assert!(checked(&world, "asks.q.q1.choice.0"));
    assert!(
        sent_answers(&world).is_empty(),
        "a click on the choice picks it and sends nothing"
    );
}

/// A `width` x `height` clip of `colors.len()` frames of 100 ms each, base64.
pub(super) fn clip(colors: &[[u8; 3]], width: u16, height: u16) -> Vec<u8> {
    let mut bytes = Vec::new();
    {
        let palette: Vec<u8> = colors.iter().flatten().copied().collect();
        let mut encoder = gif::Encoder::new(&mut bytes, width, height, &palette).unwrap();
        for index in 0..colors.len() {
            let frame = gif::Frame {
                width,
                height,
                delay: 10,
                buffer: vec![index as u8; usize::from(width) * usize::from(height)].into(),
                ..gif::Frame::default()
            };
            encoder.write_frame(&frame).unwrap();
        }
    }
    bytes
}

/// What the gallery says, its zoom level left out.
fn gallery_says(world: &World) -> Vec<String> {
    [
        "gallery.caption.0",
        "gallery.frame.0",
        "gallery.caption.1",
        "gallery.frame.1",
        "gallery.status",
    ]
    .into_iter()
    .filter(|key| has(world, key))
    .map(|key| {
        (name(world, key).split(" · "))
            .filter(|part| !part.ends_with('%'))
            .collect::<Vec<_>>()
            .join(" · ")
    })
    .collect()
}

fn zoom_level(world: &World) -> u32 {
    (name(world, "gallery.status").split(" · "))
        .find_map(|part| part.strip_suffix('%')?.parse().ok())
        .unwrap()
}

#[test]
fn a_press_on_an_asks_picture_opens_all_its_pictures_to_step_pair_pause_slow_and_step_frame_by_frame()
 {
    let shots = ask(
        "a-clips",
        "api",
        "Did the edge move?",
        30,
        vec![prose(
            "![before](before.gif)\n\n![after](after.gif)\n\n![every frame](frames.gif)\n\n![broken](broken.png)",
        )],
    );
    let mut world = start(vec![shots], vec![api_working()]);
    let (before, after) = (
        clip(&[[200, 0, 0], [0, 200, 0], [0, 0, 200]], 1600, 900),
        clip(&[[9, 9, 9], [99, 99, 99], [199, 199, 199]], 1600, 900),
    );
    let frames = clip(&[[90, 90, 0]], 400, 1600);
    world.daemon.on_file_open(move |at| {
        let path = at["ask_picture"]["path"].as_str().unwrap_or_default();
        Ok(match path.rsplit('/').next() {
            Some("before.gif") => before.clone(),
            Some("after.gif") => after.clone(),
            Some("frames.gif") => frames.clone(),
            _ => b"hello".to_vec(),
        })
    });
    open_sheet(&mut world);
    world.settle();
    assert!(
        world.runtime_rests_for(Duration::from_secs(20)),
        "the sheet shows its clips still"
    );

    world.gesture(|app| app.click(Target::role("image").name("before")));
    assert_eq!(
        gallery_says(&world),
        [
            "1 of 4 · before",
            "frame 1 of 3",
            "One picture · paused at 1x"
        ],
        "the gallery opens paused on the first frame"
    );
    world.window_controls_take(74.0, 0.0);
    assert!(
        world.rect("gallery.caption.0")[0] >= 74.0,
        "the caption clears the window's own controls"
    );
    assert!(world.runtime_rests_for(Duration::from_secs(20)));
    letter(&mut world, " ");
    plain(&mut world, Key::Left);
    assert_eq!(name(&world, "gallery.caption.0"), "4 of 4 · broken");
    world.settle_until("a picture that cannot decode to say so", |world| {
        (world.runtime().elements().into_iter())
            .any(|e| e.text.as_deref() == Some("Could not read this picture"))
    });
    plain(&mut world, Key::Right);
    plain(&mut world, Key::Right);
    plain(&mut world, Key::Right);
    assert_eq!(name(&world, "gallery.caption.0"), "3 of 4 · every frame");
    assert!(
        !has(&world, "gallery.frame.0"),
        "a one-frame GIF is a still"
    );
    world.advance(Duration::from_millis(100));
    assert!(
        world.runtime_rests_for(Duration::from_secs(20)),
        "a still shown alone plays nothing"
    );
    plain(&mut world, Key::Left);
    assert_eq!(
        gallery_says(&world),
        [
            "2 of 4 · after",
            "frame 1 of 3",
            "One picture · playing at 1x"
        ]
    );
    world.cover(true);
    world.advance(Duration::from_secs(5));
    assert!(
        world.runtime_rests_for(Duration::from_secs(20)),
        "a covered window plays nothing"
    );
    world.cover(false);
    world.advance(Duration::from_millis(150));
    letter(&mut world, " ");
    assert_eq!(
        gallery_says(&world),
        [
            "2 of 4 · after",
            "frame 2 of 3",
            "One picture · paused at 1x"
        ]
    );
    world.advance(Duration::from_millis(100));
    assert!(
        world.runtime_rests_for(Duration::from_secs(20)),
        "past the frame it was showing, a paused clip wakes nothing"
    );

    letter(&mut world, ".");
    assert_eq!(name(&world, "gallery.frame.0"), "frame 3 of 3");
    letter(&mut world, ".");
    assert_eq!(
        name(&world, "gallery.frame.0"),
        "frame 1 of 3",
        "a step past the end wraps"
    );
    letter(&mut world, ",");
    assert_eq!(name(&world, "gallery.frame.0"), "frame 3 of 3");

    letter(&mut world, "[");
    letter(&mut world, "[");
    world.gesture(|app| {
        app.key(KeyEvent {
            key: Key::Text("[".into()),
            mods: Mods {
                alt: true,
                ..Mods::default()
            },
        })
    });
    letter(&mut world, " ");
    world.advance(Duration::from_millis(900));
    letter(&mut world, " ");
    assert_eq!(
        gallery_says(&world),
        [
            "2 of 4 · after",
            "frame 3 of 3",
            "One picture · paused at 0.1x"
        ],
        "at 0.1x a 100 ms frame shows for a second"
    );
    letter(&mut world, " ");
    world.advance(Duration::from_millis(200));
    letter(&mut world, " ");
    assert_eq!(name(&world, "gallery.frame.0"), "frame 1 of 3");

    plain(&mut world, Key::Left);
    letter(&mut world, "v");
    plain(&mut world, Key::Down);
    let fitted = zoom_level(&world);
    assert_eq!(
        gallery_says(&world),
        [
            "1 of 4 · before",
            "frame 1 of 3",
            "2 of 4 · after",
            "frame 1 of 3",
            "Two together · paused at 0.1x"
        ],
        "two clips on one clock"
    );
    letter(&mut world, ".");
    assert_eq!(
        (
            name(&world, "gallery.frame.0"),
            name(&world, "gallery.frame.1")
        ),
        ("frame 2 of 3".into(), "frame 2 of 3".into())
    );
    letter(&mut world, "+");
    let (left, right) = (
        world.rect("gallery.picture.0"),
        world.rect("gallery.picture.1"),
    );
    assert_eq!(
        (left[2], left[3]),
        (right[2], right[3]),
        "one zoom for both"
    );
    assert!(zoom_level(&world) > fitted, "+ zooms in");
    let pane = world.rect("gallery.pane.0");
    let middle = (
        (pane[0] + pane[2] / 2.0) as f32,
        (pane[1] + pane[3] / 2.0) as f32,
    );
    for (delta, wheel, gesture) in [
        (0.2, true, "a zooming wheel notch"),
        (-0.3, false, "a pinch"),
    ] {
        let before = zoom_level(&world);
        world.gesture(|app| {
            app.runtime.magnify_event(
                rune::MagnifyEvent::new(delta)
                    .at(middle.0, middle.1)
                    .wheel(wheel),
            )
        });
        assert_eq!(zoom_level(&world) > before, delta > 0.0, "{gesture} zooms");
        assert_ne!(zoom_level(&world), before, "{gesture} zooms");
        let (one, other) = (
            world.rect("gallery.picture.0"),
            world.rect("gallery.picture.1"),
        );
        assert_eq!(
            (one[2], one[3]),
            (other[2], other[3]),
            "{gesture} zooms both"
        );
    }
    let (left, right) = (
        world.rect("gallery.picture.0"),
        world.rect("gallery.picture.1"),
    );
    world.gesture(|app| app.drag(Target::key("gallery.pane.0"), (-40.0, 0.0)));
    let (moved, followed) = (
        world.rect("gallery.picture.0"),
        world.rect("gallery.picture.1"),
    );
    assert!(moved[0] < left[0], "the drag pans: {left:?} to {moved:?}");
    assert_eq!(
        moved[0] - left[0],
        followed[0] - right[0],
        "one pan for both"
    );

    plain(&mut world, Key::Down);
    assert_eq!(name(&world, "gallery.caption.1"), "3 of 4 · every frame");
    for _ in 0..40 {
        world.gesture(|app| app.press("shift+down"));
    }
    let (tall, pane) = (
        world.rect("gallery.picture.1"),
        world.rect("gallery.pane.1"),
    );
    assert!(
        (tall[1] + tall[3] - (pane[1] + pane[3])).abs() < 1.0,
        "a pan reaches the bottom of the taller picture: {tall:?} in {pane:?}"
    );

    plain(&mut world, Key::Escape);
    assert_eq!(zoom_level(&world), fitted, "Escape fits first");
    plain(&mut world, Key::Escape);
    assert!(!has(&world, "gallery"));
    assert!(has(&world, "asks.ask"), "the sheet stays");
    world.advance(Duration::from_secs(1));
    assert!(
        world.runtime_rests_for(Duration::from_secs(20)),
        "a closed gallery wakes nothing"
    );
}

pub(super) fn reads_documents(world: &World) {
    world.daemon.on("tile_document_read", |r| {
        let path = r["path"].as_str().unwrap_or_default();
        let (success, content, error) = match path.rsplit('/').next() {
            Some("plan.md") if r["host"] == "host-1" => (true, Some("# Far plan\n"), None),
            Some("plan.md") => (true, Some("# Home plan\n"), None),
            _ => (false, None, Some(format!("file not found: {path}"))),
        };
        message(TileDocumentReadResultMessage {
            request_id: r["request_id"].as_str().map(str::to_owned),
            success,
            content: content.map(str::to_owned),
            error,
            ..TileDocumentReadResultMessage::new()
        })
    });
}

fn panel_reads(world: &World) -> Vec<String> {
    headings_in(world, "asks.panel.document")
}

fn close_tab(world: &mut World) {
    let chord = if crate::wire::mac() {
        "mod+w"
    } else {
        "mod+shift+w"
    };
    world.gesture(|app| app.press(chord));
}

#[test]
fn file_links_in_an_ask_open_in_tabs_of_its_panel_read_from_the_machine_each_names() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().to_string_lossy().into_owned();
    let report = format!("{folder}/report.pdf");
    std::fs::write(&report, b"%PDF-1.4").unwrap();
    let mut state = one_desktop(vec![Session {
        host: Some("host-1".into()),
        ..api_working()
    }]);
    state.outposts = Some(vec![OutpostInfo {
        id: "host-1".into(),
        name: "far".into(),
        destination: "far".into(),
        ..OutpostInfo::default()
    }]);
    let mut asked = ask(
        "a-far",
        "api",
        "Plan",
        5,
        vec![prose(
            "Read [the far plan](notes/plan.md), [the home plan](plan.md) and [the report](report.pdf).",
        )],
    );
    asked.base_dir = "/far/shop".into();
    asked.host = Some("host-1".into());
    let placed = |text: &str, host: Option<&str>, path: String| AskReference {
        kind: attn_protocol::AskReferenceKind::File,
        text: text.into(),
        host: host.map(str::to_owned),
        path,
        line: 1,
    };
    asked.references = Some(vec![
        placed(
            "notes/plan.md",
            Some("host-1"),
            "/far/shop/notes/plan.md".into(),
        ),
        placed("plan.md", None, format!("{folder}/plan.md")),
        placed("report.pdf", None, report.clone()),
    ]);
    let mut world = start_on(state, vec![asked], &[]);
    reads_documents(&world);
    open_sheet(&mut world);

    world.gesture(|app| app.click(Target::key("notes/plan.md")));
    world.gesture(|app| app.click(Target::key("plan.md")));
    let reads: Vec<_> = (world.daemon.sent_of("tile_document_read").iter())
        .map(|s| (s["path"].clone(), s["host"].clone()))
        .collect();
    assert_eq!(
        reads,
        [
            (
                serde_json::json!("/far/shop/notes/plan.md"),
                serde_json::json!("host-1")
            ),
            (
                serde_json::json!(format!("{folder}/plan.md")),
                serde_json::Value::Null
            ),
        ]
    );
    assert!(has(&world, "asks.sheet"), "Asks stays open");
    assert!(
        world.daemon.sent_of("open_markdown").is_empty(),
        "no tile opens"
    );
    assert!(world.opened_links().is_empty());
    assert_eq!(name(&world, "asks.panel.tab.0"), "plan.md · far");
    assert_eq!(name(&world, "asks.panel.tab.1"), "plan.md");
    assert_eq!(panel_reads(&world), ["Home plan"]);

    world.gesture(|app| app.press("mod+shift+["));
    assert_eq!(panel_reads(&world), ["Far plan"]);
    world.gesture(|app| app.press("mod+shift+]"));
    assert_eq!(panel_reads(&world), ["Home plan"]);
    world.gesture(|app| app.press("mod+shift+]"));
    assert_eq!(panel_reads(&world), ["Far plan"], "the tabs go round");

    close_tab(&mut world);
    assert!(!has(&world, "asks.panel.tab.1"));
    assert_eq!(panel_reads(&world), ["Home plan"]);
    close_tab(&mut world);
    assert!(!has(&world, "asks.panel"), "the last tab closes the panel");
    assert!(has(&world, "asks.sheet"), "closing tabs leaves Asks open");

    world.gesture(|app| app.click(Target::key("report.pdf")));
    assert_eq!(
        world.opened_links(),
        [attn_term::links::file_url(&report)],
        "a file other than markdown keeps the system opener"
    );
}

const NOTES: &str = "https://example.com/notes";
const MIGRATION_LINK: &str = "attn-seed:s-cache1";

fn start_on_links() -> World {
    let mut world = start_with_seeds(
        vec![ask(
            "a-links",
            "api",
            "Links",
            30,
            vec![
                prose(&format!(
                    "Read [the notes]({NOTES}) before cache-migration lands."
                )),
                question("q1", "text", "Ready?", &[]),
            ],
        )],
        vec![api_working()],
        vec![migration(None)],
    );
    open_sheet(&mut world);
    world
}

/// Drags from the first letter of link `link` to past the end of the text `holder`.
fn drag_from_link(world: &mut World, link: &str, holder: &str) {
    let [x, y, _, h] = world.rect(link);
    let [hx, _, hw, _] = world.rect(holder);
    let line = (y + h / 2.0) as f32;
    let (from, to) = ((x as f32 + 1.0, line), ((hx + hw) as f32 + 4.0, line));
    world.gesture(|app| {
        app.drag_from(from, to);
        app.release(to);
    });
    world.settle();
}

#[test]
fn a_drag_that_starts_on_a_link_selects_and_the_copy_key_copies_it_though_the_note_held_the_keyboard()
 {
    for (link, rest) in [
        (NOTES, "the notes before cache-migration lands."),
        (MIGRATION_LINK, "cache-migration lands."),
    ] {
        let mut world = start_on_links();
        add_note(&mut world);
        type_into(&mut world, NOTE, "draft");
        assert_eq!(focused(&world).as_deref(), Some(NOTE));

        drag_from_link(&mut world, link, "asks.part.0");

        assert_eq!(copied(&mut world).as_deref(), Some(rest), "from {link}");
        assert!(world.opened_links().is_empty(), "a drag opens nothing");
        assert_eq!(garden_heading(&world), None, "a drag opens no seed");
    }
}

/// Three questions, one of each kind the number keys and ⇥ treat differently: one choice, any
/// choices and a written answer with a suggestion.
fn release_plan() -> Ask {
    ask(
        "a-plan",
        "api",
        "Release plan",
        28,
        vec![
            prose("The load test found a regression in the cache warmup."),
            question("q1", "one", "Which region first?", &["eu", "us"]),
            question("q2", "any", "Which checks?", &["smoke", "load", "soak"]),
            recommending(question("q3", "text", "Which date?", &[]), "Monday"),
        ],
    )
}

fn active(world: &World) -> Vec<String> {
    ["q1", "q2", "q3"]
        .into_iter()
        .filter(|q| {
            world
                .screen()
                .get(Target::key(format!("asks.q.{q}")))
                .value
                .as_deref()
                == Some("active")
        })
        .map(str::to_owned)
        .collect()
}

pub(super) fn field_text(world: &World, key: &str) -> String {
    world
        .screen()
        .get(Target::key(key))
        .value
        .unwrap_or_default()
}

#[test]
fn number_keys_pick_in_the_active_question_and_tab_moves_it_to_the_written_field() {
    let mut world = start(vec![release_plan()], vec![api_working()]);
    open_sheet(&mut world);
    assert_eq!(active(&world), ["q1"]);
    let room = |world: &mut World| {
        let rows: Vec<_> = (0..2)
            .map(|i| world.rect(&format!("asks.q.q1.choice.{i}")))
            .collect();
        rows.iter()
            .map(|r| [r[0], r[1] - rows[0][1], r[2], r[3]])
            .collect::<Vec<_>>()
    };
    let rows_before = room(&mut world);

    letter(&mut world, "1");
    assert!(checked(&world, "asks.q.q1.choice.0"), "1 picks eu");
    assert_eq!(active(&world), ["q1"], "a pick keeps the question");
    assert_eq!(focused(&world).as_deref(), Some("asks.q.q1.choice.0"));

    plain(&mut world, Key::Tab);
    assert_eq!(focused(&world).as_deref(), Some("asks.q.q1.condition"));
    plain(&mut world, Key::Tab);
    assert_eq!(active(&world), ["q2"]);
    assert_eq!(focused(&world).as_deref(), Some("asks.q.q2.choice.0"));
    assert_eq!(rows_before, room(&mut world), "the keycaps keep their room");

    rest_but_for_ages(&mut world);
    letter(&mut world, "2");
    letter(&mut world, "3");
    assert!(checked(&world, "asks.q.q2.choice.1"), "2 toggles load");
    assert!(checked(&world, "asks.q.q2.choice.2"), "3 toggles soak");
    assert!(!checked(&world, "asks.q.q2.choice.0"));
    assert_eq!(active(&world), ["q2"], "a pick of any keeps the question");

    letter(&mut world, "4");
    assert_eq!(focused(&world).as_deref(), Some("asks.q.q2.other.field"));
    world.gesture(|app| app.type_text("4 nodes"));
    assert_eq!(field_text(&world, "asks.q.q2.other.field"), "4 nodes");

    plain(&mut world, Key::Tab);
    assert_eq!(focused(&world).as_deref(), Some("asks.q.q3.text.field"));
    assert_eq!(active(&world), ["q3"]);
    world.gesture(|app| app.type_text("12 May"));
    assert_eq!(field_text(&world, "asks.q.q3.text.field"), "12 May");

    world.gesture(|app| app.press("shift+tab"));
    assert_eq!(active(&world), ["q2"]);
    assert_eq!(
        focused(&world).as_deref(),
        Some("asks.q.q2.condition"),
        "going back enters a question at its last control"
    );

    send_key(&mut world);
    assert_eq!(
        sent_answers(&world),
        [serde_json::json!({
            "ask_id": "a-plan",
            "answers": [
                {"key": "q1", "picked": ["eu"]},
                {"key": "q2", "picked": ["load", "soak"], "other": "4 nodes"},
                {"key": "q3", "picked": [], "text": "12 May"},
            ],
        })]
    );
}

#[test]
fn picking_an_answer_leaves_the_ask_where_the_person_reads_it() {
    let context = "The cache warms from the primary before it takes traffic.\n\n".repeat(40);
    let mut second = question("q2", "one", "Which cache?", &["Redis", "Valkey"]);
    second.question.as_mut().unwrap().context = Some(context);
    let plan = ask(
        "a-far",
        "api",
        "Far apart",
        28,
        vec![
            question("q1", "one", "Which region?", &["eu", "us"]),
            second,
        ],
    );
    let mut world = start(vec![plan], vec![api_working()]);
    open_sheet(&mut world);
    let before = world.rect("asks.q.q1");

    letter(&mut world, " ");
    assert!(checked(&world, "asks.q.q1.choice.0"), "space picks eu");
    letter(&mut world, "2");
    assert!(checked(&world, "asks.q.q1.choice.1"), "2 picks in q1 again");
    assert_eq!(world.rect("asks.q.q1")[1], before[1], "space scrolls");

    click(&mut world, "asks.q.q1.choice.1");
    assert!(checked(&world, "asks.q.q1.choice.1"));
    assert_eq!(world.rect("asks.q.q1")[1], before[1], "a press scrolls");

    letter(&mut world, "1");
    assert!(checked(&world, "asks.q.q1.choice.0"), "1 picks in q1 again");
    assert_eq!(
        world.rect("asks.q.q1")[1],
        before[1],
        "a number key scrolls"
    );
}

#[test]
fn the_sheet_opened_again_in_a_short_window_shows_the_whole_field_the_keyboard_is_in() {
    let words = AskPart {
        markdown: Some(
            "The nightly export has finished. We can send the report after the follow-up check."
                .into(),
        ),
        ..AskPart::default()
    };
    let announcement = question(
        "q1",
        "text",
        "What should the release announcement say?",
        &[],
    );
    let plan = ask(
        "a-text",
        "api",
        "Release announcement",
        28,
        vec![words, announcement],
    );
    let mut world = start_with(vec![plan], vec![api_working()], &[("uiScale", "1.5")]);
    world.resize((1050.0, 780.0));
    open_sheet(&mut world);
    world.gesture(|app| app.type_text("Response text."));
    world.gesture(|app| app.press("escape"));
    world.resize((800.0, 600.0));
    open_sheet(&mut world);

    let field = focused(&world).expect("a field has the keyboard");
    let [_, top, _, height] = world.rect("asks.ask");
    let [_, box_top, _, box_height] = world.rect(&format!("{field}-resizable"));
    assert!(
        box_top >= top && box_top + box_height <= top + height,
        "{field} {box_top}+{box_height} is outside {top}+{height}"
    );
}

#[test]
fn tab_walks_the_questions_and_the_note_then_the_sheets_controls_and_never_the_list_of_asks() {
    let mut world = start(
        vec![release_plan(), release_day()],
        vec![api_working(), web_waiting()],
    );
    open_sheet(&mut world);
    click(&mut world, "asks.row.a-plan");
    let mut walk = vec![focused(&world).unwrap_or_default()];
    for _ in 0..8 {
        plain(&mut world, Key::Tab);
        walk.push(focused(&world).unwrap_or_default());
    }
    assert_eq!(
        walk,
        [
            "asks.q.q1.choice.0",
            "asks.q.q2.choice.0",
            "asks.q.q3.text.field",
            "asks.q.q3.suggestion",
            "asks.note.add",
            "asks.attach",
            "asks.keys",
            "asks.replied",
            "asks.close",
        ]
    );
    let mut back = Vec::new();
    for _ in 0..10 {
        world.gesture(|d| d.press("shift+tab"));
        back.push(focused(&world).unwrap_or_default());
    }
    assert_eq!(
        back,
        [
            "asks.replied",
            "asks.keys",
            "asks.attach",
            "asks.note.add",
            "asks.q.q3.suggestion",
            "asks.q.q3.text.field",
            "asks.q.q2.choice.0",
            "asks.q.q1.choice.0",
            "asks.snooze",
            "asks.open-agent",
        ]
    );
}

#[test]
fn q_quotes_the_selected_passage_into_the_note_and_puts_the_keyboard_there() {
    let mut world = start(vec![release_plan()], vec![api_working()]);
    world.resize((1000.0, 1000.0));
    open_sheet(&mut world);
    add_note(&mut world);
    type_into(&mut world, NOTE, "Looks fine.");
    drag_from_edge(&mut world, "asks.part.0");

    letter(&mut world, "q");

    assert_eq!(
        field_text(&world, NOTE),
        "Looks fine.\n\n> The load test found a regression in the cache warmup.\n"
    );
    assert_eq!(focused(&world).as_deref(), Some(NOTE));
    world.gesture(|app| app.type_text("Which one?"));
    assert!(field_text(&world, NOTE).ends_with("warmup.\nWhich one?"));
}

#[test]
fn a_note_stays_open_on_its_ask_while_another_asks_note_is_written() {
    let mut world = start(
        vec![cache_store(), release_day()],
        vec![api_working(), web_waiting()],
    );
    world.resize((1000.0, 1000.0));
    open_sheet(&mut world);
    assert_eq!(shown(&world).as_deref(), Some("Release day"));
    drag_across(&mut world, "asks.subject");
    letter(&mut world, "q");
    click(&mut world, "asks.row.a-cache1");
    add_note(&mut world);
    world.gesture(|app| app.type_text("Fine by me."));
    click(&mut world, "asks.row.a-release");
    assert_eq!(shown(&world).as_deref(), Some("Release day"));

    world.gesture(|app| app.press("mod+a"));
    world.gesture(|app| app.press("backspace"));
    world.gesture(|app| app.type_text("Ship next week."));

    assert_eq!(focused(&world).as_deref(), Some(NOTE));
    assert_eq!(field_text(&world, NOTE), "Ship next week.");
}

#[test]
fn the_sheet_key_and_open_asks_open_on_the_agent_on_screens_ask_the_shown_one_when_it_is_that_agents_else_its_oldest()
 {
    let mut world = start(
        vec![cache_store(), rollout(), release_day()],
        vec![api_working(), web_waiting()],
    );
    world.open_desktop();
    open_sheet(&mut world);
    assert_eq!(rows(&world), ["a-release", "a-cache1", "a-rollout"]);
    assert_eq!(shown(&world).as_deref(), Some("Cache store"));

    click(&mut world, "asks.row.a-rollout");
    plain(&mut world, Key::Escape);
    open_sheet(&mut world);
    assert_eq!(shown(&world).as_deref(), Some("Rollout"));

    click(&mut world, "asks.row.a-release");
    plain(&mut world, Key::Escape);
    open_sheet(&mut world);
    assert_eq!(shown(&world).as_deref(), Some("Cache store"));

    click(&mut world, "asks.row.a-release");
    plain(&mut world, Key::Escape);
    run_open_asks(&mut world);
    assert_eq!(shown(&world).as_deref(), Some("Cache store"));
}

#[test]
fn a_condition_added_under_a_pick_is_sent_with_it_and_shown_once_replied() {
    let mut world = start(vec![cache_store()], vec![api_working()]);
    open_sheet(&mut world);

    assert!(!has(&world, "asks.q.q1.condition"));
    click(&mut world, "asks.q.q1.choice.0");
    click(&mut world, "asks.q.q1.condition");
    assert_eq!(
        focused(&world).as_deref(),
        Some("asks.q.q1.condition.field")
    );
    assert_eq!(
        name(&world, "asks.q.q1.condition.field"),
        "Condition on Postgres"
    );
    type_into(
        &mut world,
        "asks.q.q1.condition.field",
        "skip the Windows VM step",
    );
    click(&mut world, "asks.send");

    assert_eq!(
        sent_answers(&world)[0]["answers"],
        serde_json::json!([{"key": "q1", "picked": ["Postgres"], "condition": "skip the Windows VM step"}])
    );

    let answered = AskAnswer {
        condition: Some("skip the Windows VM step".into()),
        ..picked("q1", &["Postgres"])
    };
    update_asks(
        &mut world,
        vec![replied(cache_store(), vec![answered], None)],
    );
    letter(&mut world, "r");
    assert_eq!(
        world
            .screen()
            .get(Target::key("asks.q.q1.condition"))
            .value
            .as_deref(),
        Some("Condition: skip the Windows VM step")
    );
}

#[test]
fn a_number_key_pick_and_a_typed_answer_each_drop_the_condition() {
    let mut world = start(vec![cache_store()], vec![api_working()]);
    open_sheet(&mut world);

    letter(&mut world, "1");
    click(&mut world, "asks.q.q1.condition");
    type_into(&mut world, "asks.q.q1.condition.field", "only after VACUUM");
    click(&mut world, "asks.q.q1.choice.0");
    assert!(
        has(&world, "asks.q.q1.condition.field"),
        "the same pick keeps it"
    );
    letter(&mut world, "2");
    assert!(checked(&world, "asks.q.q1.choice.1"), "2 picks Redis");
    assert!(!has(&world, "asks.q.q1.condition.field"));
    assert!(has(&world, "asks.q.q1.condition"));

    click(&mut world, "asks.q.q1.condition");
    type_into(&mut world, "asks.q.q1.condition.field", "only today");
    type_into(&mut world, "asks.q.q1.other.field", "SQLite");
    click(&mut world, "asks.q.q1.choice.0");
    assert!(!has(&world, "asks.q.q1.condition.field"));
    click(&mut world, "asks.send");
    assert_eq!(
        sent_answers(&world)[0]["answers"],
        serde_json::json!([{"key": "q1", "picked": ["Postgres"]}])
    );
}

#[test]
fn a_multi_choice_condition_stays_while_any_pick_remains_and_goes_with_the_last() {
    let mut world = start(vec![release_day()], vec![api_working()]);
    open_sheet(&mut world);

    click(&mut world, "asks.q.q1.choice.0");
    click(&mut world, "asks.q.q1.choice.1");
    click(&mut world, "asks.q.q1.condition");
    assert_eq!(
        name(&world, "asks.q.q1.condition.field"),
        "Condition on macOS, Linux"
    );
    type_into(&mut world, "asks.q.q1.condition.field", "after the freeze");

    click(&mut world, "asks.q.q1.choice.1");
    assert_eq!(
        name(&world, "asks.q.q1.condition.field"),
        "Condition on macOS"
    );
    click(&mut world, "asks.q.q1.choice.0");
    assert!(!has(&world, "asks.q.q1.condition.field"));

    click(&mut world, "asks.q.q1.choice.1");
    assert!(!has(&world, "asks.q.q1.condition.field"));
    click(&mut world, "asks.send");
    assert_eq!(
        sent_answers(&world)[0]["answers"],
        serde_json::json!([{"key": "q1", "picked": ["Linux"]}])
    );
}

#[test]
fn accept_all_recommended_keeps_a_multi_choice_condition_and_drops_a_one_choice_one_for_a_new_pick()
{
    let mut world = start(vec![rollout()], vec![api_working()]);
    open_sheet(&mut world);

    click(&mut world, "asks.q.q1.choice.1");
    click(&mut world, "asks.q.q1.condition");
    type_into(&mut world, "asks.q.q1.condition.field", "only in the day");
    click(&mut world, "asks.q.q2.choice.0");
    click(&mut world, "asks.q.q2.choice.1");
    scroll_to(&mut world, "asks.q.q2.condition");
    click(&mut world, "asks.q.q2.condition");
    type_into(&mut world, "asks.q.q2.condition.field", "after the freeze");
    click(&mut world, "asks.accept");

    assert!(checked(&world, "asks.q.q2.choice.0"));
    assert!(!checked(&world, "asks.q.q2.choice.1"));
    assert!(has(&world, "asks.q.q2.condition.field"));
    assert!(checked(&world, "asks.q.q1.choice.0"));
    assert!(!has(&world, "asks.q.q1.condition.field"));
    click(&mut world, "asks.send");
    assert_eq!(
        sent_answers(&world)[0]["answers"],
        serde_json::json!([
            {"key": "q1", "picked": ["eu"]},
            {"key": "q2", "picked": ["smoke"], "condition": "after the freeze"},
            {"key": "q3", "picked": [], "text": "Monday"},
        ])
    );
}

#[test]
fn a_follow_up_ask_says_what_it_follows_and_unfolds_to_the_earlier_answer() {
    let mut follow_up = ask(
        "a-follow",
        "web",
        "Postgres version",
        5,
        vec![question("q1", "one", "Which version?", &["16", "17"])],
    );
    follow_up.re = Some(AskThread {
        ask_id: "a-cache1".into(),
        subject: Some("Cache store".into()),
        answer: Some(
            "**1. Which store should keep the cache?**\n\nAnswer: Postgres (the recommended choice)\n\n> Keep it boring.".into(),
        ),
        answered_at: Some(ago(10)),
        ..AskThread::default()
    });
    let mut after_gone = ask(
        "a-after",
        "web",
        "Pool size",
        4,
        vec![question("q1", "one", "How many?", &["10", "20"])],
    );
    after_gone.re = Some(AskThread {
        ask_id: "a-gone".into(),
        ..AskThread::default()
    });
    let mut world = start(vec![follow_up, after_gone], vec![web_waiting()]);
    open_sheet(&mut world);

    assert_eq!(shown(&world).as_deref(), Some("Postgres version"));
    assert_eq!(
        name(&world, "asks.follows"),
        "Follows Cache store · you answered 10m ago"
    );
    assert!(!has(&world, "asks.follows.answer"));
    click(&mut world, "asks.follows");
    let answer: Vec<String> = world
        .screen()
        .descendants(Target::key("asks.follows.answer"))
        .into_iter()
        .filter_map(|n| n.name)
        .collect();
    assert!(
        answer
            .iter()
            .any(|said| said.contains("Answer: Postgres (the recommended choice)")),
        "{answer:?}"
    );
    click(&mut world, "asks.follows");
    assert!(!has(&world, "asks.follows.answer"));

    letter(&mut world, "j");
    assert_eq!(shown(&world).as_deref(), Some("Pool size"));
    assert_eq!(name(&world, "asks.follows"), "Follows a-gone");
    rest_but_for_ages(&mut world);
}

#[test]
fn a_follow_up_ask_names_the_client_that_answered_the_earlier_one() {
    let mut follow_up = ask(
        "a-follow",
        "web",
        "Postgres version",
        5,
        vec![question("q1", "one", "Which version?", &["16", "17"])],
    );
    follow_up.re = Some(AskThread {
        ask_id: "a-cache1".into(),
        subject: Some("Cache store".into()),
        answer: Some("Answer: Postgres".into()),
        answered_at: Some(ago(10)),
        answered_by: Some("Scout".into()),
    });
    let mut world = start(vec![follow_up], vec![web_waiting()]);
    open_sheet(&mut world);

    assert_eq!(
        name(&world, "asks.follows"),
        "Follows Cache store · Scout answered 10m ago"
    );
}

fn long_question(count: usize) -> World {
    let choices: Vec<_> = (1..=count).map(|i| format!("Choice {i}")).collect();
    let labels: Vec<_> = choices.iter().map(String::as_str).collect();
    let plan = ask(
        "a-long",
        "api",
        "Approval",
        28,
        vec![
            question("q1", "any", "Which checks?", &labels),
            question("q2", "one", "Which region?", &["eu", "us"]),
        ],
    );
    start(vec![plan], vec![api_working()])
}

fn down(world: &mut World, times: usize) {
    for _ in 0..times {
        plain(world, Key::Down);
    }
}

#[test]
fn down_reaches_every_choice_of_a_long_question_then_its_condition_and_other_and_space_picks() {
    for full_keyboard_access in [false, true] {
        let mut world = long_question(12);
        world.gesture(|app| app.runtime.set_full_keyboard_access(full_keyboard_access));
        open_sheet(&mut world);
        assert_eq!(focused(&world).as_deref(), Some("asks.q.q1.choice.0"));

        down(&mut world, 11);
        assert_eq!(focused(&world).as_deref(), Some("asks.q.q1.choice.11"));
        assert!(
            !checked(&world, "asks.q.q1.choice.11"),
            "moving picks nothing"
        );
        letter(&mut world, " ");
        assert!(
            checked(&world, "asks.q.q1.choice.11"),
            "space picks choice 12"
        );

        down(&mut world, 1);
        assert_eq!(focused(&world).as_deref(), Some("asks.q.q1.condition"));
        plain(&mut world, Key::Up);
        assert_eq!(focused(&world).as_deref(), Some("asks.q.q1.choice.11"));
        down(&mut world, 1);
        letter(&mut world, " ");
        assert_eq!(
            focused(&world).as_deref(),
            Some("asks.q.q1.condition.field")
        );
        world.gesture(|app| app.type_text("on main"));
        down(&mut world, 1);
        assert_eq!(
            focused(&world).as_deref(),
            Some("asks.q.q1.condition.field"),
            "the field keeps its arrows"
        );

        plain(&mut world, Key::Tab);
        assert_eq!(
            focused(&world).as_deref(),
            Some("asks.q.q1.other.field"),
            "past the condition's field, where ↓ stays, ⇥ reaches Other"
        );
        world.gesture(|app| app.type_text("canary"));
        plain(&mut world, Key::Tab);
        assert_eq!(focused(&world).as_deref(), Some("asks.q.q2.choice.0"));

        send_key(&mut world);
        assert_eq!(
            sent_answers(&world),
            [serde_json::json!({
                "ask_id": "a-long",
                "answers": [
                    {"key": "q1", "picked": ["Choice 12"], "other": "canary", "condition": "on main"},
                ],
            })],
            "case: full keyboard access {full_keyboard_access}"
        );
    }
}

#[test]
fn the_arrows_stay_in_a_written_answer_and_walk_the_note_s_controls() {
    let mut world = start(vec![release_plan()], vec![api_working()]);
    open_sheet(&mut world);
    plain(&mut world, Key::Tab);
    plain(&mut world, Key::Tab);
    assert_eq!(focused(&world).as_deref(), Some("asks.q.q3.text.field"));
    plain(&mut world, Key::Down);
    assert_eq!(focused(&world).as_deref(), Some("asks.q.q3.text.field"));

    plain(&mut world, Key::Tab);
    assert_eq!(focused(&world).as_deref(), Some("asks.q.q3.suggestion"));
    plain(&mut world, Key::Up);
    assert_eq!(focused(&world).as_deref(), Some("asks.q.q3.text.field"));

    plain(&mut world, Key::Tab);
    plain(&mut world, Key::Tab);
    assert_eq!(focused(&world).as_deref(), Some("asks.note.add"));
    world.gesture(|d| d.press("space"));
    assert_eq!(focused(&world).as_deref(), Some(NOTE));
    world.gesture(|app| app.type_text("thanks"));
    plain(&mut world, Key::Down);
    assert_eq!(focused(&world).as_deref(), Some(NOTE));
    plain(&mut world, Key::Tab);
    assert_eq!(focused(&world).as_deref(), Some("asks.attach"));
    plain(&mut world, Key::Up);
    assert_eq!(focused(&world).as_deref(), Some(NOTE));
}

#[test]
fn the_note_waits_behind_add_a_note_which_n_or_a_press_opens_with_the_keyboard_in_it() {
    let mut world = start(vec![release_plan()], vec![api_working()]);
    world.resize((1000.0, 1000.0));
    open_sheet(&mut world);
    assert!(!has(&world, NOTE), "an empty note waits behind Add a note");
    letter(&mut world, "n");
    assert_eq!(focused(&world).as_deref(), Some(NOTE));
    world.gesture(|app| app.type_text("thanks"));
    click(&mut world, "asks.q.q1.choice.0");
    assert_eq!(
        field_text(&world, NOTE),
        "thanks",
        "a written note stays open"
    );

    let mut world = start(vec![release_plan()], vec![api_working()]);
    open_sheet(&mut world);
    add_note(&mut world);
    assert_eq!(focused(&world).as_deref(), Some(NOTE));
}

#[test]
fn a_replied_ask_takes_a_follow_up_sent_with_the_send_chord_and_says_who_it_went_to() {
    let answered = replied(cache_store(), vec![picked("q1", &["Postgres"])], None);
    let mut world = start(vec![answered], vec![api_working()]);
    world.daemon.on("ask_follow_up", |r| {
        message(AskFollowUpResultMessage {
            request_id: r["request_id"].as_str().unwrap().into(),
            ask_id: r["ask_id"].as_str().unwrap().into(),
            success: true,
            holder: Some(attn_protocol::SessionID::new("api")),
            ..AskFollowUpResultMessage::new()
        })
    });
    open_sheet(&mut world);
    letter(&mut world, "r");
    assert!(!has(&world, "asks.follow-up.field"));

    letter(&mut world, "f");
    assert_eq!(focused(&world).as_deref(), Some("asks.follow-up.field"));
    assert!(disabled(&world, "asks.follow-up.send"));
    world.gesture(|app| app.type_text("Redis after all: the cache is hot."));
    send_key(&mut world);

    let sent: Vec<_> = world
        .daemon
        .sent_of("ask_follow_up")
        .into_iter()
        .map(|r| (r["ask_id"].clone(), r["text"].clone()))
        .collect();
    assert_eq!(
        sent,
        [(
            serde_json::json!("a-cache1"),
            serde_json::json!("Redis after all: the cache is hot.")
        )]
    );
    assert!(world.daemon.sent_of("ask_answer").is_empty());
    assert!(!has(&world, "asks.follow-up.field"));
    assert!(has(&world, "asks.follow-up"));
    assert_eq!(name(&world, "notice.text"), "Follow-up sent to api");
}

#[test]
fn text_typed_while_a_follow_up_sends_stays_in_the_field_after_the_daemon_takes_it() {
    let answered = replied(cache_store(), vec![picked("q1", &["Postgres"])], None);
    let mut world = start(vec![answered], vec![api_working()]);
    world.daemon.on("ask_follow_up", |_| ());
    open_sheet(&mut world);
    letter(&mut world, "r");
    letter(&mut world, "f");
    world.gesture(|app| app.type_text("Use Redis."));
    send_key(&mut world);
    let sent = world.daemon.sent_of("ask_follow_up");
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["text"], "Use Redis.");

    world.gesture(|app| app.type_text(" After the backup finishes."));
    world.daemon.reply_to(
        &sent[0],
        message(AskFollowUpResultMessage {
            ask_id: "a-cache1".into(),
            success: true,
            holder: Some(attn_protocol::SessionID::new("api")),
            ..AskFollowUpResultMessage::new()
        }),
    );
    world.settle();

    assert_eq!(
        world
            .screen()
            .find(Target::key("asks.follow-up.field"))
            .and_then(|n| n.value)
            .as_deref(),
        Some("Use Redis. After the backup finishes.")
    );
    assert_eq!(focused(&world).as_deref(), Some("asks.follow-up.field"));
    assert_eq!(name(&world, "notice.text"), "Follow-up sent to api");
    assert_eq!(world.daemon.sent_of("ask_follow_up").len(), 1);
}

fn stranded_cache_store() -> Ask {
    Ask {
        seed_id: Some("s-cache".into()),
        seed_title: Some("Cache migration".into()),
        stranded: Some(true),
        ..ask(
            "a-cache1",
            "api",
            "Cache store",
            30,
            vec![question(
                "q1",
                "one",
                "Which store?",
                &["Postgres", "Redis"],
            )],
        )
    }
}

fn chief_of(profile: &str) -> CrewMember {
    CrewMember {
        id: "chief".into(),
        name: "Chief".into(),
        profile_id: ProfileID::new(profile),
        chief: Some(true),
        ..CrewMember::default()
    }
}

fn start_with_crew(asks: Vec<Ask>, crew: Vec<CrewMember>) -> World {
    let mut state = one_desktop(vec![]);
    state.crew = Some(crew);
    start_on(state, asks, &[])
}

#[test]
fn a_stranded_ask_says_no_agent_will_get_the_answer_and_sends_it_to_the_chief() {
    let mut world = start_with_crew(vec![stranded_cache_store()], vec![chief_of("work")]);
    open_sheet(&mut world);

    assert_eq!(name(&world, "asks.from"), "No agent will get this answer");
    assert!(name(&world, "asks.send").starts_with("Send to Chief"));
    click(&mut world, "asks.q.q1.choice.1");
    send_key(&mut world);

    let sent = sent_answers(&world);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["to_chief"], serde_json::json!(true));
}

#[test]
fn a_stranded_ask_keeps_send_when_the_profile_has_no_chief() {
    for crew in [vec![], vec![chief_of("home")]] {
        let mut world = start_with_crew(vec![stranded_cache_store()], crew);
        open_sheet(&mut world);

        assert_eq!(name(&world, "asks.from"), "No agent will get this answer");
        let send = name(&world, "asks.send");
        assert!(
            send.starts_with("Send ") && !send.contains("Chief"),
            "{send}"
        );
        click(&mut world, "asks.q.q1.choice.1");
        send_key(&mut world);

        let sent = sent_answers(&world);
        assert_eq!(sent.len(), 1);
        assert!(sent[0].get("to_chief").is_none_or(|v| v.is_null()));
    }
}

#[test]
fn a_held_ask_sends_to_its_agent_even_with_a_chief() {
    let held = Ask {
        stranded: None,
        ..stranded_cache_store()
    };
    let mut state = one_desktop(vec![api_working()]);
    state.crew = Some(vec![chief_of("work")]);
    let mut world = start_on(state, vec![held], &[]);
    open_sheet(&mut world);

    assert_ne!(name(&world, "asks.from"), "No agent will get this answer");
    assert!(!name(&world, "asks.send").contains("Chief"));
    click(&mut world, "asks.q.q1.choice.1");
    send_key(&mut world);

    assert!(
        sent_answers(&world)[0]
            .get("to_chief")
            .is_none_or(|v| v.is_null())
    );
}

#[test]
fn a_follow_up_on_a_stranded_replied_ask_goes_to_the_chief() {
    let answered = replied(stranded_cache_store(), vec![picked("q1", &["Redis"])], None);
    let mut world = start_with_crew(vec![answered], vec![chief_of("work")]);
    world.daemon.on("ask_follow_up", |r| {
        message(AskFollowUpResultMessage {
            request_id: r["request_id"].as_str().unwrap().into(),
            ask_id: r["ask_id"].as_str().unwrap().into(),
            success: true,
            ..AskFollowUpResultMessage::new()
        })
    });
    open_sheet(&mut world);
    letter(&mut world, "r");

    assert_eq!(name(&world, "asks.from"), "No agent will get a follow-up");
    letter(&mut world, "f");
    world.gesture(|app| app.type_text("Use Redis."));
    assert!(name(&world, "asks.follow-up.send").starts_with("Send to Chief"));
    send_key(&mut world);

    let sent = world.daemon.sent_of("ask_follow_up");
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["to_chief"], serde_json::json!(true));
    assert_eq!(name(&world, "notice.text"), "Follow-up sent to Chief");
}

#[test]
fn the_rail_groups_asks_by_agent_names_each_groups_count_and_steps_through_the_group() {
    let ops = session("ops", "working");
    let api_second = ask(
        "a-api2",
        "api",
        "Drop legacy index",
        10,
        vec![question("q1", "one", "Drop it now?", &["Yes", "Later"])],
    );
    let ops_ask = ask(
        "a-ops",
        "ops",
        "Deploy window",
        20,
        vec![question("q1", "one", "Deploy today?", &["Yes", "No"])],
    );
    let mut world = start(
        vec![cache_store(), ops_ask, api_second, release_day()],
        vec![api_working(), ops, web_waiting()],
    );
    open_sheet(&mut world);

    assert_eq!(rows(&world), ["a-release", "a-cache1", "a-api2", "a-ops"]);
    assert_eq!(name(&world, "asks.group.session.web"), "web");
    assert_eq!(name(&world, "asks.group.session.api"), "api, 2 asks");
    assert_eq!(name(&world, "asks.group.session.ops"), "ops");

    letter(&mut world, "j");
    assert_eq!(name(&world, "asks.subject"), "Cache store");
    letter(&mut world, "j");
    assert_eq!(name(&world, "asks.subject"), "Drop legacy index");
    letter(&mut world, "k");
    assert_eq!(name(&world, "asks.subject"), "Cache store");

    world.daemon.on("ask_answer", |request| {
        message(AskAnswerResultMessage {
            request_id: request["request_id"].as_str().unwrap().into(),
            ask_id: request["ask_id"].as_str().unwrap().into(),
            success: true,
            ..AskAnswerResultMessage::new()
        })
    });
    letter(&mut world, "1");
    send_key(&mut world);
    assert_eq!(
        name(&world, "asks.subject"),
        "Drop legacy index",
        "answering one ask of a multi-ask agent advances to its next ask"
    );
}

#[test]
fn the_rail_groups_by_current_holder_across_handover_crew_waiting_and_stranded_asks() {
    let chief = Session {
        chief_of_staff: Some(true),
        crew_member: Some("chief".into()),
        label: "Chief".into(),
        ..session("s-chief", "working")
    };
    let successor = Session {
        label: "successor".into(),
        ..session("s-b", "working")
    };
    let opal = Session {
        crew_member: Some("opal".into()),
        ..session("s-opal", "working")
    };

    let handed_over = migration(Some("s-b"));
    let mut second_seed = super::garden::seed("s-two", "Second work");
    second_seed.tender = Some(PartyView {
        name: "successor".into(),
        r#ref: attn_protocol::PartyRef::new("session:s-b"),
        session_id: Some(attn_protocol::SessionID::new("s-b")),
    });
    let mut keel_seed = super::garden::seed("s-keel", "Keel task");
    keel_seed.tender = Some(PartyView {
        name: "Keel".into(),
        r#ref: attn_protocol::PartyRef::new("member:keel"),
        session_id: None,
    });
    let mut opal_seed = super::garden::seed("s-opaltask", "Opal task");
    opal_seed.tender = Some(PartyView {
        name: "Opal".into(),
        r#ref: attn_protocol::PartyRef::new("member:opal"),
        session_id: None,
    });
    let mut waiting_seed = super::garden::seed("s-wait", "Waiting work");
    waiting_seed.wait = Some(SeedWaitView {
        tender: Some(WaitTender {
            session_id: attn_protocol::SessionID::new("s-dormant"),
            label: "dormant".into(),
            agent: "claude".into(),
            ..WaitTender::default()
        }),
        ..SeedWaitView::default()
    });
    let orphan_seed = super::garden::seed("s-orphan", "Orphan seed");

    let mut ask_handed = ask("a-hand", "s-a", "Handed over ask", 40, vec![prose("One")]);
    ask_handed.seed_id = Some("s-cache1".into());
    ask_handed.seed_title = Some("Cache store migration".into());

    let mut ask_second = ask("a-two", "s-b", "Second seed ask", 35, vec![prose("Two")]);
    ask_second.seed_id = Some("s-two".into());
    ask_second.seed_title = Some("Second work".into());

    let mut ask_keel_direct = ask(
        "a-keel1",
        "s-old-keel",
        "Direct keel ask",
        30,
        vec![prose("A")],
    );
    ask_keel_direct.crew_member = Some("keel".into());
    let mut ask_keel_seed = ask(
        "a-keel2",
        "s-old-keel",
        "Seed keel ask",
        25,
        vec![prose("B")],
    );
    ask_keel_seed.seed_id = Some("s-keel".into());
    ask_keel_seed.seed_title = Some("Keel task".into());

    let mut ask_wait1 = ask("a-wait1", "s-dormant", "Waiting one", 20, vec![prose("W1")]);
    ask_wait1.seed_id = Some("s-wait".into());
    let mut ask_wait2 = ask("a-wait2", "s-dormant", "Waiting two", 18, vec![prose("W2")]);
    ask_wait2.seed_id = Some("s-wait".into());

    let mut ask_chief = ask("a-chief", "s-chief", "Chief question", 15, vec![prose("C")]);
    ask_chief.crew_member = Some("chief".into());

    let mut ask_opal = ask("a-opal", "s-old-opal", "Opal ask", 14, vec![prose("P")]);
    ask_opal.seed_id = Some("s-opaltask".into());

    let orphans_question = question("q1", "text", "Which queue?", &[]);
    let mut ask_orphan1 = ask(
        "a-orp1",
        "s-gone1",
        "Orphan one",
        12,
        vec![orphans_question],
    );
    ask_orphan1.seed_id = Some("s-orphan".into());
    ask_orphan1.seed_title = Some("Orphan seed".into());
    ask_orphan1.stranded = Some(true);

    let mut ask_orphan2 = ask("a-orp2", "s-gone2", "Orphan two", 10, vec![prose("O2")]);
    ask_orphan2.seed_id = Some("s-orphan".into());
    ask_orphan2.seed_title = Some("Orphan seed".into());
    ask_orphan2.stranded = Some(true);

    let mut ask_dead = ask("a-dead", "s-dead", "Dead session ask", 5, vec![prose("D")]);
    ask_dead.stranded = Some(true);

    let mut ask_told = ask("a-told", "s-b", "Told before harvest", 3, vec![prose("T")]);
    ask_told.seed_id = Some("s-orphan".into());
    ask_told.seed_title = Some("Orphan seed".into());

    let mut state = one_desktop(vec![chief, successor, opal]);
    state.seeds = Some(vec![
        handed_over,
        second_seed,
        keel_seed,
        opal_seed,
        waiting_seed,
        orphan_seed,
    ]);
    state.crew = Some(vec![chief_of("work")]);
    let mut world = start_on(
        state,
        vec![
            ask_handed,
            ask_keel_direct,
            ask_second,
            ask_wait1,
            ask_keel_seed,
            ask_chief,
            ask_opal,
            ask_orphan1,
            ask_dead,
            ask_wait2,
            ask_orphan2,
            ask_told,
        ],
        &[],
    );
    open_sheet(&mut world);

    assert_eq!(
        rows(&world),
        [
            "a-hand", "a-two", "a-told", "a-keel1", "a-keel2", "a-wait1", "a-wait2", "a-chief",
            "a-opal", "a-orp1", "a-orp2", "a-dead",
        ]
    );
    assert_eq!(
        name(&world, "asks.group.session.s-b"),
        "successor, 3 asks",
        "an ask without questions about a seed nobody tends stays with its open asker"
    );
    assert!(!has(&world, "asks.group.session.s-a"));
    assert_eq!(
        name(&world, "asks.group.crew.keel"),
        "Keel (between sessions), 2 asks"
    );
    assert_eq!(
        name(&world, "asks.group.waiting.s-dormant"),
        "dormant · waiting, 2 asks"
    );
    assert_eq!(
        name(&world, "asks.group.session.s-chief"),
        "Chief",
        "stranded asks stay out of the Chief's own group"
    );
    assert_eq!(
        name(&world, "asks.group.session.s-opal"),
        "Opal",
        "a crew member's seed belongs to the session the member runs in now"
    );
    assert_eq!(
        name(&world, "asks.group.seed.s-orphan"),
        "Orphan seed · no agent, 2 asks"
    );
    assert_eq!(name(&world, "asks.group.closed.s-dead"), "Closed agent");

    click(&mut world, "asks.row.a-orp1");
    assert!(
        name(&world, "asks.send").starts_with("Send to Chief"),
        "stranded ask routes to Chief while staying in its own seed group"
    );
    click(&mut world, "asks.row.a-keel2");
    assert_eq!(name(&world, "asks.from"), "Keel (between sessions)");
}

fn when_cond(key: &str, op: &str, value: &str) -> AskWhen {
    AskWhen {
        key: key.into(),
        op: attn_protocol::AskWhenOp::from_wire(op),
        value: value.into(),
    }
}

fn number_question(
    key: &str,
    prompt: &str,
    integer: bool,
    min: Option<f64>,
    max: Option<f64>,
    recommended: Option<&str>,
    when: Vec<AskWhen>,
) -> AskPart {
    AskPart {
        question: Some(AskQuestion {
            key: key.into(),
            kind: attn_protocol::AskQuestionKind::Number,
            prompt: prompt.into(),
            choices: Vec::new(),
            recommended: recommended.map(str::to_owned),
            when: (!when.is_empty()).then_some(when),
            number: Some(AskNumberSpec {
                integer: integer.then_some(true),
                min,
                max,
            }),
            ..AskQuestion::default()
        }),
        ..AskPart::default()
    }
}

fn conditional_rollout() -> Ask {
    let mut env = recommending(
        question("env", "one", "Which environment?", &["Staging", "Prod"]),
        "Prod",
    );
    env.question.as_mut().unwrap().when = Some(vec![when_cond("mode", "eq", "Custom")]);
    ask(
        "a-cond",
        "api",
        "Conditional rollout",
        10,
        vec![
            recommending(
                question("mode", "one", "Which mode?", &["Simple", "Custom"]),
                "Custom",
            ),
            env,
            number_question(
                "workers",
                "How many workers?",
                true,
                Some(1.0),
                Some(16.0),
                Some("8"),
                vec![when_cond("env", "neq", "Staging")],
            ),
            question("notes", "text", "Any notes?", &[]),
        ],
    )
}

fn scroll_up_to(world: &mut World, key: &str) {
    let [x, y, w, h] = world.rect("asks.ask");
    for _ in 0..20 {
        let [_, top, _, _] = world.rect(key);
        if top >= y {
            return;
        }
        let at = ((x + w / 2.0) as f32, (y + h / 2.0) as f32);
        world.gesture(|app| {
            app.runtime
                .wheel_event(rune::WheelEvent::new(0.0, 60.0).at(at.0, at.1))
        });
    }
    panic!("{key} stays above the ask's view");
}

fn prompt_number(world: &World, key: &str) -> String {
    world
        .screen()
        .descendants(Target::key(format!("asks.q.{key}.prompt")))
        .into_iter()
        .filter_map(|n| n.name)
        .next()
        .unwrap_or_default()
}

#[test]
fn conditional_questions_reveal_in_order_preserve_drafts_omit_hidden_on_send_and_reply_and_roundtrip_copy()
 {
    let mut world = start_with(
        vec![conditional_rollout()],
        vec![api_working()],
        &[("asks_button_motion", "off")],
    );
    open_sheet(&mut world);

    assert!(has(&world, "asks.q.mode"));
    assert!(!has(&world, "asks.q.env"));
    assert!(!has(&world, "asks.q.workers"));
    assert!(has(&world, "asks.q.notes"));
    assert_eq!(prompt_number(&world, "notes"), "2");

    click(&mut world, "asks.q.mode.choice.1");
    assert!(has(&world, "asks.q.env"));
    assert!(!has(&world, "asks.q.workers"));
    assert_eq!(prompt_number(&world, "env"), "2");
    assert_eq!(prompt_number(&world, "notes"), "3");

    click(&mut world, "asks.q.env.choice.1");
    assert!(has(&world, "asks.q.workers"));
    assert_eq!(prompt_number(&world, "workers"), "3");
    assert_eq!(prompt_number(&world, "notes"), "4");
    assert_eq!(name(&world, "asks.q.workers.hint"), "Whole number · 1–16");

    type_into(&mut world, "asks.q.workers.number.field", "3.");
    assert_eq!(name(&world, "asks.q.workers.error"), "Enter a whole number");
    assert!(disabled(&world, "asks.send"));

    scroll_up_to(&mut world, "asks.q.mode.choice.0");
    click(&mut world, "asks.q.mode.choice.0");
    assert!(!has(&world, "asks.q.env"));
    assert!(!has(&world, "asks.q.workers"));
    assert_eq!(prompt_number(&world, "notes"), "2");
    assert!(!disabled(&world, "asks.send"));

    click(&mut world, "asks.q.mode.choice.1");
    assert!(has(&world, "asks.q.workers"));
    assert!(checked(&world, "asks.q.env.choice.1"));
    assert_eq!(name(&world, "asks.q.workers.error"), "Enter a whole number");
    assert!(disabled(&world, "asks.send"));

    scroll_up_to(&mut world, "asks.subject");
    click(&mut world, "asks.subject");
    rest_but_for_ages(&mut world);
    assert!(world.runtime_rests_for(Duration::from_secs(20)));

    world.clipboard.set_text("");
    letter(&mut world, "c");
    let copied = world
        .clipboard
        .text()
        .map(|t| t.to_string())
        .unwrap_or_default();
    for want in [
        ":::question mode",
        ":::question env",
        "When: mode = Custom",
        ":::question-int workers",
        "When: env != Staging",
        "Min: 1",
        "Max: 16",
        "Recommended: 8",
    ] {
        assert!(
            copied.contains(want),
            "copied markdown missing {want:?}:\n{copied}"
        );
    }

    click(&mut world, "asks.q.mode.choice.0");
    send_key(&mut world);
    let sent = sent_answers(&world).pop().expect("ask_answer sent");
    assert_eq!(
        sent["answers"],
        serde_json::json!([{"key": "mode", "picked": ["Simple"]}])
    );

    update_asks(
        &mut world,
        vec![replied(
            conditional_rollout(),
            vec![picked("mode", &["Simple"])],
            None,
        )],
    );
    letter(&mut world, "r");
    assert!(has(&world, "asks.q.mode"));
    assert!(!has(&world, "asks.q.env"));
    assert!(!has(&world, "asks.q.workers"));
    assert!(has(&world, "asks.q.notes"));
    assert_eq!(prompt_number(&world, "notes"), "2");
    world.advance(Duration::from_secs(10));
    assert!(!has(&world, "asks.error"));
    rest_but_for_ages(&mut world);
    assert!(world.runtime_rests_for(Duration::from_secs(15)));
}

#[test]
fn accept_all_recommended_cascades_in_document_order_and_numeric_bounds_validate_inline() {
    let mut world = start_with(
        vec![conditional_rollout()],
        vec![api_working()],
        &[("asks_button_motion", "off")],
    );
    open_sheet(&mut world);

    assert!(has(&world, "asks.accept"));
    click(&mut world, "asks.accept");
    assert!(checked(&world, "asks.q.mode.choice.1"));
    assert!(checked(&world, "asks.q.env.choice.1"));
    assert!(has(&world, "asks.q.workers"));
    assert!(!has(&world, "asks.q.workers.error"));
    assert!(!disabled(&world, "asks.send"));

    send_key(&mut world);
    let sent = sent_answers(&world).pop().expect("ask_answer sent");
    assert_eq!(
        sent["answers"],
        serde_json::json!([
            {"key": "mode", "picked": ["Custom"]},
            {"key": "env", "picked": ["Prod"]},
            {"key": "workers", "picked": [], "text": "8"}
        ])
    );
    world.advance(Duration::from_secs(10));
    assert!(!has(&world, "asks.error"));
    rest_but_for_ages(&mut world);
    assert!(world.runtime_rests_for(Duration::from_secs(15)));
}

#[test]
fn other_satisfies_neq_and_numeric_out_of_range_blocks_send_until_fixed() {
    let mut world = start_with(
        vec![ask(
            "a-other-num",
            "api",
            "Other and number",
            5,
            vec![
                question("mode", "one", "Which mode?", &["Simple", "Custom"]),
                number_question(
                    "ratio",
                    "Drift ratio?",
                    false,
                    Some(-2.5),
                    Some(2.5),
                    Some("0.5"),
                    vec![when_cond("mode", "neq", "Simple")],
                ),
            ],
        )],
        vec![api_working()],
        &[("asks_button_motion", "off")],
    );
    open_sheet(&mut world);

    assert!(!has(&world, "asks.q.ratio"));
    type_into(&mut world, "asks.q.mode.other.field", "Manual");
    assert!(has(&world, "asks.q.ratio"));
    assert_eq!(name(&world, "asks.q.ratio.hint"), "-2.5–2.5");

    type_into(&mut world, "asks.q.ratio.number.field", "9.5");
    assert_eq!(
        name(&world, "asks.q.ratio.error"),
        "Must be between -2.5 and 2.5"
    );
    assert!(disabled(&world, "asks.send"));

    click(&mut world, "asks.q.ratio.number.field");
    world.gesture(|app| app.press("mod+a"));
    plain(&mut world, Key::Backspace);
    assert!(!has(&world, "asks.q.ratio.error"));
    click(&mut world, "asks.q.ratio.suggestion");
    assert!(!disabled(&world, "asks.send"));
    send_key(&mut world);
    let sent = sent_answers(&world).pop().expect("ask_answer sent");
    assert_eq!(
        sent["answers"],
        serde_json::json!([
            {"key": "mode", "picked": [], "other": "Manual"},
            {"key": "ratio", "picked": [], "text": "0.5"}
        ])
    );
    world.advance(Duration::from_secs(10));
    assert!(!has(&world, "asks.error"));
    rest_but_for_ages(&mut world);
    assert!(world.runtime_rests_for(Duration::from_secs(15)));
}

#[test]
fn an_ask_is_where_it_was_left_when_its_reader_comes_back_to_it() {
    let long = |id: &str, minutes: i64| {
        let body: String = (0..80)
            .map(|n| format!("Paragraph {n} of a long ask.\n\n"))
            .collect();
        ask(id, "api", id, minutes, vec![prose(&body)])
    };
    let asks = vec![long("a-one", 30), long("a-two", 20)];
    let mut world = start(asks, vec![api_working()]);
    open_sheet(&mut world);
    let at = |world: &World| world.screen().scrolled(Target::key("asks.ask"));
    let first = shown(&world).expect("an ask");
    world.gesture(|d| {
        d.update(|_, tx| {
            tx.instant();
            tx.scroll_to_y("asks.ask", 900.0);
        })
    });
    world.advance(Duration::from_secs(2));
    assert_eq!(at(&world), Some(900.0));

    let other = if first == "a-one" { "a-two" } else { "a-one" };
    for ask in [other, first.as_str()] {
        world.gesture(|d| d.click(Target::key(format!("asks.row.{ask}"))));
        world.settle();
        assert_eq!(shown(&world).as_deref(), Some(ask));
    }
    assert_eq!(at(&world), Some(900.0), "after another ask");
    open_sheet(&mut world);
    assert_eq!(at(&world), None);
    open_sheet(&mut world);
    assert_eq!(at(&world), Some(900.0), "after the sheet closed");
}
