//! The catalog's commands: who may call each, what it answers, and how a refusal reads.

use std::collections::{BTreeMap, HashMap};
use std::error::Error;
use std::fmt;
use std::sync::Arc;

use attn_protocol::go_values::REFUSAL_UNCLASSIFIED;
use attn_protocol::{CommandRefusal, Response};
use attn_rt::golang::{self, quote};
use attn_rt::{BoxFuture, CancelCtx};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::value::RawValue;

use crate::protocol::{cli_text, mentioned_text, refusal_of};

#[rustfmt::skip]
mod generated;
pub use generated::*;

pub(crate) struct Spec {
    name: &'static str,
    needs_session: bool,
    anyone: bool,
    session_flag: bool,
    runs_without_daemon: bool,
    runs_here: bool,
    external: bool,
    caller: &'static str,
    session_target: bool,
    fixes: &'static [(&'static str, &'static str)],
}

fn spec(name: &str) -> Option<&'static Spec> {
    let at = SPECS.binary_search_by_key(&name, |spec| spec.name).ok()?;
    Some(&SPECS[at])
}

/// A paired program outside attn.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Client {
    pub id: String,
    pub name: String,
}

#[derive(Clone, Debug, Default)]
pub struct Caller {
    pub session: String,
    pub profile: String,
    pub terminal: String,
    pub directory: String,
    pub git_environment: BTreeMap<String, String>,
    pub through_tools: bool,
    pub only_reads: bool,
    pub launch_tools: Vec<LaunchTool>,
    /// The client that calls, or None when a session or the user does.
    pub client: Option<Client>,
}

/// A tool that not every launch is offered and the caller's is.
#[derive(Clone, Debug)]
pub struct LaunchTool {
    pub name: String,
    pub map_line: String,
    pub rules: String,
}

impl Caller {
    pub fn sees(&self, profile: &str) -> bool {
        match self.client {
            Some(_) => !self.profile.is_empty() && self.profile == profile,
            None => self.profile.is_empty() || self.profile == profile,
        }
    }

    pub fn launch_tool(&self, name: &str) -> Option<&LaunchTool> {
        self.launch_tools.iter().find(|tool| tool.name == name)
    }
}

pub const CODE_USAGE: &str = "usage";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Refusal {
    pub code: String,
    pub message: String,
    pub fix: String,
    /// Whether what the caller passed is at fault.
    pub arguments: bool,
}

impl fmt::Display for Refusal {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        to.write_str(&self.message)
    }
}

impl Error for Refusal {}

pub fn usage(message: impl Into<String>) -> Refusal {
    refuse(CODE_USAGE, message)
}

pub fn no_command(name: &str) -> Refusal {
    usage(format!("{} is not a command", quote(name)))
}

pub fn refuse(code: &str, message: impl Into<String>) -> Refusal {
    Refusal {
        code: code.into(),
        message: message.into(),
        fix: String::new(),
        arguments: true,
    }
}

pub fn as_refusal(err: &(dyn Error + 'static)) -> Refusal {
    let mut chain =
        std::iter::successors(Some(err), |err: &&(dyn Error + 'static)| (*err).source());
    if let Some(refusal) = chain.find_map(|err| err.downcast_ref::<Refusal>()) {
        return refusal.clone();
    }
    Refusal {
        code: refusal_of(err).unwrap_or(REFUSAL_UNCLASSIFIED).into(),
        message: mentioned_text(err),
        ..Refusal::default()
    }
}

/// What a handler answers, and what follows once the caller has it.
#[derive(Default)]
pub struct Then {
    pub result: Box<RawValue>,
    pub after: Option<BoxFuture<()>>,
    pub shown_once: bool,
    /// The result is a guide, which an agent's tools show in their own words for the commands it names.
    pub teaching: bool,
    /// The result is JSON as a program wrote it, so a string stays JSON.
    pub as_written: bool,
}

impl Then {
    pub fn teach(guide: impl Into<String>) -> Result<Then, HandlerError> {
        Ok(Then {
            teaching: true,
            ..Then::answer(&guide.into())?
        })
    }

    pub fn answer(result: &impl Serialize) -> Result<Then, HandlerError> {
        Ok(Then {
            result: RawValue::from_string(golang::json_unescaped(result)?)?,
            ..Then::default()
        })
    }

    /// The answer of a program, in its own JSON.
    pub fn as_written(json: Box<RawValue>) -> Then {
        Then {
            result: json,
            as_written: true,
            ..Then::default()
        }
    }

    /// The result when it is text.
    pub fn text(&self) -> Option<String> {
        if self.as_written {
            return None;
        }
        serde_json::from_str(self.result.get()).ok()
    }
}

pub type HandlerError = Box<dyn Error + Send + Sync>;

pub type Handler =
    Arc<dyn Fn(CancelCtx, Caller, &str) -> BoxFuture<Result<Then, HandlerError>> + Send + Sync>;

/// A handler of arguments of one type. It takes the place of a missing or null argument object with an empty one.
pub fn typed<A, F>(run: impl Fn(CancelCtx, Caller, A) -> F + Send + Sync + 'static) -> Handler
where
    A: DeserializeOwned + Default,
    F: Future<Output = Result<Then, HandlerError>> + Send + 'static,
{
    Arc::new(move |ctx, caller, raw| {
        let args = match raw.trim() {
            "" | "null" => Ok(A::default()),
            raw => serde_json::from_str(raw),
        };
        match args {
            Ok(args) => Box::pin(run(ctx, caller, args)),
            Err(err) => {
                let refused = usage(format!("arguments: {}", as_go_says(&err)));
                Box::pin(async move { Err(refused.into()) })
            }
        }
    })
}

/// Go names an unknown field its own way.
pub fn as_go_says(err: &serde_json::Error) -> String {
    let said = err.to_string();
    let unknown = said.strip_prefix("unknown field `");
    match unknown.and_then(|rest| rest.split_once('`')) {
        Some((field, _)) => format!("json: unknown field {}", quote(field)),
        None => said,
    }
}

/// An argument that is JSON of any kind, kept as it was written. A null is one too.
fn as_written<'de, D: Deserializer<'de>>(from: D) -> Result<Option<Box<RawValue>>, D::Error> {
    Box::<RawValue>::deserialize(from).map(Some)
}

/// Whether the catalog has the command, and whether it runs on the machine it is called on rather than at the home.
pub fn runs_here(name: &str) -> Option<bool> {
    spec(name).map(|spec| spec.runs_here)
}

pub fn caller_role(name: &str) -> &'static str {
    match spec(name) {
        Some(spec) if !spec.caller.is_empty() => spec.caller,
        _ => "caller",
    }
}

pub fn session_flag_names_target(name: &str) -> bool {
    spec(name).is_some_and(|spec| spec.session_target)
}

pub struct Layer {
    handlers: HashMap<&'static str, Handler>,
}

impl Layer {
    /// Fails when a command of the catalog has no handler, or a handler no command.
    pub fn new(handlers: HashMap<&'static str, Handler>) -> Result<Layer, String> {
        Layer::serving(handlers, |_| true)
    }

    pub fn without_daemon(handlers: HashMap<&'static str, Handler>) -> Result<Layer, String> {
        Layer::serving(handlers, |spec| spec.runs_without_daemon)
    }

    fn serving(
        handlers: HashMap<&'static str, Handler>,
        serves: fn(&Spec) -> bool,
    ) -> Result<Layer, String> {
        let unknown = handlers
            .keys()
            .filter(|name| !spec(name).is_some_and(serves));
        let unknown = unknown.map(|name| {
            let name = quote(name);
            format!("handler for {name}, which is not a catalog command this layer serves")
        });
        let missing = SPECS
            .iter()
            .filter(|spec| serves(spec) && !handlers.contains_key(spec.name));
        let missing = missing.map(|spec| format!("no handler for {}", quote(spec.name)));
        let mut problems: Vec<_> = unknown.chain(missing).collect();
        if problems.is_empty() {
            return Ok(Layer { handlers });
        }
        problems.sort();
        Err(format!("command layer: {}", problems.join("; ")))
    }

    /// The arguments are a JSON object, or empty.
    pub async fn run(
        &self,
        ctx: CancelCtx,
        caller: Caller,
        name: &str,
        args: &str,
    ) -> Result<Then, Refusal> {
        let (Some(handler), Some(spec)) = (self.handlers.get(name), spec(name)) else {
            return Err(no_command(name));
        };
        if caller.client.is_some() {
            if caller.profile.is_empty() {
                let unbound = "external client caller has no bound profile";
                return Err(refuse(CODE_NOT_ALLOWED, unbound));
            }
            if !spec.external {
                let name = quote(name);
                let not_served = format!("{name} is not available to external clients");
                return Err(refuse(CODE_NOT_ALLOWED, not_served));
            }
        }
        if !caller.terminal.is_empty()
            && !spec.anyone
            && (spec.needs_session || caller.profile.is_empty())
        {
            let shows_none = format!("terminal {} is not showing a session", caller.terminal);
            return Err(refuse(
                "no_session",
                match spec.session_flag {
                    false => shows_none,
                    true => format!(
                        "{shows_none}; pass {{session}} <id> to identify the caller; {{profile}} <name|id> selects a garden and does not identify a session"
                    ),
                },
            ));
        }
        handler(ctx, caller, args).await.map_err(|err| {
            let mut refusal = as_refusal(&*err);
            let mut fixes = spec.fixes.iter();
            if refusal.fix.is_empty()
                && let Some((_, fix)) = fixes.find(|(code, _)| *code == refusal.code)
            {
                refusal.fix = fix.to_string();
            }
            refusal
        })
    }
}

/// The answer to a command that did what it was asked, with its result in the order that the handler wrote it.
#[derive(Serialize)]
pub struct Done {
    command_result: Box<RawValue>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    command_shown_once: bool,
    ok: bool,
}

/// The answer to a command, as the socket carries it.
#[derive(Serialize)]
#[serde(untagged)]
pub enum Reply {
    Done(Done),
    Refused(Box<Response>),
}

impl Reply {
    /// The second is what follows once the caller has the first.
    pub fn of(ran: Result<Then, Refusal>) -> (Reply, Option<BoxFuture<()>>) {
        match ran {
            Ok(then) => {
                let done = Done {
                    command_result: then.result,
                    command_shown_once: then.shown_once,
                    ok: true,
                };
                (Reply::Done(done), then.after)
            }
            Err(refusal) => (Reply::Refused(Box::new(refused(refusal))), None),
        }
    }
}

pub fn refused(refusal: Refusal) -> Response {
    let mut reply = Response::default();
    if !refusal.arguments {
        reply.error = Some(cli_text(&refusal.message).into_owned());
        reply.refusal = Some(refusal.code.clone());
    }
    reply.command_refusal = Some(CommandRefusal {
        code: refusal.code,
        message: refusal.message,
        fix: Some(refusal.fix).filter(|fix| !fix.is_empty()),
    });
    reply
}
