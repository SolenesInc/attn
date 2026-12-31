use std::collections::VecDeque;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::mpsc::{Receiver, Sender, channel};

use serde_json::{Value, json};

use crate::watched::{HANG_GUARD, Watched};

/// What the stand-in for a model answers to one request.
pub enum Reply {
    Whole(Vec<Value>),
    /// The events come at once, and the rest when the test says so.
    Held(Vec<Value>, Receiver<Vec<Value>>),
    Refused(u16, Value),
}

/// The rest of an answer that has begun.
pub struct HeldAnswer(Sender<Vec<Value>>);

impl HeldAnswer {
    pub fn finish(self, rest: Vec<Value>) {
        let _ = self.0.send(rest);
    }
}

impl Reply {
    pub fn held(start: Vec<Value>) -> (Reply, HeldAnswer) {
        let (finish, rest) = channel();
        (Reply::Held(start, rest), HeldAnswer(finish))
    }
}

pub fn said(text: &str) -> Vec<Value> {
    let part = json!({"type": "output_text", "text": text});
    let item = |content: &[Value]| json!({"type": "message", "role": "assistant", "id": "msg", "content": content});
    vec![
        json!({"type": "response.output_item.added", "item": item(&[])}),
        json!({"type": "response.output_text.delta", "delta": text}),
        json!({"type": "response.output_item.done", "item": item(&[part])}),
    ]
}

pub fn called(id: &str, tool: &str, arguments: &Value) -> Vec<Value> {
    let item = json!({"type": "function_call", "call_id": id, "name": tool, "arguments": arguments.to_string()});
    vec![json!({"type": "response.output_item.done", "item": item})]
}

/// Answers a chat by the first of its person's words that the test named, each request with the next reply.
#[derive(Default)]
pub struct Model(Watched<State>);

#[derive(Default)]
struct State {
    scripts: Vec<(String, VecDeque<Reply>)>,
    asked: Vec<Asked>,
}

/// One request to the model.
#[derive(Clone, Debug)]
pub struct Asked {
    pub key: String,
    pub body: Value,
}

impl Asked {
    fn said_by_people(&self) -> String {
        let input = self.body["input"].as_array().into_iter().flatten();
        let users = input.filter(|item| item["role"] == "user");
        users.map(Value::to_string).collect()
    }
}

impl Model {
    pub fn answers(&self, words: &str, replies: Vec<Reply>) {
        self.0
            .change(|state| state.scripts.push((words.into(), replies.into())));
    }

    /// The request of that number, from 1, of the chat that was told the words.
    pub fn await_asked(&self, words: &str, nth: usize) -> Asked {
        self.0.wait(
            |state| {
                let asked = state.asked.iter().map(Asked::said_by_people);
                let asked: Vec<_> = asked.collect();
                format!("request {nth} with {words:?}; asked so far: {asked:?}")
            },
            |state| {
                let mut with = state.asked.iter();
                let mut with = with.by_ref().filter(|a| a.said_by_people().contains(words));
                with.nth(nth - 1).cloned()
            },
        )
    }

    pub fn times_asked(&self, words: &str) -> usize {
        self.0.change(|state| {
            let asked = state.asked.iter();
            asked
                .filter(|asked| asked.said_by_people().contains(words))
                .count()
        })
    }

    pub(crate) fn answer(&self, mut client: TcpStream, key: &str, body: &[u8]) {
        let asked = Asked {
            key: key.into(),
            body: serde_json::from_slice(body).unwrap(),
        };
        let words = asked.said_by_people();
        let reply = self.0.change(|state| {
            state.asked.push(asked);
            let mut scripts = state.scripts.iter_mut();
            let script = scripts.find(|(named, _)| words.contains(named.as_str()));
            script.and_then(|(_, replies)| replies.pop_front())
        });
        let mut send = |text: String| client.write_all(text.as_bytes()).is_ok();
        let head = |status: u16| format!("HTTP/1.1 {status} \r\nConnection: close\r\n\r\n");
        match reply.unwrap_or_else(|| Reply::Whole(said("Fine."))) {
            Reply::Refused(status, body) => {
                send(head(status) + &body.to_string());
            }
            Reply::Whole(events) => {
                send(head(200) + &lines(events) + &completed());
            }
            Reply::Held(start, rest) => {
                if send(head(200) + &lines(start))
                    && let Ok(rest) = rest.recv_timeout(HANG_GUARD)
                {
                    send(lines(rest) + &completed());
                }
            }
        }
    }
}

fn lines(events: Vec<Value>) -> String {
    let lines = events.into_iter().map(|event| format!("data: {event}\n\n"));
    lines.collect()
}

fn completed() -> String {
    let usage = json!({"input_tokens": 1, "output_tokens": 1, "total_tokens": 2});
    let response = json!({"id": "response", "usage": usage});
    lines(vec![
        json!({"type": "response.completed", "response": response}),
    ])
}

pub(crate) fn read_body(from: &mut impl Read, headers: &[String]) -> Vec<u8> {
    let length = headers.iter().find_map(|line| {
        let (header, value) = line.split_once(": ")?;
        header
            .eq_ignore_ascii_case("content-length")
            .then(|| value.parse().unwrap())
    });
    let mut body = vec![0; length.unwrap_or(0)];
    from.read_exact(&mut body).unwrap();
    body
}
