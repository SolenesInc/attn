//! What this crate answers, against recorded answers.
#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]
#![expect(clippy::unwrap_used, reason = "integration test helpers")]

mod play;

use std::collections::BTreeMap;
use std::time::{Duration, SystemTime};

use attn_harness::attention::{self, Cost, Facts, LogEntry, Verdict};
use attn_harness::chatlog::{Compaction, NoticeEvent};
use attn_harness::harness::{
    self, AdapterFacts, AgentTools, CallerEnv, Executable, Harness, Kind, Logo, Options, Request,
    ServerCaller, Signals, TitleKind, TurnStarts, UnjudgedReplies, VerdictAsk,
};
use attn_harness::runtime::{StandingVerdict, VerdictClaim};
use attn_harness::sessionstate::{
    self, Claim, ConversationEvidence, Observation, Policy, Resolution, TerminalEvidence,
};
use attn_harness::{Named, headless, timeline};
use attn_rt::files::here;
use attn_rt::golang::{json, quote};
use serde::Deserialize;

type Answers = BTreeMap<String, String>;

struct Go {
    values: BTreeMap<String, Answers>,
}

impl Go {
    fn read() -> Go {
        let values = include_str!("../testdata/values.json");
        Go {
            values: serde_json::from_str(values).unwrap(),
        }
    }

    fn asked(&mut self, name: &str) -> Answers {
        let asked = self.values.remove(name);
        asked.unwrap_or_else(|| panic!("Go prints no {name}"))
    }

    fn agrees(&mut self, name: &str, answer: impl Fn(&str) -> String) {
        for (question, want) in self.asked(name) {
            assert_eq!(answer(&question), want, "{name} of {question:?}");
        }
    }
}

fn two(question: &str) -> (&str, &str) {
    question.split_once('|').unwrap()
}

fn or<T: ToString, E: std::fmt::Display>(answer: Result<T, E>) -> String {
    match answer {
        Ok(value) => value.to_string(),
        Err(err) => format!("error: {err}"),
    }
}

/// Runs the answer with the variables set that NAME=value entries between bars name.
fn with_env<T>(entries: &str, answer: impl FnOnce() -> T) -> T {
    let set: Vec<_> = entries
        .split('|')
        .filter_map(|entry| entry.split_once('='))
        .collect();
    for (name, value) in &set {
        // SAFETY: this test is alone in its process, and nothing it started reads the environment now.
        unsafe { std::env::set_var(name, value) };
    }
    let answer = answer();
    for (name, _) in &set {
        // SAFETY: as above.
        unsafe { std::env::remove_var(name) };
    }
    answer
}

#[tokio::test]
async fn the_harness_packages_answer_as_go_does() {
    let mut go = Go::read();
    session_states(&mut go);
    attentions(&mut go);
    harnesses(&mut go);
    environments(&mut go);
    headless_tasks(&mut go);
    no_task_runs_while_headless_work_is_off().await;
    for (chat, want) in go.asked("chats") {
        play::agrees(&chat, &want).await;
    }
    go.agrees("timeline.compaction_line", |question| {
        let (event, compaction) = two(question);
        let compaction: Compaction = serde_json::from_str(compaction).unwrap();
        timeline::compaction_line(&NoticeEvent::from(event.to_string()), &compaction)
    });
    let left: Vec<_> = go.values.keys().collect();
    assert!(left.is_empty(), "Go prints what nothing compares: {left:?}");
}

fn state_base() -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_secs(1_784_980_800)
}

fn instant(nanos: i64) -> SystemTime {
    let away = Duration::from_nanos(nanos.unsigned_abs());
    match nanos < 0 {
        true => state_base() - away,
        false => state_base() + away,
    }
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Seen {
    source: String,
    claim: String,
    detail: String,
    at: i64,
}

impl Seen {
    fn observation(self) -> Observation {
        Observation {
            source: Named::read(&self.source).unwrap(),
            claim: Named::read(&self.claim).unwrap(),
            detail: self.detail,
            observed_at: instant(self.at),
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct StateAsked {
    policy: String,
    heartbeat: Option<Seen>,
    status: Option<Seen>,
    process: Option<Seen>,
    event: Option<Seen>,
    verdict: Option<Seen>,
    busy: Option<i64>,
    moved: Option<i64>,
    background_ended: Option<i64>,
    prompt_idle: Option<i64>,
    classifying: Option<i64>,
    reviewer: bool,
    turn: bool,
    ever_turn: bool,
    tool: bool,
    work: bool,
    cron: bool,
    compacting: bool,
    prompt_owed: bool,
}

fn policy(name: &str) -> Policy {
    sessionstate::policy_for(&match name {
        "shell" => sessionstate::shell(),
        "unregistered" => sessionstate::unregistered(),
        _ => Signals {
            heartbeat: Duration::from_millis(1500),
            ..Signals::default()
        },
    })
}

fn session_states(go: &mut Go) {
    let shown = |to: Resolution, verdict_detail: &str| {
        let hold = to.state.is_none();
        let state = to.state.unwrap_or_default();
        let detail =
            match to.reason == sessionstate::Reason::ClassifierVerdict && to.detail.is_empty() {
                true => verdict_detail,
                false => &to.detail,
            };
        format!("{state} {} {} {hold}", to.reason, quote(detail))
    };
    go.agrees("sessionstate.resolve", |question| {
        let asked: StateAsked = serde_json::from_str(question).unwrap();
        let verdict_detail = asked
            .verdict
            .as_ref()
            .map(|seen| seen.detail.clone())
            .unwrap_or_default();
        let seen = |seen: Option<Seen>| seen.map(Seen::observation);
        let mut terminal = TerminalEvidence {
            heartbeat: seen(asked.heartbeat),
            program_status: seen(asked.status),
            process: seen(asked.process),
            reviewer_in_loop: asked.reviewer,
            last_busy_at: asked.busy.map(instant),
            last_movement: asked.moved.map(instant),
            ..TerminalEvidence::default()
        };
        let verdict = seen(asked.verdict.clone()).and_then(|obs| {
            let claim = match obs.claim {
                Claim::NeedsInput => VerdictClaim::Waiting,
                Claim::Idle => VerdictClaim::Idle,
                Claim::Parked => VerdictClaim::Parked,
                _ => return None,
            };
            Some(StandingVerdict {
                claim,
                observed_at: obs.observed_at,
                reply_at: None,
                turn_applied: false,
                applied_at: None,
            })
        });
        let mut conversation = ConversationEvidence {
            last_harness_event: seen(asked.event),
            standing_verdict: verdict,
            link_parked_at: None,
            turn_open: asked.turn,
            turn_ever_opened: asked.ever_turn,
            tool_open: asked.tool,
            background_work: asked.work,
            background_ended_at: asked.background_ended.map(instant),
            pending_cron: asked.cron,
            compacting: asked.compacting,
            initial_prompt_owed: asked.prompt_owed,
            prompt_idle_at: asked.prompt_idle.map(instant),
            classifying_since: asked.classifying.map(instant),
            ..ConversationEvidence::default()
        };
        let policy = policy(&asked.policy);
        let resolve = |at| {
            shown(
                sessionstate::resolve(&terminal, &conversation, &policy, at),
                &verdict_detail,
            )
        };
        let mut said = vec![resolve(state_base())];
        let mut at = state_base();
        for _ in 0..3 {
            let Some(next) = sessionstate::next_change(&terminal, &conversation, &policy, at)
            else {
                break;
            };
            let after = next.duration_since(state_base()).unwrap().as_nanos();
            said.push(format!("{after} {}", resolve(next)));
            at = next;
        }
        let dwell =
            |state| sessionstate::dwell_for(state, &terminal, &conversation, &policy).as_nanos();
        let busy = terminal.last_busy_at;
        let standing = |at: SystemTime| !busy.is_some_and(|busy_at| busy_at > at);
        let standing_verdict = conversation
            .standing_verdict
            .as_ref()
            .is_some_and(|verdict| standing(verdict.observed_at));
        let standing_event = conversation
            .last_harness_event
            .as_ref()
            .is_some_and(|seen| standing(seen.observed_at));
        said.push(format!(
            "{} {} {} {} {} {} {}",
            sessionstate::parked(&terminal, &conversation, &policy, state_base()),
            dwell(&attn_protocol::SessionState::PendingApproval),
            dwell(&attn_protocol::SessionState::Idle),
            sessionstate::classifier_verdict_pending(&conversation, &policy, state_base()),
            standing_verdict,
            standing_event,
            sessionstate::took_a_turn(&conversation),
        ));
        sessionstate::clear_program_status(&mut terminal, &mut conversation);
        said.push(shown(
            sessionstate::resolve(&terminal, &conversation, &policy, state_base()),
            &verdict_detail,
        ));
        said.join("; ")
    });
    go.agrees("sessionstate.recoverable", |_| {
        attn_protocol::SessionState::Recoverable.as_str().into()
    });
}

fn full_facts() -> Facts {
    use attention::*;
    let age = |millis| Age(Duration::from_millis(millis));
    let hour = 3_600_000;
    Facts {
        checkpoint: Some(Checkpoint::Elapsed20m),
        state: attn_protocol::SessionState::Idle,
        in_state_for: age(hour * 3 / 2 + 1500),
        run_started_by: Some(RunStarter::User),
        since_model_request: Some(age(499)),
        turn_owed: true,
        report_unread: true,
        user_focused_after_stop: true,
        open_tool: Some(Tool {
            reason: "AskUserQuestion".into(),
            open_for: age(hour),
        }),
        background: Background::Reported(vec![
            Task {
                id: "t".into(),
                kind: "shell".into(),
                description: "d".into(),
                command: "a && b < c".into(),
                agent_type: "x".into(),
                name: "n".into(),
                server: "s".into(),
                tool: "u".into(),
                wakes_agent: "exit".into(),
                age: age(3000),
            },
            Task::default(),
        ]),
        wakes: vec![
            Wake {
                seed: "s-1".into(),
                seed_status: "growing".into(),
                tender_live: Some(true),
                tender_state: attn_protocol::SessionState::Idle,
                tender_active: Some(false),
                ..Wake::of(WakeKind::WatchedSeed)
            },
            Wake {
                due_in: Some(age(60_000)),
                waited: Some(age(0)),
                ..Wake::of(WakeKind::Wait)
            },
            Wake {
                subject: "é".into(),
                ..Wake::of(WakeKind::Snooze)
            },
        ],
        delegates: vec![Delegate {
            session: attn_protocol::SessionID::new("d"),
            stake: "s-2".into(),
            live: true,
            state: attn_protocol::SessionState::Working,
            active: true,
            owes_user_turn: true,
            reports_here: true,
        }],
        launch: Launch::ByDelegation,
        result_goes_to: Recipient::Dispatcher,
        done_worker: None,
        automation: Some(Automation {
            name: "nightly".into(),
            next_run_in: Some(age(26 * hour)),
            replaced: true,
        }),
        stake: Some(Seed {
            id: "s-3".into(),
            slug: "sl".into(),
            title: "T".into(),
            status: "harvested".into(),
            checks_done: 1,
            checks_total: 2,
        }),
        tended: vec![Seed {
            id: "s-4".into(),
            status: "growing".into(),
            ..Seed::default()
        }],
        watched_prs: vec![
            Pr {
                url: "u".into(),
                state: "open".into(),
                ci: "green".into(),
                checked_at: "now".into(),
            },
            Pr {
                url: "v".into(),
                state: "merged".into(),
                ..Pr::default()
            },
        ],
        daemon_down_for: Some(age(2000)),
        last_message: "Done.\n\u{2028}<b>".into(),
    }
}

fn attentions(go: &mut Go) {
    use attention::{Failure, Kind};
    let facts = |name: &str| match name {
        "full" => full_facts(),
        _ => Facts::default(),
    };
    go.agrees("attention.facts", |name| json(&facts(name)).unwrap());
    go.agrees("attention.fingerprint", |name| facts(name).fingerprint());
    go.agrees("attention.verdict", |name| {
        let verdict = match name {
            "rule" => attention::rules(&Facts {
                turn_owed: true,
                ..Facts::default()
            }),
            "none" => attention::rules(&Facts::default()),
            _ => Verdict {
                failure: Some(Failure::Harness),
                fallback: Some(Failure::Unavailable),
                fallback_reason: "down".into(),
                probabilities: [("open", 0.1), ("quiet", 1e-7), ("unsure", 1.0)]
                    .map(|(name, p)| (name.into(), p))
                    .into(),
                latency: Duration::from_secs(1),
                ..Verdict::new(Kind::Quiet, "haiku", "r <")
            },
        };
        format!("{verdict}\n{}", json(&verdict).unwrap())
    });
    go.agrees("attention.log_entry", |entry| {
        let entry: LogEntry = serde_json::from_str(entry).unwrap();
        json(&entry).unwrap()
    });
    go.agrees("attention.cost_plus", |question| {
        #[derive(Default, Deserialize)]
        #[serde(rename_all = "PascalCase", default)]
        struct Priced {
            tokens_in: i64,
            tokens_out: i64,
            #[serde(rename = "USD")]
            usd: Option<f64>,
            source: String,
        }
        let read = |cost: &str| {
            let cost: Priced = serde_json::from_str(cost).unwrap();
            Cost {
                tokens_in: cost.tokens_in,
                tokens_out: cost.tokens_out,
                usd: cost.usd,
                source: attn_protocol::ModelCallUsdSource::from_wire(cost.source),
            }
        };
        let (a, b) = two(question);
        let Cost {
            tokens_in,
            tokens_out,
            usd,
            source,
        } = read(a).plus(&read(b));
        let usd = usd.map_or("null".into(), |usd| usd.to_string());
        format!(
            r#"{{"TokensIn":{tokens_in},"TokensOut":{tokens_out},"USD":{usd},"Source":"{source}"}}"#
        )
    });
    go.agrees("attention.turn", |question| {
        let at = |i: usize| {
            let second = u64::from(question.as_bytes()[i] - b'0');
            (second != 0).then(|| SystemTime::UNIX_EPOCH + Duration::from_secs(second))
        };
        let (opened, settled, third) = (at(0), at(1), at(2));
        let by_agent = attention::turn_by_agent(opened, settled, third);
        format!(
            "{by_agent} {}",
            attention::capture_reply_owed(opened, settled, third)
        )
    });
    go.agrees("attention.states", |state| {
        let parsed = attn_protocol::SessionState::from_wire(state);
        let answers = [
            attention::opens_turn(&parsed),
            attention::opens_turn_after_notification(&parsed),
            attention::session_active(&parsed),
            attention::run_failed(state),
            attention::closes_agent(state),
        ];
        answers.map(|yes| yes.to_string()).join(" ")
    });
}

fn harnesses(go: &mut Go) {
    go.agrees("harness.logo", |question| {
        let (view, body) = two(question);
        let body = body.parse().map_or(body.into(), |count| "x".repeat(count));
        or(Logo::new(view.parse().unwrap(), body).map(|logo| logo.hash()))
    });
    go.agrees("harness.map_at_launch", |url| {
        let plain = AgentTools {
            url: url.into(),
            ..AgentTools::default()
        };
        let tools = AgentTools {
            credential: "c".into(),
            instructions: "map".into(),
            name: "n".into(),
            ..plain.clone()
        };
        let ((served, carried), (plain, none)) = (tools.map_at_launch(), plain.map_at_launch());
        let quoted = [&served.instructions, &plain.url, &none]
            .map(|text| quote(text))
            .join(" ");
        format!("{} {carried} {quoted}", served.url)
    });
    go.agrees("harness.launch_carries_map", |query| {
        harness::launch_carries_map(query).to_string()
    });
    go.agrees("harness.env_ref", |value| {
        let single = harness::single_env_ref(value);
        let bearer = harness::bearer_env_ref(" authorization ", value);
        format!(
            "{} {} {} {} {} {} {}",
            quote(single.unwrap_or_default()),
            single.is_some(),
            quote(bearer.unwrap_or_default()),
            bearer.is_some(),
            harness::bearer_env_ref("X-Key", value).is_some(),
            harness::has_env_ref(value),
            harness::expand_env_template(value, &|name| format!("<{name}>")),
        )
    });
    go.agrees("harness.server_caller", |terminal| {
        let caller = harness::parse_server_caller(terminal);
        let session = harness::chat_of_anchor(terminal);
        let parsed = caller.is_some();
        let caller = caller.unwrap_or_default();
        let ServerCaller {
            variable,
            scope,
            conversation,
        } = &caller;
        let quoted = [variable, scope, conversation]
            .map(|text| quote(text))
            .join(" ");
        let is_chat = session.is_some();
        let named = session
            .map(attn_protocol::SessionID::into_inner)
            .or_else(|| (!terminal.is_empty()).then(|| terminal.into()));
        format!(
            "{quoted} {parsed} {} {} {is_chat}",
            caller.terminal(),
            quote(&named.unwrap_or_default())
        )
    });
    go.agrees("harness.direct_command", |executable| {
        let texts = |texts: &[&str]| texts.iter().map(ToString::to_string).collect::<Vec<_>>();
        let command = harness::direct_command(
            "PROGRAM",
            executable,
            &texts(&["claude", "--a", "b c"]),
            &texts(&["PROGRAM=x", "PROGRAM_B=y", "PROGRAM", "A=1=2"]),
        );
        format!(
            "{}{}{}",
            json(&command.argv).unwrap(),
            json(&command.env).unwrap(),
            command.login_shell
        )
    });
    go.agrees("harness.accept", |question| {
        let asked: serde_json::Value = serde_json::from_str(question).unwrap();
        let is = |group: &str, name: &str| asked[group][name] == true;
        let codex = Harness {
            id: "codex".into(),
            display_name: "Codex".into(),
            ..Harness::default()
        };
        let facts = AdapterFacts {
            options: Options {
                auto_approve_unreviewed: is("Options", "AutoApproveUnreviewed"),
                automation_executable: is("Options", "AutomationExecutable"),
                model_pin: is("Options", "ModelPin"),
                ..Options::default()
            },
            ..AdapterFacts::default()
        };
        let request = Request {
            initial_prompt: is("Request", "InitialPrompt"),
            model: is("Request", "Model"),
            effort: is("Request", "Effort"),
            yolo: is("Request", "Yolo"),
            auto_approve: is("Request", "AutoApprove"),
            automation_executable: is("Request", "AutomationExecutable"),
            context_cap: is("Request", "ContextCap"),
            advisor: is("Request", "Advisor"),
        };
        or(codex.accept(&facts, &request).map(|()| "taken"))
    });
    go.agrees("harness.words", |_| {
        let program = Executable {
            own: "bin/x".into(),
            ..Executable::default()
        };
        [
            harness::no_compaction("x"),
            harness::NoChat(attn_protocol::SessionID::new("s")).to_string(),
            harness::NoShellMarksError {
                shell: "fish".into(),
            }
            .to_string(),
            harness::ShellExitError { code: 3 }.to_string(),
            harness::TranscriptUnavailable.to_string(),
            harness::own_program("/d", "codex", Kind::Chat, &program),
            json(&harness::APPROVED_AGENT_TOOLS).unwrap(),
        ]
        .join("\n")
    });
    go.agrees("harness.owes", |question| {
        let asked: [u64; 5] = serde_json::from_str(question).unwrap();
        let at = |i: usize| SystemTime::UNIX_EPOCH + Duration::from_secs(asked[i]);
        let ask = VerdictAsk {
            at: at(1),
            judged_turn: String::new(),
            unjudged: (asked[2] != 0).then(|| UnjudgedReplies {
                after: at(2),
                before: at(3),
            }),
        };
        let written = (asked[0] != 0).then(|| at(0));
        ask.owes(written, Duration::from_secs(asked[4])).to_string()
    });
    let folder = tempfile::tempdir().unwrap();
    let (program, link) = (folder.path().join("program"), folder.path().join("link"));
    std::fs::write(&program, "program").unwrap();
    std::os::unix::fs::symlink(&program, &link).unwrap();
    go.agrees("harness.executable_stamp", |seconds| {
        let seconds: i64 = seconds.parse().unwrap();
        let away = Duration::from_secs(seconds.unsigned_abs());
        let modified = match seconds < 0 {
            true => SystemTime::UNIX_EPOCH - away,
            false => SystemTime::UNIX_EPOCH + away,
        };
        std::fs::File::open(&program)
            .unwrap()
            .set_modified(modified)
            .unwrap();
        let stamp = |path: &str| here(|fs| harness::executable_stamp(fs, path));
        let whole = std::fs::canonicalize(&program).unwrap();
        let stamped = stamp(link.to_str().unwrap()).replace(whole.to_str().unwrap(), "PATH");
        format!("{stamped}{}{}", stamp("relative"), stamp("/no/such"))
    });
}

fn environments(go: &mut Go) {
    go.agrees("harness.capability_env", |question| {
        let (id, set) = two(question);
        with_env(set, || {
            let said = harness::capability_env(id, "HOOKS");
            let facts = AdapterFacts {
                signals: Signals {
                    reports_steps: true,
                    reports_background_tasks: true,
                    titles: Some(TitleKind::Claude),
                    ..Signals::default()
                },
                options: Options {
                    resume: true,
                    ..Options::default()
                },
                ..AdapterFacts::default()
            };
            let AdapterFacts {
                signals, options, ..
            } = harness::apply_capability_env(id, facts);
            let answers = [
                said == Some(true),
                said.is_some(),
                signals.turn_starts == TurnStarts::Reported,
                signals.reports_tools,
                signals.reports_background_tasks,
                signals.reports_steps,
                signals.stops_readable,
                signals.stops_classified,
                signals.titles.is_none(),
                options.resume,
                options.yolo,
                options.initial_prompt,
                options.launch_instructions,
                options.model_pin,
                options.effort_pin,
            ];
            answers.map(|yes| yes.to_string()).join(" ")
        })
    });
    go.agrees("harness.resolve_executable", |question| {
        let (configured, set) = two(question);
        with_env(set, || {
            let resolve = |variable| harness::resolve_executable(variable, configured, "fallback");
            format!("{},{}", resolve("ATTN_TEST_PROGRAM"), resolve(""))
        })
    });
    let callers = [("", "ONLY"), ("SCOPE_A", "CONV_A"), ("SCOPE_B", "CONV_A")].map(
        |(scope, conversation)| CallerEnv {
            scope: scope.into(),
            conversation: conversation.into(),
        },
    );
    with_env("ATTN_TERMINAL_ID=|ATTN_SESSION_ID=", || {});
    go.agrees("harness.terminal_from_env", |set| {
        let terminal = with_env(set, || harness::terminal_from_env(&callers));
        format!(
            "{terminal} {}",
            harness::caller_env_keys(&callers).join(",")
        )
    });
}

fn headless_tasks(go: &mut Go) {
    go.agrees("headless.switch", |raw| {
        with_env(&format!("{}={raw}", headless::ENV_VAR), || {
            let parsed = headless::parse_switch(raw);
            let overrides = headless::environment_override();
            let said = format!(
                "{} {} {} {} {}",
                parsed == Some(true),
                parsed.is_some(),
                quote(overrides.as_deref().unwrap_or_default()),
                overrides.is_some(),
                headless::describe(),
            );
            headless::set_stored_enabled(false);
            let off = headless::describe();
            headless::set_stored_enabled(true);
            format!("{said} {off}")
        })
    });
    go.agrees("headless.refusal", |caller| {
        headless::refusal(caller).to_string()
    });
    go.agrees("headless.failed", |question| {
        let (stdout, stderr) = two(question);
        let stdout = stdout.replace("LONG", &"é".repeat(3000));
        let failure = headless::failed("", &stdout, stderr, "exit status 1".into());
        let result = failure.result;
        format!(
            "{}\n{}\n{}",
            failure.error, result.diagnostics, result.failure_output
        )
    });
    go.agrees("headless.environment", |question| {
        let env = headless::Env {
            names: vec!["CLAUDE_X".into()],
            prefixes: vec!["ANTHROPIC_".into()],
            extra: Some(Box::new(|filtered| {
                vec![format!("EXTRA={}", filtered.len())]
            })),
        };
        let user: Vec<String> = question.split('|').map(Into::into).collect();
        with_env("ATTN_WRAPPER_PATH=/bin/sh", || {
            here(|fs| env.environment(fs, &user))
        })
        .join("|")
    });
}

async fn no_task_runs_while_headless_work_is_off() {
    let folder = tempfile::tempdir().unwrap();
    let made = folder.path().join("made");
    let task = headless::TaskCommand {
        executable: "/usr/bin/touch".into(),
        args: vec![made.to_str().unwrap().into()],
        prompt: String::new(),
        work_dir: String::new(),
        provider: "Test".into(),
        env: headless::Env::default(),
        user_env: Vec::new(),
    };
    headless::set_stored_enabled(false);
    let ran =
        headless::run_command(&attn_rt::CancelCtx::background(), task, |_| String::new()).await;
    headless::set_stored_enabled(true);
    let refused = headless::refusal("Test headless task").to_string();
    assert_eq!(ran.ended.unwrap_err().error.to_string(), refused);
    assert!(!made.exists());
}
