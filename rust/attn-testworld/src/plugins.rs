use std::collections::{HashMap, VecDeque};
use std::io::{BufRead, BufReader};
use std::net::Shutdown;
use std::os::unix::net::UnixStream;
use std::sync::Arc;
use std::thread;

use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::World;
use crate::door::send_line;
use crate::watched::Watched;

const API_VERSION: u32 = 7;

/// A plugin that brings a harness. It launches whatever the daemon asks of it, and finds each conversation it is asked about.
pub struct HarnessPlugin {
    conn: UnixStream,
    heard: Arc<Watched<Heard>>,
}

#[derive(Default)]
struct Heard {
    answers: HashMap<String, Value>,
    launches: VecDeque<HarnessLaunch>,
    storage_stalls: bool,
    unanswered_inspections: usize,
}

/// A start or a resume that the daemon asked of the plugin.
#[derive(Debug, Deserialize)]
pub struct HarnessLaunch {
    #[serde(default)]
    pub method: String,
    pub session_id: String,
    pub run_id: String,
    #[serde(default)]
    pub resume_session_id: String,
}

impl World {
    /// Connects a plugin that registers the harness with these capabilities.
    pub fn harness_plugin(&self, harness: &str, capabilities: &[&str]) -> HarnessPlugin {
        let conn = UnixStream::connect(self.client().socket).unwrap();
        let heard = Arc::new(Watched::<Heard>::default());
        let (listening, hears) = (conn.try_clone().unwrap(), heard.clone());
        thread::spawn(move || listen(&listening, &hears));
        let plugin = HarnessPlugin { conn, heard };
        let name = format!("{harness}-plugin");
        plugin.call(
            "hello",
            json!({"name": name, "version": "0.1.0", "attn_api_version": API_VERSION, "generation": 1}),
        );
        let capabilities: HashMap<_, _> = capabilities.iter().map(|name| (name, true)).collect();
        plugin.call(
            "driver.register",
            json!({"agent": harness, "capabilities": capabilities}),
        );
        plugin
    }
}

impl HarnessPlugin {
    pub fn call(&self, method: &str, params: Value) -> Value {
        let id = Uuid::new_v4().to_string();
        let request = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        send_line(&self.conn, request).unwrap();
        let answer = self.heard.wait(
            |_| format!("the daemon's answer to {method}"),
            |heard| heard.answers.remove(&id),
        );
        assert!(answer["error"].is_null(), "{method}: {answer}");
        answer["result"].clone()
    }

    pub fn launched(&self) -> HarnessLaunch {
        self.heard.wait(
            |_| "a launch by the plugin".into(),
            |heard| heard.launches.pop_front(),
        )
    }

    pub fn has_launched(&self) -> bool {
        self.heard.change(|heard| !heard.launches.is_empty())
    }

    pub fn reports_conversation(&self, run: &HarnessLaunch, conversation: &str) {
        self.call(
            "session.report_metadata",
            json!({
                "session_id": run.session_id, "run_id": run.run_id, "seq": 1,
                "metadata": {"native_id": conversation}, "resume_session_id": conversation,
            }),
        );
    }

    pub fn reports_state(&self, run: &HarnessLaunch, state: &str) {
        self.call(
            "session.report_state",
            json!({"session_id": run.session_id, "run_id": run.run_id, "seq": 1, "state": state}),
        );
    }

    /// Leaves each question about a conversation without an answer until the storage is mended.
    pub fn stall_storage(&self) {
        self.heard.change(|heard| heard.storage_stalls = true);
    }

    pub fn await_stalled_inspection(&self) {
        self.heard.wait(
            |_| "a question about a conversation".into(),
            |heard| (heard.unanswered_inspections > 0).then_some(()),
        );
    }

    pub fn mend_storage(&self) {
        self.heard.change(|heard| heard.storage_stalls = false);
    }
}

impl Drop for HarnessPlugin {
    fn drop(&mut self) {
        let _ = self.conn.shutdown(Shutdown::Both);
    }
}

fn listen(conn: &UnixStream, heard: &Watched<Heard>) {
    let lines = BufReader::new(conn.try_clone().unwrap()).lines();
    for line in lines.map_while(Result::ok) {
        let message: Value = serde_json::from_str(&line).unwrap();
        let Some(method) = message["method"].as_str() else {
            let refuses_a_late_answer = message["id"].is_number();
            if refuses_a_late_answer {
                continue;
            }
            let id = message["id"].as_str().unwrap().to_string();
            heard.change(|heard| heard.answers.insert(id, message));
            continue;
        };
        if let Some(result) = heard.change(|heard| heard.answer(method, &message["params"])) {
            let answer = json!({"jsonrpc": "2.0", "id": message["id"], "result": result});
            let _ = send_line(conn, answer);
        }
    }
}

impl Heard {
    fn answer(&mut self, method: &str, params: &Value) -> Option<Value> {
        match method {
            "driver.spawn" | "driver.resume" => {
                let launch: HarnessLaunch = serde_json::from_value(params.clone()).unwrap();
                self.launches.push_back(HarnessLaunch {
                    method: method.into(),
                    ..launch
                });
                Some(json!({"argv": ["/bin/cat"]}))
            }
            "driver.resume_available" if self.storage_stalls => {
                self.unanswered_inspections += 1;
                None
            }
            "driver.resume_available" => {
                let mut conversations = params["conversations"].clone();
                for conversation in conversations.as_array_mut().unwrap() {
                    conversation["available"] = true.into();
                }
                Some(json!({"availability": conversations}))
            }
            _ => Some(json!({"ok": true})),
        }
    }
}
