use std::fmt::Write as _;
use std::sync::Arc;
use std::time::Duration;

use attn_documents::livedoc::{
    Author, AuthorKind, Edit, Op, Splice, Suggestion, SuggestionMode, SuggestionState,
};
use attn_foundation::modeltiers;
use attn_harness::RawJson;
use attn_harness::harness::{Bound, OneShotRequest};
use attn_harness::headless::Task;
use attn_protocol::{
    DocumentRefineMessage, DocumentRefineResultMessage, LiveDocRefineAction, LiveDocRefineMessage,
    LiveDocRefusedMessage, LiveDocSuggestionAct, LiveDocSuggestionMessage,
};
use attn_rt::cancel::CtxError;
use attn_rt::golang::quote;
use attn_rt::receive::From;
use attn_rt::{CancelCtx, clock, golang};
use attn_transcript::prompts;
use serde::Deserialize;

use crate::commands_doc::AGENT_EDIT_ACTIVITY;
use crate::prelude::*;
use attnd_base::documents::live_doc::{DAEMON_CLIENT, new_id};
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::websocket::WsClient;
use attnd_state::documents::live_doc::{Actor, Entry, EntryKind};
use attnd_state::documents::refine::Refining;
use attnd_state::monitor::model_calls::sender;

// Go's receipt: model calls answered in 1.86 to 5.63 s (s-jhntry c6-timings.txt). For a call that hangs.
const REFINE_LIMIT: Duration = Duration::from_secs(90);

const REFINE_LIMIT_TIMER: &str = "editor-refine-limit";

const SCHEMA: &str = r#"{"type":"object","properties":{"alternatives":{"type":"array","items":{"type":"string"}}},"required":["alternatives"],"additionalProperties":false}"#;

const NOT_OPENED: &str = "this client has not opened the document";

struct Refinement {
    tier: &'static str,
    activity: &'static str,
}

fn refinement(action: &LiveDocRefineAction) -> Option<Refinement> {
    let (tier, activity) = match action {
        LiveDocRefineAction::Tighten => (modeltiers::LIGHT, "Tighten"),
        LiveDocRefineAction::Clarify => (modeltiers::LIGHT, "Clarify"),
        LiveDocRefineAction::List => (modeltiers::LIGHT, "Make a list"),
        LiveDocRefineAction::Diagram => (modeltiers::STANDARD, "Diagram"),
        LiveDocRefineAction::Ask => (modeltiers::STANDARD, "Refine"),
        LiveDocRefineAction::Unrecognized(_) => return None,
    };
    Some(Refinement { tier, activity })
}

pub struct Refined {
    alternatives: Result<Vec<String>, String>,
    author: Author,
}

fn no_room() -> String {
    format!(
        "{} model calls are already running, attn's limit; retry when one answers",
        sender::RUNNING_TRIPWIRE
    )
}

fn refused(doc: &str, client: &str, suggestion: &str, error: &str) -> LiveDocRefusedMessage {
    LiveDocRefusedMessage {
        doc: doc.to_owned(),
        client: client.to_owned(),
        suggestion: Some(suggestion.to_owned()),
        error: error.to_owned(),
        ..LiveDocRefusedMessage::default()
    }
}

#[methods]
impl Daemon {
    pub async fn live_doc_refine(self: Arc<Self>, from: From<Self>, msg: LiveDocRefineMessage) {
        let client = from.client;
        let profile = from.profile;
        let (doc, client_id) = (msg.doc.clone(), msg.client.clone());
        let suggestion = msg.suggestion.clone();
        let member = self
            .open_documents
            .live
            .member_doc(&client, &doc, &client_id);
        let is_open = match member {
            Some(open) => {
                open.post(move |actor| {
                    Box::pin(async move { actor.receive_refine(&profile, msg).await })
                })
                .await
            }
            None => false,
        };
        if !is_open {
            self.send_to_client(&client, &refused(&doc, &client_id, &suggestion, NOT_OPENED));
        }
    }

    pub async fn live_doc_suggestion(
        self: Arc<Self>,
        from: From<Self>,
        msg: LiveDocSuggestionMessage,
    ) {
        let client = from.client;
        let profile = from.profile;
        let (doc, client_id) = (msg.doc.clone(), msg.client.clone());
        let suggestion = msg.suggestion.clone();
        let member = self
            .open_documents
            .live
            .member_doc(&client, &doc, &client_id);
        let is_open = match member {
            Some(open) => {
                open.post(move |actor| {
                    Box::pin(async move { actor.receive_suggestion_act(&profile, msg).await })
                })
                .await
            }
            None => false,
        };
        if !is_open {
            self.send_to_client(&client, &refused(&doc, &client_id, &suggestion, NOT_OPENED));
        }
    }

    pub async fn document_refine(self: Arc<Self>, from: From<Self>, msg: DocumentRefineMessage) {
        let (client, profile) = (from.client, from.profile);
        if msg.request_id.is_empty() {
            return;
        }
        let mut answer = DocumentRefineResultMessage {
            request_id: msg.request_id.clone(),
            ..DocumentRefineResultMessage::default()
        };
        match self.refine_passage(&client, &profile, msg).await {
            Some(Ok(alternatives)) => {
                (answer.ok, answer.alternatives) = (true, Some(alternatives));
            }
            Some(Err(err)) => answer.error = Some(err),
            None => return,
        }
        self.send_to_client(&client, &answer);
    }

    /// Nothing when the daemon is stopping.
    async fn refine_passage(
        self: &Arc<Self>,
        client: &Arc<WsClient>,
        profile: &str,
        msg: DocumentRefineMessage,
    ) -> Option<Result<Vec<String>, String>> {
        if refinement(&msg.action).is_none() {
            return Some(Err(format!(
                "{} is not a refinement",
                quote(msg.action.as_str())
            )));
        }
        let ask = msg.ask.unwrap_or_default().trim().to_owned();
        if msg.action == LiveDocRefineAction::Ask && ask.is_empty() {
            return Some(Err("an ask needs the words to ask".to_owned()));
        }
        if msg.passage.trim().is_empty() {
            return Some(Err("a refinement needs a passage".to_owned()));
        }
        let Some(_admitted) = self.admit_model_call() else {
            return Some(Err(no_room()));
        };
        let (ctx, stops) = self.life.ctx().with_cancel();
        let (gone, ended) = (client.clone(), ctx.clone());
        let watches = self.life.go("document refine cancel", async move {
            tokio::select! {
                () = gone.gone.cancelled() => stops.cancel(),
                _ = ended.done() => {}
            }
        });
        if !watches {
            return None;
        }
        let asked = Asked {
            action: msg.action,
            ask,
            passage: msg.passage,
            before: msg.before,
            after: msg.after,
        };
        let refined = self.refine(&ctx, profile, &asked).await;
        ctx.cancel();
        Some(refined.alternatives)
    }

    async fn refine(self: &Arc<Self>, ctx: &CancelCtx, profile: &str, asked: &Asked) -> Refined {
        let mut author = Author {
            kind: AuthorKind::Refine,
            ..Author::default()
        };
        let harness = self
            .model_call_harness(profile, "", Task::EditorRefine)
            .await;
        let (name, call) = match harness {
            Ok(harness) => harness,
            Err(err) => {
                return Refined {
                    alternatives: Err(err.to_string()),
                    author,
                };
            }
        };
        let tier = refinement(&asked.action).map_or("", |refinement| refinement.tier);
        let model = self.resolve_tier_model(ctx, profile, &name, tier, "");
        let model = match model.await {
            Ok(model) => model,
            Err(why) => {
                author.harness = name;
                return Refined {
                    alternatives: Err(why),
                    author,
                };
            }
        };
        let effort = self.tier_effort(&name, tier);
        (author.harness, author.name) = (name, model.clone());
        let ask = [("ask", asked.ask.as_str())];
        let values: prompts::Values = if asked.action == LiveDocRefineAction::Ask {
            &ask
        } else {
            &[]
        };
        let instruction = prompts::render_text("editor-refine", asked.action.as_str(), values);
        let input = [
            ("instruction", instruction.trim()),
            ("before", &asked.before),
            ("passage", &asked.passage),
            ("after", &asked.after),
        ];
        let request = OneShotRequest {
            model,
            effort,
            system: prompts::render_text("editor-refine", "instructions", &[]),
            input: prompts::render_text("editor-refine", "request", &input),
            schema: RawJson::new(SCHEMA),
            bound: Bound {
                max_turns: 2,
                ..Bound::default()
            },
            ..OneShotRequest::default()
        };
        let (ctx, _ends) = self
            .clock
            .with_timeout(ctx, REFINE_LIMIT_TIMER, REFINE_LIMIT);
        let (result, made) = call.run_counted(&ctx, request).await;
        author.model_call = made.at;
        let ended = ctx.err();
        let alternatives = match result {
            _ if ended == Some(CtxError::DeadlineExceeded) => Err(format!(
                "the model did not answer within {}",
                golang::duration_string(REFINE_LIMIT)
            )),
            Err(_) if ended.is_some() => Err("stopped before the model answered".to_owned()),
            Err(failure) => {
                let output = failure.result.failure_output.trim();
                Err(if output.is_empty() {
                    failure.to_string()
                } else {
                    output.to_owned()
                })
            }
            Ok(result) => parse_refinement(result.structured.text(), &result.text),
        };
        Refined {
            alternatives,
            author,
        }
    }
}

struct Asked {
    action: LiveDocRefineAction,
    ask: String,
    passage: String,
    before: String,
    after: String,
}

fn parse_refinement(structured: &str, text: &str) -> Result<Vec<String>, String> {
    #[derive(Default, Deserialize)]
    #[serde(default)]
    struct Answer {
        #[serde(deserialize_with = "golang::zero_if_null")]
        alternatives: Vec<Option<String>>,
    }
    let answer = if structured.is_empty() {
        text.trim()
    } else {
        structured
    };
    let parsed: Option<Answer> = serde_json::from_str(&golang::tolerant_json(answer.as_bytes()))
        .map_err(|err| format!("the model's answer is not a refinement: {err}"))?;
    let given = parsed
        .unwrap_or_default()
        .alternatives
        .into_iter()
        .flatten();
    let given: Vec<String> = given.filter(|text| !text.trim().is_empty()).collect();
    if given.is_empty() {
        return Err("the model answered no alternative".to_owned());
    }
    Ok(given)
}

fn surrounding_paragraphs(text: &str, start: usize, end: usize) -> (String, String) {
    let from = text[..start].rfind("\n\n").unwrap_or(0);
    let prev = text[..from].rfind("\n\n").unwrap_or(0);
    let before = text[prev..from].trim().to_owned();
    let Some(to) = text[end..].find("\n\n") else {
        return (before, String::new());
    };
    let rest = text[end + to..].trim_start_matches('\n');
    let next = rest.find("\n\n").unwrap_or(rest.len());
    (before, rest[..next].trim().to_owned())
}

fn waits_for_its_model(s: &Suggestion) -> bool {
    let is_answered = !s.alternatives.is_empty() || !s.error.is_empty();
    !is_answered && matches!(s.state, SuggestionState::Pending | SuggestionState::Stale)
}

#[methods]
impl Actor {
    fn refuse_suggestion(&self, client_id: &str, suggestion: &str, err: &str) {
        if let Some(conn) = self.d.open_documents.live.member(self.id(), client_id) {
            let message = refused(self.id(), client_id, suggestion, err);
            self.d.send_to_client(&conn, &message);
        }
    }

    async fn receive_refine(&mut self, profile: &str, msg: LiveDocRefineMessage) {
        let started = match self.asked_for(&msg) {
            Ok(suggestion) => self.start_refine(&msg.client, profile, suggestion).await,
            Err(err) => Err(err),
        };
        if let Err(err) = started {
            self.refuse_suggestion(&msg.client, &msg.suggestion, &err);
        }
    }

    fn asked_for(&self, msg: &LiveDocRefineMessage) -> Result<Suggestion, String> {
        let ask = msg.ask.as_deref().unwrap_or_default().trim();
        let Some(&floor) = self.floors.get(&msg.client) else {
            return Err(NOT_OPENED.to_owned());
        };
        if msg.suggestion.is_empty() {
            return Err("a refinement needs a suggestion id".to_owned());
        }
        if refinement(&msg.action).is_none() {
            return Err(format!(
                "{} is not a refinement",
                quote(msg.action.as_str())
            ));
        }
        if msg.action == LiveDocRefineAction::Ask && ask.is_empty() {
            return Err("an ask needs the words to ask".to_owned());
        }
        if msg.base > self.rev || msg.base < floor {
            let (base, rev) = (msg.base, self.rev);
            return Err(format!(
                "base {base} is not between rev {floor} and rev {rev}"
            ));
        }
        if msg.start < 0 || msg.start >= msg.end {
            return Err("a refinement needs a passage".to_owned());
        }
        if self.document.suggestion(&msg.suggestion).is_some() {
            return Err(format!("suggestion {} already exists", msg.suggestion));
        }
        let mut suggestion = Suggestion {
            id: msg.suggestion.clone(),
            edit: new_id(),
            author: Author {
                kind: AuthorKind::Refine,
                ..Author::default()
            },
            action: msg.action.as_str().to_owned(),
            ask: ask.to_owned(),
            note: String::new(),
            start: msg.start,
            end: msg.end,
            asked: String::new(),
            state: SuggestionState::Pending,
            alternatives: Vec::new(),
            error: String::new(),
            mode: if msg.action == LiveDocRefineAction::Diagram {
                SuggestionMode::InsertAfter
            } else {
                SuggestionMode::Replace
            },
        };
        for entry in self.history.iter().filter(|entry| entry.rev > msg.base) {
            if let Some(op) = &entry.op {
                suggestion.go_through(&op.splices);
            }
        }
        let passage = self.text().get(passage(&suggestion));
        suggestion.asked = passage.unwrap_or_default().to_owned();
        Ok(suggestion)
    }

    /// A refinement that is not admitted changes nothing.
    async fn start_refine(
        &mut self,
        client_id: &str,
        profile: &str,
        suggestion: Suggestion,
    ) -> Result<(), String> {
        let admitted = self.d.admit_model_call().ok_or_else(no_room)?;
        let id = suggestion.id.clone();
        let place = passage(&suggestion);
        let (action, ask) = (
            LiveDocRefineAction::from_wire(&suggestion.action),
            suggestion.ask.clone(),
        );
        let asked_passage = suggestion.asked.clone();
        self.refining.remove(&id);
        self.sequence(Entry::suggest(suggestion), client_id).await?;
        self.refine_runs += 1;
        let run = self.refine_runs;
        let (ctx, stops) = self.d.life.ctx().with_cancel();
        self.refining
            .insert(id.clone(), Refining { _stops: stops, run });
        let (before, after) = surrounding_paragraphs(self.text(), place.start, place.end);
        let asked = Asked {
            action,
            ask,
            passage: asked_passage,
            before,
            after,
        };
        let (d, doc, profile) = (self.d.clone(), self.handle(), profile.to_owned());
        let refined_id = id.clone();
        let runs = self.d.life.go("editor refine", async move {
            let refined = {
                let _admitted = admitted;
                d.refine(&ctx, &profile, &asked).await
            };
            doc.post(move |actor| {
                Box::pin(async move { actor.refined(&refined_id, run, refined).await })
            })
            .await;
        });
        if !runs {
            self.refining.remove(&id);
        }
        Ok(())
    }

    async fn refined(&mut self, id: &str, run: u64, refined: Refined) {
        if self
            .refining
            .get(id)
            .is_none_or(|current| current.run != run)
        {
            return;
        }
        self.refining.remove(id);
        let Some(mut suggestion) = self.document.suggestion(id).cloned() else {
            return;
        };
        suggestion.author = refined.author;
        match refined.alternatives {
            Err(err) => (suggestion.state, suggestion.error) = (SuggestionState::Failed, err),
            Ok(alternatives) => {
                if suggestion.state == SuggestionState::Pending {
                    suggestion.state = SuggestionState::Ready;
                }
                suggestion.alternatives = alternatives;
            }
        }
        let kept = self
            .sequence(Entry::suggest(suggestion), DAEMON_CLIENT)
            .await;
        if let Err(err) = kept {
            self.logf(&format!("keep refinement {id}: {err}"));
        }
    }

    async fn receive_suggestion_act(&mut self, profile: &str, msg: LiveDocSuggestionMessage) {
        if let Err(err) = self.act_on_suggestion(profile, &msg).await {
            self.refuse_suggestion(&msg.client, &msg.suggestion, &err);
        }
    }

    async fn act_on_suggestion(
        &mut self,
        profile: &str,
        msg: &LiveDocSuggestionMessage,
    ) -> Result<(), String> {
        if !self.floors.contains_key(&msg.client) {
            return Err(NOT_OPENED.to_owned());
        }
        let Some(mut suggestion) = self.document.suggestion(&msg.suggestion).cloned() else {
            return Err(format!("no suggestion {}", msg.suggestion));
        };
        match &msg.act {
            LiveDocSuggestionAct::Dismiss => {
                self.refining.remove(&suggestion.id);
                let dismiss = Entry {
                    suggestion_id: suggestion.id,
                    ..Entry::new(EntryKind::Dismiss)
                };
                self.sequence(dismiss, &msg.client).await
            }
            LiveDocSuggestionAct::Retry => {
                if suggestion.author.kind == AuthorKind::Agent {
                    return Err("an agent's suggestion asks no model to try again; dismiss it or ask the agent".to_owned());
                }
                let ask = msg.ask.as_deref().unwrap_or_default().trim();
                if suggestion.start >= suggestion.end {
                    return Err("its passage is gone; select the text again".to_owned());
                }
                if !ask.is_empty() {
                    (suggestion.action, suggestion.ask) =
                        (LiveDocRefineAction::Ask.as_str().to_owned(), ask.to_owned());
                    suggestion.mode = SuggestionMode::Replace;
                }
                suggestion.asked = self.text()[passage(&suggestion)].to_owned();
                suggestion.state = SuggestionState::Pending;
                suggestion.alternatives.clear();
                suggestion.error.clear();
                self.start_refine(&msg.client, profile, suggestion).await
            }
            LiveDocSuggestionAct::Accept => {
                let alternative = msg.alternative.unwrap_or_default();
                self.accept(&suggestion, alternative).await
            }
            LiveDocSuggestionAct::Unrecognized(act) => {
                Err(format!("{} is not an act on a suggestion", quote(act)))
            }
        }
    }

    async fn accept(&mut self, suggestion: &Suggestion, alternative: i64) -> Result<(), String> {
        let id = &suggestion.id;
        if suggestion.state != SuggestionState::Ready {
            let state = match &suggestion.state {
                SuggestionState::Pending => "pending",
                SuggestionState::Ready => "ready",
                SuggestionState::Failed => "failed",
                SuggestionState::Stale => "stale",
                SuggestionState::Other(state) => state,
            };
            return Err(format!("suggestion {id} is {state}, not ready"));
        }
        let chosen = usize::try_from(alternative).ok();
        let Some(text) = chosen.and_then(|at| suggestion.alternatives.get(at)) else {
            return Err(format!("suggestion {id} has no alternative {alternative}"));
        };
        let place = passage(suggestion);
        let splice = match suggestion.mode {
            SuggestionMode::InsertAfter => {
                let line = self.text()[place.end..].find('\n');
                let mut ins = "\n\n".to_owned();
                let _ = write!(ins, "{}", text.trim_end_matches('\n'));
                Splice {
                    at: line.map_or(self.text().len(), |at| place.end + at),
                    del: 0,
                    ins,
                }
            }
            _ => Splice {
                at: place.start,
                del: place.len(),
                ins: text.clone(),
            },
        };
        let activity = match suggestion.author.kind {
            AuthorKind::Agent => AGENT_EDIT_ACTIVITY,
            _ => refinement(&LiveDocRefineAction::from_wire(&suggestion.action))
                .map_or(suggestion.action.as_str(), |r| r.activity),
        };
        let edit = Edit {
            id: suggestion.edit.clone(),
            author: suggestion.author.clone(),
            activity: activity.to_owned(),
            at: clock::process().wall().into(),
            reviewed: true,
        };
        self.sequence_by_daemon(vec![splice], edit).await
    }

    /// An edit of the text as it is now, made by the daemon.
    pub async fn sequence_by_daemon(
        &mut self,
        splices: Vec<Splice>,
        edit: Edit,
    ) -> Result<(), String> {
        let op = Op {
            id: new_id(),
            base: self.rev as usize,
            client: DAEMON_CLIENT.to_owned(),
            splices,
        };
        self.sequence(Entry::splices(op, Some(edit)), DAEMON_CLIENT)
            .await
    }

    pub async fn fail_waiting(&mut self, reason: &str) {
        let waiting = self.document.suggestions.iter();
        let waiting: Vec<Suggestion> = waiting
            .filter(|s| waits_for_its_model(s))
            .cloned()
            .collect();
        for mut suggestion in waiting {
            let id = suggestion.id.clone();
            self.refining.remove(&id);
            (suggestion.state, suggestion.error) = (SuggestionState::Failed, reason.to_owned());
            let kept = self
                .sequence(Entry::suggest(suggestion), DAEMON_CLIENT)
                .await;
            if let Err(err) = kept {
                self.logf(&format!("fail refinement {id}: {err}"));
            }
        }
    }
}

fn passage(suggestion: &Suggestion) -> std::ops::Range<usize> {
    suggestion.start.max(0) as usize..suggestion.end.max(0) as usize
}
