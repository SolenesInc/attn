//! The program of a harness's chats from its download to the sign-out, with a server that attn downloads from.

use std::collections::HashSet;
use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

use attn_adapters::chatdef;
use attn_harness::harness::{Kind, own_program};
use parking_lot::Mutex;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Notify;

use super::{Installed, Stage, link_kept, write};

/// What a program has read once attn has started it and asked it to initialize.
const STARTED_AND_ASKED: usize = 2;
/// Past the tripwire on a program that attn asks what it offers.
const PROBE: Duration = Duration::from_secs(31);

/// Serves the files of a folder. It holds an answer for good when the folder does not have the file.
struct Downloads {
    address: String,
    folder: PathBuf,
    held: Arc<Notify>,
    corrupt: Arc<Mutex<HashSet<String>>>,
}

impl Downloads {
    async fn serve(root: &str) -> Downloads {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let served = Downloads {
            address: format!("http://{}", listener.local_addr().unwrap()),
            folder: PathBuf::from(root).join("served"),
            held: Arc::default(),
            corrupt: Arc::default(),
        };
        std::fs::create_dir(&served.folder).unwrap();
        let (folder, held, corrupt) = (
            served.folder.clone(),
            served.held.clone(),
            served.corrupt.clone(),
        );
        tokio::spawn(async move {
            while let Ok((conn, _)) = listener.accept().await {
                tokio::spawn(answer(conn, folder.clone(), held.clone(), corrupt.clone()));
            }
        });
        served
    }

    /// An archive that holds the program, which runs the agent of the play.
    fn archive(&self, root: &str, own: &str, version: &str) -> Value {
        let made = PathBuf::from(root).join("tmp/made").join(version);
        write(&made.join(own), &program(root), 0o755);
        let name = format!("{version}.tar.gz");
        let path = self.folder.join(&name);
        let tar = Command::new("tar")
            .arg("-czf")
            .arg(&path)
            .arg("-C")
            .arg(&made)
            .arg(own)
            .status();
        assert!(tar.unwrap().success());
        let digest: String = Sha256::digest(std::fs::read(path).unwrap())
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        let archive = json!({"url": format!("{}/{name}", self.address), "digest": format!("sha256:{digest}")});
        let platforms = ["linux-amd64", "linux-arm64", "darwin-amd64", "darwin-arm64"];
        platforms
            .iter()
            .map(|platform| (platform.to_string(), archive.clone()))
            .collect()
    }

    fn publish(&self, harness: &str, release: Value) {
        let (name, text) = match harness {
            "attnx" => ("latest.json", release.to_string()),
            _ => ("downloads.json", json!({harness: release}).to_string()),
        };
        write(&self.folder.join(name), &text, 0o600);
    }
}

/// Answers a request, unless the client hangs up first.
async fn answer(
    mut conn: TcpStream,
    folder: PathBuf,
    held: Arc<Notify>,
    corrupt: Arc<Mutex<HashSet<String>>>,
) -> Option<()> {
    let mut lines = BufReader::new(&mut conn).lines();
    let asks = lines.next_line().await.ok()??;
    while !lines.next_line().await.ok()??.is_empty() {}
    let name = asks.split([' ', '/']).nth(2).unwrap().to_string();
    let Ok(mut body) = std::fs::read(folder.join(&name)) else {
        held.notify_one();
        let _ = conn.read(&mut [0]).await;
        return None;
    };
    if corrupt.lock().contains(&name) {
        body.insert(0, b'x');
    }
    let head = format!(
        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    conn.write_all(head.as_bytes()).await.ok()?;
    conn.write_all(&body).await.ok()
}

/// The program that attn installs, which runs the agent of the play.
fn program(root: &str) -> String {
    let first = Installed::FIRST_START;
    format!("#!/bin/sh\n[ \"$*\" = {first} ] || exec '{root}/bin/agent' \"$@\"\n")
}

/// Stands in for npm, whose install puts the program in the folder that attn names.
fn npm(root: &str, own: &str) {
    let folder = PathBuf::from(root).join("npm");
    write(&folder.join("program"), &program(root), 0o755);
    let script = format!(
        "#!/bin/sh\nfor word; do\n  if [ \"$last\" = --prefix ]; then into=$word; fi\n  last=$word\ndone\ncase $last in\n  *@broken) echo 'npm error 404'; exit 3;;\nesac\nmkdir -p \"$into/$(dirname '{own}')\"\ncp \"${{0%/*}}/program\" \"$into/{own}\"\n"
    );
    link_kept(&folder.join("npm"), &script);
}

/// Answers what attn asks a program that it starts only to ask.
pub fn ready(line: &Value) -> Option<Value> {
    let result = match line["method"].as_str() {
        Some("initialize") => json!({
            "protocolVersion": 1,
            "agentInfo": {"name": "agent", "title": "Agent", "version": "3.1.0"},
            "agentCapabilities": {"loadSession": true, "auth": {"logout": {}, "status": {}}},
            "authMethods": [
                {"id": "key", "name": "A key"},
                {"id": "terminal", "name": "In a terminal", "type": "terminal", "args": ["--login"], "env": {"LOGIN": "1"}},
            ],
        }),
        Some("session/new") => json!({
            "sessionId": "probe",
            "models": {"currentModelId": "small", "availableModels": [
                {"modelId": "small", "name": "Small"},
                {"modelId": "large", "name": "Large", "description": "The large one"},
            ]},
            "configOptions": [{"id": "model", "name": "Model", "category": "model", "type": "select", "currentValue": "small", "options": [
                {"value": "small", "name": "Small"},
                {"value": "large", "name": "Large"},
            ]}],
        }),
        Some(_) => json!({}),
        None if line["type"] == "control_request" => {
            let response = json!({
                "models": [
                    {"value": "default", "displayName": "Default (recommended)", "description": "Opus 5.6", "resolvedModel": "claude-opus-5-6"},
                    {"value": "haiku", "displayName": "Haiku", "description": "Haiku 5.5"},
                ],
                "account": {"email": "ada@example.com", "subscriptionType": "max"},
                "commands": [],
            });
            let response = json!({"subtype": "success", "request_id": line["request_id"], "response": response});
            return Some(json!({"type": "control_response", "response": response}));
        }
        None => return None,
    };
    (!line["id"].is_null()).then(|| json!({"jsonrpc": "2.0", "id": line["id"], "result": result}))
}

fn signed_out(line: &Value) -> Option<Value> {
    if line["method"] == "session/new" {
        let error = json!({"code": -32000, "message": "Authentication required"});
        return Some(json!({"jsonrpc": "2.0", "id": line["id"], "error": error}));
    }
    ready(line)
}

/// Starts a session although nobody is signed in, and offers nothing in it.
fn signed_out_in_a_session(line: &Value) -> Option<Value> {
    if line["method"] == "session/new" {
        let update = json!({"state": "unauthenticated"});
        return Some(json!([
            {"jsonrpc": "2.0", "method": "auth/status_update", "params": update},
            {"jsonrpc": "2.0", "id": line["id"], "result": {"sessionId": "probe"}},
        ]));
    }
    ready(line)
}

fn broken(line: &Value) -> Option<Value> {
    let error = json!({"code": -32603, "message": "it broke"});
    (!line["id"].is_null()).then(|| json!({"jsonrpc": "2.0", "id": line["id"], "error": error}))
}

fn unreadable(_: &Value) -> Option<Value> {
    Some(json!("no message"))
}

impl Stage {
    async fn does(&mut self, what: &str) -> Value {
        self.order(json!({"do": what})).await
    }

    async fn provides(&mut self) {
        for refresh in [false, true] {
            self.order(json!({"do": "provider", "refresh": refresh}))
                .await;
        }
    }

    async fn ends(&mut self, flow: &Value) {
        for how in [
            json!({}),
            json!({"cancel": true}),
            json!({"exited": false}),
            json!({"exited": true}),
        ] {
            let mut order =
                json!({"do": "signInAnswer", "flow": flow["flow"].as_str().unwrap_or_default()});
            super::merge(&mut order, &how);
            self.order(order).await;
        }
    }
}

pub async fn play(stage: &mut Stage) {
    let (root, harness) = (stage.root.clone(), stage.harness.clone());
    let def = chatdef::of(&harness).unwrap();
    let own = &def.executable.own;
    let server = Downloads::serve(&root).await;
    if !own.is_empty() {
        npm(&root, own);
        let path = own_program(
            &format!("{root}/data"),
            &harness,
            Kind::Chat,
            &def.executable,
        );
        stage.installed = Some(Installed::at(path));
    }
    let listing = server
        .folder
        .join("downloads.json")
        .to_str()
        .unwrap()
        .to_string();
    stage.env.push(("ATTN_ACP_DOWNLOADS", listing));
    stage.env.push((
        "ATTN_ATTNX_LATEST_RELEASE",
        format!("{}/latest.json", server.address),
    ));
    stage.change_world(&json!({
        "executable": "",
        "loginEnv": [format!("PATH={root}/npm:/usr/bin:/bin"), format!("HOME={root}/home")],
        "binaries": {
            "--version": {"output": "attnx 1.0.0\n"},
            "account": {"output": r#"{"chatgpt":null}"#},
            "refresh": {"output": r#"{"changed":true,"failed":{}}"#},
            "models --all": {"output": r#"[{"provider":"openai","id":"gpt-6.1-terra","name":"GPT-6.1 Terra","contextWindow":1050000,"efforts":["low","high"]}]"#},
        },
    }));
    stage.replies = Some(ready);
    let releases = |version: &str| match &harness[..] {
        "pi" => json!({"version": version, "npm": [format!("{harness}@{version}")]}),
        _ if own.is_empty() => json!({"version": version}),
        _ => {
            json!({"version": version, "protocol": 1, "archives": server.archive(&root, own, version)})
        }
    };
    let first = releases("1.0.0");
    server.publish(&harness, first.clone());
    stage.start().await;
    stage.provides().await;
    stage.does("health").await;
    stage.does("models").await;
    stage.does("remove").await;
    stage.order(json!({"do": "install", "cancel": true})).await;

    if first["archives"].is_object() && !own.is_empty() {
        let name = "1.0.0.tar.gz";
        let (path, aside) = (server.folder.join(name), server.folder.join("aside"));
        std::fs::rename(&path, &aside).unwrap();
        let install = stage.begin(json!({"do": "install"})).await;
        let is_held = tokio::time::timeout(stage.patience, server.held.notified());
        is_held.await.expect("nothing asked for the file");
        let cancels = stage.begin(json!({"do": "install", "cancel": true})).await;
        stage.hears(cancels).await;
        stage.ended("install", install).await;
        stage.ended("cancel", cancels).await;
        std::fs::rename(&aside, &path).unwrap();
        server.corrupt.lock().insert(name.into());
        stage.does("install").await;
        server.corrupt.lock().clear();
    }
    for bad in [
        json!({"version": "1.0.0", "npm": ["agent@broken"]}),
        json!({"version": "1.0.0", "protocol": 7}),
        json!({}),
    ] {
        server.publish(&harness, bad);
        stage.does("install").await;
    }
    server.publish(&harness, first);
    stage.does("install").await;
    stage.provides().await;
    stage.does("health").await;
    stage.does("install").await;

    let next = releases("1.1.0");
    server.publish(&harness, next);
    stage.provides().await;
    stage
        .order(json!({"do": "cron", "kind": "attnx_release_check"}))
        .await;
    stage.does("install").await;
    stage.provides().await;

    for refresh in [false, true] {
        stage
            .order(json!({"do": "models", "refresh": refresh}))
            .await;
    }
    for account in [
        json!({"chatgpt": {"email": "ada@example.com", "ended": false}}),
        json!({"chatgpt": {"email": "", "ended": false}}),
        json!({"chatgpt": {"email": "ada@example.com", "ended": true}}),
        json!("none"),
    ] {
        stage
            .put(json!({"binaries": {"account": {"output": account.to_string()}}}))
            .await;
        stage.provides().await;
        let flow = stage.does("signIn").await;
        stage.ends(&flow).await;
        let flow = stage.does("signOut").await;
        stage.ends(&flow).await;
    }
    stage.put(json!({"secrets": {"attnx.openai_key": "sk-openai", "attnx.anthropic_key": "sk-anthropic"}})).await;
    for replies in [signed_out, signed_out_in_a_session, broken] {
        stage.replies = Some(replies);
        stage.provides().await;
        stage.order(json!({"do": "models", "refresh": true})).await;
        let flow = stage.does("signIn").await;
        stage.ends(&flow).await;
    }
    if ["codex", "agy", "opencode", "pi"].contains(&&harness[..]) {
        stage.replies = Some(unreadable);
        let asks = stage
            .begin(json!({"do": "provider", "refresh": true}))
            .await;
        stage.arms("acp-probe").await;
        stage.told((STARTED_AND_ASKED, 0)).await;
        stage.pass(PROBE).await;
        stage.ended("unreadable", asks).await;
    }
    stage.replies = Some(ready);
    stage.does("remove").await;
    stage.does("remove").await;
    stage.provides().await;
    stage
        .put(json!({"executable": format!("{root}/bin/agent")}))
        .await;
    stage.provides().await;
    stage.does("install").await;
    stage.does("signOut").await;
    stage
        .put(json!({"executable": format!("{root}/bin/none")}))
        .await;
    stage.provides().await;
    stage.set("chat_agents_enabled", "false").await;
    for what in [
        "provider", "install", "remove", "signIn", "signOut", "models", "health",
    ] {
        stage.does(what).await;
    }
}
