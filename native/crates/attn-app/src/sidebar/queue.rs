use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

use attn_client::Facts;
use attn_protocol::{Ask, QueueOrder, QueuePlace, Session, SessionID};

use super::model::{AgentState, desktop_title, ordered_desktops};
use crate::setting;

pub const QUEUE_MODE: &str = "queue_mode_enabled";
pub const QUEUE_CREW: &str = "queue_crew_enabled";
pub const QUEUE_SHOW_HIDDEN: &str = "queue_show_hidden_sessions";
pub const QUEUE_V2: &str = "queue_v2_enabled";
pub const QUEUE_FOLD: &str = "queue.fold";

/// Whether the agent search is the one picker of agents: the waiting count opens it in place, and no
/// other list of them has a key of its own.
pub(crate) fn one_picker(facts: &Facts) -> bool {
    setting::on(&facts.settings, QUEUE_V2)
}

/// What a place in the queue opens: an agent, or an ask that no agent is left to hold.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Entry {
    Agent(SessionID),
    Ask(String),
}

/// A place in the queue as the window last saw it, whether the agent there owed a turn, and what
/// the home had come after it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Turn {
    pub entry: Entry,
    pub owed: bool,
    pub next: Option<Entry>,
}

#[derive(Clone, Debug)]
pub struct QueueRow<'a> {
    pub session: &'a Session,
    pub desktop: Option<&'a str>,
    pub desktop_title: String,
    pub offline: bool,
    pub since: Option<&'a str>,
}

impl<'a> QueueRow<'a> {
    fn order(&self) -> Order<'a> {
        Order {
            offline: self.offline,
            ..Order::of(self.session, self.since)
        }
    }

    fn entry(&self) -> Entry {
        Entry::Agent(self.session.id.clone())
    }
}

/// Where a turn stands in the queue while the home sends no order.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct Order<'a> {
    offline: bool,
    no_priority: bool,
    since: &'a str,
    id: &'a str,
}

impl<'a> Order<'a> {
    fn of(session: &'a Session, since: Option<&'a str>) -> Order<'a> {
        Order {
            offline: false,
            no_priority: session.priority != Some(true),
            since: since.unwrap_or(""),
            id: session.id.as_str(),
        }
    }
}

/// The home's order of what waits for the user, by what each place opens.
struct HomeOrder<'a> {
    places: &'a [QueuePlace],
}

impl<'a> HomeOrder<'a> {
    fn of(facts: &'a Facts) -> Option<HomeOrder<'a>> {
        let order: &QueueOrder = facts.queue_order.as_ref().as_ref()?;
        Some(HomeOrder {
            places: &order.places,
        })
    }

    fn entry(place: &QueuePlace) -> Option<Entry> {
        let agent = place.session_id.clone().map(Entry::Agent);
        agent.or_else(|| place.ask_id.clone().map(Entry::Ask))
    }

    /// What comes after `entry` among what the window `lists`, which leaves runs out that the home
    /// has in its order.
    fn next(&self, entry: &Entry, lists: impl Fn(&Entry) -> bool) -> Option<Entry> {
        let mut places = self.places.iter();
        let mut at = places.find(|place| HomeOrder::entry(place).as_ref() == Some(entry))?;
        for _ in self.places {
            at = self.places.get(usize::try_from(at.next?).ok()?)?;
            if let Some(next) = HomeOrder::entry(at).filter(&lists) {
                return Some(next);
            }
        }
        None
    }

    fn holds(&self, session: &Session) -> bool {
        (self.places.iter()).any(|place| place.session_id.as_ref() == Some(&session.id))
    }
}

/// A place in the queue.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Place<'b, 'a> {
    Agent(&'b QueueRow<'a>),
    Ask(&'a Ask),
}

#[derive(Clone, Debug, Default)]
pub struct Bands<'a> {
    pub chief: Option<QueueRow<'a>>,
    pub turns: Vec<QueueRow<'a>>,
    pub(crate) asks: Vec<&'a Ask>,
    order: Option<&'a [QueuePlace]>,
    pub settled: Vec<QueueRow<'a>>,
    pub crew: Vec<QueueRow<'a>>,
    pub snoozed: Vec<QueueRow<'a>>,
}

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

pub fn compare_wake_order(a: &Session, b: &Session) -> Ordering {
    a.turn_snoozed_until
        .as_deref()
        .unwrap_or("")
        .cmp(b.turn_snoozed_until.as_deref().unwrap_or(""))
        .then_with(|| a.id.cmp(&b.id))
}

pub fn in_automations_queue(session: &Session) -> bool {
    session.automations_queue == Some(true)
}

/// Whether the queue holds open asks too, in the home's order: Queue v2, in queue flow.
pub(crate) fn holds_asks(facts: &Facts) -> bool {
    facts.queue_order.is_some()
}

/// Whether the queue lists only what waits, without the agents above each.
pub(crate) fn folded(facts: &Facts) -> bool {
    setting::on(&facts.settings, QUEUE_FOLD)
}

/// Opens the run of agents that `first` begins in the queue's tree, or closes it.
pub(crate) fn toggle_run(state: &mut crate::State, first: &str) {
    let opened = &mut state.window.open_runs;
    if !opened.remove(first) {
        opened.insert(first.to_owned());
    }
}

pub(crate) fn set_folded(state: &crate::State, folded: bool) {
    let value = if folded { "true" } else { "false" };
    crate::picker::set_setting(state, QUEUE_FOLD, value);
}

/// Whether the queue lists `session` where the home keeps the order.
fn in_home_order(facts: &Facts, session: &Session) -> bool {
    HomeOrder::of(facts).is_some_and(|order| order.holds(session)) && !runs_apart(facts, session)
}

/// Since when an open ask of `session` has waited for the user, where the queue holds asks. A
/// bot's chat stands for the asks of its workers and its routines too.
pub(crate) fn asks_since<'a>(facts: &'a Facts, session: &'a Session) -> Option<&'a str> {
    if !holds_asks(facts) {
        return None;
    }
    if let Some(bot) = super::bots::bot_for_session(facts, session) {
        let oldest = super::bots::asks_brought(facts, bot).into_iter().next()?;
        return Some(&oldest.created_at);
    }
    let needs = session.needs_you.as_ref()?;
    (needs.asks.as_ref())
        .is_some_and(|asks| !asks.is_empty())
        .then_some(needs.since.as_str())
}

/// Since when `session` needs the user, for an open ask or for its turn.
pub(crate) fn needs_since<'a>(facts: &'a Facts, session: &'a Session) -> Option<&'a str> {
    asks_since(facts, session).or(session.turn_opened_at.as_deref())
}

/// A run of an automation that the Automations section lists. One with an open ask that needs the
/// user is in the queue instead.
pub(crate) fn runs_apart(facts: &Facts, session: &Session) -> bool {
    in_automations_queue(session) && asks_since(facts, session).is_none()
}

pub fn participates(session: &Session, crew_in_queue: bool, bots_enabled: bool) -> bool {
    session.command_terminal != Some(true)
        && !(bots_enabled && super::bots::chat_of_a_bot(session))
        && !in_automations_queue(session)
        && (session.crew_member.as_deref().unwrap_or("").is_empty() || crew_in_queue)
}

pub fn wanting(facts: &Facts) -> Vec<&Session> {
    let queue_flow = setting::on(&facts.settings, QUEUE_MODE);
    let crew_in_queue = setting::on(&facts.settings, QUEUE_CREW);
    let bots_enabled = super::bots::enabled(facts);
    let order = HomeOrder::of(facts);
    Places::of(facts)
        .agents()
        .filter(|s| !crate::outpost::offline(s, facts) && !runs_apart(facts, s))
        .filter(|s| {
            if let Some(order) = &order {
                order.holds(s)
            } else if queue_flow {
                participates(s, crew_in_queue, bots_enabled) && s.turn_owed == Some(true)
            } else {
                matches!(
                    crate::sidebar::model::agent_state(s),
                    AgentState::WaitingInput
                        | AgentState::PendingApproval
                        | AgentState::Failed
                        | AgentState::Unknown
                )
            }
        })
        .collect()
}

/// What to open for the user who asks for what waits, or who leaves the agent `left`.
pub(crate) fn wanted(facts: &Facts, left: Option<&SessionID>, now_ms: i64) -> Option<Entry> {
    if holds_asks(facts) {
        let bands = bands(facts, now_ms);
        return match left {
            Some(left) => bands.next_after(&bands.seen(&[]), &Entry::Agent(left.clone())),
            None => bands.first(),
        };
    }
    (wanting(facts).into_iter())
        .filter(|s| Some(&s.id) != left)
        .min_by_key(|s| Order::of(s, s.turn_opened_at.as_deref()))
        .map(|s| Entry::Agent(s.id.clone()))
}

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
        && participates(
            session,
            setting::on(settings, QUEUE_CREW),
            super::bots::enabled(facts),
        );
    let settles = session.turn_owed == Some(true) || marked_finished(session);
    QueueActions {
        settle: settles && (in_queue || in_automations_queue(session)),
        snooze: in_queue,
    }
}

fn marked_finished(session: &Session) -> bool {
    session
        .attention
        .as_ref()
        .is_some_and(|attention| attention.verdict == "finished")
}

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
                (
                    Some(d.id.as_str()),
                    desktop_title(d, &facts.desktops),
                    Vec::new(),
                )
            })
            .collect();
        let place_of: HashMap<&str, usize> = desktops
            .iter()
            .enumerate()
            .map(|(place, d)| (d.id.as_str(), place))
            .collect();
        let hidden_place = places.len();
        let shows_hidden =
            setting::on(settings, QUEUE_MODE) && setting::on(settings, QUEUE_SHOW_HIDDEN);
        places.push((None, String::new(), Vec::new()));
        for session in facts.sessions.iter() {
            let in_profile = session.profile_id.as_str() == facts.profiles.selected;
            let hidden = shows_hidden && session.hidden == Some(true);
            let place = match desktop_of.get(session.id.as_str()) {
                Some(desktop) => place_of[desktop],
                None if in_profile && (hidden || in_home_order(facts, session)) => hidden_place,
                None => continue,
            };
            if !super::bots::unlisted(facts, session) {
                places[place].2.push(session);
            }
        }
        Places { places, desktop_of }
    }

    pub fn agents(&self) -> impl Iterator<Item = &'a Session> + '_ {
        self.places
            .iter()
            .flat_map(|(_, _, sessions)| sessions.iter().copied())
            .filter(|s| s.command_terminal != Some(true))
    }
}

pub fn bands(facts: &Facts, now_ms: i64) -> Bands<'_> {
    bands_of(facts, now_ms, false)
}

pub fn automation_bands(facts: &Facts, now_ms: i64) -> Bands<'_> {
    bands_of(facts, now_ms, true)
}

fn bands_of(facts: &Facts, now_ms: i64, automations_queue: bool) -> Bands<'_> {
    let crew_in_queue = setting::on(&facts.settings, QUEUE_CREW);
    let Places { places, desktop_of } = Places::of(facts);
    let order = HomeOrder::of(facts).filter(|_| !automations_queue);
    let mut bands = Bands {
        order: order.as_ref().map(|order| order.places),
        ..Bands::default()
    };
    for (desktop, title, sessions) in &places {
        for &session in sessions {
            let waits = order.as_ref().is_some_and(|order| order.holds(session));
            if session.command_terminal == Some(true)
                || super::bots::runs_as_a_bot(facts, session) && !waits
                || runs_apart(facts, session) != automations_queue
            {
                continue;
            }
            let row = QueueRow {
                session,
                desktop: *desktop,
                desktop_title: title.clone(),
                offline: crate::outpost::offline(session, facts),
                since: needs_since(facts, session),
            };
            if session.chief_of_staff == Some(true) && bands.chief.is_none() {
                bands.chief = Some(row.clone());
            }
            if !session.crew_member.as_deref().unwrap_or("").is_empty() {
                bands.crew.push(row.clone());
                if !crew_in_queue && !waits {
                    continue;
                }
            }
            let under_its_parent = session.parent_session_id.as_ref().is_some_and(|parent| {
                desktop_of.get(parent.as_str()).copied() == *desktop && desktop.is_some()
            });
            if under_its_parent && !waits {
                continue;
            }
            if waits {
                bands.turns.push(row);
            } else if is_snoozed(session.turn_snoozed_until.as_deref(), now_ms) {
                bands.snoozed.push(row);
            } else if order.is_none() && session.turn_owed == Some(true) {
                bands.turns.push(row);
            } else {
                bands.settled.push(row);
            }
        }
    }
    match &order {
        Some(order) => {
            let at = |row: &QueueRow<'_>| {
                let id = Some(&row.session.id);
                (order.places.iter()).position(|place| place.session_id.as_ref() == id)
            };
            bands.turns.sort_by_cached_key(at);
            bands.asks = (order.places.iter())
                .filter_map(|place| place.ask_id.as_ref())
                .filter_map(|id| facts.asks.iter().find(|ask| &ask.id == id))
                .collect();
        }
        None => bands.turns.sort_by(|a, b| a.order().cmp(&b.order())),
    }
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
    /// The oldest agent that needs the user.
    pub fn head(&self) -> Option<&'a Session> {
        self.turns
            .iter()
            .find(|row| !row.offline)
            .map(|row| row.session)
    }

    /// Every place in the queue, in the order to take them.
    pub(crate) fn places(&self) -> Vec<Place<'_, 'a>> {
        let Some(order) = self.order else {
            return self.turns.iter().map(Place::Agent).collect();
        };
        let agents: HashMap<&SessionID, &QueueRow<'a>> =
            (self.turns.iter().map(|row| (&row.session.id, row))).collect();
        (order.iter())
            .filter_map(|place| match (&place.session_id, &place.ask_id) {
                (Some(id), _) => agents.get(id).copied().map(Place::Agent),
                (None, Some(id)) => {
                    (self.asks.iter().find(|ask| &ask.id == id)).map(|ask| Place::Ask(ask))
                }
                (None, None) => None,
            })
            .collect()
    }

    /// Since when each place in the queue needs the user.
    pub(crate) fn since(&self) -> impl Iterator<Item = &'a str> + '_ {
        let agents = self.turns.iter().filter_map(|row| row.since);
        agents.chain(self.asks.iter().map(|ask| ask.created_at.as_str()))
    }

    /// What the oldest place in the queue opens.
    pub(crate) fn first(&self) -> Option<Entry> {
        self.reachable().into_iter().next()
    }

    fn reachable(&self) -> Vec<Entry> {
        (self.places().into_iter())
            .filter_map(|place| match place {
                Place::Agent(row) => (!row.offline).then(|| row.entry()),
                Place::Ask(ask) => Some(Entry::Ask(ask.id.clone())),
            })
            .collect()
    }

    pub fn owed(&self) -> (usize, usize) {
        let unreachable = self.turns.iter().filter(|row| row.offline).count();
        (
            self.turns.len() - unreachable + self.asks.len(),
            unreachable,
        )
    }

    pub fn step(&self, from: Option<&attn_protocol::SessionID>, step: isize) -> Option<&Session> {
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
        let next = match order.iter().position(|s| Some(&s.id) == from) {
            None if step > 0 => 0,
            None => n - 1,
            Some(at) => (at as isize + step).rem_euclid(n),
        };
        Some(order[next as usize])
    }

    pub(crate) fn advance_after_turn_closed(
        &self,
        previous: &[Turn],
        on_screen: Option<&SessionID>,
    ) -> Option<Option<Entry>> {
        let id = on_screen?;
        let on_screen = Entry::Agent(id.clone());
        let left = previous.iter().find(|turn| turn.entry == on_screen)?;
        let closed = (self.settled.iter().filter(|_| left.owed))
            .chain(&self.snoozed)
            .find(|row| &row.session.id == id)?;
        if closed.offline || closed.session.turn_by_agent == Some(true) {
            return None;
        }
        Some(self.next_after(previous, &on_screen))
    }

    pub(crate) fn next_after(&self, previous: &[Turn], left: &Entry) -> Option<Entry> {
        let reachable = self.reachable();
        let first = || reachable.first().filter(|entry| *entry != left).cloned();
        if self.head().is_some_and(|head| head.priority == Some(true))
            && let Some(first) = first()
        {
            return Some(first);
        }
        if self.order.is_some() {
            return (previous.iter().find(|turn| turn.entry == *left))
                .and_then(|turn| turn.next.clone())
                .filter(|next| reachable.contains(next))
                .or_else(first);
        }
        let at = previous
            .iter()
            .position(|turn| turn.entry == *left)
            .map_or(0, |at| at + 1);
        let n = previous.len();
        (0..n)
            .map(|offset| &previous[(at + offset) % n].entry)
            .find(|entry| *entry != left && reachable.contains(entry))
            .cloned()
            .or_else(first)
    }

    /// The queue to remember, after `before`. The home sends its order after the agent that changed
    /// it, so an agent whose turn just closed still owes it here until the order leaves it out.
    pub(crate) fn seen(&self, before: &[Turn]) -> Vec<Turn> {
        let closing = |row: &QueueRow<'_>| {
            let needs = row.session.needs_you.as_ref();
            let asks = needs.and_then(|needs| needs.asks.as_ref());
            asks.is_none_or(Vec::is_empty)
                && (before.iter()).any(|turn| turn.owed && turn.entry == row.entry())
        };
        let order = self.order.map(|places| HomeOrder { places });
        let places = self.places();
        let listed: HashSet<Entry> = (places.iter())
            .map(|place| match place {
                Place::Agent(row) => row.entry(),
                Place::Ask(ask) => Entry::Ask(ask.id.clone()),
            })
            .collect();
        let next = |entry: &Entry| order.as_ref()?.next(entry, |next| listed.contains(next));
        (places.into_iter())
            .map(|place| {
                let (entry, owed) = match place {
                    Place::Agent(row) => {
                        let owed = row.session.turn_owed == Some(true) || closing(row);
                        (row.entry(), owed)
                    }
                    Place::Ask(ask) => (Entry::Ask(ask.id.clone()), false),
                };
                Turn {
                    next: next(&entry),
                    entry,
                    owed,
                }
            })
            .collect()
    }
}

pub fn wake_time_short(until: Option<&str>, now_ms: i64) -> String {
    wake_time(until, now_ms, "tmrw", |at| {
        let local = rune::time::LocalTime::at(at);
        format!("{}:{:02}", local.hour, local.minute)
    })
}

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
    let weekday = crate::calendar::WEEKDAYS[(days + 4).rem_euclid(7) as usize];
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
