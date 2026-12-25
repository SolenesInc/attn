use std::sync::Arc;

use attn_foundation::command::{
    CODE_LETTER_AND_RETRY, Caller, HandlerError, HandoffArgs, Then, refuse,
};
use attn_foundation::protocol::RefusedError;
use attn_foundation::who::Actor;
use attn_garden::crew::{HANDOFFS_DIR_NAME, Member, file_handoff, validate_handoff_note};
use attn_protocol::go_values::REFUSAL_WRONG_STATE;
use attn_protocol::{CrewHandoffResult, SessionID};
use attn_rt::CancelCtx;
use attn_rt::files::{self, Fs};
use attn_rt::golang::filepath;
use attn_rt::golang::text::PathError;
use attn_store::SessionClose;

use super::crew_paths::{
    require_crew_files, validate_crew_handoffs_dir, validate_crew_letter_path,
};
use crate::daemon::{Daemon, Features};

const CLOSED: &str = "closed";
const SUCCESSOR: &str = "successor";

pub fn register(f: &mut Features) {
    f.catalog("handoff", Daemon::run_handoff);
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
            .crew_handoff(&caller.session, args.letter, args.retry)
            .await;
        Then::answer(&filed.map_err(|err| super::failed("crew handoff", err))?)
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
        let Some(member) = self.crew_member_for_session(session).await else {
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
        let filed = files::outside(move |fs| filed_letter(fs, &data_root, &of, &id)).await?;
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
            file_handoff(fs, &by.home_dir(&data_root), &by.id, &note, now, &id)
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
                    day.previous_chief = SessionID::new();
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
        if self.crew_switch_due(&member, session).await {
            match self.crew_switch_harness(&member, session).await {
                Ok(successor) => {
                    result.session_id = Some(successor);
                    result.outcome = Some(SUCCESSOR.into());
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
        let closed = SessionClose {
            by: Some(Actor::ATTN),
            reason: "crew member closed its session".into(),
            ..SessionClose::default()
        };
        let teardown = self.prepare_session_teardown(session).await;
        let teardown = teardown.map_err(|err| {
            let what = format!("prepare {}'s session to close", member.name);
            super::failed(&what, err)
        })?;
        let teardown = self.commit_session_close(teardown, closed, None).await?;
        self.terminate_session_async(teardown, libc::SIGTERM).await;
        self.logf(&format!(
            "crew: {} is between sessions — session {session} ended and no successor started",
            member.name
        ));
        result.outcome = Some(CLOSED.into());
        Ok(result)
    }
}
