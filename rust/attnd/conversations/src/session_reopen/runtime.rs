//! Opens a closed session again: in its folder, or in its worktree once that is back.

use std::fmt;
use std::sync::Arc;

use attn_git::worktree_maintenance::{CleanupProtection, ForegroundProtection};
use attn_protocol::{
    ProfileID, ReopenWorktreeMessage, ReopenWorktreeResult, Response, SessionID,
    SessionReopenAction, SessionReopenMessage, SessionReopenResult, SessionReopenResultMessage,
};
use attn_rt::CancelCtx;
use attn_rt::golang::quote;
use attn_rt::receive::{Beside, From, Recovery, Rules, SocketCaller, within_profile};
use attn_session_monitor::session_lifecycle::SessionPhase;

use crate::prelude::*;
use crate::session_reopen::{DIRECTORY_MISSING, SessionReopenVerdict, text};
use attnd_base::conversations::session_reopen::runtime::{Outcome, ReopenPlan, Reopened, Result};
use attnd_base::conversations::session_reopen::{NoReturn, WorktreeReturn};
use attnd_base::crew::failed;
use attnd_base::repositories::error_of;
use attnd_base::sessions::launch::stored_intent_spawn;
use attnd_base::sessions::session_profile::LaunchPlacement;
use attnd_base::sessions::spawn_pipeline::SpawnPolicy;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;

const COLS: i64 = 80;

const ROWS: i64 = 24;

pub fn register(f: &mut Features) {
    let c = &mut f.commands;
    c.socket(
        Daemon::serve_session_reopen,
        of_reopened_session(),
        Recovery::Served,
    );
    c.app(
        Daemon::answer_session_reopen,
        Beside,
        of_reopened_session(),
        Recovery::Served,
        Rules {
            refuses: Some(|d, client, m, refusal| {
                let reply = SessionReopenResultMessage {
                    request_id: m.request_id.clone().unwrap_or_default(),
                    error: Some(refusal.reason().into()),
                    ..SessionReopenResultMessage::new()
                };
                d.send_to_client(client, &reply);
            }),
            ..Rules::default()
        },
    );
}

fn of_reopened_session() -> attn_rt::receive::Scope<Daemon, SessionReopenMessage> {
    within_profile(|d: &Daemon, profile, m: &SessionReopenMessage| {
        Box::pin(d.require_session_in_profile(profile, m.session_id.as_str()))
    })
}

/// The session cannot open again that way.
#[derive(Debug)]
pub struct ReopenRefused {
    verdict: Box<SessionReopenVerdict>,
    action: SessionReopenAction,
}

impl fmt::Display for ReopenRefused {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        let ReopenRefused { verdict, action } = self;
        let id = &verdict.session_id;
        let reason = match verdict.reason.trim() {
            "" => "the saved execution does not allow it",
            reason => reason,
        };
        if verdict.actions.is_empty() {
            return write!(to, "{id} cannot be reopened: {reason}");
        }
        let offered: Vec<&str> = verdict
            .actions
            .iter()
            .map(SessionReopenAction::as_str)
            .collect();
        let offered = offered.join(", ");
        write!(
            to,
            "{id} cannot be reopened with {action}: {reason}. Offered instead: {offered}"
        )
    }
}

impl std::error::Error for ReopenRefused {}

fn refused(err: String) -> Response {
    Response {
        ok: false,
        error: Some(err),
        ..Response::default()
    }
}

#[methods]
impl Daemon {
    /// Opens the session again by one of the actions that its verdict offers, or by the plain one for "".
    pub async fn reopen_session(
        self: &Arc<Self>,
        id: &str,
        action: &SessionReopenAction,
        beside: Option<LaunchPlacement>,
    ) -> Result<SessionReopenResult> {
        let id = id.trim().to_string();
        self.await_harness_of(&id).await;
        let reopening = async {
            let background = CancelCtx::background();
            let maintenance = &self.repositories.maintenance;
            let protection = maintenance
                .protect_from_automatic_cleanup(&background)
                .await;
            self.reopen_session_protected(&protection, &id, action, beside)
                .await
        };
        let outcome = self
            .resume_as_member(&SessionID::new(&id), Box::pin(reopening))
            .await?;
        if let Some(placed) = &outcome.placed {
            self.finish_launch(placed).await;
        }
        Ok(outcome.result)
    }

    /// Why the closed session never comes back, or None when its conversation is there or when nobody can tell now.
    pub async fn lost_conversation(self: &Arc<Self>, id: &str) -> Option<String> {
        self.await_harness_of(id).await;
        let entry = self
            .store
            .across_profiles("look up ledger entry to check lost conversation")
            .session_ledger_entry(id)
            .await?;
        let verdict = self.resolve_reopen(&CancelCtx::background(), &entry).await;
        let verdict = Box::new(verdict.ok()?);
        if !verdict.conversation_gone {
            return None;
        }
        let action = SessionReopenAction::Reopen;
        Some(ReopenRefused { verdict, action }.to_string())
    }

    async fn await_harness_of(&self, id: &str) {
        let entry = self
            .store
            .across_profiles("look up ledger entry to await session harness")
            .session_ledger_entry(id)
            .await;
        if let Some(entry) = entry.filter(|entry| text(&entry.host).is_empty()) {
            self.await_harness(&CancelCtx::background(), &entry.agent)
                .await;
        }
    }

    async fn reopen_session_protected(
        self: &Arc<Self>,
        protection: &ForegroundProtection,
        id: &str,
        action: &SessionReopenAction,
        beside: Option<LaunchPlacement>,
    ) -> Result<Outcome> {
        if id.is_empty() {
            return Err("session_id is required".into());
        }
        let _lease = self.lock_session_to_reopen(id).await;
        let entry = self
            .store
            .across_profiles("look up ledger entry to reopen session")
            .session_ledger_entry(id)
            .await
            .ok_or_else(|| {
            format!(
                "no ledger row for session {id} on this daemon; a session that ran before the ledger, or on another daemon, is not here. Its seed may still hand the work over from its saved dispatch"
            )
        })?;
        let host = text(&entry.host).to_string();
        let directory = entry.directory.as_unverified_str().to_string();
        let verdict = self.resolve_reopen(protection.ctx(), &entry).await;
        let verdict =
            verdict.map_err(|err| format!("resolve reopen eligibility for session {id}: {err}"))?;
        if verdict.live {
            return Ok(Outcome {
                result: SessionReopenResult {
                    session_id: SessionID::new(id),
                    profile_id: verdict.profile_id,
                    directory,
                    action: SessionReopenAction::Reopen,
                    already_running: Some(true),
                    ..SessionReopenResult::default()
                },
                placed: None,
            });
        }
        let action = if action.is_empty() {
            &SessionReopenAction::Reopen
        } else {
            action
        };
        if !verdict.offers(action) {
            return Err(Box::new(ReopenRefused {
                verdict: Box::new(verdict),
                action: action.clone(),
            }));
        }
        self.perform_reopen_locked(protection, verdict, host, action, beside)
            .await
    }

    /// The caller holds the session's lease.
    async fn perform_reopen_locked(
        self: &Arc<Self>,
        protection: &ForegroundProtection,
        verdict: SessionReopenVerdict,
        host: String,
        action: &SessionReopenAction,
        beside: Option<LaunchPlacement>,
    ) -> Result<Outcome> {
        let id = verdict.session_id.as_str();
        let profile = self.live_launch_profile(verdict.profile_id.as_str()).await;
        profile.map_err(|err| failed(&format!("reopen {id}"), err))?;
        let ctx = protection.ctx();
        let target = verdict.machine_target();
        let back = match action {
            SessionReopenAction::Reopen if verdict.directory_state != DIRECTORY_MISSING => None,
            SessionReopenAction::Reopen => {
                let returned = self.return_to_worktree(ctx, WorktreeReturn { host, target });
                Some(returned.await.map_err(NoReturn::into_error)?)
            }
            SessionReopenAction::RecreateWorktreeAndReopen
            | SessionReopenAction::FetchRecreateAndReopen => {
                let asked = ReopenWorktreeMessage {
                    host,
                    target,
                    action: action.clone(),
                    recreate_path: verdict.recreate_path.clone(),
                    remote: verdict.inspection.remote.clone(),
                    stale_registration: verdict.inspection.stale_registration,
                    ..ReopenWorktreeMessage::default()
                };
                let recreated: ReopenWorktreeResult =
                    self.call(ctx, asked).await.map_err(error_of)?;
                if let Some(why) = recreated.refused {
                    return Err(NoReturn::Refused(why).into_error().into());
                }
                Some(recreated)
            }
            SessionReopenAction::Unrecognized(other) => {
                return Err(format!("{} is not a reopen action", quote(other)).into());
            }
        };
        let (created, directory) = match back {
            Some(back) => (back.path, back.cwd.into_unverified_string()),
            None => (
                String::new(),
                verdict.execution.cwd.as_unverified_str().to_string(),
            ),
        };
        let start = self.admit_session_directory(ctx, id, &directory).await?;
        let plan = ReopenPlan {
            session: id.into(),
            start,
            label: String::new(),
            profile: verdict.profile_id.to_string(),
            starts_launching: false,
            item: LaunchPlacement::default(),
            beside,
        };
        let reopened = self.reopen_session_runtime_locked(protection, plan).await?;
        Ok(Outcome {
            result: SessionReopenResult {
                session_id: SessionID::new(reopened.session),
                profile_id: ProfileID::new(reopened.profile),
                directory,
                action: action.clone(),
                already_running: reopened.already_running.then_some(true),
                worktree_created: Some(created).filter(|created| !created.is_empty()),
            },
            placed: reopened.placed,
        })
    }

    pub async fn reopen_session_runtime(
        self: &Arc<Self>,
        protection: &ForegroundProtection,
        plan: ReopenPlan,
    ) -> Result<Reopened> {
        let id = plan.session.clone();
        self.await_harness_of(&id).await;
        let reopening = async {
            let _lease = self.lock_session_to_reopen(&id).await;
            self.reopen_session_runtime_locked(protection, plan).await
        };
        let mut reopened = self
            .resume_as_member(&SessionID::new(&id), Box::pin(reopening))
            .await?;
        if let Some(placed) = reopened.placed.take() {
            self.finish_launch(&placed).await;
        }
        Ok(reopened)
    }

    /// The caller holds the session's lease.
    async fn reopen_session_runtime_locked(
        self: &Arc<Self>,
        protection: &ForegroundProtection,
        plan: ReopenPlan,
    ) -> Result<Reopened> {
        let id = &*plan.session;
        let all = self.store.across_profiles("reopen session runtime by id");
        let entry = all.session_ledger_entry(id).await;
        let entry = entry.ok_or_else(|| format!("session {id} is not in the ledger"))?;
        let prior = all.session(id).await;
        if let Some(prior) = &prior {
            if self.is_session_launching(id).await {
                return Err(format!("session {id} is launching").into());
            }
            if self.session_live(id).await {
                return Ok(Reopened {
                    session: id.into(),
                    profile: prior.profile_id.to_string(),
                    already_running: true,
                    placed: None,
                });
            }
        }
        let intent = self.store.launch_intent(id).await;
        let intent = intent.ok_or_else(|| format!("session {id} has no stored launch intent"))?;
        let directory = self.admitted_directory(&plan.start, id, text(&entry.host));
        let directory = directory.map_err(|err| failed(&format!("reopen {id}"), err.into()))?;
        if entry.agent.trim().is_empty() {
            return Err(format!("session {id} saved no agent to start").into());
        }
        let profile = match plan.profile.trim() {
            "" => self.store.session_profile_id(id).await?,
            profile => ProfileID::new(profile),
        };
        let live = self.live_launch_profile(profile.as_str()).await;
        live.map_err(|err| failed(&format!("reopen {id}"), err))?;

        let beside = match &plan.beside {
            None if !plan.item.off_desktop => {
                let beside_bot = self.placement_beside_bot(id).await;
                beside_bot.map(LaunchPlacement::focused_beside)
            }
            beside => beside.clone(),
        };
        let placement = beside.unwrap_or(LaunchPlacement {
            reopen: true,
            ..plan.item.clone()
        });
        if prior.is_none() {
            let closed = attn_protocol::Session {
                id: SessionID::new(id),
                host: entry.host.clone(),
                directory: directory.clone().into(),
                agent: entry.agent.clone(),
                kind: entry.kind.clone(),
                profile_id: profile.clone(),
                ..attn_protocol::Session::default()
            };
            let (spawn, mut policy) = self.reopening_spawn(&closed, intent.clone(), &plan).await;
            policy.launch_placement = Some(placement.clone());
            self.check_spawn_locked(protection, spawn, policy)
                .await
                .map_err(|err| failed("spawn reopened session", err))?;
        }

        self.wait_for_session_teardown(id).await;
        let phase = self.session_phase(id).await;
        let lifecycles = self.sessions.lifecycles();
        let run = match prior.is_some() && phase == SessionPhase::Hidden {
            true => lifecycles.begin_attached_run(self.life.ctx(), id),
            false => {
                let begun = lifecycles.begin_launch(self.life.ctx(), id);
                begun.map_err(|err| err.to_string())
            }
        };
        let run = run.map_err(|err| format!("reopen {id}: {err}"))?;
        let prepared = self
            .show_reopened(&plan, &placement, directory.clone())
            .await;
        let session = match prepared {
            Ok(session) => session,
            Err(err) => {
                drop(run);
                self.settle_launch_phase_after_run(id).await;
                return Err(err);
            }
        };
        let (spawn, policy) = self.reopening_spawn(&session, intent, &plan).await;
        let placed = self
            .run_spawn_pipeline_locked(protection, spawn, policy, Some(run))
            .await
            .map_err(|err| failed("spawn reopened session", err))?;
        if self
            .store
            .for_profile(profile.as_str())
            .session(id)
            .await
            .is_none()
        {
            return Err("reopened session was not persisted".into());
        }
        self.logf(&format!(
            "reopen: session {id} is back in {directory} in profile {profile}"
        ));
        Ok(Reopened {
            session: id.into(),
            profile: profile.into_inner(),
            already_running: false,
            placed: Some(placed),
        })
    }

    async fn reopening_spawn(
        &self,
        session: &attn_protocol::Session,
        intent: attn_store::LaunchIntent,
        plan: &ReopenPlan,
    ) -> (attn_protocol::SpawnSessionMessage, SpawnPolicy) {
        let (mut spawn, mut policy) =
            stored_intent_spawn(session, intent, plan.start.clone(), COLS, ROWS);
        policy.from_ledger = true;
        policy.starts_launching = plan.starts_launching;
        let conversation = self.store.resume_session_id(session.id.as_str()).await;
        let conversation = conversation.trim();
        if !conversation.is_empty() {
            spawn.resume_session_id = Some(conversation.into());
        }
        (spawn, policy)
    }

    /// Stores the session as open, under its new name, and gives it a place on a desktop when it has none.
    async fn show_reopened(
        self: &Arc<Self>,
        plan: &ReopenPlan,
        placement: &LaunchPlacement,
        directory: String,
    ) -> Result<attn_protocol::Session> {
        let id = &*plan.session;
        self.store.clear_session_intentional_close(id).await;
        self.store.reopen_session(id).await?;
        self.resolve_supervisor_close(id).await;
        let session = self
            .store
            .across_profiles("load reopened session by id")
            .session(id)
            .await;
        let mut session = session.ok_or_else(|| format!("session {id} did not open again"))?;
        session.directory = directory.into();
        self.store
            .add_checked_unless_teardown(session.clone(), "")
            .await?;
        let profile_store = self.store.for_profile(session.profile_id.as_str());
        if !plan.label.is_empty() {
            let label = profile_store.update_session_label(id, &plan.label, Vec::new());
            label.await?;
        }
        if profile_store.session_placement(id).await?.is_none() {
            self.place_announcing(&session, Some(placement), None, None)
                .await?;
        }
        Ok(session)
    }

    async fn serve_session_reopen(
        self: Arc<Self>,
        _: SocketCaller,
        m: SessionReopenMessage,
    ) -> Response {
        let action = m.action.unwrap_or_default();
        match self
            .reopen_session(m.session_id.as_str(), &action, None)
            .await
        {
            Ok(reopened) => Response {
                ok: true,
                session_reopen_result: Some(reopened),
                ..Response::default()
            },
            Err(err) => refused(err.to_string()),
        }
    }

    async fn answer_session_reopen(self: Arc<Self>, from: From<Self>, m: SessionReopenMessage) {
        let action = m.action.unwrap_or_default();
        let reopened = self
            .reopen_session(m.session_id.as_str(), &action, None)
            .await;
        let mut reply = SessionReopenResultMessage {
            request_id: m.request_id.unwrap_or_default(),
            success: reopened.is_ok(),
            ..SessionReopenResultMessage::new()
        };
        match reopened {
            Ok(result) => reply.result = Some(result),
            Err(err) => {
                let refused = err.downcast_ref::<ReopenRefused>();
                reply.reopen = refused.map(|refused| refused.verdict.wire());
                reply.error = Some(err.to_string());
            }
        }
        self.send_to_client(&from.client, &reply);
    }
}
