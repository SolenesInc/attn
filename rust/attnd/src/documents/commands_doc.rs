use std::sync::Arc;

use attn_documents::attndoc;
use attn_documents::livedoc::{
    Author, Collab, Document, Edit, Suggestion, SuggestionMode, SuggestionState, Thread,
    ThreadKind, ThreadMessage, diff,
};
use attn_foundation::command::{
    self, CODE_NOT_COLLABORATOR, CODE_PASSAGE_NOT_FOUND, CODE_PASSAGE_NOT_UNIQUE, CODE_STALE_STAMP,
    CODE_THREAD_NOT_FOUND, Caller, DocCommentArgs, DocEditArgs, DocReplyArgs, DocThreadsArgs,
    HandlerError, Refusal,
};
use attn_foundation::setting;
use attn_protocol::{DocCommentResult, DocEditResult, DocReplyResult, DocThreadsResult};
use attn_rt::CancelCtx;
use attn_rt::clock;
use attn_rt::golang::quote;
use attn_rt::golang::text::to_lower;
use attn_store::{FILE_ACTIVITY_EDITED, FileActivity, LiveDocCollab};
use serde::Serialize;
use serde::de::DeserializeOwned;

use super::doc_backing::DocBacking;
use super::live_doc::{Actor, DAEMON_CLIENT, Entry, EntryKind, decode_live_doc_row, new_id};
use super::live_docs::collab_includes;
use crate::daemon::Daemon;

pub const AGENT_EDIT_ACTIVITY: &str = "Doc edit";

/// Which edits of an agent wait as suggestions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentEditPolicy {
    SuggestAll,
    SuggestOnYours,
    ApplyAll,
}

impl AgentEditPolicy {
    pub fn parse(value: &str) -> Result<AgentEditPolicy, String> {
        match to_lower(value.trim()).as_str() {
            "" | "suggest_on_yours" => Ok(AgentEditPolicy::SuggestOnYours),
            "suggest_all" => Ok(AgentEditPolicy::SuggestAll),
            "apply_all" => Ok(AgentEditPolicy::ApplyAll),
            _ => Err(format!(
                "{} is suggest_all, suggest_on_yours or apply_all, not {}",
                setting::NOTEBOOK_AGENT_EDITS.key,
                quote(value)
            )),
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            AgentEditPolicy::SuggestAll => "suggest_all",
            AgentEditPolicy::SuggestOnYours => "suggest_on_yours",
            AgentEditPolicy::ApplyAll => "apply_all",
        }
    }

    fn holds(self, doc: &Document, start: usize, end: usize) -> bool {
        match self {
            AgentEditPolicy::ApplyAll => false,
            AgentEditPolicy::SuggestAll => true,
            AgentEditPolicy::SuggestOnYours => doc.fragment.holds_user_text(start, end),
        }
    }
}

/// Why a `doc` command did nothing.
#[derive(Debug)]
pub enum DocError {
    Refused(Refusal),
    Failed(String),
}

impl DocError {
    pub fn usage(message: impl Into<String>) -> DocError {
        DocError::Refused(command::usage(message))
    }

    pub fn refused(code: &'static str, message: String) -> DocError {
        DocError::Refused(command::refuse(code, message))
    }
}

impl From<String> for DocError {
    fn from(err: String) -> DocError {
        DocError::Failed(err)
    }
}

impl From<HandlerError> for DocError {
    fn from(err: HandlerError) -> DocError {
        match err.downcast::<Refusal>() {
            Ok(refusal) => DocError::Refused(*refusal),
            Err(err) => DocError::Failed(err.to_string()),
        }
    }
}

impl DocError {
    fn of(self, command: &str) -> DocError {
        match self {
            DocError::Failed(err) => DocError::Failed(format!("{command}: {err}")),
            refused => refused,
        }
    }
}

impl From<DocError> for HandlerError {
    fn from(err: DocError) -> HandlerError {
        match err {
            DocError::Refused(refusal) => refusal.into(),
            DocError::Failed(message) => message.into(),
        }
    }
}

fn not_collaborator(path: &str) -> DocError {
    DocError::refused(
        CODE_NOT_COLLABORATOR,
        format!("this session is not invited to an active Collab session on {path}"),
    )
}

/// The value in the shape that the protocol gives it.
pub fn wire<T: DeserializeOwned>(value: &impl Serialize) -> T {
    let shaped = serde_json::to_value(value).and_then(serde_json::from_value);
    shaped.unwrap_or_else(|err| panic!("live document wire shape: {err}"))
}

fn stored_collab(row: &LiveDocCollab) -> Option<Collab> {
    let mut current = None;
    let entries = std::iter::once(&row.written_collab).chain(&row.collab_ops);
    for raw in entries {
        match raw.as_deref().unwrap_or_default() {
            "" | "null" => current = None,
            raw => {
                if let Ok(next) = serde_json::from_str(raw) {
                    current = Some(next);
                }
            }
        }
    }
    current.filter(|collab: &Collab| collab.active)
}

fn unique_passage(text: &str, needle: &str, display: &str) -> Result<usize, DocError> {
    let Some(start) = text.find(needle) else {
        return Err(DocError::refused(
            CODE_PASSAGE_NOT_FOUND,
            format!("{display} does not hold the passage"),
        ));
    };
    let step = needle.chars().next().map_or(0, char::len_utf8);
    if text[start + step..].contains(needle) {
        return Err(DocError::refused(
            CODE_PASSAGE_NOT_UNIQUE,
            format!("{display} holds the passage more than once"),
        ));
    }
    Ok(start)
}

impl Actor {
    fn admits(&self, profile_id: &str, session: &str, path: &str) -> Result<&Collab, DocError> {
        let collab = self.document.collab.as_ref();
        collab
            .filter(|collab| collab_includes(collab, profile_id, session))
            .ok_or_else(|| not_collaborator(path))
    }

    fn is_message_visible(&self, message: &ThreadMessage) -> bool {
        !message.pending || self.publishing.contains(&message.id)
    }

    /// The id of the suggestion that the edit waits in, or nothing for an edit that was applied.
    async fn agent_edit(
        &mut self,
        old: &str,
        replacement: String,
        note: String,
        author: Author,
        policy: AgentEditPolicy,
    ) -> Result<Option<String>, DocError> {
        let start = unique_passage(self.text(), old, &self.backing().display())?;
        let end = start + old.len();
        if policy.holds(&self.document, start, end) {
            let suggestion = Suggestion {
                id: new_id(),
                edit: new_id(),
                author,
                action: String::new(),
                ask: String::new(),
                note,
                start: start as i64,
                end: end as i64,
                asked: old.to_owned(),
                state: SuggestionState::Ready,
                alternatives: vec![replacement],
                error: String::new(),
                mode: SuggestionMode::Replace,
            };
            let id = suggestion.id.clone();
            self.sequence(Entry::suggest(suggestion), DAEMON_CLIENT)
                .await?;
            return Ok(Some(id));
        }
        let mut splices = diff(old, &replacement);
        for splice in &mut splices {
            splice.at += start;
        }
        let edit = Edit {
            id: new_id(),
            author,
            activity: AGENT_EDIT_ACTIVITY.to_owned(),
            at: clock::process().wall().into(),
            ..Edit::default()
        };
        self.sequence_by_daemon(splices, edit).await?;
        Ok(None)
    }
}

impl Daemon {
    pub fn agent_edit_policy(&self) -> AgentEditPolicy {
        let named = self.store.setting(&setting::NOTEBOOK_AGENT_EDITS.key);
        AgentEditPolicy::parse(&named).unwrap_or(AgentEditPolicy::SuggestOnYours)
    }

    pub async fn caller_directory(&self, caller: &Caller) -> String {
        if !caller.directory.is_empty() || caller.session.is_empty() {
            return caller.directory.clone();
        }
        let profile = self.caller_scope(caller).await;
        let session = self
            .store
            .for_profile(&profile)
            .session(&caller.session)
            .await;
        session.map(|session| session.directory).unwrap_or_default()
    }

    async fn caller_scope(&self, caller: &Caller) -> String {
        if !caller.profile.is_empty() {
            return caller.profile.clone();
        }
        let owner = self.store.session_profile_id(&caller.session).await;
        owner.unwrap_or_default()
    }

    pub async fn active_doc_collab(&self, backing: &DocBacking) -> Option<Collab> {
        let key = backing.key();
        let live = &self.open_documents.live;
        let (known, generation) = live.collab_for(&key);
        if known.is_some() {
            return known;
        }
        let row = self.store.live_doc_collab(&key).await.ok()??;
        let collab = stored_collab(&row)?;
        live.set_collab_if_generation(backing, Some(&collab), generation);
        Some(collab)
    }

    async fn hydrate_collabs(self: &Arc<Self>) {
        let live = &self.open_documents.live;
        if live.is_collabs_hydrated() {
            return;
        }
        let rows = match self.store.collab_live_docs().await {
            Ok(rows) => rows,
            Err(err) => {
                self.logf(&format!("live documents: hydrate collabs: {err}"));
                return;
            }
        };
        let mut found = Vec::new();
        for row in rows {
            let Some(collab) = stored_collab(&row) else {
                continue;
            };
            let backing = self.backing_from_stored_key(&collab.profile_id, &row.path);
            if let Some(backing) = backing.await {
                found.push((backing, collab));
            }
        }
        live.finish_collab_hydrate(found);
    }

    async fn resolve_caller_collab_doc(
        self: &Arc<Self>,
        caller: &Caller,
        path: &str,
    ) -> Result<(DocBacking, String), DocError> {
        let session_id = caller.session.trim();
        if session_id.is_empty() {
            return Err(not_collaborator(path));
        }
        let scope = self.caller_scope(caller).await;
        let session = self.store.for_profile(&scope).session(session_id).await;
        let Some(session) = session else {
            return Err(not_collaborator(path));
        };
        let profile_id = session.profile_id;
        let host = self.outpost(session.host.as_deref().unwrap_or_default());
        let directory = self.caller_directory(caller).await;
        let named = self.resolve_doc_backing(&profile_id, &host, path, &directory);
        if let Ok(backing) = named.await {
            let collab = self.active_doc_collab(&backing).await;
            if collab.is_some_and(|collab| collab_includes(&collab, &profile_id, session_id)) {
                return Ok((backing, profile_id));
            }
        }
        self.hydrate_collabs().await;
        let live = &self.open_documents.live;
        let mut matches = live.find_collabs_for_session(&profile_id, session_id, path);
        match (matches.pop(), matches.is_empty()) {
            (Some(only), true) => Ok((only, profile_id)),
            (Some(_), false) => Err(DocError::Failed(format!(
                "{path} matches multiple active Collab documents for this session"
            ))),
            (None, _) => Err(not_collaborator(path)),
        }
    }

    pub async fn record_doc_edited(&self, profile_id: &str, session: &str, backing: &DocBacking) {
        let host = match backing.host() {
            "" => self.store.machine_id(),
            host => host,
        };
        let activity = FileActivity {
            profile_id: profile_id.to_owned(),
            host: host.to_owned(),
            path: backing.path(),
            source: FILE_ACTIVITY_EDITED.to_owned(),
            session_id: session.to_owned(),
            at: self.clock.wall(),
        };
        let store = self.store.for_profile(profile_id);
        store.record_file_activity(activity).await;
    }

    pub async fn doc_edit(
        self: &Arc<Self>,
        _: &CancelCtx,
        caller: &Caller,
        args: DocEditArgs,
    ) -> Result<DocEditResult, DocError> {
        if args.old.is_empty() {
            return Err(DocError::usage("{old} is required"));
        }
        let Some(new) = args.new.clone() else {
            return Err(DocError::usage("{new} is required"));
        };
        if attndoc::is_attndoc_path(&args.path) {
            return Err(DocError::Failed(
                "doc edit of an .attndoc file is not converted".to_owned(),
            ));
        }
        let mode = to_lower(args.mode.trim());
        if !matches!(mode.as_str(), "" | "policy" | "suggest") {
            return Err(DocError::usage(format!(
                "{{mode}} must be policy or suggest, not {}",
                quote(&args.mode)
            )));
        }
        let (backing, profile_id) = self.resolve_caller_collab_doc(caller, &args.path).await?;
        let author = self.session_author(&caller.session).await;
        let default_policy = self.agent_edit_policy();
        let dry_run = args.dry_run;
        let (display, profile, session) = (
            backing.display(),
            profile_id.clone(),
            caller.session.clone(),
        );
        let changed = self.change_live_doc_for_agent(&backing, true, !dry_run, move |actor| {
            Box::pin(async move {
                let collab = actor.admits(&profile, &session, &args.path)?;
                let agreed = AgentEditPolicy::parse(&collab.policy).unwrap_or(default_policy);
                let expected = args.stamp.trim();
                if !expected.is_empty() {
                    let stamp = attndoc::stamp_bytes(actor.text().as_bytes());
                    if stamp != expected {
                        return Err(DocError::refused(
                            CODE_STALE_STAMP,
                            format!("{display} changed (stamp {stamp}, expected {expected})"),
                        ));
                    }
                }
                let mut result = DocEditResult {
                    path: display,
                    outcome: "applied".to_owned(),
                    ..DocEditResult::default()
                };
                if args.dry_run {
                    let text = actor.text();
                    let start = unique_passage(text, &args.old, &actor.backing().display())?;
                    let rest = &text[start + args.old.len()..];
                    let next = format!("{}{new}{rest}", &text[..start]);
                    result.outcome = "dry_run".to_owned();
                    result.dry_run = Some(true);
                    result.stamp = Some(attndoc::stamp_bytes(next.as_bytes()));
                    result.preview = Some(next);
                    return Ok(result);
                }
                let policy = match mode.as_str() {
                    "suggest" => AgentEditPolicy::SuggestAll,
                    _ => agreed,
                };
                let note = args.note.trim().to_owned();
                result.suggestion = actor
                    .agent_edit(&args.old, new, note, author, policy)
                    .await?;
                if result.suggestion.is_some() {
                    result.outcome = "suggested".to_owned();
                } else {
                    result.stamp = Some(attndoc::stamp_bytes(actor.text().as_bytes()));
                }
                Ok(result)
            })
        });
        let changed = changed.await.map_err(|err: DocError| err.of("doc edit"))?;
        let (mut result, hash) = changed.ok_or_else(|| not_collaborator(&backing.display()))?;
        if dry_run {
            return Ok(result);
        }
        if result.outcome == "applied" {
            result.hash = Some(hash);
        }
        self.record_doc_edited(&profile_id, &caller.session, &backing)
            .await;
        Ok(result)
    }

    pub async fn doc_comment(
        self: &Arc<Self>,
        caller: &Caller,
        args: DocCommentArgs,
    ) -> Result<DocCommentResult, DocError> {
        let text = args.text.trim().to_owned();
        if text.is_empty() {
            return Err(DocError::usage("{text} is required"));
        }
        let kind = match to_lower(args.kind.trim()).as_str() {
            "" | "comment" => ThreadKind::Comment,
            "question" => ThreadKind::Question,
            _ => {
                return Err(DocError::usage(format!(
                    "{{kind}} must be comment or question, not {}",
                    quote(&args.kind)
                )));
            }
        };
        let (backing, profile_id) = self.resolve_caller_collab_doc(caller, &args.path).await?;
        let author = self.session_author(&caller.session).await;
        let message = ThreadMessage {
            id: new_id(),
            author,
            text,
            created_at: self.clock.wall().into(),
            pending: false,
        };
        let session = caller.session.clone();
        let display = backing.display();
        let changed = self.change_live_doc_for_agent(&backing, true, false, move |actor| {
            Box::pin(async move {
                actor.admits(&profile_id, &session, &args.path)?;
                let quoted = &args.quote;
                let start = match quoted.is_empty() {
                    true => 0,
                    false => unique_passage(actor.text(), quoted, &actor.backing().display())?,
                };
                let thread = Thread {
                    id: new_thread_id(),
                    start: start as i64,
                    end: (start + quoted.len()) as i64,
                    quote: quoted.clone(),
                    kind,
                    messages: vec![message],
                    ..Thread::default()
                };
                let result = DocCommentResult {
                    path: display,
                    thread_id: thread.id.clone(),
                    anchored: !quoted.is_empty(),
                };
                let open = Entry {
                    thread: Some(thread),
                    ..Entry::new(EntryKind::ThreadOpen)
                };
                actor.sequence(open, DAEMON_CLIENT).await?;
                Ok(result)
            })
        });
        let changed = changed
            .await
            .map_err(|err: DocError| err.of("doc comment"))?;
        changed
            .map(|(result, _)| result)
            .ok_or_else(|| not_collaborator(&backing.display()))
    }

    pub async fn doc_reply(
        self: &Arc<Self>,
        caller: &Caller,
        args: DocReplyArgs,
    ) -> Result<DocReplyResult, DocError> {
        let thread_id = args.thread_id.trim().to_owned();
        let text = args.text.trim().to_owned();
        if thread_id.is_empty() {
            return Err(DocError::usage("{thread_id} is required"));
        }
        if text.is_empty() {
            return Err(DocError::usage("{text} is required"));
        }
        let (backing, profile_id) = self.resolve_caller_collab_doc(caller, &args.path).await?;
        let message = ThreadMessage {
            id: new_id(),
            author: self.session_author(&caller.session).await,
            text,
            created_at: self.clock.wall().into(),
            pending: false,
        };
        let session = caller.session.clone();
        let display = backing.display();
        let changed = self.change_live_doc_for_agent(&backing, true, false, move |actor| {
            Box::pin(async move {
                actor.admits(&profile_id, &session, &args.path)?;
                let threads = &actor.document.threads;
                let at = threads.iter().position(|thread| thread.id == thread_id);
                let is_shown = |at: &usize| {
                    let messages = &threads[*at].messages;
                    messages
                        .iter()
                        .any(|message| actor.is_message_visible(message))
                };
                let Some(at) = at.filter(is_shown) else {
                    let shown = actor.backing().display();
                    return Err(DocError::refused(
                        CODE_THREAD_NOT_FOUND,
                        format!("no thread {thread_id} in {shown}"),
                    ));
                };
                let mut result = DocReplyResult {
                    path: display,
                    thread_id: thread_id.clone(),
                    message_id: message.id.clone(),
                    resolved: false,
                };
                let reply = Entry {
                    thread_id,
                    message: Some(message),
                    resolved: Some(args.resolve),
                    ..Entry::new(EntryKind::ThreadReply)
                };
                actor.sequence(reply, DAEMON_CLIENT).await?;
                result.resolved = actor.document.threads[at].resolved;
                Ok(result)
            })
        });
        let changed = changed.await.map_err(|err: DocError| err.of("doc reply"))?;
        changed
            .map(|(result, _)| result)
            .ok_or_else(|| not_collaborator(&backing.display()))
    }

    pub async fn doc_threads(
        self: &Arc<Self>,
        caller: &Caller,
        args: DocThreadsArgs,
    ) -> Result<DocThreadsResult, DocError> {
        let (backing, profile_id) = self.resolve_caller_collab_doc(caller, &args.path).await?;
        let shown = ShownThreads {
            path: backing.display(),
            asked: args.path.clone(),
            profile_id,
            session: caller.session.clone(),
            include_resolved: args.include_resolved,
        };
        let asked = shown.clone();
        let open = self.with_open_live_doc(&backing, move |actor| {
            Box::pin(async move {
                asked.of(&actor.document, |message| actor.is_message_visible(message))
            })
        });
        if let Some(answer) = open.await {
            return answer.map_err(|err| err.of("doc threads"));
        }
        let failed = |err: String| DocError::Failed(err).of("doc threads");
        let row = self.store.live_doc(&backing.key()).await;
        let Some(row) = row.map_err(|err| failed(err.to_string()))? else {
            return Err(not_collaborator(&args.path));
        };
        let kept = decode_live_doc_row(&row).map_err(failed)?;
        shown
            .of(&kept.document, |message| !message.pending)
            .map_err(|err| err.of("doc threads"))
    }
}

#[derive(Clone)]
struct ShownThreads {
    path: String,
    asked: String,
    profile_id: String,
    session: String,
    include_resolved: bool,
}

impl ShownThreads {
    fn of(
        &self,
        document: &Document,
        is_visible: impl Fn(&ThreadMessage) -> bool,
    ) -> Result<DocThreadsResult, DocError> {
        let collab = document.collab.as_ref();
        let collab = collab
            .filter(|collab| collab_includes(collab, &self.profile_id, &self.session))
            .ok_or_else(|| not_collaborator(&self.asked))?;
        let threads = document.threads.iter();
        let threads = threads
            .filter(|thread| self.include_resolved || !thread.resolved)
            .map(|thread| {
                let messages = thread.messages.iter();
                Thread {
                    messages: messages
                        .filter(|message| is_visible(message))
                        .cloned()
                        .collect(),
                    ..thread.clone()
                }
            })
            .filter(|thread| !thread.messages.is_empty())
            .map(|thread| wire(&thread))
            .collect();
        Ok(DocThreadsResult {
            path: self.path.clone(),
            policy: collab.policy.clone(),
            collaborators: wire(&collab.collaborators),
            threads,
        })
    }
}

pub fn new_thread_id() -> String {
    format!("t-{}", &new_id()[..8])
}
