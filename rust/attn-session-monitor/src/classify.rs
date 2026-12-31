use std::sync::Arc;
use std::time::{Duration, SystemTime};

use attn_foundation::statemarker;
use attn_harness::harness::{AssistantReply, NoNewAssistantTurn, UnjudgedReplies, VerdictAsk};
use attn_harness::{Error, cause, headless};
use attn_machine::statetrace::{Observation, Outcome};
use attn_protocol::SessionState;
use attn_rt::golang::{quote, tolerant_text};
use attn_rt::{CancelCtx, files, pausepoint};
use attn_transcript::classifier::{VERDICT_PARKED, compose_yield_input};
use attn_transcript::transcript::extract_last_assistant_message;

use crate::evidence::standing_verdict;
use crate::pausepoints;
use crate::registry::{ClassifyRequest, Monitor};
use crate::stops::ClassifyingTurn;
use crate::trace::STATE_SOURCE_CLASSIFIER;

#[cfg(test)]
mod corpus;

const CLASSIFIER_TIMEOUT: Duration = Duration::from_secs(30);
const REPLY_CHARS: usize = 500;

#[derive(Clone, Debug, PartialEq, Eq)]
enum Decision {
    Apply { state: String, reason: &'static str },
    ReadTranscript,
    RunClassifier,
    Skip { reason: &'static str },
}

fn apply(state: &str, reason: &'static str) -> Decision {
    Decision::Apply {
        state: state.into(),
        reason,
    }
}

/// Whether the harness yielded with work in the background, which its stop names.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StopClassification {
    pub yielded: bool,
    pub running_background_tasks: Vec<String>,
}

fn before_transcript(
    transcript_enabled: bool,
    classifier_enabled: bool,
    stop: &StopClassification,
) -> Decision {
    if stop.yielded && !(transcript_enabled && classifier_enabled) {
        Decision::Skip {
            reason: "yield_unjudgeable",
        }
    } else if !transcript_enabled {
        apply(SessionState::Idle.as_str(), "transcript_disabled")
    } else if !classifier_enabled {
        apply(SessionState::Idle.as_str(), "classifier_disabled")
    } else {
        Decision::ReadTranscript
    }
}

fn after_transcript(reply: &Result<AssistantReply, Error>, stop: &StopClassification) -> Decision {
    match reply {
        Err(err) if cause::<NoNewAssistantTurn>(&**err).is_some() => Decision::Skip {
            reason: "no_new_assistant_turn",
        },
        Err(_) if stop.yielded => Decision::Skip {
            reason: "yield_transcript_parse_error",
        },
        Err(_) => apply(SessionState::Unknown.as_str(), "transcript_parse_error"),
        Ok(reply) if !reply.text.trim().is_empty() => Decision::RunClassifier,
        Ok(_) if stop.yielded => Decision::Skip {
            reason: "yield_empty_message",
        },
        Ok(_) => apply(SessionState::Idle.as_str(), "empty_last_message"),
    }
}

fn after_verdict(verdict: &Result<String, Error>, stop: &StopClassification) -> Decision {
    match verdict.as_deref() {
        Err(_) => apply(SessionState::Unknown.as_str(), "classifier_error"),
        Ok(state) if state == SessionState::Unknown.as_str() => apply(
            SessionState::Unknown.as_str(),
            "classifier_unknown_response",
        ),
        Ok(VERDICT_PARKED) if !stop.yielded => apply(
            SessionState::Unknown.as_str(),
            "classifier_parked_without_yield",
        ),
        Ok(state) => apply(state, "classifier"),
    }
}

/// The verdict that the agent wrote in its message, for a machine that runs no headless tasks.
pub fn classify_from_marker(
    log: impl Fn(String),
    label: &str,
    text: &str,
) -> Result<String, Error> {
    match statemarker::parse(text) {
        Err(err) => {
            log(format!(
                "classifySessionState: session={label} state marker unusable: {err}"
            ));
            Err(err.into())
        }
        Ok(None) => Err(headless::refusal("classifier").into()),
        Ok(Some(state)) => {
            log(format!(
                "classifySessionState: session={label} state marker verdict={state} (headless tasks off)"
            ));
            Ok(state)
        }
    }
}

impl Monitor {
    pub async fn classify_stop(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        transcript_path: &str,
        stop: StopClassification,
        started: SystemTime,
    ) {
        self.classify_transcript(ctx, transcript_path, stop, None, started)
            .await;
    }

    pub(crate) async fn classify_transcript(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        transcript_path: &str,
        stop: StopClassification,
        unjudged: Option<UnjudgedReplies>,
        started: SystemTime,
    ) {
        if !self.current() {
            return;
        }
        let label = self.label();
        self.log(format!(
            "classifySessionState: starting for session={label}, transcript={transcript_path}"
        ));
        let agent = self.agent();
        self.record_classifier_started(started).await;

        let signals = self.adapter(&agent).facts().signals;
        let decision = before_transcript(signals.stops_readable, signals.stops_classified, &stop);
        if decision != Decision::ReadTranscript {
            return self.apply_classification(started, started, decision).await;
        }

        let path = self.transcript_path_for(transcript_path).await;
        if path != transcript_path {
            self.log(format!(
                "classifySessionState: session {label} resolved transcript path {} -> {}",
                quote(transcript_path),
                quote(&path)
            ));
        }
        self.log(format!(
            "classifySessionState: parsing transcript for session {label}"
        ));
        let ask = VerdictAsk {
            at: started,
            judged_turn: self.lock().classified_turn.clone(),
            unjudged,
        };
        let taken = self.take_last_reply(ctx, &agent, &path, &ask).await;
        let (reply, _classifying) = match taken {
            Ok((reply, classifying)) => (Ok(reply), classifying),
            Err(err) => (Err(err), None),
        };
        if let Err(err) = &reply {
            self.log(format!(
                "classifySessionState: transcript read failed for {label}: {err} (transcript={path})"
            ));
        }
        self.classify_reply(started, reply, stop).await;
    }

    pub async fn classify_message(
        self: &Arc<Self>,
        last_message: &str,
        stop: StopClassification,
        started: SystemTime,
    ) {
        if !self.current() {
            return;
        }
        self.record_classifier_started(started).await;
        let reply = AssistantReply {
            text: last_message.into(),
            ..AssistantReply::default()
        };
        self.classify_reply(started, Ok(reply), stop).await;
    }

    async fn classify_reply(
        self: &Arc<Self>,
        started: SystemTime,
        reply: Result<AssistantReply, Error>,
        stop: StopClassification,
    ) {
        let label = self.label();
        let decision = after_transcript(&reply, &stop);
        let reply = reply.unwrap_or_default();
        let judged_through = reply.at.unwrap_or(started);
        if decision != Decision::RunClassifier {
            return self
                .apply_classification(started, judged_through, decision)
                .await;
        }
        let last_message = reply.text.trim();
        self.log(format!(
            "classifySessionState: last message for session {label}: {}",
            preview(last_message, 100)
        ));
        let text = match stop.yielded {
            true => compose_yield_input(last_message, &stop.running_background_tasks),
            false => last_message.to_string(),
        };
        let (request, headless) = {
            let locked = self.lock();
            let request = ClassifyRequest {
                session: locked.session.clone(),
                profile: locked.profile.clone(),
                agent: locked.agent.clone(),
                directory: locked.directory.clone(),
                text,
                timeout: CLASSIFIER_TIMEOUT,
            };
            (request, locked.policy.headless)
        };
        self.log(format!(
            "classifySessionState: calling classifier for session {label}"
        ));
        let verdict = self.run_classifier(request, headless).await;
        if let Err(err) = &verdict {
            self.log(format!(
                "classifySessionState: classifier error for {label}: {err}"
            ));
        }
        let decision = after_verdict(&verdict, &stop);
        if !reply.turn.is_empty() {
            self.finish_classifying_turn(&reply.turn);
        }
        self.apply_classification(started, judged_through, decision)
            .await;
    }

    async fn apply_classification(
        self: &Arc<Self>,
        started: SystemTime,
        judged_through: SystemTime,
        decision: Decision,
    ) {
        pausepoint::at(pausepoints::CLASSIFIER_VERDICT_REACHED).await;
        let label = self.label();
        let (state, reason) = match decision {
            Decision::Apply { state, reason } => (state, reason),
            Decision::Skip { reason } => {
                self.log(format!(
                    "classifySessionState: session={label} no state applied reason={reason}"
                ));
                self.trace(Observation {
                    source: STATE_SOURCE_CLASSIFIER.into(),
                    reason: reason.into(),
                    outcome: Outcome::Skipped,
                    ..Observation::default()
                });
                return self.conclude_classification(started, None, None).await;
            }
            Decision::ReadTranscript | Decision::RunClassifier => return,
        };
        self.log(format!(
            "classifySessionState: session={label} state={state} reason={reason}"
        ));
        let verdict = standing_verdict(&state, started, Some(judged_through));
        self.trace(Observation {
            source: STATE_SOURCE_CLASSIFIER.into(),
            detail: reason.into(),
            observed_at: Some(started),
            claim: state,
            outcome: Outcome::Observed,
            ..Observation::default()
        });
        self.conclude_classification(started, verdict, Some(judged_through))
            .await;
        pausepoint::at(pausepoints::CLASSIFIER_VERDICT_APPLIED).await;
    }

    async fn run_classifier(
        self: &Arc<Self>,
        request: ClassifyRequest,
        headless: bool,
    ) -> Result<String, Error> {
        if !headless {
            self.log("headless task refused (classifier)".into());
            let log = |line| self.log(line);
            return classify_from_marker(log, &self.label(), &request.text);
        }
        let (ctx, _guard) = CancelCtx::background().with_timeout(request.timeout);
        self.registry.host.classify(&ctx, request).await
    }

    async fn take_last_reply(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        agent: &str,
        path: &str,
        ask: &VerdictAsk,
    ) -> Result<(AssistantReply, Option<ClassifyingTurn>), Error> {
        let mut reply = self.last_reply(ctx, agent, path, ask).await?;
        reply.turn = reply.turn.trim().into();
        if reply.turn.is_empty() {
            return Ok((reply, None));
        }
        let classifying = self.begin_classifying_turn(&reply.turn);
        let classifying = classifying.ok_or(NoNewAssistantTurn)?;
        Ok((reply, Some(classifying)))
    }

    async fn last_reply(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        agent: &str,
        path: &str,
        ask: &VerdictAsk,
    ) -> Result<AssistantReply, Error> {
        let adapter = self.adapter(agent);
        if let Some(part) = adapter.transcript() {
            return part.last_assistant(ctx, path, REPLY_CHARS, ask).await;
        }
        let path = path.to_string();
        let text = files::outside(move |fs| extract_last_assistant_message(fs, &path, REPLY_CHARS));
        Ok(AssistantReply {
            text: text.await?,
            ..AssistantReply::default()
        })
    }
}

/// The first bytes of a text, as Go cuts it for a log.
pub(crate) fn preview(text: &str, bytes: usize) -> String {
    match text.as_bytes().get(..bytes) {
        Some(start) if text.len() > bytes => format!("{}...", tolerant_text(start)),
        _ => text.into(),
    }
}
