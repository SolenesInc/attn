use std::fmt::Write;
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use attn_foundation::command::{CODE_RUN_UNKNOWN, Caller, Refusal, Then};
use attn_modules::catalog::Effect;
use attn_network::mcpserver::Content;
use attn_script as script;
use regex::Regex;
use serde::Deserialize;
use serde::de::{Deserializer, MapAccess, Visitor};
use serde_json::value::RawValue;

use crate::agents::agent_tools::{tool_catalog, tool_json};
use crate::machines::forward::CODE_HOME_LOST;
use attnd_state::agents::agent_tools::OfferedTools;

pub const SCRIPT_COMMAND_LIMIT: usize = 1000; // Reading and noting each child of a plot with 96 children is 192 commands.

pub const SCRIPT_CALL_LIMIT: Duration = Duration::from_secs(50); // The entry attn gives Claude Code times out at 60 s, and two delegate calls of 20 s fit.

pub const SCRIPT_LEDGER_CHARS: usize = 30_000; // attn's lines take their room before the script's text, so the ledger, with one more line of at most LEDGER_ARGS_CHARS and LEDGER_RECEIPT_CHARS, stays within RESULT_TEXT. 192 notes of 190 characters, each after a read, took 41,294: a call now makes about 140 of them.

const LEDGER_STRING_CHARS: usize = 120; // The notes a script cut out of other text wrongly were 44 to 60.

const LEDGER_ARGS_CHARS: usize = 1_000; // The longest of 131 changing calls in the stored bench runs, a plot, wrote 719.

pub const LEDGER_RECEIPT_CHARS: usize = 20_000; // A plot of 96 children answered 12,940.

pub const SCRIPT_PICTURE_LIMIT: usize = 16; // The busiest script of 185 benchmarked agent runs took 8 shots.

pub const CODE_ACTS: &str = "acts";

pub const CODE_COMMAND_LIMIT: &str = "command_limit";

pub const CODE_CHANGE_LIMIT: &str = "change_limit";

pub const CODE_CALL_LIMIT: &str = "call_limit";

pub const CODE_CLIENT_GONE: &str = "client_gone";

pub const NO_COMMAND_RAN: &str = "no command after the limit ran";

pub const RUN_THE_REST: &str = "Run the rest in another call.";

pub const EFFECT_KNOWN_ONLY_AT_HOME: [&str; 2] = ["module run", "tile call"];

/// Why a call of the tools ended, which a home hears of a command that it runs for one.
pub fn call_limit() -> String {
    format!("one call runs at most {} s", SCRIPT_CALL_LIMIT.as_secs())
}

pub fn refusal(code: &str, message: impl Into<String>, fix: impl Into<String>) -> Refusal {
    Refusal {
        code: code.into(),
        message: message.into(),
        fix: fix.into(),
        arguments: false,
    }
}

/// The tool that a script came through, and what the script may run.
pub struct ScriptTool {
    pub name: String,
    /// The most that a command of the script may do.
    pub most: Effect,
    /// Whether it is served to clients outside attn.
    pub external: bool,
    pub offered: Arc<OfferedTools>,
}

pub fn effect_rank(effect: &Effect) -> u8 {
    [Effect::READ, Effect::RECORD, Effect::ACT]
        .iter()
        .position(|known| known == effect)
        .map_or(3, |rank| rank as u8)
}

/// What the script has done.
#[derive(Default)]
pub struct SoFar {
    pub ran: usize,
    pub limit: String,
    pub limit_stops: &'static str,
    pub results: Vec<String>,
    pub ledger: Vec<String>,
    pub ledger_chars: usize,
    pub read_once: Vec<ReadOnce>,
    pub pictures: Vec<Content>,
    pub unshown: usize,
}

/// A result that no later call shows again.
pub struct ReadOnce {
    pub call: String,
    pub result: String,
}

/// Refuses what a caller that only reads asked for, unless it reads.
pub fn refuse_unless_it_reads(caller: &Caller, effect: &Effect, what: &str) -> Result<(), Refusal> {
    if !caller.only_reads || *effect == Effect::READ {
        return Ok(());
    }
    Err(refusal(
        CODE_ACTS,
        format!(
            "attn_record runs only what reads here, and {what} has effect {}",
            effect.as_str()
        ),
        "Call it in a script for attn_do.",
    ))
}

pub fn refused(name: &str, refusal: &Refusal) -> script::Answer {
    script::Answer {
        refusal: Some(script::Refusal {
            code: refusal.code.clone(),
            message: tool_catalog().tool_text(&refusal.message),
            fix: tool_catalog().tool_text(&refusal.fix),
            command: name.into(),
        }),
        ..script::Answer::default()
    }
}

/// What a command answers a script: text as it is, a guide in the tools' own words, anything else as JSON.
pub fn script_answer(then: &Then) -> script::Answer {
    let (text, json) = match then.text() {
        Some(text) if then.teaching => (tool_catalog().teaching_tool_text(&text), String::new()),
        Some(text) => (text, String::new()),
        None => (String::new(), tool_json(&then.result)),
    };
    script::Answer {
        text,
        json,
        refusal: None,
    }
}

pub fn may_have_taken_effect(refusal: &Refusal) -> bool {
    [
        CODE_CALL_LIMIT,
        CODE_CLIENT_GONE,
        CODE_HOME_LOST,
        CODE_RUN_UNKNOWN,
    ]
    .contains(&&refusal.code[..])
}

pub fn chars(text: &str) -> usize {
    text.chars().count()
}

impl SoFar {
    pub fn record(&mut self, line: String) {
        self.ledger_chars += chars(&line) + 1;
        self.ledger.push(line);
    }
}

pub fn ledger_call(name: &str, args: &str) -> String {
    format!("{name} {}", ledger_value(args, LEDGER_ARGS_CHARS))
}

/// JSON as a script would write it, on one line, with its long strings cut.
pub fn ledger_value(raw: &str, limit: usize) -> String {
    let mut out = String::new();
    write_ledger_value(&mut out, raw.trim());
    cut_end(&out, limit)
}

/// The fields of an object in the order they were written, also one that comes twice.
pub struct Fields<'a>(pub Vec<(String, &'a RawValue)>);

impl<'de: 'a, 'a> Deserialize<'de> for Fields<'a> {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        struct Read;
        impl<'de> Visitor<'de> for Read {
            type Value = Fields<'de>;

            fn expecting(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                to.write_str("an object")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Fields<'de>, A::Error> {
                let mut fields = Vec::new();
                while let Some(field) = map.next_entry()? {
                    fields.push(field);
                }
                Ok(Fields(fields))
            }
        }
        from.deserialize_map(Read)
    }
}

fn write_ledger_value(out: &mut String, raw: &str) {
    static IDENTIFIER: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^[A-Za-z_$][A-Za-z0-9_$]*$").expect("the pattern is valid"));
    match raw.bytes().next() {
        Some(b'{') => {
            let Fields(fields) = serde_json::from_str(raw).unwrap_or(Fields(Vec::new()));
            out.push('{');
            for (at, (key, value)) in fields.iter().enumerate() {
                let lead = if at > 0 { ", " } else { "" };
                let key = match IDENTIFIER.is_match(key) {
                    true => key.clone(),
                    false => tool_json(key),
                };
                let _ = write!(out, "{lead}{key}: ");
                write_ledger_value(out, value.get());
            }
            out.push('}');
        }
        Some(b'[') => {
            let items: Vec<&RawValue> = serde_json::from_str(raw).unwrap_or_default();
            out.push('[');
            for (at, item) in items.iter().enumerate() {
                if at > 0 {
                    out.push_str(", ");
                }
                write_ledger_value(out, item.get());
            }
            out.push(']');
        }
        Some(b'"') => {
            let text: String = serde_json::from_str(raw).unwrap_or_default();
            out.push_str(&tool_json(&cut_end(&text, LEDGER_STRING_CHARS)));
        }
        _ => out.push_str(raw),
    }
}

pub fn cut_end(text: &str, limit: usize) -> String {
    match text.char_indices().nth(limit) {
        None => text.into(),
        Some((at, _)) => format!("{}…", &text[..at]),
    }
}
