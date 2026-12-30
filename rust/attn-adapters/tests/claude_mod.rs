//! What a session's mod and attn say to each other, step by step against the recorded ones.
#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]
#![expect(clippy::unwrap_used, reason = "integration test helpers")]

mod world;

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use attn_adapters::claude::ClaudeHarness;
use attn_harness::harness::*;
use attn_protocol::InboxRingRecord;
use attn_rt::CancelCtx;
use serde::Deserialize;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::UnixStream;
use tokio::task::JoinHandle;
use world::clock::StepClock;
use world::{World, shown_error, soon, world, write};

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Step {
    r#do: String,
    r#as: String,
    at: String,
    body: String,
    input: Option<Given>,
    arms: String,
    answer: String,
    said: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct Given {
    text: String,
    user: bool,
    turn: u8,
    ring: String,
    pending_approval: bool,
    asked_in_turn: bool,
}

impl Given {
    fn input(&self, id: &str) -> Input {
        Input {
            id: id.into(),
            text: self.text.clone(),
            voice: match self.user {
                true => Voice::User,
                false => Voice::Attn,
            },
            turn: [TurnUse::Queue, TurnUse::Steer, TurnUse::Interrupt][usize::from(self.turn)],
            ring: (!self.ring.is_empty()).then(|| InboxRingRecord {
                address: self.ring.clone(),
                authorized_seeds: Some(vec!["s-<1>".into()]),
                ..InboxRingRecord::default()
            }),
            pending_approval: self.pending_approval,
            asked_in_turn: self.asked_in_turn,
            ..Input::default()
        }
    }
}

async fn request(socket: String, method: String, path: String, body: String) -> String {
    let mut mod_side = UnixStream::connect(socket).await.unwrap();
    let length = body.len();
    let head = format!(
        "{method} {path} HTTP/1.1\r\nHost: attn\r\nConnection: close\r\nContent-Length: {length}\r\n\r\n"
    );
    mod_side.write_all((head + &body).as_bytes()).await.unwrap();
    let mut answer = String::new();
    if mod_side.read_to_string(&mut answer).await.is_err() || answer.is_empty() {
        return "hung up".into();
    }
    let (head, body) = answer.split_once("\r\n\r\n").unwrap();
    format!("{} {body}", head.split(' ').nth(1).unwrap())
}

struct Mods {
    world: Arc<World>,
    clock: StepClock,
    adapter: ClaudeHarness,
    polls: HashMap<String, JoinHandle<String>>,
    inputs: HashMap<String, JoinHandle<Custody>>,
}

fn session(terminal: &str) -> SessionFacts {
    SessionFacts {
        terminal: attn_harness::harness::TerminalID::new(terminal),
        ..SessionFacts::new(
            attn_harness::harness::SessionID::new(format!("session-of-{terminal}")),
            "claude",
            Kind::Terminal,
        )
    }
}

impl Mods {
    async fn take(&mut self, step: &Step) -> String {
        let ctx = CancelCtx::background();
        let (named, at) = (step.r#as.clone(), step.at.clone());
        match &*step.r#do {
            "poll" => {
                let path = format!("/claude/next?{at}");
                let poll = request(self.world.socket(), "GET".into(), path, String::new());
                self.polls.insert(named, tokio::spawn(poll));
            }
            "reply" => return self.polls.remove(&named).unwrap().await.unwrap(),
            "hangup" => {
                let poll = self.polls.remove(&named).unwrap();
                poll.abort();
                assert!(poll.await.unwrap_err().is_cancelled());
            }
            "send" => {
                let (method, path) = at.split_once(' ').unwrap();
                let (method, path) = (method.into(), path.into());
                let answer = request(self.world.socket(), method, path, step.body.clone()).await;
                return match named == "damaged" && answer.starts_with("400") {
                    true => "400".into(),
                    false => answer,
                };
            }
            "deliver" | "compact" => {
                let conversation = self.adapter.conversation(&session(&at));
                let input = step.input.as_ref().unwrap().input(&named);
                let compacts = step.r#do == "compact";
                let handed = tokio::spawn(async move {
                    match compacts {
                        true => conversation.compact(&ctx, input).await,
                        false => conversation.deliver(&ctx, input).await,
                    }
                });
                self.inputs.insert(named, handed);
            }
            "custody" => {
                let custody = self.inputs.remove(&named).unwrap().await.unwrap();
                let (outcome, no_time) = (custody.outcome as i32, custody.at.is_none());
                return format!("{outcome}|{no_time}|{}", custody.reason);
            }
            "advance" => self.clock.advance(&at).await,
            "reported" => self.world.report(&named),
            "reach" => {
                let channel = self.adapter.channel().unwrap();
                let reach = channel.reach(&ctx, &session(&at)).await;
                return format!("{}|{}", reach.up, reach.reason);
            }
            "can_compact" => {
                let conversation = self.adapter.conversation(&session(&at));
                return shown_error(&conversation.can_compact().await);
            }
            "launch" => {
                let req = LaunchRequest {
                    terminal: attn_harness::harness::TerminalID::new(at),
                    dir: "/work".into(),
                    ..LaunchRequest::new(Reason::Start, attn_harness::harness::SessionID::default())
                };
                let launched = self.adapter.launch(&ctx, req).await;
                return self.world.shown(&shown_error(&launched));
            }
            "recover" => self.adapter.recover(&ctx, RecoverPoint::Monitors).await,
            "stop" => {
                self.adapter.stop().await;
                let socket = self.world.socket();
                assert!(!Path::new(&socket).parent().unwrap().exists());
            }
            other => panic!("no step {other:?}"),
        }
        String::new()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_mod_and_attn_answer_each_other_as_with_go() {
    let steps: Vec<Step> =
        serde_json::from_str(include_str!("../testdata/claude_mod.json")).unwrap();
    let clock = StepClock::start();
    let world = world(clock.clock()).await;
    let version = world.stand_in(&[]).join("version");
    write(&version, "2.1.360 (Claude Code)\n", 0o600);
    let adapter = ClaudeHarness::new(world.clone());
    adapter.start(&CancelCtx::background()).await.unwrap();
    let mut mods = Mods {
        world: world.clone(),
        clock,
        adapter,
        polls: HashMap::new(),
        inputs: HashMap::new(),
    };
    for (at, step) in steps.iter().enumerate() {
        let case = format!("step {at}: {step:?}");
        let armings = mods.clock.armings(&step.arms).await;
        let answer = soon(&case, mods.take(step)).await;
        assert_eq!(answer, step.answer, "{case}");
        if !step.arms.is_empty() {
            soon(&case, mods.clock.armed_since(&step.arms, armings)).await;
        }
        mods.clock.settled().await;
        assert_eq!(world.said(step.said.len()).await, step.said, "{case}");
    }
}
