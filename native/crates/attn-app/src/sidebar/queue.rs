use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

use attn_client::Facts;
use attn_protocol::Session;

use super::model::{AgentState, desktop_title, ordered_desktops};
use crate::setting;

pub const QUEUE_MODE: &str = "queue_mode_enabled";
pub const QUEUE_CREW: &str = "queue_crew_enabled";
pub const QUEUE_SHOW_HIDDEN: &str = "queue_show_hidden_sessions";

/// One agent in the queue, and the desktop it sits on (none for a hidden session).
#[derive(Clone, Debug)]
pub struct QueueRow<'a> {
    pub session: &'a Session,
    pub desktop: Option<&'a str>,
    pub desktop_title: String,
    /// Its machine is unreachable: the row stays, but no count, step or action takes it.
    pub offline: bool,
}

/// One queue's standing order: the queue's or the automations queue's. Every member of the
/// queue lands in one band; shells land in none.
#[derive(Clone, Debug, Default)]
pub struct Bands<'a> {
    pub chief: Option<QueueRow<'a>>,
    pub turns: Vec<QueueRow<'a>>,
    pub settled: Vec<QueueRow<'a>>,
    pub crew: Vec<QueueRow<'a>>,
    pub snoozed: Vec<QueueRow<'a>>,
}

/// An RFC 3339 instant as milliseconds since 1970, or None when it does not parse.
pub fn epoch_ms(instant: &str) -> Option<i64> {
    let (date, rest) = instant.split_once('T')?;
    let mut d = date.splitn(3, '-').map(|p| p.parse::<i64>().ok());
    let (y, m, day) = (d.next()??, d.next()??, d.next()??);
    let zone_at = rest.find(['Z', 'z', '+', '-']).unwrap_or(rest.len());
    let (time, zone) = rest.split_at(zone_at);
    let mut t = time.splitn(3, ':');
    let h: i64 = t.next()?.parse().ok()?;
    let min: i64 = t.next()?.parse().ok()?;
    let sec: f64 = t.next().unwrap_or("0").parse().ok()?;
    let offset_min = match zone.chars().next() {
        None | Some('Z' | 'z') => 0,
        Some(sign) => {
            let (zh, zm) = zone[1..].split_once(':').unwrap_or((&zone[1..], "0"));
            let minutes = zh.parse::<i64>().ok()? * 60 + zm.parse::<i64>().ok()?;
            if sign == '-' { -minutes } else { minutes }
        }
    };
    let (y, m) = if m <= 2 { (y - 1, m + 9) } else { (y, m - 3) };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * m + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    let seconds = days * 86_400 + h * 3600 + min * 60 - offset_min * 60;
    Some(seconds * 1000 + (sec * 1000.0).round() as i64)
}

pub fn is_snoozed(until: Option<&str>, now_ms: i64) -> bool {
    until.and_then(epoch_ms).is_some_and(|at| at > now_ms)
}

/// How long a turn has been owed, in the coarsest unit that still reads as an age.
pub fn turn_age(opened_at: Option<&str>, now_ms: i64) -> String {
    let Some(opened) = opened_at.and_then(epoch_ms) else {
        return String::new();
    };
    let round = |n: i64, d: i64| (n + d / 2) / d;
    let seconds = round((now_ms - opened).max(0), 1000);
    if seconds < 60 {
        return "now".into();
    }
    let minutes = round(seconds, 60);
    if minutes < 60 {
        return format!("{minutes}m");
    }
    let hours = round(minutes, 60);
    if hours < 24 {
        return format!("{hours}h");
    }
    format!("{}d", round(hours, 24))
}

/// When `turn_age` next reads differently, so the window wakes then and not before. An age
/// only grows, so the first instant that reads differently is found by halving.
pub fn next_age_change(opened_at: Option<&str>, now_ms: i64) -> Option<i64> {
    opened_at.and_then(epoch_ms)?;
    let reads = turn_age(opened_at, now_ms);
    let (mut same, mut differs) = (now_ms, now_ms + 86_400_000);
    if turn_age(opened_at, differs) == reads {
        return Some(differs);
    }
    while differs - same > 1 {
        let mid = same + (differs - same) / 2;
        if turn_age(opened_at, mid) == reads {
            same = mid;
        } else {
            differs = mid;
        }
    }
    Some(differs)
}

fn compare_turn_order(a: &Session, b: &Session) -> Ordering {
    let priority = |s: &Session| s.priority != Some(true);
    priority(a)
        .cmp(&priority(b))
        .then_with(|| {
            a.turn_opened_at
                .as_deref()
                .unwrap_or("")
                .cmp(b.turn_opened_at.as_deref().unwrap_or(""))
        })
        .then_with(|| a.id.cmp(&b.id))
}

pub fn compare_wake_order(a: &Session, b: &Session) -> Ordering {
    a.turn_snoozed_until
        .as_deref()
        .unwrap_or("")
        .cmp(b.turn_snoozed_until.as_deref().unwrap_or(""))
        .then_with(|| a.id.cmp(&b.id))
}

/// Whether the daemon put the agent in the automations queue: a run of an automation that stays
/// out of the queue, or an agent delegated from one.
pub fn in_automations_queue(session: &Session) -> bool {
    session.automations_queue == Some(true)
}

/// Whether an agent takes part in the queue at all: never a command terminal or an agent of the
/// automations queue, and a crew member only when the crew queues.
pub fn participates(session: &Session, crew_in_queue: bool) -> bool {
    session.command_terminal != Some(true)
        && !in_automations_queue(session)
        && (session.crew_member.as_deref().unwrap_or("").is_empty() || crew_in_queue)
}

/// The agents that want the user, in place order: in
/// queue flow the queue's owed turns, in desktop flow every agent waiting for input or approval,
/// crew included. The automations queue and an unreachable outpost's agents want no one here.
pub fn wanting(facts: &Facts) -> Vec<&Session> {
    let queue_flow = setting::on(&facts.settings, QUEUE_MODE);
    let crew_in_queue = setting::on(&facts.settings, QUEUE_CREW);
    Places::of(facts)
        .agents()
        .filter(|s| !crate::outpost::offline(s, facts) && !in_automations_queue(s))
        .filter(|s| {
            if queue_flow {
                participates(s, crew_in_queue) && s.turn_owed == Some(true)
            } else {
                matches!(
                    AgentState::parse(&s.state),
                    AgentState::WaitingInput | AgentState::PendingApproval | AgentState::Unknown
                )
            }
        })
        .collect()
}

/// The turn ⌘J opens: the oldest of the agents that want the user, other than `except`, as
/// `oldestWantedTurn`.
pub fn oldest_wanted<'a>(facts: &'a Facts, except: Option<&str>) -> Option<&'a Session> {
    wanting(facts)
        .into_iter()
        .filter(|s| Some(s.id.as_str()) != except)
        .min_by(|a, b| compare_turn_order(a, b))
}

/// What the queue lets the user do to an agent.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct QueueActions {
    pub settle: bool,
    pub snooze: bool,
}

pub fn actions(facts: &Facts, session: &Session, now_ms: i64) -> QueueActions {
    if crate::outpost::offline(session, facts)
        || is_snoozed(session.turn_snoozed_until.as_deref(), now_ms)
    {
        return QueueActions::default();
    }
    let settings = &facts.settings;
    let in_queue = setting::on(settings, QUEUE_MODE)
        && participates(session, setting::on(settings, QUEUE_CREW));
    let settles = session.turn_owed == Some(true) || marked_finished(session);
    QueueActions {
        settle: settles && (in_queue || in_automations_queue(session)),
        snooze: in_queue,
    }
}

/// An agent the supervisor marked finished, whose settle closes it.
fn marked_finished(session: &Session) -> bool {
    session
        .attention
        .as_ref()
        .is_some_and(|attention| attention.verdict == "finished")
}

/// The selected profile's agents by place: each desktop in order with the sessions on it, then,
/// when the queue shows hidden sessions, the hidden ones on no desktop.
pub struct Places<'a> {
    pub places: Vec<(Option<&'a str>, String, Vec<&'a Session>)>,
    pub desktop_of: HashMap<&'a str, &'a str>,
}

impl<'a> Places<'a> {
    pub fn of(facts: &'a Facts) -> Places<'a> {
        let settings = &facts.settings;
        let desktops = ordered_desktops(&facts.desktops);
        let desktop_of: HashMap<&str, &str> = desktops
            .iter()
            .flat_map(|d| {
                d.panes
                    .iter()
                    .map(|p| (p.session_id.as_str(), d.id.as_str()))
            })
            .collect();
        let mut places: Vec<(Option<&str>, String, Vec<&Session>)> = desktops
            .iter()
            .map(|d| {
                let sessions = facts
                    .sessions
                    .iter()
                    .filter(|s| desktop_of.get(s.id.as_str()) == Some(&d.id.as_str()))
                    .collect();
                (
                    Some(d.id.as_str()),
                    desktop_title(d, &facts.desktops),
                    sessions,
                )
            })
            .collect();
        if setting::on(settings, QUEUE_MODE) && setting::on(settings, QUEUE_SHOW_HIDDEN) {
            let hidden = facts
                .sessions
                .iter()
                .filter(|s| {
                    s.hidden == Some(true)
                        && s.profile_id == facts.profiles.selected
                        && !desktop_of.contains_key(s.id.as_str())
                })
                .collect();
            places.push((None, String::new(), hidden));
        }
        Places { places, desktop_of }
    }

    /// Every agent but the shells, in place order: the sessions the home screen lists.
    pub fn agents(&self) -> impl Iterator<Item = &'a Session> + '_ {
        self.places
            .iter()
            .flat_map(|(_, _, sessions)| sessions.iter().copied())
            .filter(|s| s.command_terminal != Some(true))
    }
}

/// The queue the selected profile's sessions make at `now_ms`, in band order.
pub fn bands(facts: &Facts, now_ms: i64) -> Bands<'_> {
    bands_of(facts, now_ms, false)
}

/// The automations queue the selected profile's sessions make at `now_ms`, in band order.
pub fn automation_bands(facts: &Facts, now_ms: i64) -> Bands<'_> {
    bands_of(facts, now_ms, true)
}

fn bands_of(facts: &Facts, now_ms: i64, automations_queue: bool) -> Bands<'_> {
    let crew_in_queue = setting::on(&facts.settings, QUEUE_CREW);
    let Places { places, desktop_of } = Places::of(facts);
    let mut bands = Bands::default();
    for (desktop, title, sessions) in &places {
        for &session in sessions {
            if session.command_terminal == Some(true)
                || in_automations_queue(session) != automations_queue
            {
                continue;
            }
            let row = QueueRow {
                session,
                desktop: *desktop,
                desktop_title: title.clone(),
                offline: crate::outpost::offline(session, facts),
            };
            if session.chief_of_staff == Some(true) && bands.chief.is_none() {
                bands.chief = Some(row.clone());
            }
            if !session.crew_member.as_deref().unwrap_or("").is_empty() {
                bands.crew.push(row.clone());
                if !crew_in_queue {
                    continue;
                }
            }
            if session.parent_session_id.as_deref().is_some_and(|parent| {
                desktop_of.get(parent).copied() == *desktop && desktop.is_some()
            }) {
                continue;
            }
            if is_snoozed(session.turn_snoozed_until.as_deref(), now_ms) {
                bands.snoozed.push(row);
            } else if session.turn_owed == Some(true) {
                bands.turns.push(row);
            } else {
                bands.settled.push(row);
            }
        }
    }
    bands.turns.sort_by(|a, b| {
        a.offline
            .cmp(&b.offline)
            .then_with(|| compare_turn_order(a.session, b.session))
    });
    bands
        .snoozed
        .sort_by(|a, b| compare_wake_order(a.session, b.session));
    bands.crew.sort_by(|a, b| {
        a.session
            .crew_member
            .cmp(&b.session.crew_member)
            .then_with(|| a.session.id.cmp(&b.session.id))
    });
    bands
}

impl<'a> Bands<'a> {
    /// The turn at the head of the queue, on a machine the home reaches.
    pub fn head(&self) -> Option<&'a Session> {
        self.turns
            .iter()
            .find(|row| !row.offline)
            .map(|row| row.session)
    }

    /// The owed turns the user can take, and those on unreachable machines.
    pub fn owed(&self) -> (usize, usize) {
        let unreachable = self.turns.iter().filter(|row| row.offline).count();
        (self.turns.len() - unreachable, unreachable)
    }

    /// The agent `step` rows from `from` in the order the sidebar lists the queue:
    /// waiting, working, snoozed. An agent off the queue steps onto its first or last row.
    pub fn step(&self, from: Option<&str>, step: isize) -> Option<&Session> {
        let order: Vec<&Session> = self
            .turns
            .iter()
            .chain(&self.settled)
            .chain(&self.snoozed)
            .filter(|row| !row.offline)
            .map(|row| row.session)
            .collect();
        if order.is_empty() {
            return None;
        }
        let n = order.len() as isize;
        let next = match order.iter().position(|s| Some(s.id.as_str()) == from) {
            None if step > 0 => 0,
            None => n - 1,
            Some(at) => (at as isize + step).rem_euclid(n),
        };
        Some(order[next as usize])
    }

    /// Where the user lands when the turn of the agent on screen closed without them asking:
    /// `Some(None)` is home, `None` is stay put.
    pub fn advance_after_turn_closed(
        &self,
        previous_turns: &[String],
        on_screen: Option<&str>,
    ) -> Option<Option<String>> {
        let id = on_screen?;
        if !previous_turns.iter().any(|t| t == id) {
            return None;
        }
        let closed = self
            .settled
            .iter()
            .chain(&self.snoozed)
            .find(|row| row.session.id == id)?;
        if closed.offline || closed.session.turn_by_agent == Some(true) {
            return None;
        }
        Some(self.next_turn_after(previous_turns, id))
    }

    /// The turn the user moves on to from `id`: a priority head, else the next turn still owed
    /// after `id` in `previous_turns`, else the head. `None` when no other turn is owed.
    pub fn next_turn_after(&self, previous_turns: &[String], id: &str) -> Option<String> {
        if let Some(head) = self
            .head()
            .filter(|h| h.priority == Some(true) && h.id != id)
        {
            return Some(head.id.clone());
        }
        let still: HashSet<&str> = self
            .turns
            .iter()
            .filter(|r| !r.offline)
            .map(|r| r.session.id.as_str())
            .collect();
        let at = previous_turns
            .iter()
            .position(|t| t == id)
            .map_or(0, |at| at + 1);
        let n = previous_turns.len();
        (0..n)
            .map(|offset| &previous_turns[(at + offset) % n])
            .find(|t| *t != id && still.contains(t.as_str()))
            .cloned()
            .or_else(|| self.head().filter(|h| h.id != id).map(|h| h.id.clone()))
    }

    /// The ids of the owed turns, in queue order.
    pub fn turn_ids(&self) -> Vec<String> {
        self.turns.iter().map(|r| r.session.id.clone()).collect()
    }
}

const WEEKDAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];

/// When a snooze ends, as the queue row shows it on a 24-hour clock to stay narrow: "14:30"
/// today, "tmrw 9:00", or "Sat 9:00", in the user's time zone.
pub fn wake_time_short(until: Option<&str>, now_ms: i64) -> String {
    wake_time(until, now_ms, "tmrw", |at| {
        let local = rune::time::LocalTime::at(at);
        format!("{}:{:02}", local.hour, local.minute)
    })
}

/// When a snooze ends, as the home screen shows it on the user's clock: "2:30 PM" today,
/// "tomorrow 9:00 AM", or "Sat 9:00 AM", in the user's time zone.
pub fn wake_time_long(until: Option<&str>, now_ms: i64) -> String {
    wake_time(until, now_ms, "tomorrow", crate::calendar::clock)
}

fn wake_time(
    until: Option<&str>,
    now_ms: i64,
    tomorrow: &str,
    clock: impl Fn(i64) -> String,
) -> String {
    let Some(at) = until.and_then(epoch_ms) else {
        return String::new();
    };
    let local = rune::time::LocalTime::at(at);
    let time = clock(at);
    let day = |ms: i64| {
        let l = rune::time::LocalTime::at(ms);
        (l.year, l.month, l.day)
    };
    let date = day(at);
    if date == day(now_ms) {
        return time;
    }
    if date == day(now_ms + 86_400_000) {
        return format!("{tomorrow} {time}");
    }
    let days = (at.div_euclid(1000) + i64::from(local.offset)).div_euclid(86_400);
    let weekday = WEEKDAYS[(days + 4).rem_euclid(7) as usize];
    format!("{weekday} {time}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_turn_age_reads_how_long_the_turn_has_been_owed_as_format_turn_age_does() {
        let opened = epoch_ms("2026-07-26T10:00:00Z").unwrap();
        for (stamp, after_ms, reads) in [
            (Some("2026-07-26T10:00:00Z"), 30_000, "now"),
            (Some("2026-07-26T10:00:00Z"), 12 * 60_000, "12m"),
            (Some("2026-07-26T10:00:00Z"), 3 * 3_600_000, "3h"),
            (Some("2026-07-26T10:00:00Z"), 50 * 3_600_000, "2d"),
            (Some("2026-07-26T12:00:00+02:00"), 12 * 60_000, "12m"),
            (Some("2026-07-26T09:30:00.250-00:30"), 12 * 60_000, "12m"),
            (Some("2026-07-26T10:00:00Z"), -60_000, "now"),
            (None, 0, ""),
            (Some("not a date"), 0, ""),
        ] {
            assert_eq!(
                turn_age(stamp, opened + after_ms),
                reads,
                "{stamp:?} +{after_ms}"
            );
        }
    }

    #[test]
    fn the_next_age_change_is_the_first_instant_that_reads_differently() {
        let stamp = Some("2026-07-26T10:00:00Z");
        let opened = epoch_ms("2026-07-26T10:00:00Z").unwrap();
        for after_ms in [
            0,
            29_499,
            29_500,
            89_499,
            3_570_000,
            86_000_000,
            200_000_000,
        ] {
            let now = opened + after_ms;
            let next = next_age_change(stamp, now).unwrap();
            assert_ne!(turn_age(stamp, next), turn_age(stamp, now), "+{after_ms}");
            assert_eq!(
                turn_age(stamp, next - 1),
                turn_age(stamp, now),
                "+{after_ms}"
            );
        }
    }
}
