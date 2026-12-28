use std::sync::Arc;
use std::time::SystemTime;

use attn_asks::session_window::written_offset;
use attn_foundation::command::{CODE_AMBIGUOUS_SESSION, CODE_SESSION_NOT_FOUND, refuse};
use attn_protocol::{
    ResolveSessionsMessage, ResolveSessionsResultMessage, ResolvedSession, Response,
    SessionLedgerEntry, SessionListMessage, SessionListResult, SessionListResultMessage,
    SessionReopen, SessionReopenEntry, SessionShowMessage, SessionShowResult,
    SessionShowResultMessage,
};
use attn_rt::CancelCtx;
use attn_rt::golang::{parse_rfc3339, quote, rfc3339_in};
use attn_rt::receive::{
    Beside, From, Recovery, Rules, Scope, SocketCaller, own_view, within_profile,
};
use attn_store::{Kind, SessionLedgerQuery, SessionLedgerScope};
use futures_util::StreamExt;
use futures_util::future::BoxFuture;
use futures_util::stream::iter;

use crate::prelude::*;
use attnd_api::repositories::worktree_recovery::of_client_profile;
use attnd_base::sessions::session_resolve::NotOneSession;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;

const LIST_REOPEN_CONCURRENCY: usize = 4;

const UNAVAILABLE: &str = "session ledger unavailable";

pub fn register(f: &mut Features) {
    const SERVED: Recovery = Recovery::Served;
    let c = &mut f.commands;
    c.socket(
        Daemon::serve_session_list,
        of_client_profile(|m: &SessionListMessage| m.profile_id.as_deref()),
        SERVED,
    );
    c.socket(Daemon::serve_session_show, of_shown_session(), SERVED);
    c.app(
        Daemon::answer_session_list,
        Beside,
        of_client_profile(|m: &SessionListMessage| m.profile_id.as_deref()),
        SERVED,
        Rules {
            refuses: Some(|d, client, m, refusal| {
                let reply = SessionListResultMessage {
                    request_id: m.request_id.clone().unwrap_or_default(),
                    error: Some(refusal.reason().into()),
                    ..SessionListResultMessage::new()
                };
                d.send_to_client(client, &reply);
            }),
            ..Rules::default()
        },
    );
    c.app(
        Daemon::answer_session_show,
        Beside,
        of_shown_session(),
        SERVED,
        Rules {
            refuses: Some(|d, client, m, refusal| {
                let reply = SessionShowResultMessage {
                    request_id: m.request_id.clone().unwrap_or_default(),
                    error: Some(refusal.reason().into()),
                    ..SessionShowResultMessage::new()
                };
                d.send_to_client(client, &reply);
            }),
            ..Rules::default()
        },
    );
    c.app(
        Daemon::answer_resolve_sessions,
        Beside,
        own_view(),
        SERVED,
        Rules::default(),
    );
}

fn of_shown_session() -> Scope<Daemon, SessionShowMessage> {
    within_profile(|d: &Daemon, profile, m: &SessionShowMessage| {
        Box::pin(d.require_session_in_profile(profile, &m.session_id))
    })
}

fn text(value: &Option<String>) -> &str {
    value.as_deref().unwrap_or_default()
}

/// How a page of the ledger is refused.
pub enum LedgerRefusal {
    UnknownCursor(String),
    Other(String),
}

impl std::convert::From<String> for LedgerRefusal {
    fn from(why: String) -> LedgerRefusal {
        LedgerRefusal::Other(why)
    }
}

impl LedgerRefusal {
    fn text(self) -> String {
        match self {
            LedgerRefusal::UnknownCursor(why) | LedgerRefusal::Other(why) => why,
        }
    }
}

fn ledger_instant(name: &str, raw: &Option<String>) -> Result<Option<SystemTime>, String> {
    let raw = text(raw).trim();
    if raw.is_empty() {
        return Ok(None);
    }
    let at = parse_rfc3339(raw);
    at.map(Some).ok_or_else(|| {
        format!(
            "{name} {} is not an RFC3339 instant like 2026-09-05T00:00:00Z",
            quote(raw)
        )
    })
}

fn ledger_query(msg: &SessionListMessage, want_facets: bool) -> Result<SessionLedgerQuery, String> {
    let before = text(&msg.before).trim().to_string();
    let since = ledger_instant("since", &msg.since)?;
    let until = ledger_instant("until", &msg.until)?;
    if let (Some(from), Some(to)) = (since, until)
        && to <= from
    {
        let shown = |at, raw| rfc3339_in(at, written_offset(text(raw).trim()));
        let (from, to) = (shown(from, &msg.since), shown(to, &msg.until));
        return Err(format!(
            "since {from} is not before until {to}; the window is half-open and would hold nothing"
        ));
    }
    Ok(SessionLedgerQuery {
        scope: match (msg.all, msg.closed) {
            (Some(true), _) => SessionLedgerScope::All,
            (_, Some(true)) => SessionLedgerScope::Closed,
            _ => SessionLedgerScope::Live,
        },
        limit: msg.limit.unwrap_or_default(),
        facets: want_facets && before.is_empty(),
        before,
        profile_id: text(&msg.profile_id).trim().into(),
        repository: text(&msg.repository).trim().into(),
        since,
        until,
    })
}

#[methods]
impl Daemon {
    pub(super) async fn resolve_ledger_profile(&self, requested: &str) -> Result<String, String> {
        let requested = requested.trim();
        if !requested.is_empty() {
            return Ok(requested.into());
        }
        match self.store.most_recently_used_profile().await {
            Ok(profile) => Ok(profile.id),
            Err(err) => {
                self.logf(&format!("session ledger profile lookup failed: {err}"));
                Err(UNAVAILABLE.into())
            }
        }
    }

    pub(super) async fn session_ledger_page(
        self: &Arc<Self>,
        mut msg: SessionListMessage,
        want_facets: bool,
    ) -> Result<SessionListResult, LedgerRefusal> {
        let profile = self.resolve_ledger_profile(text(&msg.profile_id)).await?;
        msg.profile_id = Some(profile.clone());
        let query = ledger_query(&msg, want_facets)?;
        let page = self.store.for_profile(&profile).session_ledger(query).await;
        let mut page = page.map_err(|err| match err.kind() {
            Kind::UnknownLedgerCursor => LedgerRefusal::UnknownCursor(err.to_string()),
            Kind::LedgerLimitTooLarge => LedgerRefusal::Other(err.to_string()),
            _ => {
                self.logf(&format!("session ledger read failed: {err}"));
                LedgerRefusal::Other(UNAVAILABLE.into())
            }
        })?;
        self.decorate_ledger_entries_with_usage(&mut page.entries)
            .await;
        for entry in &mut page.entries {
            self.decorate_ledger_entry_hidden(entry).await;
            self.decorate_ledger_entry_with_title(entry);
        }
        let reopen = match msg.reopen {
            Some(true) => Some(self.reopen_verdicts_for_page(&page.entries).await),
            _ => None,
        };
        Ok(SessionListResult {
            entries: page.entries,
            omitted: page.omitted,
            facets: page.facets,
            next_before: Some(page.next_before).filter(|next| !next.is_empty()),
            reopen: reopen.filter(|verdicts| !verdicts.is_empty()),
            ..SessionListResult::default()
        })
    }

    async fn reopen_entry(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        entry: &SessionLedgerEntry,
    ) -> Option<SessionReopenEntry> {
        let id = &entry.id;
        let verdict = self.resolve_reopen(ctx, entry).await.map_err(|err| {
            self.logf(&format!(
                "session list: resolve reopen eligibility for session {id}: {err}"
            ));
        });
        let reopen = verdict.ok()?.wire();
        Some(SessionReopenEntry {
            session_id: id.clone(),
            reopen,
        })
    }

    async fn reopen_verdicts_for_page(
        self: &Arc<Self>,
        entries: &[SessionLedgerEntry],
    ) -> Vec<SessionReopenEntry> {
        let ctx = &CancelCtx::background();
        let mut verdicts: Vec<BoxFuture<'_, Option<SessionReopenEntry>>> = Vec::new();
        for entry in entries {
            if !text(&entry.closed_at).is_empty() {
                verdicts.push(Box::pin(self.reopen_entry(ctx, entry)));
            }
        }
        let verdicts = iter(verdicts).buffered(LIST_REOPEN_CONCURRENCY);
        verdicts
            .filter_map(|verdict| async { verdict })
            .collect()
            .await
    }

    pub(super) async fn decorate_shown_entry(&self, entry: &mut SessionLedgerEntry) {
        self.decorate_ledger_entry_with_usage(entry).await;
        self.decorate_ledger_entry_hidden(entry).await;
        self.decorate_ledger_entry_with_title(entry);
    }

    pub(super) async fn shown_reopen(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        entry: &SessionLedgerEntry,
    ) -> Option<SessionReopen> {
        let verdict = self.resolve_reopen(ctx, entry).await.map_err(|err| {
            let id = &entry.id;
            self.logf(&format!(
                "session show: resolve reopen eligibility for session {id}: {err}"
            ));
        });
        Some(verdict.ok()?.wire())
    }

    async fn serve_session_list(
        self: Arc<Self>,
        from: SocketCaller,
        mut m: SessionListMessage,
    ) -> Response {
        if text(&m.profile_id).trim().is_empty() && !from.profile.is_empty() {
            m.profile_id = Some(from.profile);
        }
        match self.session_ledger_page(m, false).await {
            Ok(result) => Response {
                ok: true,
                session_list_result: Some(result),
                ..Response::default()
            },
            Err(err) => refused(err.text()),
        }
    }

    async fn serve_session_show(
        self: Arc<Self>,
        from: SocketCaller,
        m: SessionShowMessage,
    ) -> Response {
        let (named, profile) = (&m.session_id, &from.profile);
        let found = match self.resolve_session(named, profile).await {
            Ok(found) => found.id,
            Err(NotOneSession::Failed(err)) => return refused(err.to_string()),
            Err(NotOneSession::NotFound) => return refused(CODE_SESSION_NOT_FOUND.into()),
            Err(NotOneSession::Ambiguous | NotOneSession::SeveralNamed(_)) => {
                let several = format!(
                    "{} matches more than one session; give more of the full id",
                    quote(named.trim())
                );
                return refused(refuse(CODE_AMBIGUOUS_SESSION, several).to_string());
            }
        };
        let entry = match profile.as_str() {
            "" => {
                self.store
                    .across_profiles("a person's shell has no profile and sees them all")
                    .session_ledger_entry(&found)
                    .await
            }
            profile => {
                let store = self.store.for_profile(profile);
                store.session_ledger_entry(&found).await
            }
        };
        let Some(mut entry) = entry else {
            return refused(CODE_SESSION_NOT_FOUND.into());
        };
        self.decorate_shown_entry(&mut entry).await;
        let reopen = self.shown_reopen(&CancelCtx::background(), &entry).await;
        Response {
            ok: true,
            session_show_result: Some(SessionShowResult { entry, reopen }),
            ..Response::default()
        }
    }

    async fn answer_session_list(self: Arc<Self>, from: From<Self>, mut m: SessionListMessage) {
        let request_id = m.request_id.take().unwrap_or_default();
        if text(&m.profile_id).trim().is_empty() && !from.profile.is_empty() {
            m.profile_id = Some(from.profile.clone());
        }
        let (result, error) = match self.session_ledger_page(m, true).await {
            Ok(result) => (Some(result), None),
            Err(err) => (None, Some(err.text())),
        };
        let reply = SessionListResultMessage {
            request_id,
            success: error.is_none(),
            result,
            error,
            ..SessionListResultMessage::new()
        };
        self.send_to_client(&from.client, &reply);
    }

    async fn answer_session_show(self: Arc<Self>, from: From<Self>, m: SessionShowMessage) {
        let id = m.session_id.trim();
        let store = self.store.for_profile(&from.profile);
        let mut entry = store.session_ledger_entry(id).await;
        let mut reopen = None;
        if let Some(entry) = &mut entry {
            self.decorate_shown_entry(entry).await;
            if !text(&entry.closed_at).is_empty() {
                reopen = self.shown_reopen(&CancelCtx::background(), entry).await;
            }
        }
        let unknown = || format!("this daemon never ran session {id}");
        let reply = SessionShowResultMessage {
            request_id: m.request_id.unwrap_or_default(),
            success: entry.is_some(),
            error: entry.is_none().then(unknown),
            entry,
            reopen,
            ..SessionShowResultMessage::new()
        };
        self.send_to_client(&from.client, &reply);
    }

    async fn answer_resolve_sessions(self: Arc<Self>, from: From<Self>, m: ResolveSessionsMessage) {
        let mut reply = ResolveSessionsResultMessage {
            request_id: m.request_id.unwrap_or_default(),
            success: true,
            ..ResolveSessionsResultMessage::new()
        };
        for r#ref in m.refs {
            let id = match self.resolve_session(&r#ref, &from.profile).await {
                Ok(found) => found.id,
                Err(NotOneSession::Failed(err)) => {
                    (reply.success, reply.error) = (false, Some(err.to_string()));
                    continue;
                }
                Err(_) => continue,
            };
            if self
                .store
                .across_profiles("resolve_session found the id in the caller's profile")
                .session(&id)
                .await
                .is_some()
            {
                continue;
            }
            if let Some(mut closed) = self
                .store
                .across_profiles("resolve_session found the id in the caller's profile")
                .session_ledger_entry(&id)
                .await
            {
                self.decorate_ledger_entry_with_usage(&mut closed).await;
                self.decorate_ledger_entry_with_title(&mut closed);
                closed.worker_seed = self.seed_of_worker(&closed.id).await;
                reply.found.push(ResolvedSession { r#ref, closed });
            }
        }
        self.send_to_client(&from.client, &reply);
    }
}

fn refused(err: String) -> Response {
    Response {
        error: Some(err),
        ..Response::default()
    }
}
