use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;

use super::opt::{Obj, Raw, Record, is_false, parse, to_raw, zero};
use super::{Effects, Error, State};

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TurnsState {
    #[serde(deserialize_with = "zero", skip_serializing_if = "is_false")]
    pub verbatim: bool,
}

#[derive(Debug, Clone)]
pub struct UserMessage {
    pub raw: Raw,
}

impl UserMessage {
    pub fn string_prompt(text: &str) -> UserMessage {
        #[derive(Serialize)]
        struct Block<'a> {
            #[serde(rename = "type")]
            block_type: &'a str,
            text: &'a str,
        }
        #[derive(Serialize)]
        struct Content<'a> {
            role: &'a str,
            content: [Block<'a>; 1],
        }
        #[derive(Serialize)]
        struct Line<'a> {
            #[serde(rename = "type")]
            line_type: &'a str,
            session_id: &'a str,
            message: Content<'a>,
            parent_tool_use_id: Option<&'a str>,
        }
        UserMessage {
            raw: to_raw(&Line {
                line_type: "user",
                session_id: "",
                message: Content {
                    role: "user",
                    content: [Block {
                        block_type: "text",
                        text,
                    }],
                },
                parent_tool_use_id: None,
            }),
        }
    }
}

/// Whether a prompt stream item is written to the CLI.
pub fn check_stream_item(m: &UserMessage) -> Result<bool, Error> {
    match Obj::lossy(m.raw.get()).text("type").as_str() {
        "control_request" => Err(Error::StreamItem),
        "update_environment_variables" => Ok(false),
        _ => Ok(true),
    }
}

impl State {
    pub(super) fn send(&mut self, message: &UserMessage, to: &mut dyn Effects) {
        match check_stream_item(message) {
            Err(error) => {
                self.refuse(Some(error), false, Vec::new(), to);
                return;
            }
            Ok(false) => return,
            Ok(true) => {}
        }
        self.d.frames.prompted = true;
        self.touch();
        let mut line = one_line(&message.raw);
        if self.d.turns.verbatim {
            line = client_composed(line);
        }
        if self.waits_for_initialize() {
            self.hold(&line);
            return;
        }
        self.write(to, &line);
    }

    pub(super) fn waits_for_initialize(&self) -> bool {
        (self.d.startup || self.d.control.holds) && !self.d.control.answered
            || self.d.lifecycle.spare.holds_prompt()
    }

    pub(super) fn end_input(&mut self, to: &mut dyn Effects) {
        self.d.input_ended = true;
        self.touch();
        self.may_close_input(to);
    }
}

/// Go's json.Compact: the line without whitespace between its tokens.
fn one_line(raw: &RawValue) -> String {
    let mut line = String::with_capacity(raw.get().len());
    let mut in_string = false;
    let mut escaped = false;
    for c in raw.get().chars() {
        if in_string {
            in_string = escaped || c != '"';
            escaped = !escaped && c == '\\';
        } else if matches!(c, ' ' | '\t' | '\r' | '\n') {
            continue;
        } else {
            in_string = c == '"';
        }
        line.push(c);
    }
    line
}

fn client_composed(line: String) -> String {
    let Ok(mut fields) = parse::<Record<Raw>>(&line) else {
        return line;
    };
    let mut set = false;
    for (key, value) in &mut fields.0 {
        if key == "client_composed" {
            *value = to_raw(&true);
            set = true;
        }
    }
    if !set {
        fields.push("client_composed", to_raw(&true));
    }
    let members: Vec<String> = fields
        .iter()
        .map(|(key, value)| format!("{}:{}", super::opt::marshal(key), one_line(value)))
        .collect();
    format!("{{{}}}", members.join(","))
}
