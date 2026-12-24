use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use super::opt::parse_object;
use super::opt::{Null, Obj, Raw, Record, parse, present, to_raw};
use super::{Effects, Error, InboundRequest, OutboundRequest, PendingCall, State, control_request};

#[derive(Debug, Clone, Default, Serialize)]
pub struct GetSettingsRequest {}

impl OutboundRequest for GetSettingsRequest {
    const SUBTYPE: &'static str = "get_settings";
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct GetUsageRequest {
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub skip_behaviors: Option<bool>,
}

impl OutboundRequest for GetUsageRequest {
    const SUBTYPE: &'static str = "get_usage";
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct ReadFileRequest {
    pub path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_bytes: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub encoding: Option<String>,
}

impl OutboundRequest for ReadFileRequest {
    const SUBTYPE: &'static str = "read_file";
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct SeedReadStateRequest {
    pub path: String,
    pub mtime: i64,
}

impl OutboundRequest for SeedReadStateRequest {
    const SUBTYPE: &'static str = "seed_read_state";
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct SetMaxThinkingTokensRequest {
    #[serde(skip_serializing_if = "Null::is_absent")]
    pub max_thinking_tokens: Null<i64>,
    #[serde(skip_serializing_if = "Null::is_absent")]
    pub thinking_display: Null<String>,
}

impl OutboundRequest for SetMaxThinkingTokensRequest {
    const SUBTYPE: &'static str = "set_max_thinking_tokens";
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct SetModelRequest {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
}

impl OutboundRequest for SetModelRequest {
    const SUBTYPE: &'static str = "set_model";
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ReadFileOptions {
    #[serde(
        rename = "maxBytes",
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub max_bytes: Option<i64>,
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub encoding: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct UsageOptions {
    #[serde(
        rename = "skipBehaviors",
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub skip_behaviors: Option<bool>,
}

macro_rules! raw_answers {
    ($($name:ident),*) => {$(
        #[derive(Debug, Clone, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $name {
            pub raw: Raw,
        }
    )*};
}

raw_answers![
    AccountInfo,
    SlashCommand,
    ModelInfo,
    AgentInfo,
    UsageReport,
    ReadFileResponse
];

#[derive(Debug, Clone, Default)]
pub struct AppliedSettings {
    pub model: String,
    pub effort: String,
    pub raw: Option<Raw>,
}

pub fn read_applied_settings(response: &str) -> Result<AppliedSettings, Error> {
    let read = |e: &str| Error::Other(format!("claudesdk: read the get_settings answer{e}"));
    let answer = Obj::read(response).ok_or_else(|| read(""))?;
    let raw = answer.raw("applied").cloned();
    let applied = raw
        .as_ref()
        .and_then(|applied| Obj::read(applied.get()))
        .ok_or_else(|| read("'s applied settings"))?;
    let (Some(model), Some(effort)) = (
        applied.checked::<String>("model"),
        applied.checked::<String>("effort"),
    ) else {
        return Err(read("'s applied settings"));
    };
    Ok(AppliedSettings { model, effort, raw })
}

/// Refuses more arguments than a method takes.
pub(super) fn takes(method: &str, args: &[Raw], count: usize) -> Result<(), Error> {
    if args.len() > count {
        return Err(Error::Other(format!(
            "claudesdk: {method} takes {count} arguments, got {}",
            args.len()
        )));
    }
    Ok(())
}

/// The argument at i, None when the caller gave none.
pub(super) fn argument<T: DeserializeOwned>(
    method: &str,
    args: &[Raw],
    i: usize,
) -> Result<Option<T>, Error> {
    args.get(i)
        .map(|arg| {
            parse(arg.get()).map_err(|e| {
                Error::Other(format!("claudesdk: argument {} of {method}: {e}", i + 1))
            })
        })
        .transpose()
}

pub(super) fn object_argument<T: DeserializeOwned + Default>(
    method: &str,
    args: &[Raw],
    i: usize,
) -> Result<T, Error> {
    args.get(i).map_or(Ok(T::default()), |arg| {
        parse_object(arg.get())
            .map_err(|e| Error::Other(format!("claudesdk: argument {} of {method}: {e}", i + 1)))
    })
}

/// The argument at i, where a null and no argument are the zero value.
pub(super) fn zero_argument<T: DeserializeOwned + Default>(
    method: &str,
    args: &[Raw],
    i: usize,
) -> Result<T, Error> {
    Ok(argument::<Option<T>>(method, args, i)?
        .flatten()
        .unwrap_or_default())
}

fn answer_part(object: Option<&Raw>, name: &str) -> Result<Option<Raw>, Error> {
    let fields: Record<Raw> =
        parse(object.map_or("", |o| o.get())).map_err(|e| Error::Other(e.to_string()))?;
    Ok(fields.get(name).cloned())
}

fn read_answer(
    s: &mut State,
    method: &str,
    reference: &str,
    args: &[Raw],
    to: &mut dyn Effects,
) -> Result<(), Error> {
    takes(method, args, 0)?;
    s.read_answer(reference.into(), to);
    Ok(())
}

pub(super) fn call_account_info(
    s: &mut State,
    reference: &str,
    args: &[Raw],
    to: &mut dyn Effects,
) -> Result<(), Error> {
    read_answer(s, "accountInfo", reference, args, to)
}

pub(super) fn result_account_info(response: Option<&Raw>) -> Result<Option<Raw>, Error> {
    answer_part(response, "account")
}

pub(super) fn call_initialization_result(
    s: &mut State,
    reference: &str,
    args: &[Raw],
    to: &mut dyn Effects,
) -> Result<(), Error> {
    read_answer(s, "initializationResult", reference, args, to)
}

pub(super) fn call_read_file(
    s: &mut State,
    reference: &str,
    args: &[Raw],
    to: &mut dyn Effects,
) -> Result<(), Error> {
    const METHOD: &str = "readFile";
    takes(METHOD, args, 2)?;
    let path = zero_argument(METHOD, args, 0)?;
    let options: ReadFileOptions = object_argument(METHOD, args, 1)?;
    let request = ReadFileRequest {
        path,
        max_bytes: options.max_bytes,
        encoding: options.encoding,
    };
    s.call(reference.into(), request.into(), to);
    Ok(())
}

pub(super) fn call_reinitialize(
    s: &mut State,
    reference: &str,
    args: &[Raw],
    to: &mut dyn Effects,
) -> Result<(), Error> {
    takes("reinitialize", args, 0)?;
    let id = s.mint();
    s.d.calls.push(PendingCall {
        id: id.clone(),
        reference: reference.into(),
        redeliver: true,
    });
    s.touch();
    let request =
        s.d.control
            .request
            .clone()
            .unwrap_or_else(super::opt::null_raw);
    s.write(to, &control_request(&id, &request));
    Ok(())
}

impl State {
    pub(super) fn redeliver(&mut self, frame: &Raw, to: &mut dyn Effects) {
        let pending = Obj::lossy(frame.get())
            .get::<Vec<Raw>>("pending_permission_requests")
            .unwrap_or_default();
        for request in pending {
            self.inbound(request.get(), to);
        }
    }
}

pub(super) fn call_seed_read_state(
    s: &mut State,
    reference: &str,
    args: &[Raw],
    to: &mut dyn Effects,
) -> Result<(), Error> {
    const METHOD: &str = "seedReadState";
    takes(METHOD, args, 2)?;
    let request = SeedReadStateRequest {
        path: zero_argument(METHOD, args, 0)?,
        mtime: zero_argument(METHOD, args, 1)?,
    };
    s.call(reference.into(), request.into(), to);
    Ok(())
}

pub(super) fn call_set_max_thinking_tokens(
    s: &mut State,
    reference: &str,
    args: &[Raw],
    to: &mut dyn Effects,
) -> Result<(), Error> {
    const METHOD: &str = "setMaxThinkingTokens";
    takes(METHOD, args, 2)?;
    let request = SetMaxThinkingTokensRequest {
        max_thinking_tokens: argument(METHOD, args, 0)?.unwrap_or_default(),
        thinking_display: argument(METHOD, args, 1)?.unwrap_or_default(),
    };
    s.call(reference.into(), request.into(), to);
    Ok(())
}

pub(super) fn call_set_model(
    s: &mut State,
    reference: &str,
    args: &[Raw],
    to: &mut dyn Effects,
) -> Result<(), Error> {
    const METHOD: &str = "setModel";
    takes(METHOD, args, 1)?;
    let model = argument::<Option<String>>(METHOD, args, 0)?.map(Option::unwrap_or_default);
    s.call(reference.into(), SetModelRequest { model }.into(), to);
    Ok(())
}

pub(super) fn call_supported_agents(
    s: &mut State,
    reference: &str,
    args: &[Raw],
    to: &mut dyn Effects,
) -> Result<(), Error> {
    read_answer(s, "supportedAgents", reference, args, to)
}

pub(super) fn result_supported_agents(response: Option<&Raw>) -> Result<Option<Raw>, Error> {
    answer_part(response, "agents")
}

pub(super) fn call_supported_commands(
    s: &mut State,
    reference: &str,
    args: &[Raw],
    to: &mut dyn Effects,
) -> Result<(), Error> {
    takes("supportedCommands", args, 0)?;
    if let Some(commands) = &s.d.control.commands {
        let mut pushed = Record::new();
        pushed.push("commands", commands.clone());
        to.resolve(super::Resolve {
            reference: reference.into(),
            result: Ok(Some(to_raw(&pushed))),
        });
        return Ok(());
    }
    s.read_answer(reference.into(), to);
    Ok(())
}

pub(super) fn result_supported_commands(response: Option<&Raw>) -> Result<Option<Raw>, Error> {
    answer_part(response, "commands")
}

pub(super) fn call_supported_models(
    s: &mut State,
    reference: &str,
    args: &[Raw],
    to: &mut dyn Effects,
) -> Result<(), Error> {
    read_answer(s, "supportedModels", reference, args, to)
}

pub(super) fn result_supported_models(response: Option<&Raw>) -> Result<Option<Raw>, Error> {
    answer_part(response, "models")
}

pub(super) fn call_usage_experimental(
    s: &mut State,
    reference: &str,
    args: &[Raw],
    to: &mut dyn Effects,
) -> Result<(), Error> {
    const METHOD: &str = "usage_EXPERIMENTAL_MAY_CHANGE_DO_NOT_RELY_ON_THIS_API_YET";
    takes(METHOD, args, 1)?;
    let options: UsageOptions = object_argument(METHOD, args, 0)?;
    let request = GetUsageRequest {
        skip_behaviors: options.skip_behaviors,
    };
    s.call(reference.into(), request.into(), to);
    Ok(())
}

pub(super) fn decode_internal_only(_id: &str, _request: &Raw) -> Result<InboundRequest, Error> {
    Err(Error::NotPorted)
}
