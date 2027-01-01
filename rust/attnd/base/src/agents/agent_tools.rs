use std::sync::LazyLock;

use attn_foundation::command::{CODE_USAGE, Caller, Refusal};
use attn_modules::catalog;
use attn_modules::catalog::{Catalog, Effect};
use attn_network::json::Raw;
use attn_network::mcpserver::{Content, Schema};
use attn_rt::{BoxFuture, golang};
use parking_lot::Mutex;
use serde_json::{Map, Value};

use crate::agents::agent_script::ledger_value;
use attnd_macros::methods;
use attnd_state::agents::agent_tools::{AgentTool, ToolDefinition};

const LOGGED_READ_CHARS: usize = 200; // The longest arguments of 10,906 reads agents ran on oma in a week were a seed_search query of 144 characters.

static CATALOG: LazyLock<Catalog> =
    LazyLock::new(|| catalog::builtin().expect("the built-in catalog is valid"));

pub fn tool_catalog() -> &'static Catalog {
    &CATALOG
}

/// What an agent looks for in what was said stays out of the log, as what was said does.
const LOGGED_BY_NAME: &str = "session search";

/// One call of a tool: who makes it, and what follows once the agent has its answer.
pub struct AgentCall {
    pub caller: Caller,
    pub who: String,
    /// The tools that not every launch is offered and the caller's is.
    pub launch: Vec<AgentTool>,
    pub after: Mutex<Vec<BoxFuture<()>>>,
    /// The hash of the token that a client called with. Its commands run only while the token stands.
    pub client_token: Option<String>,
}

pub fn schema(tool: &str, input: &Raw) -> Schema {
    Schema::parse(input).unwrap_or_else(|err| panic!("{tool}: input schema: {err}"))
}

#[methods]
impl ToolDefinition {
    pub fn effect(&self) -> &Effect {
        &self.effect
    }
}

#[methods]
impl AgentTool {
    pub fn changes(&self) -> bool {
        self.effect != Effect::READ
    }

    pub fn logged(&self, args: &Raw) -> String {
        match self.changes() || self.def.command == LOGGED_BY_NAME {
            true => self.def.name.clone(),
            false => logged_read(&self.def.name, args.text()),
        }
    }
}

pub fn logged_read(name: &str, args: &str) -> String {
    format!("{name} {}", ledger_value(args, LOGGED_READ_CHARS))
}

pub fn tool_json(answer: &impl serde::Serialize) -> String {
    golang::json_unescaped(answer).unwrap_or_default()
}

pub fn check_arguments(name: &str, raw: &Raw, schema: &Schema) -> Result<Value, Refusal> {
    let refuse = |message: String| Refusal {
        code: CODE_USAGE.into(),
        message,
        fix: format!("Call {name} with only the arguments it takes, and every one it requires."),
        arguments: true,
    };
    let args = match raw.text().trim() {
        "" | "null" => Value::Object(Map::new()),
        text => match serde_json::from_str(text) {
            Ok(args @ Value::Object(_)) => args,
            Ok(other) => {
                let kind = match other {
                    Value::Array(_) => "array",
                    Value::String(_) => "string",
                    Value::Bool(_) => "bool",
                    _ => "number",
                };
                return Err(refuse(format!(
                    "arguments must be a JSON object: json: cannot unmarshal {kind} into Go value of type map[string]interface {{}}"
                )));
            }
            Err(err) => return Err(refuse(format!("arguments must be a JSON object: {err}"))),
        },
    };
    schema.validate(&args).map_err(refuse)?;
    Ok(args)
}

pub fn text(text: String) -> Vec<Content> {
    vec![Content::Text { text }]
}
