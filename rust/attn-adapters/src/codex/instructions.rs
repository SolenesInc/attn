use std::time::Duration;

use attn_foundation::command::{self, Caller, HandlerError, SessionInstructionsArgs, Then};
use attn_harness::harness::{Host, Kind, OneShotRequest, user_env};
use attn_harness::headless::Task;
use attn_harness::{Named, RawJson};
use attn_protocol::SessionInstructionsResult;
use attn_rt::CancelCtx;
use attn_rt::files::{self, Fs};
use attn_transcript::transcript::find_codex_transcript_for_resume;

use super::harness::CODEX_ID;
use super::instructions_service::{
    ANSWER_SCHEMA, CONVERSATION_MAX, MODEL, ModelAnswer, fingerprint, instructions_prompt,
    parse_model_answer, project_codex_conversation, result_from_candidate, validate_candidate,
};
use super::trust::codex_home;

const TIMEOUT: Duration = Duration::from_secs(45);
const LOW_EFFORT: &str = "low";
const MEDIUM_EFFORT: &str = "medium";
const SNAPSHOT_MAX: u64 = 8 << 20;

/// The transcript that was asked about.
#[derive(Clone, Copy)]
pub struct Source<'a> {
    pub session: &'a str,
    pub path: &'a str,
    pub fingerprint: &'a str,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Refused {
    SessionNotFound,
    TranscriptUnavailable,
    ConversationTooLarge,
    ModelUnavailable,
    InvalidResponse,
    InvalidEvidence,
}

impl Refused {
    fn code(self) -> &'static str {
        match self {
            Refused::SessionNotFound => "session_not_found",
            Refused::TranscriptUnavailable => "transcript_unavailable",
            Refused::ConversationTooLarge => "conversation_too_large",
            Refused::ModelUnavailable => "model_unavailable",
            Refused::InvalidResponse => "invalid_response",
            Refused::InvalidEvidence => "invalid_evidence",
        }
    }

    fn message(self) -> &'static str {
        match self {
            Refused::SessionNotFound => "The target session was not found",
            Refused::TranscriptUnavailable => "The target transcript is unavailable",
            Refused::ConversationTooLarge => "The target conversation is too large to inspect",
            Refused::ModelUnavailable => "The session-instructions model is unavailable",
            Refused::InvalidResponse => "The model did not return valid structured output",
            Refused::InvalidEvidence => "The model did not return verifiable evidence",
        }
    }
}

/// What a client asks with `session instructions`.
pub async fn run_session_instructions(
    host: &dyn Host,
    ctx: &CancelCtx,
    caller: &Caller,
    args: &SessionInstructionsArgs,
) -> Result<Then, HandlerError> {
    let question = args.question.trim();
    if question.is_empty() {
        return Err(command::usage("{question} is required").into());
    }
    let sessions = host.sessions();
    let target = sessions.resolve(&args.id, &caller.profile).await?;
    let (ctx, _limit) = ctx.with_timeout(TIMEOUT);
    let asked = ask(host, &ctx, &target, question).await;
    match asked {
        Ok(result) => Then::answer(&result),
        Err(refused) => Err(command::refuse(refused.code(), refused.message()).into()),
    }
}

async fn ask(
    host: &dyn Host,
    ctx: &CancelCtx,
    target: &str,
    question: &str,
) -> Result<SessionInstructionsResult, Refused> {
    if target.trim().is_empty() {
        return Err(Refused::SessionNotFound);
    }
    let sessions = host.sessions();
    let session = sessions.get(target).await;
    let session = session.ok_or(Refused::SessionNotFound)?;
    if session.agent != CODEX_ID || session.kind != Kind::Terminal.as_str() {
        return Err(Refused::TranscriptUnavailable);
    }
    let stored = sessions.stored_conversation(target).await;
    let conversation = stored.conversation.trim().to_string();
    if conversation.is_empty() {
        return Err(Refused::TranscriptUnavailable);
    }
    let (env, stored) = (user_env(host).await, stored.path.trim().to_string());
    let path = files::outside(move |fs| {
        if !stored.is_empty() && fs.metadata(&stored).is_ok() {
            return stored;
        }
        find_codex_transcript_for_resume(fs, &codex_home(&env), &conversation)
            .trim()
            .into()
    });
    let path: String = path.await;
    if path.is_empty() {
        return Err(Refused::TranscriptUnavailable);
    }
    let read = path.clone();
    let snapshot = files::outside(move |fs| read_snapshot(fs, &read)).await;
    let snapshot = snapshot.ok_or(Refused::TranscriptUnavailable)?;
    let turns = project_codex_conversation(&snapshot).filter(|turns| !turns.is_empty());
    let turns = turns.ok_or(Refused::TranscriptUnavailable)?;
    if turns.iter().map(|turn| turn.text.len()).sum::<usize>() > CONVERSATION_MAX {
        return Err(Refused::ConversationTooLarge);
    }
    let source = Source {
        session: target,
        path: &path,
        fingerprint: &fingerprint(&snapshot),
    };
    let run = async |effort, before: &[String]| {
        let input = instructions_prompt(question, &turns, before);
        run_model(host, ctx, target, effort, input).await
    };
    let first = run(LOW_EFFORT, &[]).await?;
    let wrong = match first {
        None => vec!["the first response was not valid structured output".into()],
        Some(answer) => match validate_candidate(&answer, question, &turns).0 {
            wrong if wrong.is_empty() => {
                return Ok(result_from_candidate(&answer, source, LOW_EFFORT, &turns));
            }
            wrong => wrong,
        },
    };
    let retry = run(MEDIUM_EFFORT, &wrong).await?;
    let retry = retry.ok_or(Refused::InvalidResponse)?;
    match validate_candidate(&retry, question, &turns) {
        (wrong, _) if wrong.is_empty() => {
            Ok(result_from_candidate(&retry, source, MEDIUM_EFFORT, &turns))
        }
        (_, true) => Err(Refused::InvalidResponse),
        (_, false) => Err(Refused::InvalidEvidence),
    }
}

/// None when the file is not there, empty or too large.
fn read_snapshot(fs: &Fs, path: &str) -> Option<Vec<u8>> {
    let size = fs.metadata(path).ok()?.len();
    match size {
        1..=SNAPSHOT_MAX => fs.read(path).ok(),
        _ => None,
    }
}

/// None when the model answered with something else than an answer.
async fn run_model(
    host: &dyn Host,
    ctx: &CancelCtx,
    target: &str,
    effort: &str,
    input: String,
) -> Result<Option<ModelAnswer>, Refused> {
    let task = Task::SessionInstructions.as_str();
    let call = host.headless(task, CODEX_ID, target).await;
    let call = call.map_err(|_| Refused::ModelUnavailable)?;
    let request = OneShotRequest {
        model: MODEL.into(),
        effort: effort.into(),
        input,
        schema: RawJson::new(ANSWER_SCHEMA),
        ..OneShotRequest::default()
    };
    match call.run(ctx, request).await {
        Ok(result) => Ok(parse_model_answer(&result.text)),
        Err(failure) => {
            let diagnostic = match failure.result.diagnostics.trim() {
                "" => "unknown headless failure",
                diagnostic => diagnostic,
            };
            host.logf(&format!("session instructions model failed: {diagnostic}"));
            Err(Refused::ModelUnavailable)
        }
    }
}
