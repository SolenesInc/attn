use std::sync::Arc;
use std::time::SystemTime;

use attn_asks::automation::zone::Zone;
use attn_asks::session_window::{session_list_window, wanted};
use attn_foundation::command::{
    CODE_AMBIGUOUS_SESSION, CODE_NO_ROUTING, CODE_NO_SESSION, CODE_SESSION_NOT_FOUND,
    CODE_UNKNOWN_ACTION, Caller, CommandError, HandlerError, Refusal, RefusalCode, SessionBellArgs,
    SessionListArgs, SessionMemoryArgs, SessionPriorityArgs, SessionRenameArgs, SessionReopenArgs,
    SessionRoutingArgs, SessionShowArgs, SessionSnoozeArgs, SessionUnsnoozeArgs, Then, refuse,
    usage,
};
use attn_protocol::{
    ProfileID, ProfileRef, SessionID, SessionLedgerEntry, SessionListMessage, SessionListResult,
    SessionReopenAction, SessionShowResult, SessionSnoozeOutcome, SessionSnoozeResult, session_id,
};
use attn_rt::CancelCtx;
use attn_rt::golang::{quote, rfc3339, rfc3339_nano};
use attn_store::{PhonePushBell, effective_phone_push_bell, valid_phone_push_level};

use crate::prelude::*;
use crate::session_ledger::{LedgerProfile, LedgerRefusal};
use attnd_base::conversations::commands_session::session_snooze_instant;
use attnd_base::sessions::session_profile::LaunchPlacement;
use attnd_base::sessions::session_resolve::{NotOneSession, SessionMatch, several_named};
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;

const REOPEN_ACTIONS: [&str; 3] = [
    "reopen",
    "recreate_worktree_and_reopen",
    "fetch_recreate_and_reopen",
];

pub fn register(f: &mut Features) {
    f.catalog_legacy("session bell", Daemon::run_session_bell);
    f.catalog_legacy("session list", Daemon::run_session_list);
    f.catalog_legacy("session priority", Daemon::run_session_priority);
    f.catalog("session memory", Daemon::run_session_memory);
    f.catalog_legacy("session rename", Daemon::run_session_rename);
    f.catalog_legacy("session reopen", Daemon::run_session_reopen);
    f.catalog_legacy("session routing", Daemon::run_session_routing);
    f.catalog_legacy("session show", Daemon::run_session_show);
    f.catalog_legacy("session snooze", Daemon::run_session_snooze);
    f.catalog_legacy("session unsnooze", Daemon::run_session_unsnooze);
}

pub(super) fn session_refusal(
    named: &str,
    err: NotOneSession,
    not_found: impl Into<HandlerError>,
) -> HandlerError {
    let several = match err {
        NotOneSession::NotFound => return not_found.into(),
        NotOneSession::Failed(err) => return err.into(),
        NotOneSession::SeveralNamed(sessions) => several_named(named, &sessions),
        NotOneSession::Ambiguous => format!(
            "{} matches more than one session; give more of the full id",
            quote(named.trim())
        ),
    };
    refuse(CODE_AMBIGUOUS_SESSION, several).into()
}

fn session_target(caller: &Caller, target: &str) -> Result<String, HandlerError> {
    match (target.trim(), caller.session.as_str()) {
        ("", "") => Err(refuse(
            CODE_NO_SESSION,
            "no session: pass {target} or run inside an attn session",
        )
        .into()),
        ("", own) => Ok(own.into()),
        (target, _) => Ok(target.into()),
    }
}

#[methods]
impl Daemon {
    pub(super) async fn ledger_entry_in_scope(
        &self,
        caller: &Caller,
        id: &str,
        found: Result<SessionMatch, NotOneSession>,
        not_found: impl Into<HandlerError>,
    ) -> Result<SessionLedgerEntry, HandlerError> {
        let found = match found {
            Ok(found) => found,
            Err(err) => return Err(session_refusal(id, err, not_found)),
        };
        let store = self.store.for_profile(&found.profile);
        let entry = store.session_ledger_entry(&found.id).await;
        entry
            .filter(|entry| caller.sees(entry.profile_id.as_str()))
            .ok_or_else(|| not_found.into())
    }

    async fn live_session_in_scope(
        &self,
        caller: &Caller,
        id: &str,
    ) -> Result<String, HandlerError> {
        let unknown = || format!("unknown live session {id}");
        match self.resolve_live_target_session(id, &caller.profile).await {
            Ok(found) if caller.sees(&found.profile) => Ok(found.id),
            Ok(_) => Err(unknown().into()),
            Err(err) => Err(session_refusal(id, err, unknown())),
        }
    }

    async fn run_session_list(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        args: SessionListArgs,
    ) -> Result<Then, HandlerError> {
        if args.tree {
            let given = [
                ("closed", args.closed),
                ("all", args.all),
                ("limit", args.limit.is_some()),
                ("before", !args.before.is_empty()),
                ("repository", !args.repository.is_empty()),
                ("last", !args.last.is_empty()),
                ("since", !args.since.is_empty()),
                ("until", !args.until.is_empty()),
                ("reopen", args.reopen),
            ];
            if let Some((name, _)) = given.iter().find(|(_, on)| *on) {
                return Err(usage(format!("{{tree}} supports only {{profile}}; omit {{{name}}} to see complete live delegation chains")).into());
            }
            let tree = self
                .session_tree(&caller, &ProfileRef::new(args.profile))
                .await;
            return Then::answer(&tree?);
        }
        if args.closed && args.all {
            return Err(usage("{closed} and {all} ask for different lists; pass one").into());
        }
        if let Some(limit) = args.limit.filter(|limit| *limit < 0) {
            return Err(usage(format!("{{limit}} {limit} is not a number of rows")).into());
        }
        let asked = ProfileRef::new(&args.profile);
        let profile = match self
            .resolve_ledger_profile(&caller.profile, &asked, false)
            .await
            .map_err(LedgerRefusal::into_handler_error)?
        {
            LedgerProfile::Only(id) => id,
            LedgerProfile::Empty => return Then::answer(&SessionListResult::default()),
            LedgerProfile::All => unreachable!("default_all is false"),
        };
        let mut before = args.before.trim().to_string();
        if !before.is_empty() {
            match self.resolve_session(&before, profile.as_str()).await {
                Ok(found) => before = found.id,
                Err(NotOneSession::NotFound) => {}
                Err(err) => return Err(session_refusal(&before, err, "")),
            }
        }
        let (since, until) = session_list_window(&args, &Zone::local(), self.clock.wall())?;
        let message = SessionListMessage {
            closed: args.closed.then_some(true),
            all: args.all.then_some(true),
            limit: args.limit.filter(|limit| *limit > 0),
            before: wanted(&before),
            profile_id: wanted(profile.as_str()).map(ProfileRef::new),
            repository: wanted(&args.repository),
            reopen: args.reopen.then_some(true),
            since,
            until,
            ..SessionListMessage::new()
        };
        match self.session_ledger_page(message, false).await {
            Ok(page) => Then::answer(&page),
            Err(err) => Err(err.into_handler_error()),
        }
    }

    async fn run_session_show(
        self: Arc<Self>,
        ctx: CancelCtx,
        caller: Caller,
        args: SessionShowArgs,
    ) -> Result<Then, HandlerError> {
        let id = args.id.trim();
        let not_found = refuse(
            CODE_SESSION_NOT_FOUND,
            format!("no session {} in the ledger", quote(id)),
        );
        let found = self.resolve_target_session(id, &caller.profile).await;
        let entry = self.ledger_entry_in_scope(&caller, id, found, not_found);
        let mut entry = entry.await?;
        self.decorate_shown_entry(&mut entry).await;
        let reopen = self.shown_reopen(&ctx, &entry).await;
        Then::answer(&SessionShowResult { entry, reopen })
    }

    async fn run_session_reopen(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        args: SessionReopenArgs,
    ) -> Result<Then, HandlerError> {
        let action = match args.action.trim() {
            "" => SessionReopenAction::Reopen,
            raw => SessionReopenAction::parse_known(raw).ok_or_else(|| {
                let unknown = format!(
                    "{} is not a reopen action; the actions are {}",
                    quote(raw),
                    REOPEN_ACTIONS.join(", ")
                );
                refuse(CODE_UNKNOWN_ACTION, unknown)
            })?,
        };
        let id = args.id.trim();
        let not_found = refuse(
            CODE_SESSION_NOT_FOUND,
            format!("no session {} in the ledger", quote(id)),
        );
        let found = self.resolve_session(id, &caller.profile).await;
        let entry = self.ledger_entry_in_scope(&caller, id, found, not_found);
        let id = entry.await?.id;
        let of_caller = self.is_worker_of(id.as_str(), &caller.session).await;
        let place = of_caller.then(LaunchPlacement::nowhere);
        Then::answer(&self.reopen_session(id.as_str(), &action, place).await?)
    }

    async fn run_session_priority(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        args: SessionPriorityArgs,
    ) -> Result<Then, HandlerError> {
        let priority = args.priority.as_str();
        if priority != "on" && priority != "off" {
            let not = quote(priority);
            return Err(usage(format!("priority is on or off, not {not}")).into());
        }
        let id = session_target(&caller, &args.target)?;
        let id = self.live_session_in_scope(&caller, &id).await?;
        self.set_session_priority(&id, priority == "on").await?;
        Then::answer(&format!("{} priority {priority}", session_id::short(&id)))
    }

    async fn run_session_rename(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        args: SessionRenameArgs,
    ) -> Result<Then, HandlerError> {
        let id = session_target(&caller, &args.target)?;
        let id = self.live_session_in_scope(&caller, &id).await?;
        let name = args.name.trim();
        self.rename_session(&id, name, &caller.session).await?;
        let (id, name) = (session_id::short(&id), quote(name));
        Then::answer(&format!("{id} renamed to {name}"))
    }

    async fn run_session_routing(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        args: SessionRoutingArgs,
    ) -> Result<Then, HandlerError> {
        let routing = args.routing.trim();
        if args.clear != routing.is_empty() {
            return Err(refuse(
                CODE_NO_ROUTING,
                "pass a routing, or {clear} to remove the session's routing",
            )
            .into());
        }
        let id = self.live_session_in_scope(&caller, &args.target).await?;
        let stored = self.set_session_routing(&id, routing).await?;
        let id = session_id::short(&id);
        Then::answer(&match stored.as_str() {
            "" => format!("{id} routing cleared; the chain above or delegation.routing decides"),
            stored => format!("{id} delegates to {stored}"),
        })
    }

    async fn run_session_memory(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        args: SessionMemoryArgs,
    ) -> Result<Then, CommandError> {
        let limit = args.limit.trim();
        if args.clear != limit.is_empty() {
            let why = "pass either a limit, or {clear} to return the agent to the normal limit";
            return Err(CommandError::refuse(RefusalCode::BadMemoryLimit, why));
        }
        let id = self.live_session_in_scope(&caller, &args.target).await;
        let id = id.map_err(|err| match err.downcast::<Refusal>() {
            Ok(refusal) => CommandError::from(*refusal),
            Err(unknown) => CommandError::refuse(RefusalCode::SessionNotFound, unknown.to_string()),
        })?;
        let holds = self.set_session_memory_limit(&id, limit).await?;
        Then::answer(&format!("{} {holds}", session_id::short(&id)))
    }

    async fn run_session_bell(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        args: SessionBellArgs,
    ) -> Result<Then, HandlerError> {
        let (level, raw_until) = (args.level.trim(), args.until.trim());
        if args.clear && !(level.is_empty() && raw_until.is_empty()) {
            return Err(usage("{clear} does not take a level or {until}").into());
        }
        if level.is_empty() && !raw_until.is_empty() {
            return Err(usage("{until} requires a level (all, attention or none)").into());
        }
        let id = self.live_session_in_scope(&caller, &args.target).await?;
        let scope = match caller.profile.as_str() {
            "" => self.store.session_profile_id(&id).await.unwrap_or_default(),
            own => ProfileID::new(own),
        };
        let store = self.store.for_profile(scope.as_str());
        let Some(session) = store.session(&id).await else {
            return Err(format!("unknown live session {id}").into());
        };
        let (profile, short) = (&session.profile_id, session_id::short(&id));
        if args.clear {
            self.clear_session_push_bell(profile.as_str(), "", &id)
                .await?;
            return Then::answer(&format!("{short} bell cleared"));
        }
        if level.is_empty() {
            let bells = store.live_session_phone_push_bells(&id, self.clock.now());
            let bell = effective_phone_push_bell(&bells.await?, "");
            return Then::answer(&match bell {
                None => format!("{short} bell default"),
                Some(bell) => shown_bell(&short, &bell.level, bell.until),
            });
        }
        if !valid_phone_push_level(level) {
            let not = quote(level);
            return Err(usage(format!("bell level is all, attention or none, not {not}")).into());
        }
        let until = match raw_until {
            "" => None,
            raw => Some(session_snooze_instant(raw, self.clock.now())?),
        };
        let bell = PhonePushBell {
            profile_id: profile.to_string(),
            device_id: String::new(),
            session_id: id.to_string(),
            level: level.into(),
            until,
        };
        self.set_session_push_bell(profile.as_str(), bell).await?;
        Then::answer(&shown_bell(&short, level, until))
    }

    async fn run_session_snooze(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        args: SessionSnoozeArgs,
    ) -> Result<Then, HandlerError> {
        if args.until.trim().is_empty() {
            return Err(usage("{until} is required").into());
        }
        let until = session_snooze_instant(&args.until, self.clock.now())?;
        Then::answer(&self.snooze_each(&caller, args.ids, Some(until)).await)
    }

    async fn run_session_unsnooze(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        args: SessionUnsnoozeArgs,
    ) -> Result<Then, HandlerError> {
        Then::answer(&self.snooze_each(&caller, args.ids, None).await)
    }

    async fn snooze_each(
        self: &Arc<Self>,
        caller: &Caller,
        ids: Vec<String>,
        until: Option<SystemTime>,
    ) -> SessionSnoozeResult {
        let until = until.map(rfc3339_nano);
        let mut outcomes = Vec::with_capacity(ids.len());
        for raw in ids {
            let mut outcome = SessionSnoozeOutcome {
                session_id: SessionID::new(raw.trim()),
                ..SessionSnoozeOutcome::default()
            };
            match self
                .snooze_one(caller, &mut outcome.session_id, until.as_deref())
                .await
            {
                Ok(()) => outcome.until.clone_from(&until),
                Err(err) => outcome.error = Some(err.to_string()),
            }
            outcomes.push(outcome);
        }
        SessionSnoozeResult { outcomes }
    }

    /// Snoozes the session until then, or wakes it. The id becomes that of the session it names.
    async fn snooze_one(
        self: &Arc<Self>,
        caller: &Caller,
        id: &mut SessionID,
        until: Option<&str>,
    ) -> Result<(), HandlerError> {
        *id = SessionID::new(self.live_session_in_scope(caller, id.as_str()).await?);
        let action = until.map_or("unsnooze", |_| "snooze");
        self.authorize_snooze(&caller.session, id.as_str(), action)
            .await?;
        match until {
            Some(until) => self.snooze_turn(id.as_str(), until).await,
            None => self.wake_turn(id.as_str()).await,
        }
    }
}

fn shown_bell(session: &str, level: &str, until: Option<SystemTime>) -> String {
    match until {
        Some(until) => format!("{session} bell {level} until {}", rfc3339(until)),
        None => format!("{session} bell {level}"),
    }
}
