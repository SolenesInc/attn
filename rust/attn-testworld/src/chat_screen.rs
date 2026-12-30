use attn_foundation::protocol::CourierFrame;
use attn_machine::courier::Inflater;
use attn_protocol::{ChatState, ChatWatchMessage, CourierAckMessage};
use serde_json::Value;
use uuid::Uuid;

use crate::App;
use crate::chats::shown;

/// What an app that shows a chat has of it. The daemon sends the whole chat first and then each change.
pub struct ChatScreen {
    app: App,
    courier: String,
    inflater: Inflater,
    applied: u32,
    chat: Value,
}

impl App {
    pub fn watch_chat(&self, chat: &str) -> ChatScreen {
        let courier = Uuid::new_v4().to_string();
        self.send(&ChatWatchMessage {
            courier: courier.clone(),
            session_id: chat.into(),
            ..ChatWatchMessage::default()
        });
        ChatScreen {
            app: self.clone(),
            courier,
            inflater: Inflater::default(),
            applied: 0,
            chat: Value::Null,
        }
    }
}

impl App {
    /// The chat's state as an app that opens it now is shown it.
    pub fn chat_state(&self, chat: &str) -> ChatState {
        self.watch_chat(chat).await_state(|_| true)
    }
}

impl ChatScreen {
    pub fn await_row(&mut self, matches: impl Fn(&Value) -> bool) -> Value {
        self.wait(|chat| {
            let rows = chat["rows"].as_array().into_iter().flatten();
            rows.into_iter().find(|row| matches(row)).cloned()
        })
    }

    /// Every row that the app is shown, once one of them matches.
    pub fn rows_once(&mut self, matches: impl Fn(&Value) -> bool) -> Vec<Value> {
        self.wait(|chat| {
            let rows = chat["rows"].as_array()?;
            rows.iter().any(&matches).then(|| rows.clone())
        })
    }

    pub fn await_rows(&mut self, matches: impl Fn(&[Value]) -> bool) -> Vec<Value> {
        self.wait(|chat| {
            let rows = chat["rows"].as_array()?;
            matches(rows).then(|| rows.clone())
        })
    }

    /// Waits until the rows are such, as `App::chat_shows` gives them.
    pub fn await_shown(&mut self, matches: impl Fn(&[String]) -> bool) -> Vec<String> {
        self.wait(|chat| {
            let shown = shown(serde_json::from_value(chat.get("rows")?.clone()).unwrap());
            matches(&shown).then_some(shown)
        })
    }

    pub fn await_state(&mut self, matches: impl Fn(&ChatState) -> bool) -> ChatState {
        self.wait(|chat| {
            let state = chat.get("state")?;
            let state: ChatState = serde_json::from_value(state.clone()).unwrap();
            matches(&state).then_some(state)
        })
    }

    fn wait<R>(&mut self, check: impl Fn(&Value) -> Option<R>) -> R {
        loop {
            if let Some(found) = check(&self.chat) {
                return found;
            }
            self.app.send(&CourierAckMessage {
                applied: self.applied.into(),
                courier: self.courier.clone(),
                ..CourierAckMessage::default()
            });
            self.apply_next();
        }
    }

    fn apply_next(&mut self) {
        let frame = self.app.next_courier_frame(&self.courier, &self.chat);
        let frame = CourierFrame::decode(&frame).unwrap();
        assert!(
            frame.fresh || frame.n == self.applied + 1,
            "message {} followed {}",
            frame.n,
            self.applied
        );
        let load = self.inflater.inflate(frame.load, frame.fresh).unwrap();
        let items: Vec<Value> = serde_json::from_slice(&load).unwrap();
        for mut item in items {
            match item["_tag"].as_str() {
                Some("timeline") => self.chat = item["timeline"].take(),
                Some("change") => {
                    for op in item["ops"].as_array().unwrap() {
                        change(&mut self.chat, op);
                    }
                }
                _ => {}
            }
        }
        self.applied = frame.n;
    }
}

fn change(chat: &mut Value, op: &Value) {
    let (last, parents) = op[1].as_array().unwrap().split_last().unwrap();
    let parent = parents.iter().fold(chat, |at, key| child(at, key));
    match op[0].as_str().unwrap() {
        "s" => *child(parent, last) = op[2].clone(),
        "d" => {
            let object = parent.as_object_mut().unwrap();
            object.remove(last.as_str().unwrap());
        }
        "a" => {
            let text = child(parent, last);
            *text = format!("{}{}", text.as_str().unwrap(), op[2].as_str().unwrap()).into();
        }
        "p" => {
            let list = child(parent, last).as_array_mut().unwrap();
            let [from, removed] = [&op[2], &op[3]].map(|n| n.as_u64().unwrap() as usize);
            list.splice(from..from + removed, op[4].as_array().unwrap().clone());
        }
        kind => panic!("a change of an unknown kind {kind:?}: {op}"),
    }
}

fn child<'a>(parent: &'a mut Value, key: &Value) -> &'a mut Value {
    match key.as_u64() {
        Some(at) => &mut parent[at as usize],
        None => &mut parent[key.as_str().unwrap()],
    }
}
