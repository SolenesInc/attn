#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]

use std::path::Path;
use std::time::Duration;

use attn_protocol::{
    AgentMsgResult, AgentMsgStatus, ChatStatus, DelegateAssignment, DelegateAssignmentKind,
    DelegateCheckout, DelegateCheckoutKind, DelegateMessage, ResolveSessionsMessage,
    ResolveSessionsResultMessage, SessionID, SessionKind, SessionReopen, SessionShowMessage,
    SessionShowResultMessage, SessionState,
};
use attn_testworld::{App, CLAUDE, CODEX, Client, Phone, World, git, git_repository};
use serde_json::{Value, json};

use crate::bot_branches::{a_bot_and_its_routine, a_bot_and_its_routine_on};
use crate::bot_worker_rules::{closes, reopens};

const DAY: Duration = Duration::from_hours(24);
const LOG_IS_GONE: &str = "log goes when the chat closes";
const HARNESS_WHOSE_IDLE_AGENT_RUNS_ON: &str = CODEX;
const TASK: &str = "Migrate the first table";

fn says(app: &App, chat: &str, words: &str) -> String {
    app.say_to_chat(chat, words);
    format!("you said: {words}")
}

fn shows(text: &str) -> impl Fn(&Value) -> bool {
    move |row| {
        let shown = row["text"].as_str().unwrap_or_default();
        row["_tag"] == "assistant" && shown.ends_with(text)
    }
}

fn a_watch_ends_at_the_close_and_another_follows_the_resumed_chat(
    app: &App,
    phone: &Phone,
    chat: &str,
) {
    let mut before = phone.watch_chat(chat, "before");
    let first = says(app, chat, "sweep the floor");
    before.await_row(shows(&first));
    app.await_session(chat, |s| s.state == SessionState::Idle);

    closes(app, chat);
    let ended = phone.courier_ended("before");
    assert!(ended["outpost"].is_null(), "{ended}");
    assert!(!ended["reason"].as_str().unwrap().is_empty(), "{ended}");

    reopens(app, chat);
    let mut after = phone.watch_chat(chat, "after");
    after.await_row(shows(&first));
    let second = says(app, chat, "and the tables");
    after.await_row(shows(&second));
}

#[test]
fn a_watch_of_an_attnx_chat_ends_when_it_closes_and_another_follows_it_after_resume() {
    let mut w = World::with_cloud_and_attnx_providers();
    let app = w.app();
    let chat = w.attnx_chat(&app);
    let phone = w.phone(&app);
    a_watch_ends_at_the_close_and_another_follows_the_resumed_chat(&app, &phone, &chat);
}

#[test]
fn a_watch_of_a_bots_worker_ends_when_it_closes_and_another_follows_it_after_resume() {
    let mut w = World::with_cloud(&[CLAUDE, CODEX]);
    let (app, cli) = (w.app(), w.client());
    let [bot, _] = a_bot_and_its_routine(&w, &app, &cli);
    let worker = cli.delegate(&bot, CODEX, "chat", &w.path("shop"), "Migrate the table");
    let worker = worker.session_id.to_string();
    app.await_session(&worker, |s| s.state == SessionState::Idle);
    let phone = w.phone(&app);
    a_watch_ends_at_the_close_and_another_follows_the_resumed_chat(&app, &phone, &worker);
}

struct WorkerInACheckout<'a> {
    w: &'a World,
    app: &'a App,
    cli: &'a Client,
    repo: &'a Path,
    bot: &'a str,
    session: String,
    seed: String,
}

impl WorkerInACheckout<'_> {
    fn gets_from_its_bot(&self, target: &str, words: &str) -> AgentMsgResult {
        let message = json!({"target": target, "text": words});
        self.cli.run_as(self.bot, "agent msg", message)
    }

    fn assert_kept(&self, kept: bool, when: &str) {
        let shown: Value = self.cli.run("session show", json!({"id": self.session}));
        let verdict: SessionReopen = serde_json::from_value(shown["reopen"].clone()).unwrap();
        assert_eq!(verdict.reopenable, kept, "{when}: {verdict:?}");
        if !kept {
            let why = verdict.reason.unwrap_or_default();
            assert!(why.contains(LOG_IS_GONE), "{when}: {why}");
        }
        let of_chat = format!("refs/attn/chats/{}/", self.session);
        let refs = git(
            self.repo,
            &["for-each-ref", "--format=%(refname)", &of_chat],
        );
        assert_eq!(!refs.is_empty(), kept, "{when} its refs are {refs:?}");
        let folder = self.w.data().join("chats").join(&self.session);
        assert_eq!(folder.exists(), kept, "{when}: {}", folder.display());
        self.assert_app_shows_kept(kept, when);
    }

    fn assert_app_shows_kept(&self, kept: bool, when: &str) {
        let resolve = ResolveSessionsMessage {
            request_id: Some(format!("resolve {when}")),
            refs: vec![self.session.clone()],
            ..ResolveSessionsMessage::new()
        };
        let resolved = self.app.request(
            &resolve,
            "resolve_sessions_result",
            |found: &ResolveSessionsResultMessage| {
                Some(&found.request_id) == resolve.request_id.as_ref()
            },
        );
        let seeds: Vec<_> = (resolved.found.iter())
            .map(|found| found.closed.worker_seed.as_deref())
            .collect();
        assert_eq!(seeds, [Some(&*self.seed)], "{when}");

        let show = SessionShowMessage {
            request_id: Some(format!("show {when}")),
            session_id: SessionID::new(&self.session),
            ..SessionShowMessage::new()
        };
        let shown = self.app.request(
            &show,
            "session_show_result",
            |shown: &SessionShowResultMessage| Some(&shown.request_id) == show.request_id.as_ref(),
        );
        let is_gone = shown.reopen.unwrap().conversation_gone.unwrap_or_default();
        assert_eq!(is_gone, !kept, "{when}");
    }
}

fn answers(app: &App, chat: &str, turns: usize) {
    let mut screen = app.watch_chat(chat);
    screen.await_rows(|rows| {
        let answered = rows.iter().filter(|row| row["_tag"] == "assistant");
        answered.count() == turns
    });
    screen.await_state(|state| state.status == ChatStatus::Idle);
}

#[test]
fn a_bots_closed_worker_keeps_its_log_for_thirty_days_after_its_last_close() {
    let mut w = World::new(&[CLAUDE, CODEX]);
    let (app, cli) = (w.app(), w.client());
    let [bot, _] = a_bot_and_its_routine_on(&w, &app, &cli, HARNESS_WHOSE_IDLE_AGENT_RUNS_ON);
    let repo = git_repository(&w, "shop");
    let delegated = cli.delegate_request(&DelegateMessage {
        source_session_id: Some(SessionID::new(&bot)),
        agent: Some(CLAUDE.into()),
        kind: Some(SessionKind::Chat),
        cwd: repo.to_str().unwrap().into(),
        request_id: "first-table".into(),
        assignment: DelegateAssignment {
            kind: DelegateAssignmentKind::New,
            brief: Some(TASK.into()),
            ..DelegateAssignment::default()
        },
        checkout: Some(DelegateCheckout {
            kind: DelegateCheckoutKind::Reuse,
            branch: "main".into(),
            ..DelegateCheckout::default()
        }),
        ..DelegateMessage::new()
    });
    let worker = WorkerInACheckout {
        w: &w,
        app: &app,
        cli: &cli,
        repo: &repo,
        bot: &bot,
        session: delegated.session_id.to_string(),
        seed: delegated.seed_id,
    };
    let chat = &*worker.session;
    answers(&app, chat, 1);
    let agent_ends = w.pause_every("chat-agent-end-handled");
    closes(&app, chat);
    agent_ends.held().release();

    w.advance(29 * DAY);
    let sent = worker.gets_from_its_bot(chat, "also add an index");
    assert_ne!(sent.status, AgentMsgStatus::Refused, "{sent:?}");
    let turn = w.await_chat_turn("unread items in your attn inbox");
    assert!(turn.remembers.concat().contains(TASK), "{turn:?}");
    answers(&app, chat, 2);
    closes(&app, chat);
    agent_ends.held().release();

    w.advance(29 * DAY);
    worker.assert_kept(true, "29 days after the second close");
    w.advance(DAY + Duration::from_hours(1));
    worker.assert_kept(false, "30 days after the second close");

    for target in [chat, &worker.seed] {
        let sent = worker.gets_from_its_bot(target, "one more index");
        assert_eq!(sent.status, AgentMsgStatus::Refused, "{sent:?}");
        assert!(sent.detail.contains(LOG_IS_GONE), "{sent:?}");
    }
}
