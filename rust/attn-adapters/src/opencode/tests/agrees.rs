//! What this adapter answers, against the recorded answers.

use std::collections::BTreeMap;

use attn_foundation::unixsock::{SocketDirKind, socket_dir};
use attn_harness::harness::{
    AgentTools, Identified, LaunchOptions, LaunchRequest, OneShot, OneShotRequest, TurnUse, Voice,
};
use attn_harness::{Error, RawJson};
use attn_rt::golang::quote;
use serde::Deserialize;
use serde::de::DeserializeOwned;

use super::super::api::{CreateSession, Location, Message, ModelRef, Permission, everything};
use super::super::conversation::message_id;
use super::super::harness::{MACHINE_SCOPE, instructions_id, pinned_model, root_id};
use super::super::oneshot::extract_structured_json;
use super::super::transcript::message_events;
use super::*;

fn go<T: DeserializeOwned>(name: &str) -> T {
    let values = include_str!("../../../testdata/opencode.json");
    let mut values: Value = serde_json::from_str(values).unwrap();
    let name = values.get_mut(name).unwrap().take();
    serde_json::from_value(name).unwrap()
}

#[derive(Clone, Deserialize)]
struct Answer {
    status: u16,
    body: String,
}

type Answers = BTreeMap<String, VecDeque<Answer>>;

/// Gives the answers to a request line one after the other, and the last one from then on.
async fn plays(answers: &Answers) -> Arc<StandIn> {
    let answers = Mutex::new(answers.clone());
    StandIn::open(move |line| {
        let mut answers = answers.lock();
        let queued = answers.get_mut(line)?;
        let answer = match queued.len() {
            1 => queued[0].clone(),
            _ => queued.pop_front()?,
        };
        Some((answer.status, answer.body))
    })
    .await
}

fn or_error<T>(answer: &Result<T, Error>) -> String {
    match answer {
        Ok(_) => "ok".into(),
        Err(err) => format!("error: {err}"),
    }
}

fn played(state: &str) -> Stage {
    let stage = stage(state);
    let far = session("sess_far", "prof2", "");
    let sessions = &stage.host.sessions;
    sessions.all.lock().push(far);
    let elsewhere = (
        attn_harness::harness::SessionID::new("sess_far"),
        "ses_elsewhere".into(),
    );
    sessions.conversations.lock().extend([elsewhere]);
    let env = [
        "HOME=/home/u",
        "XDG_STATE_HOME=",
        "XDG_DATA_HOME=/data/u",
        "MISE_STATE_DIR=",
    ];
    *stage.host.env.lock() = env.map(String::from).to_vec();
    stage
}

fn placed(stage: &Stage, text: &str) -> String {
    let data = stage.host.data.path().to_str().unwrap();
    let dir = stage.opencode.0.profile_dir("prof1");
    let password = std::fs::read_to_string(format!("{dir}/password"));
    let text = match password {
        Ok(password) => text.replace(&password, "PASSWORD"),
        Err(_) => text.into(),
    };
    let sockets = socket_dir(SocketDirKind::OpenCodeView, data);
    text.replace(&sockets, "SOCKETS").replace(data, "DATA")
}

fn told(stage: &Stage) -> Vec<String> {
    let told = stage.host.told().into_iter();
    let read = |line: String| match line.split_once("does not parse") {
        Some((before, _)) => format!("{before}does not parse"),
        None => line,
    };
    told.map(read).collect()
}

#[tokio::test]
async fn names() {
    let stage = played(STATE_IDLE);
    let r = &stage.opencode.0;
    let pinned = |model, effort| match pinned_model(model, effort) {
        Ok(Some(model)) => format!("{}|{}|{}", model.provider, model.id, model.variant),
        other => or_error(&other),
    };
    let refused = |called: Identified| {
        let refusal = called.refusal.unwrap();
        let (code, message, fix) = (refusal.code, refusal.message, refusal.fix);
        format!("{}|{code}|{message}|{fix}", called.who)
    };
    let (subject, machine) = (tool_subject("prof1"), tool_subject(MACHINE_SCOPE));
    let (other, named) = (
        RawJson::new(r#"{"other":1}"#),
        RawJson::new(r#"{"ai.opencode/sessionID":" ses_x "}"#),
    );
    let who = stage.opencode.authenticate(&subject).unwrap();
    let nothing = SessionFacts::new(
        attn_harness::harness::SessionID::default(),
        ID,
        Kind::Terminal,
    );
    let nothing = stage.opencode.conversation(&nothing);
    let gone = ConversationRef {
        profile: MACHINE_SCOPE.into(),
        id: "ses_a".into(),
        ..ConversationRef::default()
    };
    let empty = StandIn::says(&[]).await;
    stage.attach(MACHINE_SCOPE, &empty, "opencode").await;
    let gone = stage.opencode.prepare(&stage.ctx, &gone).await.unwrap_err();
    assert!(super::super::is(&gone, Known::NotFound));
    let answers = [
        ("root", root_id("sess_1")),
        ("message", message_id("in_1")),
        ("instructions", instructions_id("ses_attn1")),
        ("socket", placed(&stage, &r.view_socket("term_1"))),
        ("launch file", placed(&stage, &r.launch_file("term_1"))),
        ("profile dir", placed(&stage, &r.profile_dir("prof1"))),
        ("machine dir", placed(&stage, &r.profile_dir(MACHINE_SCOPE))),
        ("server terminal", server_terminal("prof1").into_inner()),
        ("pinned", pinned("p/m/n", "high")),
        ("pinned nothing", pinned("", "")),
        ("pinned effort", pinned("", "high")),
        ("pinned no model", pinned("p/", "")),
        ("pinned quoted", pinned("\"q\"", "")),
        ("who", format!("{} {}", who.who, who.per_call)),
        (
            "unnamed",
            refused(stage.opencode.identify_call(&subject, &other).await),
        ),
        (
            "no session",
            refused(stage.opencode.identify_call(&machine, &named).await),
        ),
        ("no compaction", or_error(&nothing.can_compact().await)),
        ("missing", gone.to_string()),
    ];
    let answers = answers.map(|(name, answer)| (name.to_string(), answer));
    assert_eq!(BTreeMap::from(answers), go("names"));
}

#[derive(Deserialize)]
struct Requested {
    answers: Answers,
    asked: Vec<String>,
    got: String,
}

const ODD: &str = "ses a/b?c&d<é>%";

async fn request(name: &str, at: &Endpoint) -> String {
    let ctx = &CancelCtx::background();
    let message = |id: &str, text: &str, resume, delivery| Message {
        id: id.into(),
        text: text.into(),
        resume,
        delivery,
    };
    match name {
        "session" => or_error(&at.session(ctx, ODD).await),
        "session unauthorized" | "session failed" => or_error(&at.session(ctx, "ses_a").await),
        "create" => {
            let asked = CreateSession {
                id: "ses_a".into(),
                location: Location {
                    directory: "/a&b".into(),
                },
                model: Some(ModelRef {
                    provider: "p".into(),
                    id: "m".into(),
                    variant: String::new(),
                }),
                metadata: BTreeMap::from([("attn", "s".into())]),
                permissions: everything("deny"),
            };
            or_error(&at.create_session(ctx, &asked).await)
        }
        "archive" => or_error(&at.archive(ctx, "ses_a").await),
        "sessions" => {
            let listed = at.sessions(ctx, "parentID", "a b&").await;
            let ids: Vec<String> = listed.iter().flatten().map(|one| one.id.clone()).collect();
            format!("{} {}", or_error(&listed), ids.join(" "))
        }
        "delete" => or_error(&at.delete_session(ctx, "ses_a").await),
        "synthetic" => {
            let text = "a <b> & \u{2028} \"é\"";
            let message = message("msg_1", text, true, "steer");
            or_error(&at.synthetic(ctx, ODD, &message).await)
        }
        "prompt" => or_error(&at.prompt(ctx, "ses_a", &message("m", "t", false, "")).await),
        "permissions" => {
            let asked = at.permissions(ctx, "ses_a").await;
            format!("{} {}", or_error(&asked), asked.unwrap()[0].detail())
        }
        "allow once" => {
            let asked = Permission {
                id: "per/1".into(),
                session: ODD.into(),
                ..Permission::default()
            };
            or_error(&at.allow_once(ctx, &asked).await)
        }
        "interrupt" => {
            let interrupted = at.interrupt(ctx, "ses_a").await;
            format!("{} {}", or_error(&interrupted), interrupted.unwrap())
        }
        "messages" => or_error(&at.messages(ctx, "ses_a", "desc", "", "user", 2).await),
        "messages after" => or_error(&at.messages(ctx, "ses_a", "desc", "c=1&", "", 2).await),
        "models" => {
            let listed = super::super::harness::list_models(ctx, at).await;
            let answered = or_error(&listed);
            let models = listed.unwrap();
            let list = attn_rt::golang::json(&models.list).unwrap();
            format!("{answered} {list} {}", models.detail)
        }
        "reload" => or_error(&at.reload(ctx).await),
        name => panic!("Go asks {name}"),
    }
}

#[tokio::test]
async fn requests() {
    for (name, want) in go::<BTreeMap<String, Requested>>("requests") {
        let server = plays(&want.answers).await;
        let at = Endpoint {
            url: server.url.clone() + "/",
            ..server.at()
        };
        let wanted = want
            .got
            .replace("\"effort_levels\":null", "\"effort_levels\":[]");
        assert_eq!(request(&name, &at).await, wanted, "{name}");
        assert_eq!(server.asked(), want.asked, "{name}");
    }
}

#[test]
fn messages() {
    #[derive(Deserialize)]
    struct Read {
        message: String,
        events: String,
    }
    for want in go::<Vec<Read>>("messages") {
        let message = attn_rt::gojson::parse(want.message.as_bytes()).unwrap();
        let events = message_events("ses_root", &message);
        let events = events.map_or("open".into(), |events| {
            let lines = events.iter().map(|event| {
                format!(
                    "{} {} {} {} {} {} {}\n",
                    event.timestamp,
                    event.kind.as_str(),
                    quote(&event.role),
                    quote(&event.text),
                    event.tool_name,
                    event.tool_call_id,
                    event.is_error
                )
            });
            lines.collect::<String>()
        });
        assert_eq!(events, want.events, "{}", want.message);
    }
}

#[test]
fn extractions() {
    #[derive(Deserialize)]
    struct Extraction {
        text: String,
        schema: String,
        found: bool,
        json: String,
    }
    for want in go::<Vec<Extraction>>("extractions") {
        let found = extract_structured_json(&want.text, &want.schema);
        let expected = want.found.then_some(&want.json[..]);
        assert_eq!(found, expected, "{:?} as {}", want.text, want.schema);
    }
}

#[derive(Deserialize)]
struct Launched {
    conversation: String,
    model: String,
    effort: String,
    prompt: String,
    off: bool,
    tools: bool,
    answers: Answers,
    asked: Vec<String>,
    started: Vec<String>,
    command: Vec<String>,
    failure: String,
}

fn without_instructions(asked: &str) -> String {
    const GIVEN: &str = "/synthetic application/json ";
    const TEXT: &str = r#","text":""#;
    if let Some((_, body)) = asked.split_once(GIVEN)
        && let (Some(start), Some(end)) = (body.find(TEXT), body.rfind(r#"","resume":false}"#))
    {
        let head = &asked[..asked.len() - body.len()];
        let (start, end) = (&body[..start + TEXT.len()], &body[end..]);
        return format!("{head}{start}INSTRUCTIONS{end}");
    }
    asked.into()
}

#[tokio::test]
async fn launches() {
    for (name, want) in go::<BTreeMap<String, Launched>>("launches") {
        let stage = played(STATE_IDLE);
        let server = plays(&want.answers).await;
        let on = (!want.off).to_string();
        let on = ("opencode_terminal_enabled".into(), on);
        stage.host.settings.lock().extend([on]);
        *stage.host.server_tools.lock() = want.tools.then(|| AgentTools {
            url: "http://127.0.0.1:1/mcp?a=1&b=2".into(),
            credential: "credential of ".into(),
            ..AgentTools::default()
        });
        let plugin = |name: &str| McpServer {
            name: name.into(),
            ..McpServer::default()
        };
        let pair = |name: &str, value: &str| (name.to_string(), value.to_string());
        *stage.host.mcp_servers.lock() = vec![
            McpServer {
                url: "http://never".into(),
                ..plugin("Attn")
            },
            McpServer {
                url: "https://far/v1?a&b".into(),
                headers: BTreeMap::from([pair("X-Key", "Bearer ${KEY}")]),
                ..plugin("far")
            },
            McpServer {
                command: "near".into(),
                args: vec!["-x".into()],
                env: BTreeMap::from([pair("B", "2"), pair("A", "${A}")]),
                ..plugin("near")
            },
            plugin("neither"),
        ];
        stage.starts_at("prof1", &server.url);
        let request = LaunchRequest {
            terminal: attn_harness::harness::TerminalID::new("term_1"),
            profile: "prof1".into(),
            dir: "/work/".into(),
            conversation: want.conversation,
            initial_prompt: want.prompt,
            options: LaunchOptions {
                model: want.model.into(),
                effort: want.effort,
                ..LaunchOptions::default()
            },
            ..LaunchRequest::new(
                attn_harness::harness::Reason::Start,
                attn_harness::harness::SessionID::new("sess_1"),
            )
        };
        let command = stage.opencode.launch(&stage.ctx, request).await;
        assert_eq!(or_error(&command), want.failure, "{name}");
        let mut words = Vec::new();
        if let Ok(command) = command {
            let launch = std::fs::read_to_string(stage.opencode.0.launch_file("term_1")).unwrap();
            words.extend(command.argv);
            words.extend(command.env);
            words.extend([
                command.executable,
                command.dir,
                command.login_shell.to_string(),
            ]);
            for word in &mut words {
                let named = word.replace(&launch, "LAUNCH").replace(&server.url, "URL");
                *word = placed(&stage, &named);
            }
        }
        assert_eq!(words, want.command, "{name}");
        let started = std::mem::take(&mut *stage.host.terminals.started.lock());
        let started = started.into_iter().flat_map(|spec| {
            let named = [
                spec.id.into_inner(),
                spec.agent,
                spec.label,
                spec.dir,
                spec.executable,
            ];
            named.into_iter().chain(spec.argv).chain(spec.env)
        });
        let started: Vec<String> = started.map(|word| placed(&stage, &word)).collect();
        assert_eq!(started, want.started, "{name}");
        let asked = server.asked();
        let asked: Vec<String> = asked
            .iter()
            .map(|line| without_instructions(line))
            .collect();
        assert_eq!(asked, want.asked, "{name}");
    }
}

#[tokio::test]
async fn follows() {
    #[derive(Deserialize)]
    struct Followed {
        working: bool,
        yolo: bool,
        compact: BTreeMap<String, String>,
        answers: Answers,
        events: Vec<String>,
        told: Vec<Vec<String>>,
        asked: Vec<String>,
    }
    for (name, want) in go::<BTreeMap<String, Followed>>("follows") {
        let stage = played(if want.working {
            STATE_WORKING
        } else {
            STATE_IDLE
        });
        let server = plays(&want.answers).await;
        if want.yolo {
            stage
                .host
                .sessions
                .unprompted
                .lock()
                .insert(attn_harness::harness::SessionID::new("sess_1"));
        }
        let attached = stage.attach("prof1", &server, "opencode").await;
        for (conversation, input) in &want.compact {
            stage.compacting(conversation, "sess_1", input);
        }
        let mut follower = stage.follower(&attached, server.at());
        let mut wanted = want.told.iter();
        for event in &want.events {
            let read = attn_rt::gojson::parse(event.as_bytes()).unwrap();
            follower.handle(&stage.ctx, read).await;
            assert_eq!(&told(&stage), wanted.next().unwrap(), "{name}: {event}");
        }
        follower.server_gone().await;
        assert_eq!(&told(&stage), wanted.next().unwrap(), "{name}, at its end");
        assert_eq!(server.asked(), want.asked, "{name}");
    }
}

#[tokio::test]
async fn deliveries() {
    #[derive(Deserialize)]
    struct Delivered {
        compact: bool,
        user: bool,
        turn: u8,
        asks: bool,
        answers: Answers,
        asked: Vec<String>,
        told: Vec<String>,
        got: String,
    }
    for (name, want) in go::<BTreeMap<String, Delivered>>("deliveries") {
        let stage = played(STATE_IDLE);
        let server = plays(&want.answers).await;
        stage.attach("prof1", &server, "opencode").await;
        let input = Input {
            id: "in_1".into(),
            text: "do <it>".into(),
            voice: if want.user { Voice::User } else { Voice::Attn },
            turn: [TurnUse::Queue, TurnUse::Steer, TurnUse::Interrupt][want.turn as usize],
            pending_approval: want.asks,
            ..Input::default()
        };
        let conversation = stage.conversation();
        let custody = match want.compact {
            true => conversation.compact(&stage.ctx, input).await,
            false => conversation.deliver(&stage.ctx, input).await,
        };
        let pending = stage.opencode.0.compacted("ses_root").unwrap_or_default();
        let got = format!(
            "{} {} {} at={} pending={}",
            custody.outcome as u8,
            quote(&custody.reason),
            custody.took_as as u8,
            custody.at.is_some(),
            pending.input
        );
        assert_eq!(got, want.got, "{name}");
        assert_eq!(server.asked(), want.asked, "{name}");
        assert_eq!(told(&stage), want.told, "{name}");
    }
}

#[tokio::test]
async fn one_shots() {
    #[derive(Deserialize)]
    struct Asked {
        system: String,
        input: String,
        schema: String,
        model: String,
        effort: String,
        dir: String,
        answers: Answers,
        asked: Vec<String>,
        got: String,
    }
    for (name, want) in go::<BTreeMap<String, Asked>>("one shots") {
        let stage = played(STATE_IDLE);
        let server = plays(&want.answers).await;
        stage.attach("prof1", &server, "/bin/opencode").await;
        let request = OneShotRequest {
            profile: "prof1".into(),
            model: want.model,
            effort: want.effort,
            system: want.system,
            input: want.input,
            schema: RawJson::new(want.schema),
            dir: want.dir,
            ..OneShotRequest::default()
        };
        let (failure, result) = match stage.opencode.run(&stage.ctx, request).await {
            Ok(result) => ("ok".to_string(), result),
            Err(failed) => (format!("error: {}", failed.error), *failed.result),
        };
        let usage = result.usage;
        let got = format!(
            "{failure}: {} {} {} {} {} {} {} {} {} {}",
            result.model,
            quote(&result.text),
            result.structured.text(),
            quote(&result.failure_output),
            usage.tokens_in,
            usage.tokens_out,
            usage.cache_read,
            usage.cache_write,
            usage.cost_usd,
            usage.turns
        );
        assert_eq!(got, want.got, "{name}");
        let asked = server.asked();
        let asked: Vec<String> = asked.iter().map(|line| placed(&stage, line)).collect();
        assert_eq!(asked, want.asked, "{name}");
    }
}

#[tokio::test]
async fn routes() {
    #[derive(Deserialize)]
    struct Routed {
        method: String,
        path: String,
        launch: String,
        body: String,
        answers: Answers,
        status: u16,
        said: String,
        told: Vec<String>,
        shows: String,
    }
    for (name, want) in go::<BTreeMap<String, Routed>>("routes") {
        let stage = played(STATE_IDLE);
        let server = plays(&want.answers).await;
        stage.attach("prof1", &server, "opencode").await;
        let r = &stage.opencode.0;
        let socket = r.open_view("term_1", "prof1", "ses_1", "launch1").await;
        let request = format!("{} {}", want.method, want.path);
        let (status, mut said) = report(&socket.unwrap(), &request, &want.launch, &want.body).await;
        if status == 400 {
            said.clear();
        }
        assert_eq!((status, said), (want.status, want.said), "{name}");
        assert_eq!(told(&stage), want.told, "{name}");
        assert_eq!(r.views.lock()["term_1"].shows, want.shows, "{name}");
    }
}
