//! The catalog's commands: who may call each, what it answers, and how a refusal reads.

use std::collections::{BTreeMap, HashMap};
use std::error::Error;
use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use attn_protocol::go_values::REFUSAL_UNCLASSIFIED;
use attn_protocol::{CommandRefusal, Response};
use attn_rt::golang::{self, quote};
use attn_rt::{BoxFuture, CancelCtx};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::value::RawValue;

use crate::protocol::{RefusedError, cli_text, mentioned_text, refusal_of};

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

/// Structured error returned by catalog command handlers.
///
/// Bare strings and arbitrary boxed errors do not convert into `CommandError`, and
/// `CommandError::refuse` requires a closed [`RefusalCode`]:
///
/// ```compile_fail,E0277
/// use attn_foundation::command::CommandError;
/// let _: CommandError = String::from("oops").into();
/// ```
///
/// ```compile_fail,E0277
/// use attn_foundation::command::CommandError;
/// let _: CommandError = "oops".into();
/// ```
///
/// ```compile_fail,E0277
/// use attn_foundation::command::{CommandError, HandlerError};
/// let err: HandlerError = "oops".into();
/// let _: CommandError = err.into();
/// ```
///
/// ```compile_fail,E0308
/// use attn_foundation::command::CommandError;
/// let _ = CommandError::refuse("not_found", "missing");
/// ```
///
/// Structured refusals convert cleanly:
///
/// ```
/// use attn_foundation::command::{CommandError, Refusal, RefusalCode, refuse};
/// use attn_foundation::protocol::RefusedError;
/// let _: CommandError = CommandError::refuse(RefusalCode::NotFound, "missing");
/// let _: CommandError = refuse("not_found", "missing").into();
/// let _: CommandError = Refusal::default().into();
/// let _: CommandError = RefusedError::new("not_found", "missing").into();
/// ```
#[derive(Debug)]
pub enum CommandError {
    Refusal(Refusal),
    Retryable {
        code: RefusalCode,
        message: String,
        retry_after: Option<Duration>,
    },
    Internal {
        op: &'static str,
        source: Box<dyn Error + Send + Sync>,
    },
}

impl CommandError {
    pub fn refuse(code: RefusalCode, message: impl Into<String>) -> Self {
        Self::Refusal(refuse(code.as_str(), message))
    }

    pub fn usage(message: impl Into<String>) -> Self {
        Self::refuse(RefusalCode::Usage, message)
    }

    pub fn retryable(
        code: RefusalCode,
        message: impl Into<String>,
        retry_after: Option<Duration>,
    ) -> Self {
        Self::Retryable {
            code,
            message: message.into(),
            retry_after,
        }
    }

    pub fn internal(op: &'static str, source: impl Error + Send + Sync + 'static) -> Self {
        Self::Internal {
            op,
            source: Box::new(source),
        }
    }

    pub fn from_legacy(op: &'static str, err: impl Into<HandlerError>) -> Self {
        let err = err.into();
        if let Some(command_err) = error_chain(&*err).find_map(|e| e.downcast_ref::<CommandError>())
        {
            return Self::Refusal(command_err.to_refusal());
        }
        if let Some(refusal) = error_chain(&*err).find_map(|e| e.downcast_ref::<Refusal>()) {
            return Self::Refusal(refusal.clone());
        }
        if let Some(code) = refusal_of(&*err) {
            return Self::Refusal(Refusal {
                code: code.into(),
                message: mentioned_text(&*err),
                ..Refusal::default()
            });
        }
        Self::Internal { op, source: err }
    }

    pub fn to_refusal(&self) -> Refusal {
        match self {
            Self::Refusal(refusal) => refusal.clone(),
            Self::Retryable { code, message, .. } => Refusal {
                code: code.as_str().into(),
                message: message.clone(),
                fix: String::new(),
                arguments: false,
            },
            Self::Internal { op, source } => {
                let mut refusal = as_refusal(&**source);
                if !op.is_empty() && refusal.code == REFUSAL_UNCLASSIFIED {
                    refusal.message = format!("{op}: {}", refusal.message);
                }
                refusal
            }
        }
    }
}

impl fmt::Display for CommandError {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Refusal(refusal) => fmt::Display::fmt(refusal, to),
            Self::Retryable { message, .. } => to.write_str(message),
            Self::Internal { op: "", source } => fmt::Display::fmt(source, to),
            Self::Internal { op, source } => write!(to, "{op}: {source}"),
        }
    }
}

impl Error for CommandError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Refusal(refusal) => Some(refusal),
            Self::Retryable { .. } => None,
            Self::Internal { source, .. } => Some(&**source),
        }
    }
}

impl From<Refusal> for CommandError {
    fn from(refusal: Refusal) -> Self {
        Self::Refusal(refusal)
    }
}

impl From<RefusedError> for CommandError {
    fn from(err: RefusedError) -> Self {
        Self::Refusal(Refusal {
            code: err.refusal().into(),
            message: err.mentioned().into(),
            fix: String::new(),
            arguments: false,
        })
    }
}

fn error_chain<'a>(
    err: &'a (dyn Error + 'static),
) -> impl Iterator<Item = &'a (dyn Error + 'static)> {
    std::iter::successors(Some(err), |err: &&(dyn Error + 'static)| (*err).source())
}

pub fn as_refusal(err: &(dyn Error + 'static)) -> Refusal {
    if let Some(command_err) = error_chain(err).find_map(|err| err.downcast_ref::<CommandError>()) {
        return command_err.to_refusal();
    }
    if let Some(refusal) = error_chain(err).find_map(|err| err.downcast_ref::<Refusal>()) {
        return refusal.clone();
    }
    Refusal {
        code: refusal_of(err).unwrap_or(REFUSAL_UNCLASSIFIED).into(),
        message: mentioned_text(err),
        ..Refusal::default()
    }
}

pub trait EncodeError {
    fn encode(err: serde_json::Error) -> Self;
}

impl EncodeError for CommandError {
    fn encode(err: serde_json::Error) -> Self {
        CommandError::internal("encode command result", err)
    }
}

impl EncodeError for HandlerError {
    fn encode(err: serde_json::Error) -> Self {
        err.into()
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
    pub fn teach<E: EncodeError>(guide: impl Into<String>) -> Result<Then, E> {
        Ok(Then {
            teaching: true,
            ..Then::answer::<E>(&guide.into())?
        })
    }

    pub fn answer<E: EncodeError>(result: &impl Serialize) -> Result<Then, E> {
        let json = golang::json_unescaped(result).map_err(E::encode)?;
        let result = RawValue::from_string(json).map_err(E::encode)?;
        Ok(Then {
            result,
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
    F: Future<Output = Result<Then, CommandError>> + Send + 'static,
{
    Arc::new(move |ctx, caller, raw| {
        let args = match raw.trim() {
            "" | "null" => Ok(A::default()),
            raw => serde_json::from_str(raw),
        };
        match args {
            Ok(args) => {
                let fut = run(ctx, caller, args);
                Box::pin(async move {
                    fut.await
                        .map_err(|err| HandlerError::from(err.to_refusal()))
                })
            }
            Err(err) => {
                let refused = usage(format!("arguments: {}", as_go_says(&err)));
                Box::pin(async move { Err(refused.into()) })
            }
        }
    })
}

/// Legacy handler accepting untyped [`HandlerError`].
pub fn typed_legacy<A, F>(
    run: impl Fn(CancelCtx, Caller, A) -> F + Send + Sync + 'static,
) -> Handler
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
            let mut fixes = spec.fixes.iter().chain(SERVER_FIXES.iter());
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
        reply.refusal = Some(attn_protocol::Refusal::from_wire(refusal.code.clone()));
    }
    reply.command_refusal = Some(CommandRefusal {
        code: refusal.code,
        message: refusal.message,
        fix: Some(refusal.fix).filter(|fix| !fix.is_empty()),
    });
    reply
}
