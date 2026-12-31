#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]

use std::fs;

use attn_protocol::{
    AutomationDefinitionSummary, AutomationRunSummary, Bot, ChatModelMessage, ChatResultMessage,
    CrewApplyResult, CrewHandoffResult, CrewStartResult, DelegateResult, DocumentRefineMessage,
    DocumentRefineResultMessage, LaunchChoices, RetryLaunchMessage, RetryLaunchResultMessage,
    Routine, SessionReopenMessage, SessionReopenResultMessage,
};
use attn_testworld::{
    App, CLAUDE, CODEX, Client, OPENCODE, Run, World, queried_session, register_sessions,
};
use serde_json::{Value, json};

const DEFAULT: &str = "claude-opus-fake";
const CODEX_DEFAULT: &str = "gpt-6.1-terra";
const OTHER: &str = "claude-sonnet-fake";

struct Start<'a> {
    w: &'a World,
    app: &'a App,
    cli: &'a Client,
}

enum Shown {
    Terminal(String),
    Chat(String),
}

impl Start<'_> {
    fn terminal(&self) -> String {
        self.w.spawn(self.app, CLAUDE, &self.w.path("shop"), |_| {})
    }

    fn chat(&self, harness: &str) -> String {
        let folder = self.w.path("shop");
        let chat = self.w.spawn(self.app, harness, &folder, |m| {
            m.kind = Some(attn_protocol::SessionKind::Chat);
        });
        self.app
            .await_session(&chat, |s| s.state == attn_protocol::SessionState::Idle);
        chat
    }

    fn delegate(&self, chat: bool) -> String {
        let folder = self.w.path("shop");
        let args = json!({"brief": "# Discount field", "cwd": folder, "agent": CLAUDE, "chat": chat, "model": "default"});
        let made: DelegateResult = self.cli.run_as("lead", "delegate", args);
        made.session_id.into_inner()
    }

    fn crew(&self) -> String {
        let args = json!({"name": "Trellis", "agent": CLAUDE});
        let _: Value = self.cli.run("crew create", args);
        let args = json!({"member": "trellis"});
        self.cli
            .run::<CrewStartResult>("crew start", args)
            .session_id
            .into_inner()
    }

    fn chief(&self) -> String {
        let args = json!({"member": "chief", "agent": CLAUDE});
        let _: Value = self.cli.run("crew set", args);
        let args = json!({"member": "chief"});
        self.cli
            .run::<CrewStartResult>("crew start", args)
            .session_id
            .into_inner()
    }

    fn automation(&self) -> String {
        let definition = json!({
            "api_version": "attn.dev/automations/v1alpha1",
            "name": "Nightly check",
            "trigger": {"type": "manual"},
            "prompt": "Report the flaky tests.",
            "launch": {"driver": CLAUDE},
            "location": {"type": "directory", "path": self.w.path("shop")},
        });
        let args = json!({"definition": definition.to_string()});
        let made: AutomationDefinitionSummary = self.cli.run("automation apply", args);
        let args = json!({"id": made.id});
        let run: AutomationRunSummary = self.cli.run("automation run", args);
        run.session_id
            .expect("a session of the automation")
            .into_inner()
    }

    fn bot(&self) -> String {
        let made: Bot = self.cli.run("bot new", json!({"name": "Ledger"}));
        (self.app).await_session(made.session_id.as_str(), |s| {
            s.state == attn_protocol::SessionState::Idle
        });
        made.session_id.into_inner()
    }

    fn routine(&self) -> String {
        let args = json!({"bot": "Ledger", "name": "Count", "prompt": "Count the till.", "cron": "0 6 * * *", "time_zone": "UTC"});
        let made: Routine = self.cli.run("routine new", args);
        let args = json!({"bot": "Ledger", "routine": made.id.to_string()});
        let _: Value = self.cli.run("routine run", args.clone());
        self.w.await_chat_turn("Count the till.");
        let shown: Routine = self.cli.run("routine show", args);
        shown
            .session
            .expect("a session of the routine")
            .into_inner()
    }

    fn switched(&self) -> String {
        let chat = self.chat(CODEX);
        let pick = ChatModelMessage {
            request_id: "switch".into(),
            session_id: attn_protocol::SessionID::new(&chat),
            harness: Some(CLAUDE.into()),
            ..ChatModelMessage::default()
        };
        let answers = |told: &ChatResultMessage| told.request_id == "switch";
        let told = self.app.request(&pick, "chat_result", answers);
        assert!(told.success, "{:?}", told.failure);
        chat
    }

    fn terminal_models(&self, id: &str, run: &Run) -> [Option<String>; 2] {
        let shown = queried_session(self.cli, id).model;
        [run.flag("--model").map(String::from), shown]
    }

    /// What the program was started with and what the session shows, by the ways an app and the CLI read them.
    fn models(&self, started: &Shown) -> [Option<String>; 2] {
        match started {
            Shown::Terminal(id) => self.terminal_models(id, &self.w.launched(id)),
            Shown::Chat(id) => {
                let words = format!("price the cart of {id}");
                self.app.say_to_chat(id, &words);
                let turn = self.w.await_chat_turn(&words);
                let shown = self.app.chat_state(id).model.and_then(|model| model.model);
                [turn.flag("--model").map(String::from), shown]
            }
        }
    }
}

fn reopen(app: &App, session: &str) {
    let ask = SessionReopenMessage {
        session_id: attn_protocol::SessionID::new(session),
        request_id: Some("reopen".into()),
        ..SessionReopenMessage::default()
    };
    let answers = |told: &SessionReopenResultMessage| told.request_id == "reopen";
    let told = app.request(&ask, "session_reopen_result", answers);
    assert!(told.success, "{:?}", told.error);
}

#[test]
fn every_way_to_start_a_session_runs_the_exact_model_that_the_session_shows() {
    let mut w = World::new(&[CLAUDE, CODEX]);
    let (app, cli) = (w.app(), w.client());
    for setting in ["chat_agents_enabled", "modules_enabled", "bots_enabled"] {
        app.set(setting, "true");
    }
    fs::create_dir_all(w.path("shop")).unwrap();
    register_sessions(&w, &cli, &["lead"]);
    let start = Start {
        w: &w,
        app: &app,
        cli: &cli,
    };
    let exact = || [Some(DEFAULT.to_string()), Some(DEFAULT.to_string())];

    let kept = start.terminal();
    let run = w.launched(&kept);
    assert_eq!(start.terminal_models(&kept, &run), exact(), "a terminal");
    app.type_line(&kept, "price the cart");
    run.prompted();
    run.reply("Priced. <!-- attn:state=idle -->");
    app.await_session(&kept, |s| s.state == attn_protocol::SessionState::Idle);
    let member = start.crew();
    assert_eq!(
        start.models(&Shown::Terminal(member.clone())),
        exact(),
        "a crew member"
    );

    let table: [(&str, &dyn Fn() -> Shown); 11] = [
        ("a reload", &|| {
            app.reload(&kept);
            Shown::Terminal(kept.clone())
        }),
        ("a reopened session", &|| {
            let args = json!({"self": true, "target": "", "reason": "finished"});
            let _: Value = cli.run_as(&kept, "agent close", args);
            reopen(&app, &kept);
            Shown::Terminal(kept.clone())
        }),
        ("a delegation", &|| Shown::Terminal(start.delegate(false))),
        ("a delegation to a chat", &|| {
            Shown::Chat(start.delegate(true))
        }),
        ("a crew member that changes harness", &|| {
            let args = json!({"member": "trellis", "agent": CODEX});
            let _: Value = cli.run("crew set", args);
            let _: Value = cli.run("crew apply", json!({"member": "trellis"}));
            let args = json!({"letter": "The till is counted."});
            let filed: CrewHandoffResult = cli.run_as(&member, "handoff", args);
            Shown::Terminal(filed.session_id.expect("a successor").into_inner())
        }),
        ("the chief", &|| Shown::Terminal(start.chief())),
        ("an automation", &|| Shown::Terminal(start.automation())),
        ("a chat", &|| Shown::Chat(start.chat(CLAUDE))),
        ("a chat that changes harness", &|| {
            Shown::Chat(start.switched())
        }),
        ("a bot", &|| Shown::Chat(start.bot())),
        ("a routine", &|| Shown::Chat(start.routine())),
    ];
    for (way, begin) in table {
        let started = begin();
        let on = match way.contains("a crew member") {
            true => Some(CODEX_DEFAULT.to_string()),
            false => Some(DEFAULT.to_string()),
        };
        assert_eq!(start.models(&started), [on.clone(), on], "{way}");
    }

    w.restart();
    assert_eq!(
        queried_session(&w.client(), &kept).model,
        exact()[0],
        "after a restart"
    );
}

#[test]
fn a_model_that_the_harness_does_not_list_is_refused_with_those_it_lists() {
    let mut w = World::new(&[CLAUDE]);
    let app = w.app();
    app.set("chat_agents_enabled", "true");
    let refused = |kind: &str, model: &str| {
        let told = w.try_spawn(&app, CLAUDE, &w.path("shop"), |m| {
            m.kind = Some(attn_protocol::SessionKind::from_wire(kind));
            m.model = Some(model.into());
        });
        assert!(!told.success, "a {kind} started on {model}");
        let why = told.error.unwrap_or_default();
        for part in [model, DEFAULT, OTHER, "claude-haiku-fake"] {
            assert!(why.contains(part), "{kind} {model}: {why}");
        }
    };
    for kind in ["terminal", "chat"] {
        refused(kind, "opus");
        refused(kind, "claude-nope");
    }
    w.claude_lists(&[]);
    refused("terminal", "opus");
}

#[test]
fn a_session_goes_on_with_its_model_after_the_harness_stops_listing_it() {
    let mut w = World::new(&[CLAUDE]);
    let (app, cli) = (w.app(), w.client());
    let on_other = |m: &mut attn_protocol::SpawnSessionMessage| m.model = Some(OTHER.into());
    let kept = w.spawn(&app, CLAUDE, &w.path("shop"), on_other);
    assert_eq!(w.launched(&kept).flag("--model"), Some(OTHER));

    w.claude_lists(&[DEFAULT]);
    let unlisted = |m: &mut attn_protocol::SpawnSessionMessage| m.model = Some("opus".into());
    assert!(!w.try_spawn(&app, CLAUDE, &w.path("shop"), unlisted).success);
    let told = w.try_spawn(&app, CLAUDE, &w.path("shop"), on_other);
    assert!(
        !told.success,
        "a new session started on a model that is gone"
    );

    app.reload(&kept);
    assert_eq!(w.launched(&kept).flag("--model"), Some(OTHER));
    assert_eq!(queried_session(&cli, &kept).model.as_deref(), Some(OTHER));
}

#[test]
fn a_routine_runs_on_the_model_of_its_bot_after_the_harness_stops_listing_it() {
    let mut w = World::new(&[CLAUDE]);
    let (app, cli) = (w.app(), w.client());
    for setting in ["chat_agents_enabled", "modules_enabled", "bots_enabled"] {
        app.set(setting, "true");
    }
    let start = Start {
        w: &w,
        app: &app,
        cli: &cli,
    };
    let bot = start.bot();
    app.say_to_chat(&bot, "Open the till.");
    w.await_chat_turn("Open the till.");
    let put_bot_on_a_model_that_goes = |model: &str| {
        w.claude_lists(&[DEFAULT, OTHER, "claude-haiku-fake"]);
        app.pick_for_chat(&bot, CLAUDE, model);
        w.claude_lists(&[DEFAULT]);
        let told = w.try_spawn(&app, CLAUDE, &w.path("shop"), |m| {
            m.kind = Some(attn_protocol::SessionKind::Chat);
            m.model = Some("opus".into());
        });
        assert!(!told.success, "a chat started on opus");
    };
    let runs_on = |routine: &str| {
        let shown = app.chat_state(routine).model;
        shown.and_then(|model| model.model)
    };

    put_bot_on_a_model_that_goes(OTHER);
    let routine = start.routine();
    assert_eq!(runs_on(&routine).as_deref(), Some(OTHER), "the first run");

    app.await_session(&routine, |s| s.state == attn_protocol::SessionState::Idle);
    put_bot_on_a_model_that_goes("claude-haiku-fake");
    let args = json!({"bot": "Ledger", "routine": "1", "prompt": "Count the coins."});
    let _: Value = cli.run("routine set", args);
    let args = json!({"bot": "Ledger", "routine": "1"});
    let _: Value = cli.run("routine run", args);
    w.await_chat_turn("Count the coins.");
    assert_eq!(
        runs_on(&routine).as_deref(),
        Some("claude-haiku-fake"),
        "a later run"
    );
}

#[test]
fn a_bots_routines_start_after_its_chat_moves_to_a_harness_without_efforts() {
    const DEEPSEEK: &str = "opencode/deepseek-v4.1-flash-free";
    const CODEX_LUNA: &str = "gpt-6-luna";

    let mut w = World::new(&[CLAUDE, OPENCODE, CODEX]);
    let (app, cli) = (w.app(), w.client());
    for setting in ["chat_agents_enabled", "modules_enabled", "bots_enabled"] {
        app.set(setting, "true");
    }
    let start = Start {
        w: &w,
        app: &app,
        cli: &cli,
    };
    let bot = start.bot();
    let await_turn_settled = |chat: &str, words: &str| {
        let mut screen = app.watch_chat(chat);
        screen.await_row(|row| {
            row["_tag"] == "assistant"
                && row["text"]
                    .as_str()
                    .is_some_and(|text| text.contains(words))
        });
        screen
            .await_state(|s| s.status == attn_protocol::ChatStatus::Idle)
            .model
            .expect("settled chat model")
    };

    app.say_to_chat(&bot, "/effort high");
    let mut bot_screen = app.watch_chat(&bot);
    bot_screen.await_state(|s| s.model.as_ref().and_then(|m| m.effort.as_deref()) == Some("high"));
    let claude_routine = start.routine();
    let on_claude = await_turn_settled(&claude_routine, "Count the till.");
    assert_eq!(
        on_claude.effort.as_deref(),
        Some("high"),
        "a routine on a harness with efforts keeps the effort the user picked"
    );

    app.pick_for_chat(&bot, OPENCODE, DEEPSEEK);
    app.say_to_chat(&bot, "Note the rent cap.");
    let on_opencode = await_turn_settled(&bot, "Note the rent cap.");
    assert_eq!(on_opencode.harness, OPENCODE);
    assert_eq!(on_opencode.model.as_deref(), Some(DEEPSEEK));
    assert_eq!(
        on_opencode.effort, None,
        "a harness without effort pins keeps no effort even when the agent reports thought_level"
    );

    let made: Routine = cli.run(
        "routine new",
        json!({"bot": "Ledger", "name": "Weekly look", "prompt": "Check the notes.", "cron": "0 9 * * 1", "time_zone": "UTC"}),
    );
    let weekly = json!({"bot": "Ledger", "routine": made.id.to_string()});
    let _: Value = cli.run("routine run", weekly.clone());
    let shown: Routine = cli.run("routine show", weekly);
    let weekly_chat = shown.session.expect("a session of the new routine");
    let weekly_model = await_turn_settled(weekly_chat.as_str(), "Check the notes.");
    assert_eq!(weekly_model.harness, OPENCODE);
    assert_eq!(weekly_model.model.as_deref(), Some(DEEPSEEK));
    assert_eq!(weekly_model.effort, None);

    let _: Value = cli.run(
        "routine set",
        json!({"bot": "Ledger", "routine": "1", "prompt": "Recount the till."}),
    );
    let _: Value = cli.run("routine run", json!({"bot": "Ledger", "routine": "1"}));
    let switched_routine = await_turn_settled(&claude_routine, "Recount the till.");
    assert_eq!(switched_routine.harness, OPENCODE);
    assert_eq!(switched_routine.model.as_deref(), Some(DEEPSEEK));
    assert_eq!(switched_routine.effort, None);

    let refused = app.request(
        &ChatModelMessage {
            request_id: "bad-codex-effort".into(),
            session_id: attn_protocol::SessionID::new(&bot),
            harness: Some(CODEX.into()),
            model: CODEX_LUNA.into(),
            effort: Some("ultra".into()),
            ..ChatModelMessage::new()
        },
        "chat_result",
        |told: &ChatResultMessage| told.request_id == "bad-codex-effort",
    );
    assert!(
        !refused.success,
        "an effort that the chosen model does not list must be refused"
    );

    let picked = app.request(
        &ChatModelMessage {
            request_id: "codex-xhigh".into(),
            session_id: attn_protocol::SessionID::new(&bot),
            harness: Some(CODEX.into()),
            model: CODEX_LUNA.into(),
            effort: Some("xhigh".into()),
            ..ChatModelMessage::new()
        },
        "chat_result",
        |told: &ChatResultMessage| told.request_id == "codex-xhigh",
    );
    assert!(picked.success, "{:?}", picked.failure);
    app.say_to_chat(&bot, "Check codex.");
    let bot_on_codex = await_turn_settled(&bot, "Check codex.");
    assert_eq!(bot_on_codex.harness, CODEX);
    assert_eq!(bot_on_codex.model.as_deref(), Some(CODEX_LUNA));
    assert_eq!(bot_on_codex.effort.as_deref(), Some("xhigh"));

    let _: Value = cli.run(
        "routine set",
        json!({"bot": "Ledger", "routine": "1", "prompt": "Codex recount."}),
    );
    let _: Value = cli.run("routine run", json!({"bot": "Ledger", "routine": "1"}));
    let on_codex = await_turn_settled(&claude_routine, "Codex recount.");
    assert_eq!(on_codex.harness, CODEX);
    assert_eq!(on_codex.model.as_deref(), Some(CODEX_LUNA));
    assert_eq!(on_codex.effort.as_deref(), Some("xhigh"));
}

#[test]
fn a_failed_start_that_is_tried_again_on_another_harness_runs_a_model_of_that_harness() {
    let mut w = World::new(&[CLAUDE, CODEX]);
    let (app, cli) = (w.app(), w.client());
    let folder = w.path("missing-shop");
    let told = w.try_spawn(&app, CODEX, &w.path("shop"), |m| {
        m.cwd = folder.to_str().unwrap().into();
    });
    assert!(!told.success, "a session started in a missing folder");
    fs::create_dir_all(&folder).unwrap();

    let ask = RetryLaunchMessage {
        request_id: "retry-1".into(),
        session_id: told.id.clone(),
        choices: Some(LaunchChoices {
            agent: CLAUDE.into(),
            ..LaunchChoices::default()
        }),
        ..RetryLaunchMessage::new()
    };
    let answers = |told: &RetryLaunchResultMessage| told.request_id == "retry-1";
    let retried = app.request(&ask, "retry_launch_result", answers);
    assert!(retried.success, "{:?}", retried.error);
    assert_eq!(w.launched(told.id.as_str()).flag("--model"), Some(DEFAULT));
    let shown = queried_session(&cli, told.id.as_str());
    assert_eq!(shown.model.as_deref(), Some(DEFAULT));
}

#[test]
fn a_start_asks_again_for_the_models_that_an_earlier_one_could_not_get() {
    let mut w = World::new(&[CLAUDE]);
    let (app, cli) = (w.app(), w.client());
    w.claude_lists(&[]);
    let start = || w.spawn(&app, CLAUDE, &w.path("shop"), |_| {});
    let unknown = start();
    assert_eq!(w.launched(&unknown).flag("--model"), None);
    assert_eq!(queried_session(&cli, &unknown).model, None);

    w.claude_lists(&[DEFAULT, OTHER]);
    let known = start();
    assert_eq!(w.launched(&known).flag("--model"), Some(DEFAULT));
    assert_eq!(
        queried_session(&cli, &known).model.as_deref(),
        Some(DEFAULT)
    );
}

#[test]
fn a_model_call_without_a_list_of_models_fails_and_says_why() {
    let mut w = World::with_model_calls(&[CLAUDE]);
    let app = w.app();
    app.set("model_calls.agent", CLAUDE);
    w.claude_lists(&[]);
    let ask = DocumentRefineMessage {
        request_id: "refine-1".into(),
        action: attn_protocol::LiveDocRefineAction::Tighten,
        passage: "a long way to say it".into(),
        ..DocumentRefineMessage::new()
    };
    let answers = |told: &DocumentRefineResultMessage| told.request_id == "refine-1";
    let told = app.request(&ask, "document_refine_result", answers);
    let why = told.error.unwrap_or_default();
    assert!(why.contains("claude lists no models"), "{why}");
}

#[test]
fn a_model_call_runs_on_the_harness_s_own_model_when_none_it_lists_is_of_the_tier() {
    let mut w = World::with_model_calls(&[CLAUDE]);
    let app = w.app();
    app.set("model_calls.agent", CLAUDE);
    w.claude_lists(&["house-model"]);
    let ask = DocumentRefineMessage {
        request_id: "refine-1".into(),
        action: attn_protocol::LiveDocRefineAction::Tighten,
        passage: "a long way to say it".into(),
        ..DocumentRefineMessage::new()
    };
    app.send(&ask);
    let call = w.await_chat_turn("a long way to say it");
    assert_eq!(call.flag("--model"), None);
}

#[test]
fn a_crew_member_applies_a_cleared_model_and_a_changed_terminal_default_on_reload() {
    let mut w = World::new(&[CLAUDE]);
    let (app, cli) = (w.app(), w.client());
    let _: Value = cli.run("crew create", json!({"name": "Trellis", "agent": CLAUDE}));
    let _: Value = cli.run("crew set", json!({"member": "trellis", "model": OTHER}));
    let id = cli
        .run::<CrewStartResult>("crew start", json!({"member": "trellis"}))
        .session_id
        .into_inner();
    assert_eq!(w.launched(&id).flag("--model"), Some(OTHER));
    assert_eq!(queried_session(&cli, &id).model.as_deref(), Some(OTHER));

    let _: Value = cli.run("crew set", json!({"member": "trellis", "model": ""}));
    let applied: CrewApplyResult = cli.run("crew apply", json!({"member": "trellis"}));
    assert_eq!(applied.outcome, attn_protocol::CrewApplyOutcome::Reloaded);
    assert_eq!(w.launched(&id).flag("--model"), Some(DEFAULT));
    assert_eq!(queried_session(&cli, &id).model.as_deref(), Some(DEFAULT));

    app.set("default_terminal_model_claude", OTHER);
    let applied: CrewApplyResult = cli.run("crew apply", json!({"member": "trellis"}));
    assert_eq!(applied.outcome, attn_protocol::CrewApplyOutcome::Reloaded);
    assert_eq!(w.launched(&id).flag("--model"), Some(OTHER));
    assert_eq!(queried_session(&cli, &id).model.as_deref(), Some(OTHER));

    w.claude_lists(&[DEFAULT]);
    let unlisted = |m: &mut attn_protocol::SpawnSessionMessage| m.model = Some("opus".into());
    assert!(!w.try_spawn(&app, CLAUDE, &w.path("shop"), unlisted).success);
    let on_other = |m: &mut attn_protocol::SpawnSessionMessage| m.model = Some(OTHER.into());
    assert!(
        !w.try_spawn(&app, CLAUDE, &w.path("shop"), on_other).success,
        "a new session started on a model that is gone"
    );
    app.reload(&id);
    assert_eq!(w.launched(&id).flag("--model"), Some(OTHER));
    assert_eq!(queried_session(&cli, &id).model.as_deref(), Some(OTHER));

    app.set("default_terminal_model_claude", "");
    let applied: CrewApplyResult = cli.run("crew apply", json!({"member": "trellis"}));
    assert_eq!(applied.outcome, attn_protocol::CrewApplyOutcome::Reloaded);
    assert_eq!(w.launched(&id).flag("--model"), Some(DEFAULT));
    assert_eq!(queried_session(&cli, &id).model.as_deref(), Some(DEFAULT));
}
