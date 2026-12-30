//! What attn asks of an agent that a plugin registered and makes of its answers, against testdata/plugin.json.
#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]
#![expect(clippy::unwrap_used, reason = "integration test helpers")]

mod world;

use std::sync::Arc;

use attn_adapters::plugin::Source;
use attn_foundation::launchcontract::UnattendedLaunchSpec;
use attn_harness::harness::*;
use attn_harness::{Error, Named, RawJson};
use attn_rt::CancelCtx;
use attn_transcript::prompts;
use futures_util::future::BoxFuture;
use parking_lot::Mutex;
use serde::Deserialize;
use serde_json::{Value, json};
use world::clock::StepClock;
use world::{World, assert_same_error, shown_error, soon, world};

const AGENT: &str = "an-agent";

const CAPABILITIES: [&str; 16] = [
    "resume",
    "yolo",
    "initial_prompt",
    "launch_instructions",
    "model_pin",
    "effort_pin",
    "model_efforts",
    "model_discovery",
    "agent_tools",
    "pull_request_reporting",
    "state_reporting",
    "message_delivery",
    "compaction",
    "safe_during_question",
    "attributed_input",
    "resume_availability",
];

#[derive(Deserialize)]
struct Values {
    cases: Vec<Case>,
    texts: Vec<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
struct Case {
    r#do: String,
    caps: u32,
    on: u32,
    plugin: String,
    owner: String,
    name: String,
    lost: bool,
    connected: bool,
    status: String,
    detail: String,
    answer: String,
    fails: String,
    err: String,
    gives: Value,
    calls: Vec<String>,
    said: Vec<String>,
}

#[derive(Default)]
struct Plugins {
    of: Mutex<Case>,
    calls: Mutex<Vec<(String, Value)>>,
}

impl PluginHost for Plugins {
    fn drivers(&self) -> Vec<PluginDriver> {
        let of = self.of.lock();
        let declared = CAPABILITIES.iter().enumerate();
        let declared = declared.map(|(bit, name)| (name.to_string(), of.caps & (1 << bit) != 0));
        vec![PluginDriver {
            plugin: of.plugin.clone(),
            agent: AGENT.into(),
            display_name: of.name.clone(),
            capabilities: declared.chain([("unknown".into(), true)]).collect(),
            ..PluginDriver::default()
        }]
    }

    fn driver(&self, agent: &str) -> Option<PluginDriver> {
        let registered = agent == AGENT && !self.of.lock().lost;
        registered.then(|| self.drivers().remove(0))
    }

    fn health(&self, _: &str) -> PluginHealth {
        let of = self.of.lock();
        PluginHealth {
            status: of.status.clone(),
            detail: of.detail.clone(),
            connected: of.connected,
        }
    }

    fn call<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        plugin: &'a str,
        method: &'a str,
        params: Value,
    ) -> BoxFuture<'a, Result<RawJson, Error>> {
        self.calls
            .lock()
            .push((format!("{plugin}|{method}"), params));
        let (fails, answer) = {
            let of = self.of.lock();
            (of.fails.clone(), of.answer.clone())
        };
        Box::pin(async move {
            match &*fails {
                "" => Ok(RawJson::new(answer)),
                "deadline" => Err(ctx.done().await.into()),
                _ => Err(fails.into()),
            }
        })
    }
}

fn request(case: &Case) -> LaunchRequest {
    let on = |bit: u32| case.on & (1 << bit) != 0;
    let text = |bit: u32, text: &str| {
        if on(bit) {
            text.to_string()
        } else {
            String::new()
        }
    };
    let reason = match (on(1), on(2)) {
        (_, true) => Reason::Reload,
        (true, _) => Reason::Resume,
        _ => Reason::Start,
    };
    LaunchRequest {
        terminal: attn_harness::harness::TerminalID::new("t-1"),
        lifecycle: "run-1".into(),
        owner: case.owner.clone(),
        conversation: text(0, " c-1 "),
        executable: text(3, "/bin/x"),
        initial_prompt: text(8, "fix <it>"),
        dir: text(10, "/w d"),
        label: text(11, "A label"),
        profile: text(15, "p-1"),
        options: LaunchOptions {
            yolo: on(5),
            model: text(6, "a-model").into(),
            effort: text(7, "high"),
            ..LaunchOptions::default()
        },
        unattended: UnattendedLaunchSpec {
            agent: text(4, AGENT),
            model: text(4, "m"),
            executable: text(4, "/opt/u"),
            ..UnattendedLaunchSpec::default()
        },
        note: RawJson::new(text(9, r#"{"b":[1e2,"<é>"], "a":1.0}"#)),
        guidance: prompts::Launch {
            garden: on(12),
            asks: on(12),
            crew: text(12, "captain"),
            ..prompts::Launch::default()
        },
        ..LaunchRequest::new(reason, attn_harness::harness::SessionID::new("s-1"))
    }
}

fn session(case: &Case) -> SessionFacts {
    let on = |bit: u32| case.on & (1 << bit) != 0;
    SessionFacts {
        terminal: attn_harness::harness::TerminalID::new("t-1"),
        run: if on(7) && on(0) { "" } else { "run-1" }.into(),
        run_owner: case.owner.clone(),
        route: match on(1) {
            true if on(6) => "",
            true if on(7) => "terminal",
            _ => "direct",
        }
        .into(),
        conversation: if on(2) { "c-1" } else { "" }.into(),
        ..SessionFacts::new(
            attn_harness::harness::SessionID::new("s-1"),
            AGENT,
            Kind::Terminal,
        )
    }
}

fn input(case: &Case) -> Input {
    let on = |bit: u32| case.on & (1 << bit) != 0;
    Input {
        id: "in-1".into(),
        text: "do <it>".into(),
        pending_approval: on(3),
        asked_in_turn: on(4),
        voice: if on(5) { Voice::User } else { Voice::Attn },
        turn: match on(6) && on(7) {
            true => TurnUse::Steer,
            false => TurnUse::Queue,
        },
        ..Input::default()
    }
}

fn run_end(case: &Case) -> RunEnd {
    let reasons = [
        RunEndReason::Killed,
        RunEndReason::Exited,
        RunEndReason::Reloaded,
        RunEndReason::LaunchFailed,
        RunEndReason::ReloadFailed,
    ];
    RunEnd {
        session: attn_harness::harness::SessionID::new("s-1"),
        terminal: attn_harness::harness::TerminalID::new("t-1"),
        owner: case.owner.clone(),
        run: "run-1".into(),
        reason: reasons[case.on as usize >> 3],
        exit_code: (case.on & 1 != 0).then_some((case.on & 2) as i32),
        signal: if case.on & 4 != 0 { " SIGTERM " } else { "" }.into(),
    }
}

fn shown_facts(registered: &Harness, facts: &AdapterFacts) -> Value {
    let (o, s) = (&facts.options, &facts.signals);
    json!([
        registered.id,
        registered.display_name,
        registered.owner,
        s.heartbeat.as_millis() as i64,
        s.reviewer_dwell.as_millis() as i64,
        o.resume,
        o.yolo,
        o.auto_approve,
        o.initial_prompt,
        o.launch_instructions,
        o.model_pin,
        o.effort_pin,
        o.model_efforts,
        o.context_cap,
        o.picker,
        s.reports_tools,
        s.reports_background_tasks,
        s.reports_steps,
        s.stops_readable,
        s.stops_classified,
        s.state_authority == StateAuthority::ByHarness,
        s.launches_working,
        facts.recovery == Recovery::ByTerminal,
        facts.model_discovery,
        facts.activity,
        facts.agent_tools,
        facts.tool_images,
    ])
}

fn shown_custody(custody: &Custody) -> Value {
    json!([
        custody.outcome as i32,
        custody.at.is_none(),
        custody.uncertain,
        custody.reason
    ])
}

async fn shown_check(adapter: Arc<dyn Adapter>, clock: &mut StepClock, deadline: bool) -> Value {
    let conversation =
        |harness: &str, dir: &str, id: &str, dir_missing: attn_harness::harness::DirMissing| {
            ConversationRef {
                harness: harness.into(),
                dir: dir.into(),
                id: id.into(),
                dir_missing,
                ..ConversationRef::default()
            }
        };
    let missing_dir = attn_harness::harness::DirMissing::from_verdict(
        &attn_git::checkout::Verdict::decide(Ok(attn_protocol::CheckoutInspection::new(
            attn_protocol::SavedPath::new("/gone"),
            attn_protocol::PathPresence::Missing,
        ))),
    );
    let refs = [
        conversation(
            AGENT,
            "/w",
            "c-1",
            attn_harness::harness::DirMissing::Present,
        ),
        conversation(
            AGENT,
            "/w",
            "c-2",
            attn_harness::harness::DirMissing::Present,
        ),
        conversation(
            AGENT,
            "/v",
            "c-1",
            attn_harness::harness::DirMissing::Present,
        ),
        conversation(
            AGENT,
            "/w",
            "c-3",
            attn_harness::harness::DirMissing::Present,
        ),
        conversation(AGENT, "/gone", "c-4", missing_dir),
        conversation(
            "an \"other\"",
            "/w",
            "c-1",
            attn_harness::harness::DirMissing::Present,
        ),
    ];
    let timer = "resume-availability";
    let armings = clock.armings(timer).await;
    let asked = refs.clone();
    let checked = tokio::spawn(async move {
        let store = adapter.conversations();
        store.check(&CancelCtx::background(), &asked).await
    });
    if deadline {
        clock.armed_since(timer, armings).await;
        clock.advance("10s").await;
    }
    let answers = checked.await.unwrap();
    let mut gives = vec![json!(answers.len())];
    for of in &refs {
        let answer = &answers[of];
        gives.extend([
            json!(answer.resumable),
            json!(answer.check_failed),
            json!(answer.outpost_lost),
            json!(answer.reason),
        ]);
    }
    gives.into()
}

async fn asked(case: &Case, registered: Harness, clock: &mut StepClock) -> (Value, String) {
    let ctx = CancelCtx::background();
    let adapter = registered.terminal.clone().unwrap();
    let mut err = String::new();
    let gives = match &*case.r#do {
        "facts" => shown_facts(&registered, &adapter.facts()),
        "plan" => {
            let planned = adapter.plan(&request(case));
            err = shown_error(&planned);
            json!(planned.map_or("", |planned| planned.lifetime.as_str()))
        }
        "launch" => {
            let launched = adapter.launch(&ctx, request(case)).await;
            err = shown_error(&launched);
            let command = launched.unwrap_or_default();
            json!([command.argv, command.env, command.dir])
        }
        "models" => {
            let models = adapter.models(&ctx, "", false).await;
            err = shown_error(&models);
            let models = models.unwrap_or_default();
            json!([models.list, models.detail])
        }
        "health" => {
            let health = adapter.health(&ctx).await;
            json!([
                health.installation as i32,
                health.offered,
                health.executable,
                health.reason
            ])
        }
        "route" => {
            let route = adapter.runs().unwrap().route(&session(case));
            json!([route.clone().unwrap_or_default(), route.is_some()])
        }
        "deliver" => {
            let conversation = adapter.conversation(&session(case));
            shown_custody(&conversation.deliver(&ctx, input(case)).await)
        }
        "compact" => {
            let conversation = adapter.conversation(&session(case));
            shown_custody(&conversation.compact(&ctx, input(case)).await)
        }
        "can_compact" => {
            let conversation = adapter.conversation(&session(case));
            err = shown_error(&conversation.can_compact().await);
            shown_custody(&Custody::default())
        }
        "check" => shown_check(adapter, clock, case.fails == "deadline").await,
        "run_ended" => {
            adapter.runs().unwrap().run_ended(run_end(case)).await;
            Value::Null
        }
        other => panic!("no case {other:?}"),
    };
    (gives, err)
}

fn answer_as(world: &World, plugins: &Plugins, case: &Case) {
    *plugins.of.lock() = case.clone();
    let on = |bit: u32| case.on & (1 << bit) != 0;
    let mut answers = world.answers.lock();
    answers.configured = if on(14) { " /set " } else { "" }.into();
    answers.tools = on(13).then(|| AgentTools {
        url: "http://tools/<a>".into(),
        credential: "secret".into(),
        name: "attn".into(),
        description: "Tools".into(),
        instructions: String::new(),
    });
}

/// Go words an unreadable JSON value in its own way, also inside the reasons it gives.
fn assert_same_gives(rust: &Value, go: &Value, case: &str) {
    match (rust, go) {
        (Value::String(rust), Value::String(go)) => assert_same_error(rust, go, case),
        (Value::Array(rust), Value::Array(go)) if rust.len() == go.len() => {
            for (rust, go) in rust.iter().zip(go) {
                assert_same_gives(rust, go, case);
            }
        }
        _ => assert_eq!(rust, go, "{case}"),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_plugins_agent_is_asked_and_answers_as_with_go() {
    let values = include_str!("../testdata/plugin.json");
    let Values { cases, texts } = serde_json::from_str(values).unwrap();
    let whole = |params: &str| {
        let place = |at: usize| format!(r#""content":"TEXT {at}""#);
        let texts = texts.iter().enumerate();
        texts.fold(params.to_string(), |params, (at, text)| {
            params.replace(&place(at), text)
        })
    };
    let mut clock = StepClock::start();
    let world = world(clock.clock()).await;
    let plugins = Arc::new(Plugins::default());
    let source = Source::new(world.clone(), plugins.clone());
    for (at, case) in cases.iter().enumerate() {
        let shown = format!("case {at}: {case:?}");
        answer_as(&world, &plugins, case);
        let registered = source.harnesses().remove(0);
        let (gives, err) = soon(&shown, asked(case, registered, &mut clock)).await;
        assert_same_error(&err, &case.err, &shown);
        assert_same_gives(&gives, &case.gives, &shown);
        let said = world.said(case.said.len()).await;
        assert_eq!(said.len(), case.said.len(), "{shown}: {said:?}");
        for (said, want) in said.iter().zip(&case.said) {
            assert_same_error(said, want, &shown);
        }
        let want = case.calls.iter().map(|call| {
            let params = call.match_indices('|').nth(1).unwrap().0;
            let read = serde_json::from_str(&whole(&call[params + 1..])).unwrap();
            (call[..params].to_string(), read)
        });
        let calls = std::mem::take(&mut *plugins.calls.lock());
        assert_eq!(calls, want.collect::<Vec<_>>(), "{shown}");
    }
}
