use std::sync::Arc;

use attn_foundation::command::{
    CODE_LETTER_AND_RETRY, Caller, HandlerError, HandoffArgs, Then, refuse,
};
use attn_foundation::launchcontract::UnattendedLaunchSpec;
use attn_foundation::protocol::RefusedError;
use attn_foundation::who::Actor;
use attn_garden::crew::{HANDOFFS_DIR_NAME, Member, file_handoff, validate_handoff_note};
use attn_git::checkout::Admission;
use attn_protocol::go_values::REFUSAL_WRONG_STATE;
use attn_protocol::{
    CrewDayClose, CrewHandoffResult, Session, SessionID, SpawnSessionMessage, session_id,
};
use attn_rt::bus::Event;
use attn_rt::files::Fs;
use attn_rt::golang::filepath;
use attn_rt::golang::text::{PathError, equal_fold};
use attn_rt::{CancelCtx, files};
use attn_store::SessionClose;
use attn_transcript::prompts::render_text;
use uuid::Uuid;

use crate::crew_paths::{resolve_crew_work_dir, validate_crew_work_dirs};
use crate::crew_start::{LAUNCH_COLS, LAUNCH_ROWS};
use crate::prelude::*;
use attnd_base::crew::crew_paths::{
    require_crew_files, validate_crew_handoffs_dir, validate_crew_letter_path,
};
use attnd_base::crew::failed;
use attnd_base::daemon::facts::CREW_BOUND;
use attnd_base::sessions::launch::stored_intent_spawn;
use attnd_base::sessions::session_close::SessionTeardown;
use attnd_base::sessions::session_profile::LaunchPlacement;
use attnd_base::sessions::spawn_pipeline::SpawnPolicy;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;

pub fn register(f: &mut Features) {
    f.catalog_legacy("handoff", Daemon::run_handoff);
}

/// The letter that the session has filed already.
fn filed_letter(
    fs: &Fs,
    data_root: &str,
    member: &Member,
    session: &str,
) -> Result<String, HandlerError> {
    require_crew_files(fs, data_root, member)?;
    let name = &member.name;
    let Some(filed) = member.filed_letter_for(session) else {
        let refusal = format!(
            "{name}'s session has filed no letter yet, so there is no turnover to retry — write one with `{{attn handoff -m \"<your letter>\"}}`"
        );
        return Err(RefusedError::new(REFUSAL_WRONG_STATE, refusal).into());
    };
    let home = member.home_dir(data_root);
    let filed = filepath::join(&[&home, HANDOFFS_DIR_NAME, filed]);
    validate_crew_letter_path(fs, data_root, member, &filed)?;
    if let Err(err) = fs.metadata(&filed) {
        let err = PathError::new("stat", &filed, err);
        let refusal = format!(
            "{name}'s filed letter is recorded at {filed} but is not readable there ({err}); file this session's letter again with `{{attn handoff -m \"<your letter>\"}}`"
        );
        return Err(RefusedError::new(REFUSAL_WRONG_STATE, refusal).into());
    }
    Ok(filed)
}

#[methods]
impl Daemon {
    async fn run_handoff(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        args: HandoffArgs,
    ) -> Result<Then, HandlerError> {
        if args.retry && !args.letter.trim().is_empty() {
            let why = "{retry} finishes the handoff with the letter you already filed, so it takes no {letter}; drop one of the two";
            return Err(refuse(CODE_LETTER_AND_RETRY, why).into());
        }
        let filed = self
            .crew_handoff(&SessionID::new(&caller.session), args.letter, args.retry)
            .await;
        Then::answer(&filed.map_err(|err| failed("crew handoff", err))?)
    }

    /// Files the letter of the member in the session and ends the session.
    async fn crew_handoff(
        self: &Arc<Self>,
        session: &SessionID,
        note: String,
        retry: bool,
    ) -> Result<CrewHandoffResult, HandlerError> {
        let _starting = self.crew.starts.lock().await;
        if session.is_empty() {
            return Err("a handoff is filed by the member's own session; none was named (run from its terminal or pass --session)".into());
        }
        let Some(member) = self.crew_member_for_session(session.as_str()).await else {
            let refusal = "this session is not a crew member's session, so it has no letter to file. A crew handoff is a member's own letter to its successor; the note you write for whoever tends a piece of work next is `{attn seed note <id> -m \"…\" --handoff}`";
            return Err(RefusedError::new(REFUSAL_WRONG_STATE, refusal).into());
        };
        let path = match retry {
            true => self.crew_filed_letter(&member, session).await?,
            false => self.crew_file_letter(&member, session, note).await?,
        };
        self.crew_turnover(member, session, path).await
    }

    async fn crew_filed_letter(
        &self,
        member: &Member,
        session: &SessionID,
    ) -> Result<String, HandlerError> {
        let (data_root, of, id) = (self.data_root_text(), member.clone(), session.clone());
        let filed =
            files::outside(move |fs| filed_letter(fs, &data_root, &of, id.as_str())).await?;
        self.logf(&format!(
            "crew: {} is retrying its turnover with the letter already filed at {filed}",
            member.name
        ));
        Ok(filed)
    }

    async fn crew_file_letter(
        &self,
        member: &Member,
        session: &SessionID,
        note: String,
    ) -> Result<String, HandlerError> {
        let bytes = note.len();
        let (data_root, by, id) = (self.data_root_text(), member.clone(), session.clone());
        let now = self.clock.wall();
        let filed = files::outside(move |fs| {
            require_crew_files(fs, &data_root, &by)?;
            validate_handoff_note(&note)?;
            validate_crew_handoffs_dir(fs, &data_root, &by)?;
            file_handoff(
                fs,
                &by.home_dir(&data_root),
                &by.id,
                &note,
                now,
                id.as_str(),
            )
        });
        let path = filed.await?;
        self.logf(&format!(
            "crew: {} filed a letter at {path} ({bytes} bytes)",
            member.name
        ));
        self.record_crew_letter(&member.id, session, &path).await?;
        Ok(path)
    }

    async fn record_crew_letter(
        &self,
        key: &str,
        session: &SessionID,
        path: &str,
    ) -> Result<(), HandlerError> {
        let record = |member: &mut Member| {
            let bound = member.binding_session == *session;
            if bound {
                member.letter_file = filepath::base(path).into();
                member.letter_session = session.clone();
                if let Some(day) = &mut member.first_day {
                    day.previous_chief = SessionID::default();
                }
            }
            bound
        };
        if let Err(err) = self.update_crew_member(key, record).await {
            self.logf(&format!(
                "crew: recording {key}'s filed letter at {path}: {err}"
            ));
            return Err(err);
        }
        Ok(())
    }

    async fn crew_turnover(
        self: &Arc<Self>,
        member: Member,
        session: &SessionID,
        path: String,
    ) -> Result<CrewHandoffResult, HandlerError> {
        let mut result = CrewHandoffResult {
            member: member.id.clone(),
            name: member.name.clone(),
            path,
            ..CrewHandoffResult::default()
        };
        let teardown = self.prepare_session_teardown(session.as_str()).await;
        let teardown = teardown.map_err(|err| {
            let what = format!("prepare {}'s session to close", member.name);
            failed(&what, err)
        })?;
        if self.crew_switch_due(&member, session.as_str()).await {
            match self.crew_switch_harness(&member, session, teardown).await {
                Ok(successor) => {
                    result.session_id = Some(successor);
                    result.outcome = Some(CrewDayClose::Successor);
                }
                Err(err) => {
                    self.logf(&format!(
                        "crew: {}'s letter is filed but its successor did not start: {err}",
                        member.name
                    ));
                    result.successor_error = Some(err.to_string());
                }
            }
            return Ok(result);
        }
        self.close_crew_day(teardown).await?;
        self.logf(&format!(
            "crew: {} is between sessions — session {session} ended and no successor started",
            member.name
        ));
        result.outcome = Some(CrewDayClose::Closed);
        Ok(result)
    }

    async fn close_crew_day(
        self: &Arc<Self>,
        teardown: SessionTeardown,
    ) -> Result<(), HandlerError> {
        let closed = SessionClose {
            by: Some(Actor::ATTN),
            reason: "crew member closed its session".into(),
            ..SessionClose::default()
        };
        let teardown = self.commit_session_close(teardown, closed, None).await?;
        self.terminate_session_async(teardown, libc::SIGTERM).await;
        Ok(())
    }

    /// Starts the member's next session on the harness that it has now, from the letter of the session that it ends. The
    /// caller holds the starts.
    async fn crew_switch_harness(
        self: &Arc<Self>,
        member: &Member,
        old: &SessionID,
        teardown: SessionTeardown,
    ) -> Result<SessionID, HandlerError> {
        let successor = match self.start_crew_successor(member, old).await {
            Ok(successor) => successor,
            Err(err) => {
                self.cancel_session_teardown(teardown).await;
                return Err(err);
            }
        };
        self.record_member_session(&member.id, &successor).await;
        if let Err(err) = self.close_crew_day(teardown).await {
            let what =
                format!("successor {successor} is running, but session {old} could not close");
            return Err(failed(&what, err));
        }
        self.clear_crew_switching(&member.id).await;
        let (name, harness) = (&member.name, member.harness());
        let origin = format!("{name} handoff");
        self.announce_background_launch("crew", &member.id, &successor, &origin)
            .await;
        self.logf(&format!(
            "crew: {name} switched to {harness} — session {old} ended, session {successor} continues from its letter"
        ));
        Ok(successor)
    }

    /// Binds the member to a new session and starts it, or leaves the member in the one it has.
    async fn start_crew_successor(
        self: &Arc<Self>,
        member: &Member,
        old: &SessionID,
    ) -> Result<SessionID, HandlerError> {
        let session = self
            .store
            .for_profile(&member.profile_id)
            .session(old.as_str())
            .await;
        let (name, data_root, of) = (&member.name, self.data_root_text(), member.clone());
        let recorded = session.as_ref().map(|session| {
            attn_git::checkout::LocalPath::saved_here(
                &session.directory,
                "crew members live on the home",
            )
        });
        let short = session_id::short(old.as_str()).into_owned();
        let directory = files::outside(move |fs| {
            require_crew_files(fs, &data_root, &of)?;
            validate_crew_work_dirs(fs, &data_root, &of)?;
            let recorded = recorded.ok_or_else(|| format!("session {short} is no longer here"))?;
            resolve_crew_work_dir(fs, &data_root, recorded.as_str())
                .map_err(|err| format!("start {}'s next session in {recorded}: {err}", of.name))
        });
        let directory = directory.await?;
        let session = session.ok_or("the session is no longer here")?;
        let successor = SessionID::new(Uuid::new_v4().to_string());
        let machine = self.admission_machine(session.host.as_deref().unwrap_or_default());
        #[expect(
            clippy::disallowed_methods,
            reason = "the machine that starts it looks at the folder with with_ready"
        )]
        let start = Admission::recorded(successor.as_str(), &machine, &directory);
        let start = start.map_err(|err| {
            let what = format!("start {name}'s next session in {directory}");
            failed(&what, err.into())
        })?;
        let (message, policy) = self
            .crew_successor_spawn(member, &session, successor.clone(), directory, start)
            .await;
        self.transfer_crew_binding(&member.id, old, &successor)
            .await?;
        let started = Box::pin(self.run_spawn_pipeline(message, policy, None)).await;
        if let Err(err) = started {
            let undone = self
                .transfer_crew_binding(&member.id, &successor, old)
                .await;
            if let Err(err) = undone {
                self.logf(&format!(
                    "crew: could not give {name}'s binding back to session {old}: {err}"
                ));
            }
            return Err(failed(&format!("start {name}'s next session"), err));
        }
        Ok(successor)
    }

    async fn transfer_crew_binding(
        &self,
        key: &str,
        from: &SessionID,
        to: &SessionID,
    ) -> Result<(), HandlerError> {
        let transfer = |member: &mut Member| {
            let bound = member.binding_session == *from;
            if bound {
                member.binding_session = to.clone();
            }
            bound
        };
        let bound = vec![Event::new(CREW_BOUND, key)];
        let (member, moved) = self.commit_crew_update(key, transfer, bound).await?;
        if !moved {
            return Err(format!(
                "{}'s session is no longer {}; nothing was moved",
                member.name,
                session_id::short(from.as_str())
            )
            .into());
        }
        self.invalidate_garden_seed_parties("crew handoff").await;
        self.announce_committed().await;
        self.logf(&format!(
            "crew: {key}'s binding moved from session {from} to {to}"
        ));
        Ok(())
    }

    /// What starts the successor as the session before it was started, on the harness that the member has now.
    async fn crew_successor_spawn(
        &self,
        member: &Member,
        session: &Session,
        successor: SessionID,
        directory: String,
        start: Admission,
    ) -> (SpawnSessionMessage, SpawnPolicy) {
        let (cols, rows) = self.crew_session_geometry(session.id.as_str()).await;
        let (message, mut policy) = match self.store.launch_intent(session.id.as_str()).await {
            Some(intent) => stored_intent_spawn(session, intent, start, cols, rows),
            None => {
                self.logf(&format!(
                    "crew: no launch intent for {}'s closing day; the successor launches with defaults",
                    member.name
                ));
                let message = SpawnSessionMessage {
                    cwd: directory,
                    agent: session.agent.clone(),
                    profile_id: session.profile_id.clone(),
                    cols,
                    rows,
                    ..SpawnSessionMessage::default()
                };
                (message, SpawnPolicy::default())
            }
        };
        let (agent, kind) = (member.harness(), member.session_kind());
        let another = !equal_fold(&message.agent, &agent) || session.kind != *kind;
        let cwd = match message.cwd.trim().is_empty() {
            true => member.home_dir(&self.data_root_text()),
            false => message.cwd,
        };
        let message = SpawnSessionMessage {
            id: successor,
            cwd,
            priority: session.priority,
            label: Some(member.name.clone()),
            initial_prompt: Some(render_text("crew", "successor", &[])),
            kind: Some(kind.clone()),
            model: self
                .crew_start_model(member, &agent, kind)
                .named()
                .map(String::from),
            effort: self.crew_start_effort(member, &agent, kind),
            executable: message.executable.filter(|_| !another),
            agent,
            resume_session_id: None,
            placement: None,
            ..message
        };
        let launch = &policy.unattended_launch;
        let same = |planned: &str, asked: &Option<String>| {
            planned.trim() == asked.as_deref().unwrap_or_default().trim()
        };
        let as_planned = same(&launch.model, &message.model)
            && same(&launch.effort, &message.effort)
            && same(&launch.executable, &message.executable);
        if another || !as_planned {
            policy.unattended_launch = UnattendedLaunchSpec::default();
        }
        policy.launch_placement = Some(match self.placement_beside(session.id.as_str()).await {
            Some(beside) => LaunchPlacement {
                desktop_id: beside.desktop_id,
                anchor_pane_id: beside.pane_id,
                ..LaunchPlacement::vertical()
            },
            None => LaunchPlacement {
                kind: "crew".into(),
                item_id: member.id.clone(),
                ..LaunchPlacement::default()
            },
        });
        (message, policy)
    }

    async fn crew_session_geometry(&self, session: &str) -> (i64, i64) {
        let terminal = self.primary_terminal(session).await;
        let ctx = CancelCtx::background();
        let info = self.backend.session_info(&ctx, terminal.as_str()).await;
        let (cols, rows) = info.map_or((0, 0), |info| (info.cols, info.rows));
        let given = |size: u16, default| match size {
            0 => default,
            size => size.into(),
        };
        (given(cols, LAUNCH_COLS), given(rows, LAUNCH_ROWS))
    }
}
