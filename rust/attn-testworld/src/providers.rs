use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;

use serde_json::json;

use crate::model::{Model, read_body};
use crate::watched::{HANG_GUARD, Watched};

const GO_USAGE: &str = "/inference/go/v1/usage";

/// Stands in for OpenAI, Anthropic and OpenCode. What it says of a key is in the key's own words: `wrong`, `offline`,
/// `regional`, `balance` for an OpenCode key without Go, and any other is good.
pub struct Providers {
    address: SocketAddr,
    state: Arc<Watched<State>>,
    pub(crate) model: Arc<Model>,
}

#[derive(Default)]
struct State {
    opencode_refused: bool,
    go_used: Option<[i64; 3]>,
    go_fails: bool,
    held: Option<Held>,
}

struct Held {
    key: String,
    asked: Sender<()>,
    go_on: Receiver<()>,
}

/// The next question about how much of Go a key has used, which waits for its answer.
pub struct HeldUsage {
    asked: Receiver<()>,
    go_on: Sender<()>,
}

impl HeldUsage {
    pub fn await_asked(&self) {
        self.asked
            .recv_timeout(HANG_GUARD)
            .expect("nobody asked OpenCode for the usage");
    }

    pub fn answer(self) {
        self.go_on.send(()).unwrap();
    }
}

impl Providers {
    pub fn serve() -> Self {
        let door = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = door.local_addr().unwrap();
        let state = Arc::new(Watched::<State>::default());
        let model = Arc::new(Model::default());
        let (serving, answering) = (state.clone(), model.clone());
        thread::spawn(move || {
            while let Ok((client, _)) = door.accept() {
                let mut read = BufReader::new(&client);
                let mut lines = read.by_ref().lines().map_while(Result::ok);
                let Some(get) = lines.next() else { break };
                let headers: Vec<_> = lines.take_while(|line| !line.is_empty()).collect();
                if get.starts_with("POST ") {
                    let body = read_body(&mut read, &headers);
                    let (model, key) = (answering.clone(), key_in(&headers));
                    drop(read);
                    thread::spawn(move || model.answer(client, &key, &body));
                    continue;
                }
                let path = get.split_whitespace().nth(1).unwrap_or_default().to_owned();
                let state = serving.clone();
                thread::spawn(move || answer(&state, client, &path, &key_in(&headers)));
            }
        });
        Self {
            address,
            state,
            model,
        }
    }

    pub fn refuse_opencode(&self, refused: bool) {
        self.state.change(|state| state.opencode_refused = refused);
    }

    /// From then on OpenCode does not say how much of Go is used.
    pub fn fail_go_usage(&self) {
        self.state.change(|state| state.go_fails = true);
    }

    /// The percentages used from then on of the five hours, the week and the month of OpenCode Go.
    pub fn go_used(&self, used: [i64; 3]) {
        self.state.change(|state| state.go_used = Some(used));
    }

    pub fn hold_next_usage_of(&self, key: &str) -> HeldUsage {
        let (asked, was_asked) = channel();
        let (let_go, go_on) = channel();
        let key = key.into();
        self.state
            .change(|state| state.held = Some(Held { key, asked, go_on }));
        HeldUsage {
            asked: was_asked,
            go_on: let_go,
        }
    }

    pub fn url(&self) -> String {
        format!("http://{}", self.address)
    }
}

impl Drop for Providers {
    fn drop(&mut self) {
        let _ = TcpStream::connect(self.address);
    }
}

fn key_in(headers: &[String]) -> String {
    let named = |name: &str| {
        headers.iter().find_map(|line| {
            let (header, value) = line.split_once(": ")?;
            header.eq_ignore_ascii_case(name).then_some(value)
        })
    };
    let bearer = named("authorization").and_then(|value| value.strip_prefix("Bearer "));
    named("x-api-key").or(bearer).unwrap_or_default().into()
}

fn answer(state: &Watched<State>, mut client: TcpStream, path: &str, key: &str) {
    let usage = path == GO_USAGE;
    let held = state.change(|state| {
        let asks = |held: &Held| usage && held.key == key;
        state.held.take_if(|held| asks(held))
    });
    if let Some(held) = held {
        let _ = held.asked.send(());
        let _ = held.go_on.recv_timeout(HANG_GUARD);
    }
    let refused = usage && state.change(|state| state.opencode_refused);
    let fails = usage && state.change(|state| state.go_fails);
    let [hours, week, month] = state.change(|state| state.go_used).unwrap_or([1, 14, 5]);
    let limit = |used| json!({"status": "ok", "percent": used, "resetsAt": "2099-12-27T04:25:12Z"});
    let error = |kind: &str| json!({"type": "error", "error": {"type": kind}});
    let (status, body) = match (path, key) {
        (_, "offline") => return,
        (_, "regional") => ("403 Forbidden", error("RegionError")),
        (GO_USAGE | "/v1/models", "wrong") => ("401 Unauthorized", error("AuthError")),
        _ if refused => ("401 Unauthorized", json!({})),
        _ if fails => ("503 Service Unavailable", json!({})),
        (GO_USAGE, "balance") => ("403 Forbidden", error("EntitlementError")),
        (GO_USAGE, _) => (
            "200 OK",
            json!({"usage": {"rolling": limit(hours), "weekly": limit(week), "monthly": limit(month)}}),
        ),
        ("/inference/v1/models" | "/v1/models", _) => ("200 OK", json!({"data": []})),
        _ => ("404 Not Found", json!({})),
    };
    let answer = format!("HTTP/1.1 {status}\r\nConnection: close\r\n\r\n{body}");
    let _ = client.write_all(answer.as_bytes());
}
