use std::fmt;
use std::sync::Arc;

use attn_foundation::command::{
    AgentCloseArgs, CODE_AMBIGUOUS_SESSION, CODE_CROSS_PROFILE, CODE_HOME_UNREACHABLE,
    CODE_NO_SENDER, CODE_SESSION_NOT_FOUND, Caller, HandlerError, Then, refuse, usage,
};
use attn_foundation::protocol::{RefusedError, mentioned_text};
use attn_foundation::who::Party;
use attn_garden::garden::{Ask, MAX_REASON_CHARS, Verb, validate_id};
use attn_harness::Error;
use attn_protocol::go_values::{NOTE_KIND_NOTE, REFUSAL_WRONG_STATE, STATUS_GROWING};
use attn_protocol::{
    AgentCloseResult, AgentCloseRule, CompactingCloseBeginMessage, Session, session_id,
};
use attn_rt::docstore::DocError;
use attn_rt::golang::quote;
use attn_rt::{CancelCtx, pausepoint};
use attn_store::SessionClose;
use serde_json::json;

use crate::prelude::*;
use attnd_base::conversations::agent_close::{CloseRefusal, Closing};
use attnd_base::daemon::route::Nothing;
use attnd_base::desktops_files::tile_subjects::session_display_name;
use attnd_base::garden::notes::NewNote;
use attnd_base::garden::transitions::MoveAsked;
use attnd_base::garden::wait_moves::CloseSelf;
use attnd_base::machines::forward::CODE_HOME_LOST;
use attnd_base::pausepoints::ENDED_AGENT_STAYS_OPEN;
use attnd_base::sessions::session_resolve::{NotOneSession, several_named};
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;

pub fn register(f: &mut Features) {
    f.catalog_legacy("agent close", Daemon::run_agent_close);
}

const CLOSE_FAILED: &str = "close_failed";
const AGENT_ENDED: &str = "the agent that started this session finished with it";

/// Which session a close names.
enum CloseTarget {
    Session(String),
    Seed(String),
}

struct CloseAsked {
    source: String,
    target: CloseTarget,
    reason: String,
    compact: bool,
}

fn refused(code: &'static str, message: impl fmt::Display) -> CloseRefusal {
    CloseRefusal {
        code,
        message: message.to_string(),
    }
}

#[methods]
impl Daemon {
    async fn run_agent_close(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        args: AgentCloseArgs,
    ) -> Result<Then, HandlerError> {
        let mut target = args.target.trim();
        let wrong = match () {
            _ if args.self_ && !target.is_empty() => {
                usage("{self} closes the caller and cannot take a target")
            }
            _ if args.compact && !args.self_ => {
                usage("{compact} compacts your own conversation, so it only goes with {self}")
            }
            _ if !args.self_ && target.is_empty() => {
                usage("name the session or seed to close, or pass {self}")
            }
            _ if args.reason.trim().is_empty() => refuse(
                "close_reason_required",
                r#"a close needs a reason: {reason} "why this session is done". The session row stays in the ledger and the reason is what the next reader gets"#,
            ),
            _ if caller.session.is_empty() => refuse(
                CODE_NO_SENDER,
                "no caller: this shell is not an attn session, so pass --source-session <id> (`{attn agent list}` names the sessions)",
            ),
            _ => {
                if args.self_ {
                    target = &caller.session;
                }
                let asked = CloseAsked {
                    source: caller.session.to_string(),
                    target: match validate_id(target) {
                        Ok(()) => CloseTarget::Seed(target.into()),
                        Err(_) => CloseTarget::Session(target.into()),
                    },
                    reason: args.reason,
                    compact: args.compact,
                };
                match self.close_as_asked(asked).await {
                    Ok((result, after)) => {
                        return Ok(Then {
                            after,
                            ..Then::answer::<HandlerError>(&result)?
                        });
                    }
                    Err(refused) => refuse(refused.code, refused.message),
                }
            }
        };
        Err(wrong.into())
    }

    /// Closes the session that asks for it. The future ends its terminals, once the caller has its answer.
    pub async fn begin_agent_close(self: &Arc<Self>, close: CloseSelf) -> Closing {
        self.close_as_asked(CloseAsked {
            source: close.session.clone(),
            target: CloseTarget::Session(close.session),
            reason: close.reason,
            compact: close.compact,
        })
        .await
    }

    /// Closes the session of an agent that its harness started and ended, for the one that started it. When that one is
    /// closed already, the agent closes itself.
    pub async fn close_ended_agent(self: &Arc<Self>, session: &str) -> Result<(), Error> {
        let doing = "close the session of an agent that its harness ended";
        let above = self.store.session_started_by(session).await;
        let open = self.store.across_profiles(doing).session(above.as_str());
        let source = match open.await {
            Some(above) => above.id.into_inner(),
            None => session.to_string(),
        };
        if self.copied_session(session).await {
            let caller = Caller {
                session: source.clone(),
                ..Caller::default()
            };
            let args = match source == session {
                true => json!({"self": true, "reason": AGENT_ENDED}),
                false => json!({"target": session, "reason": AGENT_ENDED}),
            };
            let ctx = self.life.ctx();
            let (command, args) = ("agent close", args.to_string());
            let closed = self.forward_command(ctx, &caller, command, &args).await;
            return match closed {
                Ok(_) => Ok(()),
                Err(refusal) => {
                    self.stays_open(session, &refusal.code, refusal.message)
                        .await
                }
            };
        }
        let asked = CloseAsked {
            source,
            target: CloseTarget::Session(session.into()),
            reason: AGENT_ENDED.into(),
            compact: false,
        };
        let closing = self.close_as_asked(asked).await;
        match closing {
            Ok((_, Some(finish))) => {
                self.life.go("closeEndedAgent", finish);
                Ok(())
            }
            Ok((_, None)) => Ok(()),
            Err(refused) => {
                self.stays_open(session, refused.code, refused.message)
                    .await
            }
        }
    }

    /// A close that failed can succeed later. One that attn refuses, such as for an open ask, is for the user to decide.
    async fn stays_open(&self, session: &str, code: &str, why: String) -> Result<(), Error> {
        if [CLOSE_FAILED, CODE_HOME_UNREACHABLE, CODE_HOME_LOST].contains(&code) {
            return Err(why.into());
        }
        self.logf(&format!(
            "session {session} stays open after its harness ended its agent: {why}"
        ));
        pausepoint::at(ENDED_AGENT_STAYS_OPEN).await;
        Ok(())
    }

    async fn close_as_asked(self: &Arc<Self>, asked: CloseAsked) -> Closing {
        let source = asked.source.trim();
        let Some(caller) = self
            .store
            .across_profiles("look up caller session by id")
            .session(source)
            .await
        else {
            return Err(refused(
                CODE_SESSION_NOT_FOUND,
                format!(
                    "the caller {} is not a session on this daemon; a close is attributed to the session that asked for it",
                    quote(source)
                ),
            ));
        };
        let reason = close_reason(&asked.reason)?;
        let target = self.agent_close_target(&asked.target, &caller).await?;
        let rule = self.close_rule(&caller, &target).await?;
        let itself = rule == AgentCloseRule::Itself;
        if asked.compact {
            if !itself {
                return Err(refused(
                    "compact_requires_self",
                    "--compact compacts the conversation of the session that closes itself, so it only goes with --self",
                ));
            }
            let can = self
                .conversation(target.id.as_str())
                .await
                .can_compact()
                .await;
            can.map_err(|why| refused("compact_unavailable", why))?;
        }
        if itself {
            self.refuse_closing_itself(&target).await?;
        }
        let may = self.session_close_error(target.id.as_str()).await;
        may.map_err(|why| refused("session_close_protected", why))?;

        let mut result = AgentCloseResult {
            label: session_display_name(&target),
            reason: reason.into(),
            rule: rule.clone(),
            target_session_id: target.id.clone(),
            ..AgentCloseResult::default()
        };
        if asked.compact {
            self.close_once_compacted(&target, reason).await?;
            result.pending_compact = Some(true);
            return Ok((result, None));
        }

        self.logf(&format!(
            "agent close: session {} closes {} as {rule}: {reason}",
            caller.id, target.id
        ));
        let closed = SessionClose {
            by: Some(Party::session(caller.id.as_str()).actor()),
            reason: reason.into(),
            ..SessionClose::default()
        };
        let teardown = self
            .begin_session_close(target.id.as_str(), closed, None)
            .await;
        let teardown = teardown.map_err(|err| {
            let id = session_id::short(target.id.as_str());
            refused(
                CLOSE_FAILED,
                format!("session {id} is still running: {err}"),
            )
        })?;
        result.seed_ids = self
            .note_close_on_tended_seeds(&target, &caller, &rule, reason)
            .await;
        let d = self.clone();
        let finish = async move { drop(d.finish_session_close(teardown).await) };
        Ok((result, Some(Box::pin(finish))))
    }

    /// Under which rule the caller may close the target.
    async fn close_rule(
        &self,
        caller: &Session,
        target: &Session,
    ) -> Result<AgentCloseRule, CloseRefusal> {
        if caller.id == target.id {
            return Ok(AgentCloseRule::Itself);
        }
        let dispatch = self.garden_dispatch(target.id.as_str()).await;
        let crown = dispatch.map(|dispatch| dispatch.crown).unwrap_or_default();
        if !crown.trim().is_empty() {
            self.require_seed_in_profile(&crown, caller.profile_id.as_str(), false)
                .await
                .map_err(|err| refused(CODE_CROSS_PROFILE, err))?;
        }
        self.require_act_on_session(caller.id.as_str(), target, "close")
            .await
            .map_err(|err| refused("close_not_authorized", err))?;
        let chief = self.chief_of_profile(target.profile_id.as_str()).await;
        Ok(match chief.is_some_and(|chief| chief == caller.id) {
            true => AgentCloseRule::ChiefOfStaff,
            false => AgentCloseRule::Dispatcher,
        })
    }

    async fn refuse_closing_itself(&self, session: &Session) -> Result<(), CloseRefusal> {
        self.refuse_unread_wakes(session, None)
            .await
            .map_err(|err| refused("wake_mail_unread", err))?;
        self.refuse_stranding_self_close(session.id.as_str())
            .await
            .map_err(|err| refused("asks_stranded", err))?;
        self.refuse_growing_seeds_self_close(session, "")
            .await
            .map_err(|err| refused("growing_seeds_held", mentioned_text(&*err)))
    }

    async fn close_once_compacted(
        self: &Arc<Self>,
        target: &Session,
        reason: &str,
    ) -> Result<(), CloseRefusal> {
        let tender = self.party_of_session(target.id.as_str()).await;
        let waiting = self
            .store
            .for_profile(target.profile_id.as_str())
            .open_waits_tended_by(&tender)
            .await
            .map_err(|err| refused(CLOSE_FAILED, err))?;
        let begin = CompactingCloseBeginMessage {
            session_id: target.id.clone(),
            reason: reason.into(),
            waiting: Some(waiting).filter(|waiting| !waiting.is_empty()),
            ..CompactingCloseBeginMessage::default()
        };
        let begun = self
            .call::<_, Nothing>(&CancelCtx::background(), begin)
            .await;
        begun.map(|_| ()).map_err(|err| refused(CLOSE_FAILED, err))
    }

    async fn agent_close_target(
        &self,
        target: &CloseTarget,
        caller: &Session,
    ) -> Result<Session, CloseRefusal> {
        let original = match target {
            CloseTarget::Session(named) => named.trim(),
            CloseTarget::Seed(seed) => seed.as_str(),
        };
        let named = match target {
            CloseTarget::Session(named) => named.trim().to_owned(),
            CloseTarget::Seed(seed) => self.tender_to_close(seed, caller).await?,
        };
        if let Some(session) = self
            .store
            .across_profiles("look up exact target session id before authorization")
            .session(&named)
            .await
        {
            return Ok(session);
        }
        let found = match self
            .resolve_live_session(&named, caller.profile_id.as_str())
            .await
        {
            Err(NotOneSession::NotFound) => {
                self.live_session_named(&named, caller.profile_id.as_str())
                    .await
            }
            found => found,
        };
        let several = match found {
            Ok(found) => match self
                .store
                .for_profile(caller.profile_id.as_str())
                .session(&found.id)
                .await
            {
                Some(session) => return Ok(session),
                None => None,
            },
            Err(NotOneSession::SeveralNamed(sessions)) => Some(several_named(&named, &sessions)),
            Err(NotOneSession::Ambiguous) => Some(format!(
                "{} matches more than one session; give more of the full id (`attn agent list --json` carries full ids)",
                quote(&named)
            )),
            Err(NotOneSession::NotFound | NotOneSession::Failed(_)) => None,
        };
        Err(match several {
            Some(several) => refused(CODE_AMBIGUOUS_SESSION, several),
            None => refused(
                CODE_SESSION_NOT_FOUND,
                format!(
                    "no session matches {}; `{{attn agent list}}` names sessions; to close yourself, use `{{attn agent close --self -m \"reason\"}}`",
                    quote(original)
                ),
            ),
        })
    }

    /// The session of the agent that tends the seed.
    async fn tender_to_close(&self, seed: &str, caller: &Session) -> Result<String, CloseRefusal> {
        let elsewhere = |err| refused(CODE_CROSS_PROFILE, err);
        let (seed, _) = self.read_seed(seed).await.map_err(elsewhere)?;
        if seed.tender != Some(self.party_of_session(caller.id.as_str()).await) {
            self.require_seed_in_profile(&seed.id, caller.profile_id.as_str(), false)
                .await
                .map_err(elsewhere)?;
        }
        let id = &seed.id;
        let Some(tender) = &seed.tender else {
            return Err(refused(
                "seed_untended",
                format!(
                    "nobody is tending {id}, so there is nobody to reach; leave it on the log instead: attn seed note {id} -m \"…\""
                ),
            ));
        };
        if let Some(session) = tender.as_session() {
            return Ok(session.to_string());
        }
        if let Some(session) = self.live_session_of(tender).await {
            return Ok(session.to_string());
        }
        let name = self.party_name(tender).await;
        Err(refused(
            "seed_untended",
            format!(
                "{id} is tended by {name}, who is not in an attn session; message them by name: attn agent msg {name} \"…\""
            ),
        ))
    }

    /// Keeps a session from closing itself while it tends growing seeds that do not wait, but for the one that it is
    /// about to set a wait on.
    pub async fn refuse_growing_seeds_self_close(
        &self,
        session: &Session,
        starting_to_wait: &str,
    ) -> Result<(), HandlerError> {
        let all = match self.remembered_garden_seeds().await {
            Ok(all) => all,
            Err(DocError::Undeclared { .. }) => return Ok(()),
            Err(err) => {
                return Err(format!("reading the seeds {} tends: {err}", session.id).into());
            }
        };
        let tender = Some(Party::session(session.id.as_str()));
        let mut held = Vec::new();
        for seed in &all.seeds {
            if seed.profile_id != session.profile_id.as_str()
                || seed.status != STATUS_GROWING
                || seed.tender != tender
                || seed.id == starting_to_wait
            {
                continue;
            }
            let wait = self.open_wait_of(seed).await;
            let wait = wait.map_err(|err| format!("reading the wait of {}: {err}", seed.id))?;
            if wait.is_none() {
                held.push(format!("{} ({})", seed.id, seed.title));
            }
        }
        if held.is_empty() {
            return Ok(());
        }
        let (count, names) = (held.len(), held.join(", "));
        let refusal = if !starting_to_wait.is_empty() {
            format!(
                "{starting_to_wait} does not wait yet, because closing this session leaves {count} other growing seed(s) untended: {names}. Finish or park them first, or keep the session open while earlier seeds wait (`{{attn seed wait <id> --stay -m \"…\" --in <duration>}}`) before the last seed's wait closes it"
            )
        } else {
            let wait = match count {
                1 => "`{attn seed wait <id> -m \"…\" --in <duration>}`",
                _ => {
                    "`{attn seed wait <id> --stay -m \"…\" --in <duration>}` for earlier seeds and `{attn seed wait <id> -m \"…\" --in <duration>}` on the last"
                }
            };
            format!(
                "closing this session leaves {count} growing seed(s) untended: {names}. Finish or hand off each seed first with `{{attn seed harvest <id> -m \"…\"}}`, `{{attn seed park <id> -m \"…\"}}`, `{{attn seed wither <id> -m \"…\"}}`, or {wait}"
            )
        };
        Err(RefusedError::new(REFUSAL_WRONG_STATE, refusal).into())
    }

    /// Tells the seeds that the closed session tended, and parks the growing ones that another session left behind.
    pub(super) async fn note_close_on_tended_seeds(
        self: &Arc<Self>,
        target: &Session,
        caller: &Session,
        rule: &AgentCloseRule,
        reason: &str,
    ) -> Vec<String> {
        let mut noted = Vec::new();
        let all = match self.remembered_garden_seeds().await {
            Ok(all) => all,
            Err(DocError::Undeclared { .. }) => return noted,
            Err(err) => {
                self.logf(&format!(
                    "agent close: reading the seeds {} tended: {err}",
                    target.id
                ));
                return noted;
            }
        };
        let tender = Some(Party::session(target.id.as_str()));
        let parks = *rule != AgentCloseRule::Itself;
        for seed in &all.seeds {
            if seed.profile_id != target.profile_id.as_str() || seed.tender != tender {
                continue;
            }
            let id = &seed.id;
            let waiting = match self.open_wait_of(seed).await {
                Ok(wait) => wait.is_some(),
                Err(err) => {
                    self.logf(&format!("agent close: reading the wait of {id}: {err}"));
                    false
                }
            };
            let by = Some(self.party_of_session(caller.id.as_str()).await.actor());
            if parks && seed.status == STATUS_GROWING && !waiting {
                let asked = MoveAsked {
                    id,
                    verb: Verb::Park,
                    ask: Ask {
                        actor: by.clone(),
                        cause_session: caller.id.clone(),
                        ..Ask::default()
                    },
                    comment: &auto_park_note(target, caller, rule, reason),
                    expected: None,
                };
                match self.move_seed(asked).await {
                    Ok(_) => {
                        noted.push(id.clone());
                        continue;
                    }
                    Err(err) => self.logf(&format!(
                        "agent close: auto-parking {id} after closing {}: {err}",
                        target.id
                    )),
                }
            }
            let note = NewNote {
                body: &seed_note(target, caller, rule, reason, waiting),
                kind: NOTE_KIND_NOTE,
                document: None,
                attention_requested: false,
                cause: caller.id.clone(),
            };
            match self.append_seed_note(id, by, note).await {
                Ok(_) => noted.push(id.clone()),
                Err(err) => self.logf(&format!(
                    "agent close: noting the close of {} on {id}: {err}",
                    target.id
                )),
            }
        }
        noted
    }
}

fn close_reason(reason: &str) -> Result<&str, CloseRefusal> {
    let reason = reason.trim();
    let length = reason.chars().count() as i64;
    let why = match length {
        0 => {
            "a close needs a reason: the ledger keeps the row, and the reason is all the next reader gets"
                .into()
        }
        _ if length > MAX_REASON_CHARS => format!(
            "that reason is {length} characters and the limit is {MAX_REASON_CHARS}; say why it is done and put the detail on the seed"
        ),
        _ => return Ok(reason),
    };
    Err(refused("close_reason_required", why))
}

fn session_ref(session: &Session) -> String {
    let id = session_id::short(session.id.as_str());
    match session.label.trim() {
        "" => id.into_owned(),
        label => format!("{label} ({id})"),
    }
}

fn closer(caller: &Session, rule: &AgentCloseRule) -> String {
    let closer = session_ref(caller);
    match rule {
        AgentCloseRule::Itself => "itself".into(),
        AgentCloseRule::ChiefOfStaff => format!("the chief of staff, {closer}"),
        AgentCloseRule::Dispatcher => format!("its dispatcher, {closer}"),
        AgentCloseRule::Unrecognized(_) => closer,
    }
}

fn auto_park_note(
    target: &Session,
    caller: &Session,
    rule: &AgentCloseRule,
    reason: &str,
) -> String {
    format!(
        "Session {} was closed by {} while tending this seed. Reason: {reason}\n\nThe seed was parked automatically so whoever comes next can pick it up. `attn session show {}` reads the closed row back.",
        session_ref(target),
        closer(caller, rule),
        session_id::short(target.id.as_str())
    )
}

fn seed_note(
    target: &Session,
    caller: &Session,
    rule: &AgentCloseRule,
    reason: &str,
    waiting: bool,
) -> String {
    let next = match waiting {
        true => "and the seed has an open wait, so the end of that wait reopens that session",
        false => "so whoever comes next takes it or parks it",
    };
    format!(
        "Session {} was closed by {} while tending this seed. Reason: {reason}\n\nThe seed did not move. It still names that session as its tender, {next}. `attn session show {}` reads the closed row back.",
        session_ref(target),
        closer(caller, rule),
        session_id::short(target.id.as_str())
    )
}
