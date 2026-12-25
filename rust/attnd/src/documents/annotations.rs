use std::collections::HashSet;
use std::sync::Arc;

use attn_foundation::who::Actor;
use attn_protocol::{
    Command as _, MarkdownAnnotation, MarkdownAnnotationsGetMessage,
    MarkdownAnnotationsGetResultMessage, MarkdownAnnotationsSaveMessage,
    MarkdownAnnotationsSaveResultMessage, MarkdownAnnotationsSubmitMessage,
    MarkdownAnnotationsSubmitResultMessage, ReviewSentMessage, SessionAnnotationsSubmitMessage,
    SessionAnnotationsSubmitResultMessage,
};
use attn_rt::golang::filepath;
use attn_rt::receive::{From, Holds, Recovery, Refusal, Rules, Way, within_profile};
use attn_rt::{CancelCtx, gojson};
use attn_session_monitor::{Delivery, InputError, Stage};

use super::annotation_payload::{
    APPROVE, COMMENT, QUESTION, REQUEST_CHANGES, format_markdown_annotation_payload,
    format_question_payload, format_review_payload,
};
use crate::daemon::websocket::WsClient;
use crate::daemon::{Daemon, Features};
use crate::garden::NewNote;

const DELIVERED: &str = "delivered";
const NOTED: &str = "noted";
const SKIPPED: &str = "skipped_pending_approval";
const ERROR: &str = "error";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SourceKind {
    #[default]
    Unknown,
    File,
    Seed,
}

#[derive(Debug, Default)]
pub struct AnnotationDocumentSource {
    pub document_uri: String,
    pub kind: SourceKind,
    pub kind_name: String,
    pub path: String,
    pub host: String,
    pub seed_id: String,
    pub draft_host: String,
    pub draft_path: String,
    pub seed_title: String,
}

impl AnnotationDocumentSource {
    fn draft_key(&self) -> String {
        format!("{{{} {}}}", self.draft_host, self.draft_path)
    }

    fn pointers(&self) -> (Option<String>, Option<String>, Option<String>) {
        (
            filled(&self.path),
            filled(&self.host),
            filled(&self.seed_id),
        )
    }
}

struct Asked<'a> {
    document_uri: &'a str,
    source_kind: &'a str,
    path: &'a Option<String>,
    host: &'a Option<String>,
    seed_id: &'a Option<String>,
}

macro_rules! asked {
    ($m:expr) => {
        Asked {
            document_uri: &$m.document_uri,
            source_kind: &$m.source_kind,
            path: &$m.path,
            host: &$m.host,
            seed_id: &$m.seed_id,
        }
    };
}

fn filled(value: &str) -> Option<String> {
    (!value.is_empty()).then(|| value.to_owned())
}

fn trimmed(value: &Option<String>) -> String {
    value.as_deref().unwrap_or_default().trim().to_owned()
}

fn encode_uri_component(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&byte) {
            out.push(char::from(byte));
        } else {
            out += &format!("%{byte:02X}");
        }
    }
    out
}

pub fn seed_document_uri(seed_id: &str) -> String {
    format!("attn://seed/{}", encode_uri_component(seed_id))
}

pub fn file_document_uri(host: &str, path: &str) -> String {
    let uri = format!(
        "attn://file/{}",
        encode_uri_component(&filepath::clean(path))
    );
    match host {
        "" => uri,
        host => format!("{uri}?host={}", encode_uri_component(host)),
    }
}

fn decode_markdown_annotations(raw: &str) -> serde_json::Result<Vec<MarkdownAnnotation>> {
    if raw.trim().is_empty() {
        return Ok(Vec::new());
    }
    let marks: Option<Vec<Option<MarkdownAnnotation>>> = gojson::parse(raw.as_bytes())?;
    let marks = marks.unwrap_or_default().into_iter();
    Ok(marks.map(Option::unwrap_or_default).collect())
}

fn review_send_problem(
    source: &AnnotationDocumentSource,
    target_session: &str,
    verdict: &str,
    asking: bool,
) -> Option<String> {
    if !verdict.is_empty() && asking {
        return Some(
            "a question is asked on its own; send only_ids or verdict, not both".to_owned(),
        );
    }
    if source.kind != SourceKind::File {
        return Some("only a review document takes a question or a verdict".to_owned());
    }
    if target_session.is_empty() {
        return Some("a question or a review goes to a session; set target_session_id".to_owned());
    }
    match verdict {
        "" | APPROVE | REQUEST_CHANGES | COMMENT => None,
        verdict => Some(format!(
            "verdict {verdict} is not a verdict. Use approve, request_changes or comment"
        )),
    }
}

fn draft_questions(
    marks: &[MarkdownAnnotation],
    ids: &[String],
) -> Result<Vec<MarkdownAnnotation>, String> {
    let question = |id: &String| {
        marks
            .iter()
            .find(|mark| mark.id == *id && mark.r#type == QUESTION)
            .cloned()
            .ok_or_else(|| id.clone())
    };
    ids.iter().map(question).collect()
}

enum Sent {
    Delivered,
    Skipped,
    Failed(String),
}

pub fn register(f: &mut Features) {
    f.commands.app(
        Daemon::session_annotations_submit,
        |d: &Daemon, m: &SessionAnnotationsSubmitMessage| {
            Way::InOrderBeside(d.session_order(m.session_id.trim()))
        },
        within_profile(|d: &Daemon, profile, m: &SessionAnnotationsSubmitMessage| {
            Box::pin(d.require_session_in_profile(profile, &m.session_id))
        }),
        Recovery::Refused,
        Rules {
            refuses: Some(Daemon::refuse_session_annotations),
            ..Rules::default()
        },
    );
    f.commands.app(
        Daemon::markdown_annotations_submit,
        |d: &Daemon, m: &MarkdownAnnotationsSubmitMessage| match trimmed(&m.target_session_id) {
            target if target.is_empty() => Way::Holds,
            target => Way::InOrderBeside(d.session_order(&target)),
        },
        within_profile(
            |d: &Daemon, profile, m: &MarkdownAnnotationsSubmitMessage| {
                Box::pin(async move {
                    d.require_seed_ref_in_profile(profile, m.seed_id.as_deref(), false)
                        .await?;
                    d.require_seed_ref_in_profile(profile, m.target_seed_id.as_deref(), false)
                        .await?;
                    let target = trimmed(&m.target_session_id);
                    d.require_session_in_profile(profile, &target).await
                })
            },
        ),
        Recovery::Refused,
        Rules {
            refuses: Some(Daemon::refuse_markdown_annotations_submit),
            ..Rules::default()
        },
    );
    f.commands.app(
        Daemon::markdown_annotations_get,
        Holds,
        within_profile(|d: &Daemon, profile, m: &MarkdownAnnotationsGetMessage| {
            Box::pin(d.require_seed_ref_in_profile(profile, m.seed_id.as_deref(), true))
        }),
        Recovery::Refused,
        Rules {
            refuses: Some(Daemon::refuse_markdown_annotations_get),
            ..Rules::default()
        },
    );
    f.commands.app(
        Daemon::markdown_annotations_save,
        Holds,
        within_profile(|d: &Daemon, profile, m: &MarkdownAnnotationsSaveMessage| {
            Box::pin(d.require_seed_ref_in_profile(profile, m.seed_id.as_deref(), false))
        }),
        Recovery::Refused,
        Rules {
            refuses: Some(Daemon::refuse_markdown_annotations_save),
            ..Rules::default()
        },
    );
}

impl Daemon {
    fn refuse_session_annotations(
        &self,
        client: &Arc<WsClient>,
        m: &SessionAnnotationsSubmitMessage,
        refusal: &Refusal,
    ) {
        if matches!(refusal, Refusal::Recovering) {
            return self.send_command_error(
                client,
                SessionAnnotationsSubmitMessage::CMD,
                refusal.reason(),
            );
        }
        let answer = SessionAnnotationsSubmitResultMessage {
            request_id: m.request_id.clone(),
            session_id: m.session_id.trim().to_owned(),
            status: ERROR.to_owned(),
            error: Some(refusal.reason().to_owned()),
            ..SessionAnnotationsSubmitResultMessage::default()
        };
        self.send_to_client(client, &answer);
    }

    fn refuse_markdown_annotations_submit(
        &self,
        client: &Arc<WsClient>,
        m: &MarkdownAnnotationsSubmitMessage,
        refusal: &Refusal,
    ) {
        if matches!(refusal, Refusal::Recovering) {
            return self.send_command_error(
                client,
                MarkdownAnnotationsSubmitMessage::CMD,
                refusal.reason(),
            );
        }
        let answer = MarkdownAnnotationsSubmitResultMessage {
            request_id: m.request_id.clone(),
            document_uri: m.document_uri.clone(),
            source_kind: m.source_kind.clone(),
            status: ERROR.to_owned(),
            error: Some(refusal.reason().to_owned()),
            ..MarkdownAnnotationsSubmitResultMessage::default()
        };
        self.send_to_client(client, &answer);
    }

    fn refuse_markdown_annotations_get(
        &self,
        client: &Arc<WsClient>,
        m: &MarkdownAnnotationsGetMessage,
        refusal: &Refusal,
    ) {
        if matches!(refusal, Refusal::Recovering) {
            return self.send_command_error(
                client,
                MarkdownAnnotationsGetMessage::CMD,
                refusal.reason(),
            );
        }
        let answer = MarkdownAnnotationsGetResultMessage {
            request_id: m.request_id.clone(),
            document_uri: m.document_uri.clone(),
            source_kind: m.source_kind.clone(),
            error: Some(refusal.reason().to_owned()),
            ..MarkdownAnnotationsGetResultMessage::default()
        };
        self.send_to_client(client, &answer);
    }

    fn refuse_markdown_annotations_save(
        &self,
        client: &Arc<WsClient>,
        m: &MarkdownAnnotationsSaveMessage,
        refusal: &Refusal,
    ) {
        if matches!(refusal, Refusal::Recovering) {
            return self.send_command_error(
                client,
                MarkdownAnnotationsSaveMessage::CMD,
                refusal.reason(),
            );
        }
        let answer = MarkdownAnnotationsSaveResultMessage {
            request_id: m.request_id.clone(),
            document_uri: m.document_uri.clone(),
            source_kind: m.source_kind.clone(),
            error: Some(refusal.reason().to_owned()),
            ..MarkdownAnnotationsSaveResultMessage::default()
        };
        self.send_to_client(client, &answer);
    }

    async fn resolve_annotation_document_source(
        self: &Arc<Self>,
        asked: Asked<'_>,
    ) -> (AnnotationDocumentSource, Result<(), String>) {
        let mut source = AnnotationDocumentSource {
            document_uri: asked.document_uri.to_owned(),
            kind_name: asked.source_kind.trim().to_owned(),
            path: trimmed(asked.path),
            host: trimmed(asked.host),
            seed_id: trimmed(asked.seed_id),
            ..AnnotationDocumentSource::default()
        };
        source.kind = match source.kind_name.as_str() {
            "file" => SourceKind::File,
            "seed" => SourceKind::Seed,
            _ => SourceKind::Unknown,
        };
        let resolved = self.resolve_typed_source(&mut source).await;
        (source, resolved)
    }

    async fn resolve_typed_source(
        self: &Arc<Self>,
        source: &mut AnnotationDocumentSource,
    ) -> Result<(), String> {
        if source.document_uri.trim().is_empty() {
            return Err("document_uri is required".to_owned());
        }
        match source.kind {
            SourceKind::File => {
                if source.path.is_empty() {
                    return Err("path is required for file source".to_owned());
                }
                if !source.seed_id.is_empty() {
                    return Err("seed_id is not valid for file source".to_owned());
                }
                if !filepath::is_abs(&source.path) {
                    return Err(format!(
                        "path must be absolute for file source: {}",
                        source.path
                    ));
                }
                source.path = filepath::clean(&source.path);
                source.draft_host = match source.host.as_str() {
                    "" => self.store.machine_id().to_owned(),
                    host => host.to_owned(),
                };
                source.draft_path.clone_from(&source.path);
                let canonical = file_document_uri(&source.host, &source.path);
                if source.document_uri != canonical {
                    return Err(format!(
                        "document_uri does not match typed file source: want {canonical}"
                    ));
                }
            }
            SourceKind::Seed => {
                if source.seed_id.is_empty() {
                    return Err("seed_id is required for seed source".to_owned());
                }
                if !source.path.is_empty() || !source.host.is_empty() {
                    return Err("path and host are not valid for seed source".to_owned());
                }
                let (seed, _) = self
                    .read_seed(&source.seed_id)
                    .await
                    .map_err(|err| err.to_string())?;
                let canonical = seed_document_uri(&seed.id);
                source.seed_id = seed.id;
                source.seed_title = seed.title;
                source.draft_host = self.store.machine_id().to_owned();
                source.draft_path.clone_from(&canonical);
                if source.document_uri != canonical {
                    return Err(format!(
                        "document_uri does not match typed seed source: want {canonical}"
                    ));
                }
            }
            SourceKind::Unknown => return Err("source_kind must be file or seed".to_owned()),
        }
        Ok(())
    }

    async fn require_source_in_profile(
        self: &Arc<Self>,
        source: &AnnotationDocumentSource,
        profile: &str,
    ) -> Result<(), String> {
        if source.seed_id.is_empty() {
            return Ok(());
        }
        self.require_seed_in_profile(&source.seed_id, profile, false)
            .await
            .map_err(|err| err.to_string())
    }

    pub async fn markdown_annotations_get(
        self: Arc<Self>,
        from: From<Self>,
        m: MarkdownAnnotationsGetMessage,
    ) {
        let (source, mut resolved) = self.resolve_annotation_document_source(asked!(m)).await;
        if resolved.is_ok() {
            let profile = from.client.selected_profile();
            resolved = self.require_source_in_profile(&source, &profile).await;
        }
        let draft = match resolved {
            Ok(()) => {
                self.annotation_draft(&source, "markdown_annotations_get")
                    .await
            }
            Err(err) => Err(format!("markdown_annotations_get: {err}")),
        };
        let (path, host, seed_id) = source.pointers();
        let mut result = MarkdownAnnotationsGetResultMessage {
            request_id: m.request_id,
            document_uri: source.document_uri,
            source_kind: source.kind_name,
            path,
            host,
            seed_id,
            ..MarkdownAnnotationsGetResultMessage::default()
        };
        match draft {
            Ok((annotations, generation)) => {
                result.success = true;
                result.annotations = annotations;
                result.generation = generation;
            }
            Err(err) => result.error = Some(err),
        }
        self.send_to_client(&from.client, &result);
    }

    async fn annotation_draft(
        &self,
        source: &AnnotationDocumentSource,
        cmd: &str,
    ) -> Result<(Vec<MarkdownAnnotation>, i64), String> {
        let read = self
            .store
            .get_markdown_annotation_draft(&source.draft_host, &source.draft_path);
        let draft = read.await.map_err(|err| {
            self.logf(&format!("{cmd}: {}: {err}", source.draft_key()));
            err.to_string()
        })?;
        let annotations = decode_markdown_annotations(&draft.annotations).map_err(|err| {
            self.logf(&format!(
                "{cmd}: {}: corrupt stored draft: {err}",
                source.draft_key()
            ));
            format!("stored annotation draft is corrupt: {err}")
        })?;
        Ok((annotations, draft.generation))
    }

    pub async fn markdown_annotations_save(
        self: Arc<Self>,
        from: From<Self>,
        m: MarkdownAnnotationsSaveMessage,
    ) {
        let (source, mut resolved) = self.resolve_annotation_document_source(asked!(m)).await;
        if resolved.is_ok() {
            let profile = from.client.selected_profile();
            resolved = self.require_source_in_profile(&source, &profile).await;
        }
        let saved = match resolved {
            Ok(()) => {
                let change = self.store.change_markdown_annotations(
                    &source.draft_host,
                    &source.draft_path,
                    m.upserts,
                    m.removed_ids,
                    self.clock.wall(),
                );
                change.await.map_err(|err| {
                    self.logf(&format!(
                        "markdown_annotations_save: {}: {err}",
                        source.draft_key()
                    ));
                    err.to_string()
                })
            }
            Err(err) => Err(format!("markdown_annotations_save: {err}")),
        };
        let (path, host, seed_id) = source.pointers();
        let mut result = MarkdownAnnotationsSaveResultMessage {
            request_id: m.request_id,
            document_uri: source.document_uri,
            source_kind: source.kind_name,
            path,
            host,
            seed_id,
            ..MarkdownAnnotationsSaveResultMessage::default()
        };
        match saved {
            Ok((annotations, generation)) => {
                result.success = true;
                result.annotations = annotations;
                result.generation = generation;
            }
            Err(err) => result.error = Some(err),
        }
        self.send_to_client(&from.client, &result);
    }

    async fn send_to_session(
        self: &Arc<Self>,
        session: &str,
        request_id: &str,
        text: &str,
        log_prefix: &str,
    ) -> Sent {
        let delivery = Delivery::composed(request_id, text);
        let ctx = CancelCtx::background();
        let placed = self.place_delivery(&ctx, session, &delivery).await;
        let err = match placed {
            Ok(attempt) if attempt.stage == Stage::Placed => return Sent::Delivered,
            Ok(attempt) if attempt.err.as_ref().is_some_and(InputError::is_deferred) => {
                return Sent::Skipped;
            }
            Ok(attempt) => attempt.err.map(|err| err.to_string()),
            Err(err) => Some(err.to_string()),
        };
        let err = err.unwrap_or_default();
        self.logf(&format!("{log_prefix}: delivery failed: {err}"));
        Sent::Failed(err)
    }

    pub async fn session_annotations_submit(
        self: Arc<Self>,
        from: From<Self>,
        m: SessionAnnotationsSubmitMessage,
    ) {
        let session = m.session_id.trim().to_owned();
        let sent = if session.is_empty() {
            Sent::Failed("session_annotations_submit: session_id is required".to_owned())
        } else if m.text.trim().is_empty() {
            Sent::Failed("session_annotations_submit: text is required".to_owned())
        } else if !self.client_sees_session(&from, &session).await {
            Sent::Failed(format!(
                "session_annotations_submit: unknown session {session}"
            ))
        } else {
            let prefix = format!("session_annotations_submit: {session}");
            self.send_to_session(&session, &m.request_id, &m.text, &prefix)
                .await
        };
        let mut result = SessionAnnotationsSubmitResultMessage {
            request_id: m.request_id,
            session_id: session,
            status: ERROR.to_owned(),
            ..SessionAnnotationsSubmitResultMessage::default()
        };
        match sent {
            Sent::Delivered => {
                result.success = true;
                result.status = DELIVERED.to_owned();
            }
            Sent::Skipped => result.status = SKIPPED.to_owned(),
            Sent::Failed(err) => result.error = Some(err),
        }
        self.send_to_client(&from.client, &result);
    }

    async fn client_sees_session(&self, from: &From<Self>, session: &str) -> bool {
        let profile = from.client.selected_profile();
        let store = self.store.for_profile(&profile);
        store.session(session).await.is_some()
    }

    pub async fn markdown_annotations_submit(
        self: Arc<Self>,
        from: From<Self>,
        m: MarkdownAnnotationsSubmitMessage,
    ) {
        let (source, resolved) = self.resolve_annotation_document_source(asked!(m)).await;
        let (path, host, seed_id) = source.pointers();
        let mut result = MarkdownAnnotationsSubmitResultMessage {
            request_id: m.request_id.clone(),
            document_uri: source.document_uri.clone(),
            source_kind: source.kind_name.clone(),
            path,
            host,
            seed_id,
            status: ERROR.to_owned(),
            target_session_id: filled(&trimmed(&m.target_session_id)),
            target_seed_id: filled(&trimmed(&m.target_seed_id)),
            ..MarkdownAnnotationsSubmitResultMessage::default()
        };
        let submitted = match resolved {
            Ok(()) => {
                self.submit_annotations(&from, &source, &m, &mut result)
                    .await
            }
            Err(err) => Err(format!("markdown_annotations_submit: {err}")),
        };
        if let Err(err) = submitted {
            result.error = Some(err);
        }
        self.send_to_client(&from.client, &result);
    }

    async fn submit_annotations(
        self: &Arc<Self>,
        from: &From<Self>,
        source: &AnnotationDocumentSource,
        m: &MarkdownAnnotationsSubmitMessage,
        result: &mut MarkdownAnnotationsSubmitResultMessage,
    ) -> Result<(), String> {
        const CMD: &str = "markdown_annotations_submit";
        let refused = |err: String| format!("{CMD}: {err}");
        self.require_source_in_profile(source, &from.client.selected_profile())
            .await
            .map_err(refused)?;
        let target_session = trimmed(&m.target_session_id);
        let target_seed = trimmed(&m.target_seed_id);
        if target_session.is_empty() == target_seed.is_empty() {
            return Err(refused(
                "exactly one of target_session_id or target_seed_id is required".to_owned(),
            ));
        }
        if !target_seed.is_empty()
            && (source.kind != SourceKind::Seed || target_seed != source.seed_id)
        {
            return Err(refused(
                "target_seed_id must match the seed document source".to_owned(),
            ));
        }
        let verdict = m.verdict.as_deref().unwrap_or_default();
        let only_ids = m.only_ids.as_deref().unwrap_or_default();
        let asking = !only_ids.is_empty();
        if (!verdict.is_empty() || asking)
            && let Some(problem) = review_send_problem(source, &target_session, verdict, asking)
        {
            return Err(refused(problem));
        }
        let (whole, generation) = self.annotation_draft(source, CMD).await?;
        let annotations = if asking {
            draft_questions(&whole, only_ids)
                .map_err(|missing| format!("no question {missing} in the draft"))?
        } else {
            whole.clone()
        };
        if annotations.is_empty() && verdict.is_empty() {
            return Err("no annotations to send".to_owned());
        }
        let orphaned: HashSet<String> = m.orphaned_ids.iter().flatten().cloned().collect();
        let machine = match source.host.as_str() {
            "" => String::new(),
            host => self.outpost_name(host).await,
        };
        let payload = if asking {
            let asked: Vec<String> = annotations
                .iter()
                .map(|question| format_question_payload(source, &machine, question))
                .collect();
            asked.join("\n\n")
        } else if !verdict.is_empty() {
            format_review_payload(source, &machine, verdict, &annotations, &orphaned)
        } else {
            format_markdown_annotation_payload(source, &machine, &annotations, &orphaned)
        };
        let status = if target_session.is_empty() {
            let asked = NewNote {
                body: &payload,
                ..NewNote::default()
            };
            let note = self.append_seed_note(&target_seed, Some(Actor::USER), asked);
            note.await.map_err(|err| {
                self.logf(&format!(
                    "{CMD}: {} -> seed {target_seed}: note failed: {err}",
                    source.draft_key()
                ));
                err.to_string()
            })?;
            NOTED
        } else {
            if !self.client_sees_session(from, &target_session).await {
                return Err(format!("session not found: {target_session}"));
            }
            let prefix = format!("{CMD}: {} -> {target_session}", source.draft_key());
            match self
                .send_to_session(&target_session, &m.request_id, &payload, &prefix)
                .await
            {
                Sent::Delivered => DELIVERED,
                Sent::Skipped => {
                    result.status = SKIPPED.to_owned();
                    return Ok(());
                }
                Sent::Failed(err) => return Err(err),
            }
        };
        result.status = status.to_owned();
        result.success = true;
        if asking {
            result.annotations = Some(whole);
            result.generation = Some(generation);
            return Ok(());
        }
        let spend = self.store.spend_markdown_annotations(
            &source.draft_host,
            &source.draft_path,
            annotations,
            self.clock.wall(),
        );
        let (remaining, generation) = spend.await.map_err(|err| {
            self.logf(&format!(
                "{CMD}: {}: {status} but clearing drafts failed: {err}",
                source.draft_key()
            ));
            format!("{status}; failed to clear drafts: {err}")
        })?;
        result.annotations = (!remaining.is_empty()).then_some(remaining);
        result.generation = Some(generation);
        if verdict.is_empty() {
            return Ok(());
        }
        let sent = ReviewSentMessage {
            document: source.path.clone(),
            profile_id: from.client.selected_profile(),
            host: filled(&source.host),
            ..ReviewSentMessage::default()
        };
        self.review_sent(sent).await.map_err(|err| {
            self.logf(&format!(
                "{CMD}: {}: delivered but recording the sent review failed: {err}",
                source.draft_key()
            ));
            format!("delivered; the next review start cannot show what changed since: {err}")
        })
    }
}
