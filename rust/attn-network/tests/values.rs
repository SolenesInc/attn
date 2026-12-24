//! What this crate answers, against what Go answered (`internal/rustvalues`).
#![allow(clippy::disallowed_methods, clippy::disallowed_types)]

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io::Read;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use attn_network::acp::{self, Decoded};
use attn_network::codenav::{self, Answer, Definitions, Host, Key, Manager, Question, Worktree};
use attn_network::download::{self, Archive};
use attn_network::enrollment::{self, Home};
use attn_network::http::Proxies;
use attn_network::json::read_object;
use attn_network::mcpserver::{self, Annotations, Content, Schema, Server, Tool};
use attn_network::probetui::{self, Style};
use attn_network::{artifactsnap, codexshared, desktopentry, tooldetect};
use attn_rt::clock::FuncTimer;
use attn_rt::files::here;
use attn_rt::golang::json;
use attn_rt::{BoxFuture, CancelCtx, Lifetime, clock};
use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use futures_util::{SinkExt, StreamExt};
use hyper::Request;
use parking_lot::Mutex;
use regex::Regex;
use reqwest::Url;
use serde::Deserialize;
use serde_json::value::RawValue;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, UnixStream};
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message as Sent;
use tokio_tungstenite::tungstenite::protocol::Role;

type Answers = BTreeMap<String, String>;

struct Go {
    values: BTreeMap<String, Answers>,
    differences: Vec<String>,
}

impl Go {
    fn asked(&mut self, name: &str) -> Answers {
        let asked = self.values.remove(name);
        asked.unwrap_or_else(|| panic!("Go prints no {name}"))
    }

    fn agrees(&mut self, name: &str, mut answer: impl FnMut(&str) -> String) {
        for (question, want) in self.asked(name) {
            let answered = answer(&question);
            self.compare(name, &question, &answered, &want);
        }
    }

    fn compare(&mut self, name: &str, question: &str, answered: &str, want: &str) {
        if answered != want {
            let difference = format!("{name} of {question}\nGo:   {want}\nRust: {answered}");
            self.differences.push(difference);
        }
    }

    async fn agrees_soon<F: Future<Output = String>>(
        &mut self,
        name: &str,
        answer: impl Fn(String) -> F,
    ) {
        for (question, want) in self.asked(name) {
            let answered = answer(question.clone()).await;
            self.compare(name, &question, &answered, &want);
        }
    }
}

fn two(question: &str) -> (&str, &str) {
    question.split_once('|').unwrap_or((question, ""))
}

fn or<T: ToString, E: ToString>(answer: Result<T, E>) -> String {
    match answer {
        Ok(value) => value.to_string(),
        Err(err) => format!("error: {}", err.to_string()),
    }
}

#[tokio::test]
async fn the_network_packages_answer_as_go_does() {
    unsafe { libc::umask(0o022) };
    let values = include_str!("../testdata/values.json");
    let mut go = Go {
        values: serde_json::from_str(values).unwrap(),
        differences: Vec::new(),
    };
    enrollments(&mut go);
    agent_protocol(&mut go);
    tool_server(&mut go).await;
    tools(&mut go);
    codex_proxy(&mut go).await;
    screens(&mut go).await;
    downloads(&mut go).await;
    proxies(&mut go);
    snapshots(&mut go);
    navigation(&mut go).await;
    let left: Vec<_> = go.values.keys().collect();
    assert!(left.is_empty(), "nothing compares {left:?}");
    let differences = go.differences;
    assert!(differences.is_empty(), "{}", differences.join("\n\n"));
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct EnrollmentStep {
    #[serde(deserialize_with = "attn_rt::golang::zero_if_null")]
    files: BTreeMap<String, String>,
    op: String,
    home: AskedHome,
    machine: String,
    dial: String,
    #[serde(rename = "HomeID")]
    home_id: String,
}

#[derive(Deserialize)]
struct AskedHome {
    #[serde(rename = "ID")]
    id: String,
    #[serde(rename = "DaemonID")]
    daemon_id: String,
    #[serde(rename = "Name")]
    name: String,
    #[serde(rename = "MachineID")]
    machine_id: String,
}

fn enrollments(go: &mut Go) {
    let kept = [("d-", "1"), ("d-", "2"), ("h-", "3"), ("h-", "4")];
    let kept = kept.map(|(prefix, digit)| format!("{prefix}{}", digit.repeat(32)));
    let recorded = Regex::new(r#""recorded_at": "20[^"]*""#).unwrap();
    let made = Regex::new("(d|h)-[0-9a-f]{32}").unwrap();
    go.agrees("enrollment", |question| {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_str().unwrap();
        let steps: Vec<EnrollmentStep> = serde_json::from_str(question).unwrap();
        let told = steps.into_iter().map(|step| {
            for (name, content) in &step.files {
                fs::write(dir.path().join(name), content).unwrap();
            }
            let (status, outcome) = enrolled(root, &step, &kept[0]);
            let record = dir.path().join(enrollment::RECORD_FILE_NAME);
            let record = fs::read_to_string(record).unwrap_or_default();
            let attic = Home {
                id: kept[3].clone(),
                name: "Attic".into(),
                ..Home::default()
            };
            let unread = Regex::new("expected [a-z]+ at line .*").unwrap();
            let refusal = or(outcome.map(|()| ""));
            let refusal = unread.replace(&refusal, "UNREADABLE");
            let parts = [
                step.op.clone(),
                refusal.into_owned(),
                json(&status).unwrap(),
                status.describe(),
                status.copied_from().into(),
                format!("{} {}", status.awaits_home_id(), status.adopting()),
                or(status.check_home(&attic).map(|()| "")),
                recorded
                    .replace_all(&record, r#""recorded_at": "NOW""#)
                    .into_owned(),
            ];
            parts.join("|")
        });
        let text = told.collect::<Vec<_>>().join("\n").replace(root, "ROOT");
        let masked = made.replace_all(&text, |found: &regex::Captures| {
            if kept.iter().any(|kept| *kept == found[0]) {
                found[0].to_string()
            } else {
                format!("{}-MADE", &found[1])
            }
        });
        masked.into_owned()
    });
    go.agrees("enrollment.sent", |question| {
        or(serde_json::from_str::<enrollment::Status>(question)
            .map(|status| json(&status).unwrap()))
    });
}

fn enrolled(
    root: &str,
    step: &EnrollmentStep,
    daemon_id: &str,
) -> (enrollment::Status, Result<(), enrollment::Error>) {
    let named = |id| enrollment::Status {
        daemon_id: id,
        ..enrollment::Status::default()
    };
    let home = Home {
        id: step.home.id.clone(),
        daemon_id: step.home.daemon_id.clone(),
        name: step.home.name.clone(),
        machine_id: step.home.machine_id.clone(),
    };
    here(|fs| {
        match &step.op[..] {
            "daemon_id" => enrollment::ensure_daemon_id(fs, root).map(named),
            "read_daemon_id" => enrollment::read_daemon_id(fs, root).map(named),
            "ensure" => enrollment::ensure(fs, root, daemon_id),
            "load" => match enrollment::load(fs, root) {
                (status, Ok(())) => Ok(status),
                (status, Err(err)) => return (status, Err(err)),
            },
            "record_home" => enrollment::record_home(fs, root, &home, &step.machine, &step.dial),
            "leave" => enrollment::leave(fs, root, &step.home_id),
            _ => enrollment::record_machine_id(fs, root, &step.machine),
        }
        .map_or_else(
            |err| (enrollment::Status::default(), Err(err)),
            |status| (status, Ok(())),
        )
    })
}

fn canonical(value: &impl serde::Serialize) -> String {
    json(&tidied(serde_json::to_value(value).unwrap())).unwrap()
}

/// As Go's test tidies: without what is null and without empty lists. Go reads every number as a float.
fn tidied(value: Value) -> Value {
    match value {
        Value::Object(members) => {
            let members = members
                .into_iter()
                .map(|(name, member)| (name, tidied(member)));
            Value::Object(members.filter(|(_, member)| !member.is_null()).collect())
        }
        Value::Array(members) if members.is_empty() => Value::Null,
        Value::Array(members) => members.into_iter().map(tidied).collect(),
        Value::Number(number) => match number.as_f64() {
            Some(float) if float.fract() == 0.0 && float.abs() < 1e15 => json!(float as i64),
            Some(float) => json!(float),
            None => Value::Number(number),
        },
        value => value,
    }
}

type Calls = HashMap<String, String>;

fn agent_protocol(go: &mut Go) {
    let journals = recorded_journals();
    go.agrees("acp.journals", |name| {
        let (mut sum, mut calls, mut lines) = (Sha256::new(), Calls::new(), 0);
        for line in journals[name].split('\n') {
            let fields: Vec<&str> = line.splitn(3, ' ').collect();
            let text = match fields[..] {
                ["<", _, text] => text,
                [">", _, text] => text.split_once(' ').unwrap().1,
                _ => continue,
            };
            sum.update(reread(text, &mut calls) + "\n");
            lines += 1;
        }
        let sum: String = sum.finalize().iter().map(|b| format!("{b:02x}")).collect();
        format!("{lines} {sum}")
    });
    go.agrees("acp.lines", |line| {
        let calls = [
            ("1", acp::METHOD_SESSION_PROMPT),
            ("2", acp::METHOD_SESSION_NEW),
        ];
        let calls = calls.map(|(id, method)| (id.into(), method.into()));
        reread(line, &mut calls.into())
    });
    go.agrees("acp.written", |what| or(written(what)));
}

fn written(what: &str) -> Result<String, String> {
    let session_id = || "s".to_string();
    match what {
        "request" => {
            let params = acp::PromptParams {
                session_id: session_id(),
                prompt: vec![
                    acp::ContentBlock::text("a <b>"),
                    acp::ContentBlock::image("image/png", "aGk="),
                ],
            };
            acp::request(7, acp::METHOD_SESSION_PROMPT, &params)
        }
        "notification" => {
            let params = acp::CancelParams {
                session_id: session_id(),
            };
            acp::notification(acp::METHOD_SESSION_CANCEL, &params)
        }
        "result" => {
            let id = serde_json::from_str(r#""four""#).unwrap();
            acp::result(&id, &json!({"outcome": {"outcome": "cancelled"}}))
        }
        "error" => acp::error_reply(&acp::Id::number(4), -32601, "no \"x\""),
        "load" => {
            let pair = |name: &str, value: &str| (name.to_string(), value.to_string());
            let ((env, env_value), (header, header_value)) = (pair("K", "V"), pair("A", "B"));
            let started = acp::McpServer {
                name: "n".into(),
                command: "c".into(),
                args: vec!["a".into()],
                env: vec![acp::EnvVar {
                    name: env,
                    value: env_value,
                }],
                ..Default::default()
            };
            let called = acp::McpServer {
                kind: "http".into(),
                name: "h".into(),
                url: "http://x".into(),
                headers: vec![acp::HttpHeader {
                    name: header,
                    value: header_value,
                }],
                ..Default::default()
            };
            let params = acp::LoadSessionParams {
                session_id: session_id(),
                cwd: "/w".into(),
                mcp_servers: vec![started, called],
                ..Default::default()
            };
            acp::request(1, acp::METHOD_SESSION_LOAD, &params)
        }
        _ => Ok(acp::result(&acp::Id::default(), &1).is_err().to_string()),
    }
}

fn recorded_journals() -> BTreeMap<String, String> {
    let packed = "../../internal/harness/internal/acp/testdata/spike-journals.tar.gz";
    let packed = fs::File::open(packed).unwrap();
    let mut files = tar::Archive::new(flate2::read::GzDecoder::new(packed));
    let mut journals = BTreeMap::new();
    for file in files.entries().unwrap() {
        let mut file = file.unwrap();
        let path = file.path().unwrap().into_owned();
        if path.extension().is_some_and(|ext| ext == "journal") {
            let mut content = String::new();
            file.read_to_string(&mut content).unwrap();
            let name = path.file_stem().unwrap().to_str().unwrap();
            journals.insert(name.to_string(), content);
        }
    }
    journals
}

/// A line as the types read and write it. `calls` holds the methods of the requests so far.
fn reread(line: &str, calls: &mut Calls) -> String {
    let Ok(m) = acp::Message::parse(line.as_bytes()) else {
        return "unreadable".into();
    };
    let mut told = vec![
        json!(m.is_request()),
        json!(m.is_notification()),
        json!(m.is_response()),
        json!(m),
    ];
    fn kept<T: serde::Serialize, E>(read: Result<T, E>) -> Value {
        read.map_or(json!("unreadable"), |read| json!(read))
    }
    let id = m.id.as_ref().map(ToString::to_string).unwrap_or_default();
    if m.is_request() {
        calls.insert(id.clone(), m.method.clone());
    }
    if m.is_response() {
        let method = calls.get(&id).map_or("", String::as_str);
        told.extend(match method {
            acp::METHOD_INITIALIZE => Some(kept(m.decode_result::<acp::InitializeResult>())),
            acp::METHOD_SESSION_NEW => Some(kept(m.decode_result::<acp::NewSessionResult>())),
            acp::METHOD_SESSION_LOAD | acp::METHOD_SESSION_RESUME => {
                Some(kept(m.decode_result::<acp::LoadSessionResult>()))
            }
            acp::METHOD_SET_CONFIG_OPTION => {
                Some(kept(m.decode_result::<acp::SetConfigOptionResult>()))
            }
            acp::METHOD_SESSION_PROMPT => Some(kept(m.decode_result::<acp::PromptResult>())),
            _ => None,
        });
        return canonical(&told);
    }
    match &m.method[..] {
        acp::METHOD_INITIALIZE => told.push(kept(m.decode_params::<acp::InitializeParams>())),
        acp::METHOD_SESSION_NEW => told.push(kept(m.decode_params::<acp::NewSessionParams>())),
        acp::METHOD_SESSION_LOAD | acp::METHOD_SESSION_RESUME => {
            told.push(kept(m.decode_params::<acp::LoadSessionParams>()));
        }
        acp::METHOD_SESSION_PROMPT => told.push(kept(m.decode_params::<acp::PromptParams>())),
        acp::METHOD_SET_CONFIG_OPTION => {
            told.push(kept(m.decode_params::<acp::SetConfigOptionParams>()));
        }
        acp::METHOD_REQUEST_PERMISSION => {
            told.push(kept(m.decode_params::<acp::RequestPermissionParams>()));
        }
        acp::METHOD_SESSION_UPDATE => {
            let sent = m.decode_params::<acp::SessionNotification>();
            told.push(kept(sent.as_ref()));
            match sent.unwrap_or_default().update.decode() {
                Err(_) => told.push(json!("unreadable")),
                Ok(None) => told.push(Value::Null),
                Ok(Some(update)) => told.extend(shown(&update)),
            }
        }
        _ => {}
    }
    canonical(&told)
}

fn shown(update: &Decoded) -> Vec<Value> {
    match update {
        Decoded::Chunk(update) => vec![json!(update)],
        Decoded::ToolCall(call) => {
            vec![
                json!(call),
                json!(call.ended()),
                json!(call.background_task()),
            ]
        }
        Decoded::Plan(update) => vec![json!(update)],
        Decoded::Usage(usage) => vec![json!(usage), json!(usage.model())],
        Decoded::SessionInfo(update) => vec![json!(update)],
        Decoded::ConfigOption(update) => vec![json!(update)],
        Decoded::CurrentMode(update) => vec![json!(update)],
        Decoded::AvailableCommands(update) => vec![json!(update)],
        Decoded::Compaction(update) => vec![json!(update)],
    }
}

fn raw<T: serde::de::DeserializeOwned>(text: &str) -> T {
    serde_json::from_str(text).unwrap()
}

async fn tool_server(go: &mut Go) {
    let every_keyword = go.asked("mcpserver.every_keyword").remove("").unwrap();
    let schema = Schema::parse(&raw(&every_keyword)).unwrap();
    let checked = |schema: &Schema, arguments: &str| {
        or(schema.validate(&raw(arguments)).map(|()| "accepted"))
    };
    go.agrees("mcpserver.validate", |arguments| {
        checked(&schema, arguments)
    });
    go.agrees("mcpserver.schema", |text| {
        Schema::parse(&raw(text)).is_ok().to_string()
    });
    go.agrees("mcpserver.whole_numbers", |arguments| {
        if arguments.is_empty() {
            let nothing = schema.whole_numbers_as_text(&Default::default());
            return nothing.text().into();
        }
        schema.whole_numbers_as_text(&raw(arguments)).text().into()
    });

    #[derive(Deserialize)]
    struct Catalog {
        tools: Vec<Tool>,
    }
    let catalog = include_str!("../../../internal/daemon/agent_tools_generated.json");
    let catalog: Catalog = raw(catalog);
    let schemas = catalog.tools.into_iter().map(|tool| {
        let schema = Schema::parse(&tool.input_schema).unwrap();
        (tool.name, schema)
    });
    let schemas: HashMap<String, Schema> = schemas.collect();
    go.agrees("mcpserver.catalog", |question| {
        let (tool, arguments) = two(question);
        checked(&schemas[tool], arguments)
    });

    let say = Tool {
        name: "say".into(),
        title: "Say".into(),
        description: "says <it>".into(),
        input_schema: raw(r#"{ "type": "object" }"#),
        annotations: Some(Annotations {
            read_only_hint: true,
            ..Annotations::default()
        }),
        meta: raw(r#"{"a":1}"#),
    };
    let draw = Tool {
        name: "draw".into(),
        input_schema: raw("{}"),
        ..Tool::default()
    };
    let not_served = |tool: &str| format!("nobody serves {tool}");
    let server = &Server::new("attn", "1.2", vec![say, draw], not_served);
    go.agrees_soon("mcpserver.serve", |question| async move {
        let (method, rest) = two(&question);
        let (content_type, body) = two(rest);
        let request = Request::builder()
            .method(method)
            .header("content-type", content_type)
            .body(body.to_string())
            .unwrap();
        let instructions = || "Be <kind>.".to_string();
        let served = server.serve(request, instructions, |tool, arguments, meta| async move {
            if tool == "draw" {
                let image = Content::Image {
                    data: b"PNG".to_vec(),
                    mime_type: "image/png".into(),
                };
                return mcpserver::Answer {
                    content: vec![image],
                    is_error: true,
                };
            }
            let text = tool + arguments.text() + meta.text();
            mcpserver::Answer {
                content: vec![Content::Text { text }],
                is_error: false,
            }
        });
        let served = served.await;
        let header = |name: &str| {
            let value = served.response.headers().get(name);
            value.map_or("", |value| value.to_str().unwrap())
        };
        let status = served.response.status();
        let told = [
            status.as_str(),
            header("allow"),
            header("content-type"),
            header("x-content-type-options"),
            &served.method,
            served.response.body(),
        ];
        told.join("|")
    })
    .await;
}

fn tools(go: &mut Go) {
    #[derive(Deserialize)]
    struct Used<'a> {
        #[serde(rename = "tool_name")]
        name: String,
        #[serde(borrow, rename = "tool_input")]
        input: Option<&'a RawValue>,
        #[serde(borrow, rename = "tool_output")]
        output: Option<&'a RawValue>,
        cwd: String,
        home: String,
    }
    fn text(raw: Option<&RawValue>) -> &str {
        raw.map_or("null", RawValue::get)
    }
    go.agrees("tooldetect.markdown", |question| {
        let used: Used = serde_json::from_str(question).unwrap();
        let input = text(used.input).as_bytes();
        tooldetect::markdown_edits(&used.name, input, &used.cwd, &used.home).join("|")
    });
    go.agrees("tooldetect.pull_requests", |question| {
        let used: Used = serde_json::from_str(question).unwrap();
        let input = text(used.input).as_bytes();
        tooldetect::pull_requests_created(&used.name, input, text(used.output)).join("|")
    });
    go.agrees("tooldetect.files", |paths| {
        let paths: Vec<String> = paths.split('|').map(Into::into).collect();
        tooldetect::markdown_files(&paths, "/work", "/home/me").join("|")
    });
    go.agrees("desktopentry.render", |question| {
        let asked: BTreeMap<String, String> = raw(question);
        let field = |name: &str| asked.get(name).cloned().unwrap_or_default();
        let entry = desktopentry::Entry {
            app_name: field("AppName"),
            exec: field("Exec"),
            scheme: field("Scheme"),
        };
        or(entry.render())
    });
    go.agrees("codexshared.version", |agent| {
        codexshared::user_agent_version(agent).into()
    });
    go.agrees("codexshared.socket_dir", codexshared::socket_dir);
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct ProxiedMessage {
    text: String,
    binary: bool,
}

async fn socket_pair() -> (codexshared::Socket, codexshared::Socket) {
    let (near, far) = UnixStream::pair().unwrap();
    let near = WebSocketStream::from_raw_socket(near, Role::Client, None).await;
    let far = WebSocketStream::from_raw_socket(far, Role::Server, None).await;
    (near, far)
}

fn read_message(text: &str) -> codexshared::Message {
    read_object(text.as_bytes()).unwrap_or_default()
}

fn heard(who: &str, sent: &Sent) -> (String, String) {
    let text = String::from_utf8(sent.clone().into_data().to_vec()).unwrap();
    (format!("{who} {} {text}", sent.is_binary()), text)
}

fn like(text: String, binary: bool) -> Sent {
    if binary {
        Sent::binary(text.into_bytes())
    } else {
        Sent::text(text)
    }
}

async fn as_codex(mut socket: codexshared::Socket) -> Vec<String> {
    let mut told = Vec::new();
    while let Some(Ok(sent)) = socket.next().await {
        if sent.is_close() {
            break;
        }
        let (line, text) = heard("codex", &sent);
        told.push(line);
        let message = read_message(&text);
        let (id, method) = (message.id.text(), &message.method);
        if id.is_empty() {
            continue;
        }
        let mut replies = Vec::new();
        if method == "noisy" {
            replies.push(r#"{"method":"hidden"}"#.to_string());
            replies.push(r#"{"method":"shown", "params":{"a":"<b>"}}"#.to_string());
        }
        replies.push(if method == "fail" {
            format!(r#"{{"id":{id},"error":{{"code":1,"message":"<no>"}}}}"#)
        } else {
            format!(r#"{{"z":1, "result":{{"method":"{method}"}},"id":{id}}}"#)
        });
        for reply in replies {
            socket.send(like(reply, sent.is_binary())).await.unwrap();
        }
    }
    told
}

async fn as_screen(mut socket: codexshared::Socket, messages: Vec<ProxiedMessage>) -> Vec<String> {
    let mut told = Vec::new();
    for message in messages {
        let id = read_message(&message.text).id;
        let sent = like(message.text, message.binary);
        socket.send(sent).await.unwrap();
        while !id.is_missing() {
            let (line, text) = heard("screen", &socket.next().await.unwrap().unwrap());
            told.push(line);
            if read_message(&text).id == id {
                break;
            }
        }
    }
    told
}

async fn codex_proxy(go: &mut Go) {
    go.agrees_soon("codexshared.proxy", |question| async move {
        let messages: Vec<ProxiedMessage> = raw(&question);
        let ((screen, down), (up, codex)) = (socket_pair().await, socket_pair().await);
        let delivered: Arc<Mutex<Vec<String>>> = Arc::default();
        let kept = delivered.clone();
        let prepare = move |_: &CancelCtx, mut message: codexshared::Message| {
            let mut on_reply: Option<codexshared::OnReply> = None;
            let prepared = match &message.method[..] {
                "refuse" => Err("not <now>".to_string()),
                "change" => {
                    message.params = raw(r#"{"changed":"<yes>"}"#);
                    let kept = kept.clone();
                    on_reply = Some(Box::new(move |mut reply| {
                        reply.result = raw(r#"{"rewritten":true}"#);
                        let line = format!("delivered {}", reply.id.text());
                        let delivered: codexshared::Delivered =
                            Box::new(move || kept.lock().push(line));
                        Box::pin(async { (reply, Some(delivered)) })
                    }));
                    Ok((message, on_reply))
                }
                "watch" => {
                    on_reply = Some(Box::new(|reply| Box::pin(async { (reply, None) })));
                    Ok((message, on_reply))
                }
                _ => Ok((message, on_reply)),
            };
            let prepared: BoxFuture<codexshared::Prepared> = Box::pin(async { prepared });
            prepared
        };
        let shown = |message: &codexshared::Message| message.method != "hidden";
        let ctx = CancelCtx::background();
        let proxying = codexshared::proxy(&ctx, down, up, prepare, shown);
        let speaking = (as_codex(codex), as_screen(screen, messages));
        let (mut told, at_screen, ()) = tokio::join!(speaking.0, speaking.1, proxying);
        told.extend(at_screen);
        told.append(&mut delivered.lock());
        told.join("\n")
    })
    .await;
}

async fn screens(go: &mut Go) {
    go.agrees_soon("probetui", |question| async move {
        let (style, sizes) = two(&question);
        let (first, second) = two(sizes);
        let size = |text: &str| {
            let (cols, rows) = text.split_once('x').unwrap();
            (cols.parse().unwrap(), rows.parse().unwrap())
        };
        let (first, second) = (size(first), size(second));
        let resized = AtomicBool::new(false);
        let now = || {
            Ok(if resized.load(Ordering::Relaxed) {
                second
            } else {
                first
            })
        };
        let (mut screen, mut drawn) = tokio::io::duplex(1 << 20);
        let (winch, resizes) = tokio::sync::mpsc::channel(1);
        let (ctx, guard) = CancelCtx::background().with_cancel();
        let hour = Duration::from_secs(3600);
        let style = Style::parse(style).unwrap();
        let drawing = probetui::run(&ctx, &mut screen, style, now, resizes, hour);
        let resizing = async {
            resized.store(true, Ordering::Relaxed);
            winch.send(()).await.unwrap();
            let _taken = winch.reserve().await.unwrap();
            drop(guard);
        };
        let (drew, ()) = tokio::join!(drawing, resizing);
        drew.unwrap();
        drop(screen);
        let mut text = String::new();
        drawn.read_to_string(&mut text).await.unwrap();
        text
    })
    .await;
    go.agrees("probetui.style", |text| {
        or(Style::parse(text).map(Style::as_str))
    });
}

fn proxies(go: &mut Go) {
    go.agrees("http.proxies", |question| {
        let asked: Vec<_> = question.split('|').collect();
        let proxies = Proxies::new(asked[0], asked[1], asked[2]);
        let Some(proxy) = proxies.proxy_of(&Url::parse(asked[3]).unwrap()) else {
            return "none".into();
        };
        let host = format!("{}:{}", proxy.host_str().unwrap(), proxy.port().unwrap());
        let password = proxy.password().unwrap_or_default().replace("%40", "@");
        [proxy.scheme(), &host, proxy.username(), &password].join(" ")
    });
}

async fn downloads(go: &mut Go) {
    let archives = go.asked("download.archives").into_iter();
    let archives = archives.map(|(name, content)| (name, BASE64_STANDARD.decode(content).unwrap()));
    let archives: Arc<BTreeMap<String, Vec<u8>>> = Arc::new(archives.collect());
    let server = &serve_files(archives.clone()).await;
    let made = &Regex::new(r"tool-[0-9a-f]+").unwrap();
    let cut_short = &Regex::new("incomplete deflate stream|unexpected end of file").unwrap();
    let archives = &archives;
    go.agrees_soon("download.unpacked", |question| async move {
        let (name, digest) = two(&question);
        let mut digest = digest.to_string();
        if digest.is_empty() {
            let sum = Sha256::digest(archives.get(name).map_or(&[][..], |content| content));
            let sum: String = sum.iter().map(|byte| format!("{byte:02X}")).collect();
            digest = format!("sha256:{sum}");
        }
        let archive = Archive {
            url: format!("{server}/{name}"),
            digest,
        };
        let root = tempfile::tempdir().unwrap();
        let root = root.path().to_str().unwrap();
        let dir = format!("{root}/programs/tool");
        let ctx = CancelCtx::background();
        let installed = download::install(&dir, "v1", |scratch, into| async move {
            download::unpacked(&ctx, &archive, &scratch, &into).await
        });
        if let Err(why) = installed.await {
            let why = why.replace(server, "SERVER").replace(root, "ROOT");
            let why = made.replace_all(&why, "tool-MADE");
            return format!("error: {}", cut_short.replace(&why, "CUT SHORT"));
        }
        let left: Vec<_> = fs::read_dir(format!("{root}/programs")).unwrap().collect();
        assert_eq!(left.len(), 1, "the staging folder is left");
        format!(
            "{}\n{}",
            here(|fs| download::version(fs, &dir)),
            listed(&dir)
        )
    })
    .await;
}

async fn serve_files(files: Arc<BTreeMap<String, Vec<u8>>>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move {
        loop {
            let (mut conn, _) = listener.accept().await.unwrap();
            let mut request = Vec::new();
            while !request.ends_with(b"\r\n\r\n") {
                request.push(conn.read_u8().await.unwrap());
            }
            let request = String::from_utf8(request).unwrap();
            let path = request.split(' ').nth(1).unwrap();
            let (status, content) = match files.get(&path[1..]) {
                Some(content) => ("200 OK", &content[..]),
                None => ("404 Not Found", &b"no"[..]),
            };
            let length = content.len();
            let head = format!(
                "HTTP/1.1 {status}\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n"
            );
            conn.write_all(&[head.as_bytes(), content].concat())
                .await
                .unwrap();
        }
    });
    format!("http://{address}")
}

fn listed(dir: &str) -> String {
    let mut lines = Vec::new();
    let mut left = vec![Path::new(dir).to_path_buf()];
    while let Some(path) = left.pop() {
        let info = fs::symlink_metadata(&path).unwrap();
        let name = path.strip_prefix(dir).unwrap().to_str().unwrap();
        let name = if name.is_empty() { "." } else { name };
        let mut line = format!("{name} {:o}", info.permissions().mode() & 0o777);
        if info.is_dir() {
            left.extend(
                fs::read_dir(&path)
                    .unwrap()
                    .map(|entry| entry.unwrap().path()),
            );
        } else {
            line += " ";
            line += &fs::read_to_string(&path).unwrap();
        }
        lines.push(line);
    }
    lines.sort();
    lines.join("\n")
}

fn write_all(folder: &Path, files: &BTreeMap<String, String>) {
    for (name, content) in files {
        let path = folder.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }
}

fn snapshots(go: &mut Go) {
    let dir = tempfile::tempdir().unwrap();
    write_all(dir.path(), &go.asked("artifactsnap.files"));
    let page = dir.path().join("page.html");
    let path = page.to_str().unwrap();
    go.agrees("artifactsnap", |content| {
        fs::write(&page, content).unwrap();
        let (folded, warnings) = here(|fs| artifactsnap::snapshot(fs, path)).unwrap();
        let mut told = vec![String::from_utf8(folded).unwrap()];
        told.extend(warnings);
        told.join("\n")
    });
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Review {
    #[serde(default)]
    answers: BTreeMap<String, String>,
    command: Option<Vec<String>>,
    #[serde(default)]
    roots: Vec<String>,
    steps: Vec<ReviewStep>,
}

#[derive(Clone, Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
struct ReviewStep {
    write: BTreeMap<String, String>,
    remove: Vec<String>,
    answers: BTreeMap<String, String>,
    head: String,
    dirty: Vec<String>,
    moved: Vec<String>,
    refusal: String,
    path: String,
    kind: String,
    line: i64,
    at: i64,
}

async fn navigation(go: &mut Go) {
    go.agrees("codenav.definition", |text| {
        or(codenav::parse_definition(text).map(|def| canonical(&def)))
    });
    let builtins = codenav::builtins();
    go.agrees("codenav.builtin", |name| canonical(&builtins.0[name]));
    let mut with_ruby = builtins.clone();
    let ruby = r#"{"command":["r"],"extensions":[".rbs",".go"]}"#;
    let ruby = codenav::parse_definition(ruby).unwrap();
    with_ruby.0.insert("ruby".into(), ruby);
    go.agrees("codenav.languages", |path| {
        let languages = [&builtins, &with_ruby].map(|defs| {
            let language = defs.language_of(path).map_or("", |(language, _)| language);
            let undefined = defs.undefined_language_of(path).unwrap_or_default();
            format!("{language}|{undefined}")
        });
        languages.join("|")
    });
    go.agrees("codenav.no_definition", codenav::no_definition);
    go.agrees_soon("codenav.conversation", |question| async move {
        conversation(raw(&question)).await
    })
    .await;
}

struct Repository {
    folder: String,
    definitions: Definitions,
    step: Mutex<ReviewStep>,
    life: Lifetime,
}

impl Host for Repository {
    fn definitions(&self, _: &str) -> BoxFuture<Definitions> {
        let definitions = self.definitions.clone();
        Box::pin(async { definitions })
    }

    fn inputs(
        &self,
        _: &CancelCtx,
        _: &str,
        _: &[String],
    ) -> BoxFuture<Result<Vec<String>, String>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    fn worktree(&self, _: &CancelCtx, _: &str, _: &str) -> BoxFuture<Result<Worktree, String>> {
        let step = self.step.lock().clone();
        let within = |names: Vec<String>| {
            let paths = names.iter().map(|name| format!("{}/{name}", self.folder));
            paths.collect()
        };
        let worktree = Worktree {
            head: step.head,
            dirty: within(step.dirty),
            moved: within(step.moved),
        };
        let refusal = step.refusal;
        Box::pin(async move {
            if refusal.is_empty() {
                Ok(worktree)
            } else {
                Err(refusal)
            }
        })
    }

    fn idle_stop(&self, work: Box<dyn FnOnce() -> BoxFuture<()> + Send>) -> FuncTimer {
        let hour = Duration::from_secs(3600);
        self.life.after_func(&clock::process(), "idle", hour, work)
    }

    fn changed(&self, _: &Key, _: Vec<String>) {}

    fn logf(&self, _: &str) {}
}

async fn conversation(asked: Review) -> String {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_str().unwrap();
    let in_root = |name: &str| format!("{root}/{name}");
    let (repository, answers, log) = (in_root("repo"), in_root("answers"), in_root("log"));
    write_all(Path::new(&answers), &asked.answers);
    let script = concat!(env!("CARGO_MANIFEST_DIR"), "/testdata/language_server.sh");
    let command = asked.command.unwrap_or_else(|| {
        let server = ["/bin/sh", script, &log, &answers];
        server.map(Into::into).into()
    });
    let definition = json!({
        "command": command, "extensions": [".go"], "roots": asked.roots, "settings": {"b": [1]},
    });
    let definition = codenav::parse_definition(&definition.to_string()).unwrap();
    let host = Arc::new(Repository {
        folder: repository.clone(),
        definitions: Definitions([("go".into(), definition)].into()),
        step: Mutex::default(),
        life: Lifetime::new(),
    });
    let manager = Manager::new(codenav::Config {
        bin_dir: in_root("bin"),
        reap_dir: in_root("servers"),
        host: host.clone(),
    });
    let mut told = Vec::new();
    for step in asked.steps {
        write_all(Path::new(&repository), &step.write);
        write_all(Path::new(&answers), &step.answers);
        for name in &step.remove {
            fs::remove_file(format!("{repository}/{name}")).unwrap();
        }
        *host.step.lock() = step.clone();
        let path = format!("{repository}/{}", step.path);
        let question = Question::parse(&step.kind).unwrap();
        let ctx = CancelCtx::background();
        let asking = manager.ask(
            &ctx,
            "review",
            &repository,
            &path,
            step.line,
            step.at,
            question,
        );
        let (answer, asked) = asking.await;
        told.push(told_of(&answer, or(asked.map(|()| ""))));
    }
    manager.stop().await;
    let records = here(|fs| fs.list(in_root("servers"))).unwrap_or_default();
    assert_eq!(records.len(), 0, "a record of a server that ended is left");
    let heard = fs::read_to_string(&log).unwrap_or_default();
    let sorted = heard.lines().map(|message| {
        let message: Value = raw(message);
        json(&message).unwrap()
    });
    let is_end = |message: &String| {
        message.contains(r#""method":"shutdown""#) || message.contains(r#""method":"exit""#)
    };
    let (mut ends, messages): (Vec<String>, Vec<String>) = sorted.partition(is_end);
    ends.sort_unstable();
    told.extend(messages.into_iter().chain(ends));
    let text = told.join("\n").replace(root, "ROOT");
    let process_id = Regex::new(r#""processId":[0-9]+"#).unwrap();
    process_id
        .replace_all(&text, r#""processId":0"#)
        .into_owned()
}

fn told_of(answer: &Answer, outcome: String) -> String {
    let mut line = vec![
        answer.language.clone(),
        answer.program.clone(),
        answer.text.clone(),
        outcome,
    ];
    line.extend(answer.locations.iter().map(|l| {
        let (from, to) = ((l.line, l.character), (l.end_line, l.end_char));
        format!("{}:{}:{}-{}:{}", l.path, from.0, from.1, to.0, to.1)
    }));
    line.join("|")
}

#[test]
fn a_definition_is_an_object_that_nests_no_deeper_than_go_reads() {
    let nested = |levels: usize| {
        let settings = "[".repeat(levels) + &"]".repeat(levels);
        format!(r#"{{"command":["a"],"extensions":[".a"],"settings":{settings}}}"#)
    };
    assert!(codenav::parse_definition(&nested(9_999)).is_ok());
    assert!(codenav::parse_definition(&nested(10_000)).is_err());
    assert!(codenav::parse_definition(r#"[["a"],[".a"]]"#).is_err());
}
