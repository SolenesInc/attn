use std::sync::Arc;
use std::time::{Duration, SystemTime};

use attn_asks::automation::zone::{self, Zone};
use attn_foundation::command::{
    CODE_AMBIGUOUS_SESSION, CODE_BAD_UNTIL, CODE_NO_ROUTING, CODE_NO_SESSION, CODE_NOT_ALLOWED,
    CODE_SESSION_NOT_FOUND, CODE_UNKNOWN_ACTION, CODE_UNKNOWN_SESSION, Caller, HandlerError,
    SessionBellArgs, SessionListArgs, SessionPriorityArgs, SessionRenameArgs, SessionReopenArgs,
    SessionRoutingArgs, SessionShowArgs, SessionSnoozeArgs, SessionUnsnoozeArgs, Then, refuse,
    usage,
};
use attn_foundation::protocol::parse_duration;
use attn_protocol::{
    SessionLedgerEntry, SessionListMessage, SessionListResult, SessionShowResult,
    SessionSnoozeOutcome, SessionSnoozeResult, session_id,
};
use attn_rt::CancelCtx;
use attn_rt::golang::{parse_rfc3339, quote, rfc3339, rfc3339_in, rfc3339_nano};
use attn_store::{PhonePushBell, effective_phone_push_bell, valid_phone_push_level};

use super::session_ledger::{LedgerRefusal, written_offset};
use super::session_reopen::{FETCH_RECREATE_AND_REOPEN, RECREATE_WORKTREE_AND_REOPEN, REOPEN};
use crate::daemon::{Daemon, Features};
use crate::sessions::{NotOneSession, SessionMatch, several_named};

const SATURDAY: i64 = 6;
const MONDAY: i64 = 1;
const PRESETS: &str = "30d, 7d, today, yesterday";
const REOPEN_ACTIONS: [&str; 3] = [
    REOPEN,
    RECREATE_WORKTREE_AND_REOPEN,
    FETCH_RECREATE_AND_REOPEN,
];

pub fn register(f: &mut Features) {
    f.catalog("session bell", Daemon::run_session_bell);
    f.catalog("session list", Daemon::run_session_list);
    f.catalog("session priority", Daemon::run_session_priority);
    f.catalog("session rename", Daemon::run_session_rename);
    f.catalog("session reopen", Daemon::run_session_reopen);
    f.catalog("session routing", Daemon::run_session_routing);
    f.catalog("session show", Daemon::run_session_show);
    f.catalog("session snooze", Daemon::run_session_snooze);
    f.catalog("session unsnooze", Daemon::run_session_unsnooze);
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

fn wanted(text: &str) -> Option<String> {
    Some(text.trim())
        .filter(|text| !text.is_empty())
        .map(Into::into)
}

/// The window that the arguments name, in the words that the ledger reads.
fn session_list_window(
    args: &SessionListArgs,
    zone: &Zone,
    now: SystemTime,
) -> Result<(Option<String>, Option<String>), HandlerError> {
    let preset = args.last.trim();
    if preset.is_empty() {
        let since = session_list_instant("since", &args.since, zone)?;
        let until = session_list_instant("until", &args.until, zone)?;
        return Ok((since, until));
    }
    if wanted(&args.since).is_some() || wanted(&args.until).is_some() {
        return Err(
            usage("{last} already names a window; pass {since}/{until} instead, not both").into(),
        );
    }
    let back = match preset {
        "today" => 0,
        "yesterday" => 1,
        "7d" => 6,
        "30d" => 29,
        _ => {
            return Err(usage(format!(
                "{{last}} {} is not a preset; pass one of: {PRESETS}",
                quote(preset)
            ))
            .into());
        }
    };
    let start = |back| in_zone(zone, local_day_start(zone, now, back));
    let until = (preset == "yesterday").then(|| start(0));
    Ok((Some(start(back)), until))
}

fn in_zone(zone: &Zone, unix: i64) -> String {
    rfc3339_in(zone::at(unix), zone.offset(unix))
}

/// Midnight, or the moment that a day without one begins.
fn local_day_start(zone: &Zone, now: SystemTime, days_back: i64) -> i64 {
    let today = zone.civil(zone::unix(now));
    let day = i64::from(today.day) - days_back;
    let at = |hour| zone.date(today.year, today.month.into(), day, hour, 0);
    let (start, noon) = (at(0), at(12));
    if zone.civil(start).day == zone.civil(noon).day {
        return start;
    }
    zone.next_change(start).unwrap_or(start)
}

fn session_list_instant(
    name: &str,
    raw: &str,
    zone: &Zone,
) -> Result<Option<String>, HandlerError> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Ok(None);
    }
    if raw.len() == "2006-01-02".len()
        && let Some(shown) = parse_rfc3339(&format!("{raw}T00:00:00Z"))
    {
        let day = attn_rt::golang::civil_utc(shown);
        let midnight = zone.date(day.year, day.month.into(), day.day.into(), 0, 0);
        return Ok(Some(in_zone(zone, midnight)));
    }
    if let Some(at) = parse_rfc3339(raw) {
        return Ok(Some(rfc3339_in(at, written_offset(raw))));
    }
    Err(usage(format!(
        "{{{name}}} {} is neither a date like 2026-09-05 nor an RFC3339 instant",
        quote(raw)
    ))
    .into())
}

/// The instant that a person or an agent names for the end of a snooze or a bell.
pub fn session_snooze_instant(raw: &str, now: SystemTime) -> Result<SystemTime, HandlerError> {
    let zone = &Zone::local();
    let raw = raw.trim();
    let bad = |why: &str| -> HandlerError {
        refuse(CODE_BAD_UNTIL, format!("{{until}} {}{why}", quote(raw))).into()
    };
    if let Some(at) = parse_rfc3339(raw) {
        if at <= now {
            return Err(bad(" is in the past; choose a future instant"));
        }
        return Ok(at);
    }
    if let Ok(nanos) = parse_duration(raw) {
        return match u64::try_from(nanos) {
            Ok(nanos) if nanos > 0 => Ok(now + Duration::from_nanos(nanos)),
            _ => Err(bad(" must be a positive duration")),
        };
    }
    let shape = " must be an RFC3339 instant, a duration like 1h, or tomorrow, saturday or monday (optionally HH:MM)";
    let lower = raw.to_lowercase();
    let mut parts = lower.split_whitespace();
    let (Some(day), clock, None) = (parts.next(), parts.next(), parts.next()) else {
        return Err(bad(shape));
    };
    let (hour, minute) = match clock {
        None => (9, 0),
        Some(clock) => clock_time(clock).ok_or_else(|| bad(": use HH:MM for the local time"))?,
    };
    let today = zone.civil(zone::unix(now));
    let until_weekday = |weekday: i64| (weekday - zone::weekday(&today) + 7) % 7;
    let days = match day {
        "tomorrow" => 1,
        "saturday" => until_weekday(SATURDAY),
        "monday" => until_weekday(MONDAY),
        _ => return Err(bad(shape)),
    };
    let day = i64::from(today.day) + days;
    let on = |day| zone::at(zone.date(today.year, today.month.into(), day, hour, minute));
    let at = on(day);
    Ok(if at > now { at } else { on(day + 7) })
}

/// Go's time.Parse of 15:04, which takes an hour of one digit.
fn clock_time(text: &str) -> Option<(i64, i64)> {
    let (hour, minute) = text.split_once(':')?;
    let digits = |text: &str| text.bytes().all(|byte| byte.is_ascii_digit());
    if !(1..=2).contains(&hour.len()) || minute.len() != 2 || !digits(hour) || !digits(minute) {
        return None;
    }
    let (hour, minute) = (hour.parse().ok()?, minute.parse().ok()?);
    (hour < 24 && minute < 60).then_some((hour, minute))
}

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
            .filter(|entry| caller.sees(&entry.profile_id))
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
            let tree = self.session_tree(&caller, args.profile.trim()).await;
            return Then::answer(&tree?);
        }
        if args.closed && args.all {
            return Err(usage("{closed} and {all} ask for different lists; pass one").into());
        }
        if let Some(limit) = args.limit.filter(|limit| *limit < 0) {
            return Err(usage(format!("{{limit}} {limit} is not a number of rows")).into());
        }
        let asked = args.profile.trim();
        let profile = match caller.profile.as_str() {
            "" => self.resolve_ledger_profile(asked).await?,
            own if !asked.is_empty() && asked != own => {
                return Then::answer(&SessionListResult::default());
            }
            own => own.to_string(),
        };
        let mut before = args.before.trim().to_string();
        if !before.is_empty() {
            match self.resolve_session(&before, &profile).await {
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
            profile_id: wanted(&profile),
            repository: wanted(&args.repository),
            reopen: args.reopen.then_some(true),
            since,
            until,
            ..SessionListMessage::new()
        };
        match self.session_ledger_page(message, false).await {
            Ok(page) => Then::answer(&page),
            Err(LedgerRefusal::UnknownCursor(why)) => Err(refuse(CODE_UNKNOWN_SESSION, why).into()),
            Err(LedgerRefusal::Other(why)) => Err(why.into()),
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
        let action = args.action.trim();
        if !action.is_empty() && !REOPEN_ACTIONS.contains(&action) {
            let unknown = format!(
                "{} is not a reopen action; the actions are {}",
                quote(action),
                REOPEN_ACTIONS.join(", ")
            );
            return Err(refuse(CODE_UNKNOWN_ACTION, unknown).into());
        }
        let id = args.id.trim();
        let not_found = refuse(
            CODE_SESSION_NOT_FOUND,
            format!("no session {} in the ledger", quote(id)),
        );
        let found = self.resolve_session(id, &caller.profile).await;
        let entry = self.ledger_entry_in_scope(&caller, id, found, not_found);
        let id = entry.await?.id;
        Then::answer(&self.reopen_session(&id, action, None).await?)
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
        if caller.client.is_some()
            && (self.bot_of_session(&id).await.is_some()
                || self.routine_chat_of_session(&id).await.is_some())
        {
            let id = session_id::short(&id);
            let text = format!(
                "{id} is the chat of a bot or a routine, and external clients cannot rename those"
            );
            return Err(refuse(CODE_NOT_ALLOWED, text).into());
        }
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
            own => own.to_string(),
        };
        let store = self.store.for_profile(&scope);
        let Some(session) = store.session(&id).await else {
            return Err(format!("unknown live session {id}").into());
        };
        let (profile, short) = (&session.profile_id, session_id::short(&id));
        if args.clear {
            self.clear_session_push_bell(profile, "", &id).await?;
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
            profile_id: profile.clone(),
            device_id: String::new(),
            session_id: id.to_string(),
            level: level.into(),
            until,
        };
        self.set_session_push_bell(profile, bell).await?;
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
                session_id: raw.trim().into(),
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
        id: &mut String,
        until: Option<&str>,
    ) -> Result<(), HandlerError> {
        *id = self.live_session_in_scope(caller, id).await?;
        let action = until.map_or("unsnooze", |_| "snooze");
        self.authorize_snooze(&caller.session, id, action).await?;
        match until {
            Some(until) => self.snooze_turn(id, until).await,
            None => self.wake_turn(id).await,
        }
    }
}

fn shown_bell(session: &str, level: &str, until: Option<SystemTime>) -> String {
    match until {
        Some(until) => format!("{session} bell {level} until {}", rfc3339(until)),
        None => format!("{session} bell {level}"),
    }
}

#[cfg(test)]
mod tests {
    use attn_rt::files;
    use attn_rt::golang::Civil;

    use super::*;

    const ZONES: [&str; 9] = [
        "UTC",
        "America/New_York",
        "America/Sao_Paulo",
        "America/Havana",
        "Europe/Berlin",
        "Asia/Beirut",
        "Asia/Kolkata",
        "Australia/Lord_Howe",
        "Pacific/Chatham",
    ];
    const HOUR: i64 = 3_600;

    fn date(civil: &Civil) -> (i64, u32, u32) {
        (civil.year, civil.month, civil.day)
    }

    fn starts_day(zone: &Zone, stamp: &str, now: i64, back: i64) {
        let at = zone::unix(parse_rfc3339(stamp).expect("an RFC3339 bound"));
        let today = zone.civil(now);
        let day = |back| {
            let day = i64::from(today.day) - back;
            date(&zone.civil(zone.date(today.year, today.month.into(), day, 12, 0)))
        };
        let shown = (date(&zone.civil(at)), date(&zone.civil(at - 1)));
        let name = &zone.name;
        assert_eq!(
            shown,
            (day(back), day(back + 1)),
            "{stamp} at {now} in {name}"
        );
    }

    #[expect(clippy::disallowed_methods, reason = "a test has a thread of its own")]
    #[test]
    fn session_list_presets_start_on_local_calendar_days() {
        let from = zone::unix(parse_rfc3339("2000-01-01T00:00:00Z").unwrap());
        let to = zone::unix(parse_rfc3339("2040-01-01T00:00:00Z").unwrap());
        for name in ZONES {
            let zone = files::here(|fs| Zone::load(fs, name)).unwrap();
            let changes = std::iter::successors(Some(from), |at| zone.next_change(*at));
            for change in changes.take_while(|at| *at < to) {
                for hours in 0..8 * 24 {
                    let now = change + hours * HOUR;
                    for (preset, back) in [("today", 0), ("yesterday", 1), ("7d", 6), ("30d", 29)] {
                        let args = SessionListArgs {
                            last: preset.into(),
                            ..SessionListArgs::default()
                        };
                        let window = session_list_window(&args, &zone, zone::at(now));
                        let (since, until) = window.unwrap();
                        starts_day(&zone, &since.unwrap(), now, back);
                        assert_eq!(until.is_some(), preset == "yesterday");
                        if let Some(until) = until {
                            starts_day(&zone, &until, now, 0);
                        }
                    }
                }
            }
        }
    }
}
