//! attn's own data as a card reads it: the slices that the desktop app's module feed
//! (native/crates/attn-app/src/module) gives a screen, without those that describe the app's window.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use attn_foundation::setting::WHATS_NEW_DISMISSED;
use attn_garden::garden::live_window;
use attn_garden::layouttree::tile_leaves;
use attn_garden::profiles::Desktop;
use attn_harness::timeline::current_model;
use attn_modules::modules::{RESERVED_NAME, format_path};
use attn_protocol::go_values::EDGE_PART_OF;
use attn_protocol::{
    Ask, AutomationProvenance, BuiltinDelegationRole, PR, PRRole, Seed, SeedAnswer, Session,
    SessionID,
};
use attn_rt::golang::text::to_lower;
use serde::Serialize;
use serde_json::value::{RawValue, to_raw_value};
use serde_json::{Map, Value, json};

use crate::module_facts::{ModuleFacts, open_wait, wait_conditions};
use crate::prelude::*;
use crate::whatsnew;
use attnd_base::crew::bots::versions_wire;
use attnd_base::phones::module_facts::to_upper;
use attnd_base::repositories::github_polling::off_reason;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

/// The number of desktops that a shortcut reaches, as the desktop app numbers them.
const DESKTOP_SHORTCUT_SLOTS: usize = 9;

/// The data of a card as it goes to the phone, by path.
pub type HeldData = BTreeMap<Vec<String>, Box<RawValue>>;

pub struct CardData<'a> {
    d: &'a Daemon,
    pub held: HeldData,
}

impl CardData<'_> {
    pub fn new(d: &Daemon) -> CardData<'_> {
        CardData {
            d,
            held: HeldData::new(),
        }
    }

    pub fn put_path(&mut self, path: Vec<String>, value: &impl Serialize) {
        match to_raw_value(value) {
            Ok(raw) => {
                self.held.insert(path, raw);
            }
            Err(err) => {
                let path = format_path(&path);
                self.d
                    .logf(&format!("Home Gateway: encoding {path}: {err}"));
            }
        }
    }

    pub fn put(&mut self, slice: &str, key: &str, value: impl Serialize) {
        let path = [RESERVED_NAME, slice, key].map(String::from);
        self.put_path(path.into(), &value);
    }
}

#[derive(Serialize)]
struct CardAsk {
    from: String,
    subject: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    session: Option<SessionID>,
    to_chief: bool,
    questions: usize,
    created_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    snoozed_until: Option<String>,
}

#[derive(Serialize)]
struct CardSeed<'a> {
    id: &'a str,
    title: &'a str,
    step_slug: &'a str,
    status: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    bed_id: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pulse: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    part_of: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    agent: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    reason: Option<&'a str>,
    created_at: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    answers: Option<Vec<CardAnswer<'a>>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    result: Option<CardResult<'a>>,
}

#[derive(Serialize)]
struct CardResult<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    reader: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    told_at: Option<&'a str>,
}

#[derive(Serialize)]
struct CardAnswer<'a> {
    question: &'a str,
    answer: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    by: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    reason: Option<&'a str>,
    answered_at: &'a str,
}

impl CardAnswer<'_> {
    fn of(answer: &SeedAnswer) -> CardAnswer<'_> {
        CardAnswer {
            question: &answer.question,
            answer: &answer.answer,
            by: answer.answered_by.as_deref(),
            reason: answer.reason.as_deref(),
            answered_at: &answer.answered_at,
        }
    }
}

impl CardSeed<'_> {
    fn of(seed: &Seed) -> CardSeed<'_> {
        let mut edges = seed.edges.iter();
        CardSeed {
            id: &seed.id,
            title: &seed.title,
            step_slug: &seed.step_slug,
            status: &seed.status,
            bed_id: seed.bed_id.as_deref(),
            pulse: seed.pulse.as_deref(),
            part_of: edges
                .find(|edge| edge.kind == EDGE_PART_OF)
                .map(|edge| &edge.to[..]),
            agent: seed.last_execution_id.as_ref().map(SessionID::as_str),
            reason: seed.reason.as_deref(),
            created_at: &seed.created_at,
            answers: None,
            result: None,
        }
    }
}

#[derive(Serialize)]
struct CardWait<'a> {
    title: &'a str,
    step_slug: &'a str,
    tender: String,
    note: &'a str,
    next: &'a str,
    deadline: &'a str,
    wakes: &'a str,
    #[serde(skip_serializing_if = "String::is_empty")]
    conditions: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    check: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    check_reason: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    resume_blocked: Option<&'a str>,
}

fn filled(field: &Option<String>) -> Option<&str> {
    field.as_deref().filter(|text| !text.is_empty())
}

fn first_line(text: &str) -> &str {
    text.trim().split('\n').next().unwrap_or_default()
}

fn started_by<'a>(
    session: &'a Session,
    by_id: &HashMap<&str, &'a Session>,
) -> Option<&'a AutomationProvenance> {
    let mut seen = HashSet::new();
    let mut at = Some(session);
    while let Some(session) = at.filter(|session| seen.insert(session.id.as_str())) {
        if session.automation.is_some() {
            return session.automation.as_ref();
        }
        let above = session
            .dispatcher_session_id
            .as_ref()
            .map(SessionID::as_str);
        at = above.and_then(|above| by_id.get(above).copied());
    }
    None
}

fn is_dispatched(session: &Session) -> bool {
    let by = session.dispatcher.as_ref().map(|by| by.r#ref.as_str());
    let by_an_agent = by.is_some_and(|by| by.starts_with("member:") || by.starts_with("session:"));
    session.delegation_role.is_some() || session.dispatcher_session_id.is_some() || by_an_agent
}

fn builtin_role_icon(role: &BuiltinDelegationRole) -> &'static str {
    match role {
        BuiltinDelegationRole::Pathfinder => "search",
        BuiltinDelegationRole::Builder => "code",
        BuiltinDelegationRole::Reviewer => "list",
        BuiltinDelegationRole::Orchestrator => "spark",
        BuiltinDelegationRole::Prototyper => "layers",
        BuiltinDelegationRole::Unrecognized(_) => "",
    }
}

const ROLE_ICONS: [&str; 10] = [
    "search", "diamond", "code", "arrow", "list", "bug", "spark", "circle", "layers", "chain",
];

fn chain(session: &Session, name: &str) -> Value {
    let label = format!("Show agent chain for {name}");
    let Some(role) = &session.delegation_role else {
        return json!({"label": label, "mark": {"icon": "role-chain"}});
    };
    let builtin = role.builtin.as_ref().map(builtin_role_icon);
    let icon = filled(&role.icon).or(builtin).unwrap_or_default();
    let mark = match ROLE_ICONS.contains(&icon) {
        true => json!({"icon": format!("role-{icon}")}),
        false => {
            let first = role.name.trim().chars().next();
            let letter = first.map(|first| to_upper(first).to_string());
            json!({"letter": letter.unwrap_or_else(|| "○".into())})
        }
    };
    json!({"label": format!("{} · {label}", role.name), "mark": mark})
}

fn holds_tiles(desktop: &Desktop) -> bool {
    !tile_leaves(&desktop.tree).is_empty()
}

/// Names a desktop as the desktop app's sidebar does (desktop_title in sidebar/model.rs).
fn desktop_title(desktop: &Desktop, desktops: &[Desktop]) -> String {
    if desktop.kind == "home" {
        return "Home".into();
    }
    let name = desktop.name.trim();
    if !name.is_empty() {
        return name.into();
    }
    if desktop.shortcut_slot > 0 {
        return format!("Desktop {}", desktop.shortcut_slot);
    }
    let mut ordered: Vec<&Desktop> = desktops.iter().collect();
    ordered.sort_by(|a, b| a.order_key.cmp(&b.order_key));
    let before = ordered.iter().take_while(|other| other.id != desktop.id);
    let extra = before.filter(|other| other.shortcut_slot <= 0 && other.kind != "home");
    format!("Desktop {}", DESKTOP_SHORTCUT_SLOTS + extra.count() + 1)
}

/// The ids that the subjects of the shown cards name under one of the kinds.
fn subject_names(subjects: &[Value], kinds: &[&str]) -> HashSet<String> {
    let named = subjects
        .iter()
        .flat_map(|subject| kinds.iter().map(move |kind| &subject[*kind]));
    named
        .filter_map(|id| match id {
            Value::String(id) => Some(id.clone()),
            Value::Number(id) => Some((id.as_f64()? as i64).to_string()),
            _ => None,
        })
        .collect()
}

fn as_fields(value: &impl Serialize) -> Map<String, Value> {
    match serde_json::to_value(value) {
        Ok(Value::Object(fields)) => fields,
        _ => Map::new(),
    }
}

fn card_pull_request(index: usize, pr: &PR, names_host: bool) -> Value {
    let yours = pr.role == PRRole::Author;
    let (role, said, mark) = if yours {
        ("author", "Yours", "✏️")
    } else if to_lower(&pr.author).contains("bot") {
        ("bot-reviewer", "Review requested by a bot", "🤖")
    } else {
        ("reviewer", "Review requested", "👀")
    };
    let name = pr.repo.rsplit('/').next().unwrap_or_default();
    let heading = match yours {
        true => format!("{name} #{}", pr.number),
        false => format!("#{}", pr.number),
    };
    let mut fields = json!({
        "id": pr.id, "repo": pr.repo, "repo_name": name, "number": pr.number, "title": pr.title, "url": pr.url,
        "author": pr.author, "heading": heading, "role": role, "role_said": said, "role_mark": mark,
        "updated": pr.has_new_changes, "approved": pr.approved_by_me,
        "settled": pr.approved_by_me && !pr.has_new_changes, "index": index,
    });
    if names_host && !pr.host.is_empty() {
        fields["host"] = json!(pr.host);
    }
    if let Some(state) = filled(&pr.merge_queue_state) {
        let position = pr.merge_queue_position.filter(|position| *position > 0);
        let queue = position.map_or("Queue".into(), |position| format!("Queue #{position}"));
        fields["queue_said"] = json!(queue);
        fields["queue_state"] = json!(state);
    }
    if let Some(ci) = filled(&pr.ci_status).filter(|ci| *ci != "none") {
        fields["ci"] = json!(ci);
    }
    if yours && !pr.reason.is_empty() {
        fields["reason"] = json!(pr.reason.replace('_', " "));
    }
    fields
}

impl ModuleFacts {
    fn put_sessions(&self, data: &mut CardData<'_>) {
        let by_id = self
            .sessions
            .iter()
            .map(|session| (session.id.as_str(), session));
        let by_id: HashMap<_, _> = by_id.collect();
        let chained = self.dispatchers();
        for session in &self.sessions {
            let id = session.id.as_str();
            data.put("sessions", id, session);
            if session.kind == attn_protocol::SessionKind::Chat {
                data.put("chats", id, json!({"harness": session.agent}));
            }
            if let Some(run) = started_by(session, &by_id) {
                let superseded = run.superseded.unwrap_or_default();
                data.put("runs", id, json!({"automation": run.definition_name, "definition": run.definition_id, "superseded": superseded}));
            }
            if is_dispatched(session) || chained.contains(id) {
                data.put(
                    "chains",
                    id,
                    chain(session, &self.harnesses.display_name(session)),
                );
            }
        }
    }

    fn dispatchers(&self) -> HashSet<&str> {
        let sessions = self.sessions.iter();
        let of_sessions =
            sessions.map(|session| (&session.dispatcher_session_id, &session.closed_dispatchers));
        let waits = self.seeds.iter().filter_map(open_wait);
        let of_waits = waits.filter_map(|wait| wait.tender.as_ref());
        let of_waits =
            of_waits.map(|tender| (&tender.dispatcher_session_id, &tender.closed_dispatchers));
        let mut above = HashSet::new();
        for (open, closed) in of_sessions.chain(of_waits) {
            above.extend(open.as_ref().map(SessionID::as_str));
            let closed = closed.iter().flatten();
            above.extend(
                closed.filter_map(|closed| {
                    closed.dispatcher_session_id.as_ref().map(SessionID::as_str)
                }),
            );
        }
        above
    }

    fn put_garden(&self, data: &mut CardData<'_>) {
        let mut open: HashMap<&str, usize> = HashMap::new();
        for ask in &self.asks {
            let holders = self.sessions.iter();
            for holder in holders.filter(|session| self.ask_belongs_to(ask, session)) {
                *open.entry(holder.id.as_str()).or_default() += 1;
            }
            data.put("asks", &ask.id, self.card_ask(ask));
        }
        for (session, count) in open {
            data.put("open_asks", session, json!({"open": count}));
        }
        let tended = self
            .sessions
            .iter()
            .filter_map(|session| filled(&session.seed_id));
        let tended: HashSet<&str> = tended.collect();
        for seed in &self.seeds {
            if tended.contains(&seed.id[..]) {
                data.put("seeds", &seed.id, CardSeed::of(seed));
            }
            if let Some(wait) = open_wait(seed) {
                let shown = CardWait {
                    title: &seed.title,
                    step_slug: &seed.step_slug,
                    tender: self.waiter_name(seed),
                    note: &wait.note,
                    next: first_line(&wait.note),
                    deadline: &wait.deadline,
                    wakes: wait.wakes.as_str(),
                    conditions: wait_conditions(wait),
                    check: wait.check.as_ref().map(|check| check.state.as_str()),
                    check_reason: wait.check.as_ref().and_then(|check| filled(&check.reason)),
                    resume_blocked: filled(&wait.resume_blocked),
                };
                data.put("waits", &seed.id, shown);
            }
        }
    }

    fn card_ask(&self, ask: &attn_protocol::Ask) -> CardAsk {
        let holder = self.ask_holder(ask);
        let questions = ask.parts.iter().filter(|part| part.question.is_some());
        CardAsk {
            from: self.ask_from(ask, holder),
            subject: ask.subject.clone(),
            session: holder.map(|holder| holder.id.clone()),
            to_chief: ask.stranded == Some(true) && self.has_chief(),
            questions: questions.count(),
            created_at: ask.created_at.clone(),
            snoozed_until: holder
                .and_then(|holder| filled(&holder.turn_snoozed_until))
                .map(Into::into),
        }
    }

    fn put_crew(&self, data: &mut CardData<'_>) {
        for member in &self.crew {
            let chief = member.chief.unwrap_or_default();
            let mut fields = json!({"id": member.id, "name": member.name, "chief": chief});
            if let Some(harness) = filled(&member.agent) {
                fields["harness"] = json!(harness);
            }
            let desktop = member.launch_desktop.as_ref();
            if let Some(desktop) = desktop.and_then(|desktop| desktop.label.as_ref()) {
                fields["launch_desktop"] = json!(desktop);
            }
            let session = member.binding_session.as_ref().map(SessionID::as_str);
            if let Some(session) = session.filter(|session| !session.is_empty()) {
                fields["session"] = json!(session);
            }
            data.put("crew", &member.id, fields);
        }
    }

    fn runs_automations(&self, desktop: &Desktop) -> bool {
        if desktop.shortcut_slot > 0 || desktop.panes.is_empty() || holds_tiles(desktop) {
            return false;
        }
        let sessions = self.sessions.iter();
        let sessions = sessions.map(|session| (session.id.as_str(), session));
        let sessions: HashMap<_, _> = sessions.collect();
        let is_queued = |id: &str| {
            let session = sessions.get(id);
            session.is_some_and(|session| session.automations_queue == Some(true))
        };
        let of_automation = |id: &str| {
            let parent = sessions.get(id).map(|session| &session.parent_session_id);
            is_queued(id)
                || parent
                    .is_some_and(|up| up.as_ref().map(SessionID::as_str).is_some_and(is_queued))
        };
        let mut panes = desktop.panes.iter();
        let any = desktop
            .panes
            .iter()
            .any(|pane| is_queued(pane.session_id.as_str()));
        any && panes.all(|pane| of_automation(pane.session_id.as_str()))
    }

    fn put_desktops(&self, desktops: &[Desktop], data: &mut CardData<'_>) {
        let launching = self.crew.iter().filter(|member| !member.retired);
        let launching = launching.filter_map(|member| member.launch_desktop.as_ref());
        let launching: HashSet<&str> = launching
            .map(|launch| launch.desktop_id.as_deref().unwrap_or_default())
            .collect();
        let mut desktop_of: HashMap<&str, &str> = HashMap::new();
        for desktop in desktops {
            let slot = desktop.shortcut_slot.max(0);
            let home = desktop.kind == "home";
            let empty = desktop.panes.is_empty() && !holds_tiles(desktop);
            let is_spare =
                empty && slot == 0 && (desktop.ephemeral || launching.contains(&desktop.id[..]));
            data.put("desktops", &desktop.id, json!({
                "id": desktop.id, "name": desktop_title(desktop, desktops), "home": home, "current": false, "empty": empty,
                "listed": !home && !self.runs_automations(desktop) && !is_spare,
                "order_key": desktop.order_key, "slot": slot,
            }));
            let panes = desktop.panes.iter();
            desktop_of.extend(panes.map(|pane| (pane.session_id.as_str(), &desktop.id[..])));
        }
        let mut placed: HashMap<&str, usize> = HashMap::new();
        for session in &self.sessions {
            if let Some(desktop) = desktop_of.get(session.id.as_str()).copied() {
                let order = placed.entry(desktop).or_default();
                *order += 1;
                let place = json!({"desktop": desktop, "order": *order});
                data.put("placements", session.id.as_str(), place);
            }
        }
    }
}

#[methods]
impl Daemon {
    pub async fn attn_card_data(self: &Arc<Self>, profile: &str, subjects: &[Value]) -> HeldData {
        let sessions = self.sessions_shown_in(profile, false).await;
        let asks = self.asks_shown_in(profile).await.into_iter();
        let (seeds, named_seeds) = self.card_seeds(profile, subjects).await;
        let facts = ModuleFacts {
            profile: profile.into(),
            harnesses: self.harness_names(),
            sessions: self.sessions_for_broadcast(sessions).await,
            crew: self.crew_for_profile(profile).await,
            asks: asks.filter(|ask| ask.reply.is_none()).collect(),
            seeds,
        };
        let settings = self.settings_snapshot(profile).await;
        let data = &mut CardData::new(self);
        facts.put_sessions(data);
        facts.put_garden(data);
        self.put_named_seeds(&named_seeds, data).await;
        self.put_answered_asks(profile, subjects, data).await;
        facts.put_crew(data);
        match self.store.for_profile(profile).arrangement_seq().await {
            Ok((_, desktops, _)) => facts.put_desktops(&desktops, data),
            Err(err) => self.logf(&format!(
                "Home Gateway: desktops of profile {profile}: {err}"
            )),
        }
        self.put_machines(&facts, data).await;
        let routines = self.put_automations(profile, subjects, data).await;
        self.put_bots(&facts, &routines, subjects, data).await;
        let exchanges: Vec<String> = subject_names(subjects, &["exchange"]).into_iter().collect();
        for exchange in self.bot_exchanges(profile, &exchanges).await {
            data.put("bot_exchanges", &exchange.id, &exchange);
        }
        self.put_pull_requests(data).await;
        self.put_programs(profile, data).await;
        for bed in self.beds_shown(profile).await {
            data.put(
                "beds",
                &bed.id,
                json!({"id": bed.id, "name": bed.name, "slug": bed.slug}),
            );
        }
        for (key, value) in &settings {
            data.put("settings", key, value);
        }
        for (id, name) in &facts.harnesses.0 {
            data.put("harnesses", id, json!({"name": name}));
        }
        for phone in self.phones_snapshot(profile).await.pairings {
            let shown = json!({"name": phone.name, "connected": phone.connected});
            data.put("phones", &phone.device_id, shown);
        }
        let unread = self.unread_notifications(profile).await;
        data.put("notifications", "unread", unread.unread_count);
        data.put("notifications", "critical", unread.unread_critical_count);
        if let Some(title) = unread.critical_title {
            data.put("notifications", "critical_title", title);
        }
        let dismissed = settings.get(&*WHATS_NEW_DISMISSED.key);
        let dismissed = dismissed.is_some_and(|release| release == whatsnew::RELEASE);
        data.put("app", "name", "attn");
        data.put("app", "tagline", "attention hub");
        data.put("app", "whats_new_release", whatsnew::RELEASE);
        data.put("app", "whats_new_banner", whatsnew::BANNER);
        data.put("app", "whats_new_dismissed", dismissed);
        data.put("app", "home_open", false);
        std::mem::take(&mut data.held)
    }

    /// The seeds that a card reads of the garden, then those that the subjects name, with the seeds below them.
    pub async fn card_seeds(
        self: &Arc<Self>,
        profile: &str,
        subjects: &[Value],
    ) -> (Vec<Seed>, Vec<Seed>) {
        let read = match self.read_garden(profile).await {
            Ok(read) => read,
            Err(err) => {
                if !err.is_undeclared() {
                    self.logf(&format!("Home Gateway: reading seeds for cards: {err}"));
                }
                return Default::default();
            }
        };
        let pinned = self.pinned_seeds(&read).await;
        let live = live_window(read.seeds(), read.plots(), &pinned);
        let mut named = Vec::new();
        for id in subject_names(subjects, &["seed"]) {
            named.extend(read.plots().in_plot(&id).into_iter().cloned());
        }
        (
            self.seeds_without_bodies(&read, &live).await,
            self.seeds_without_bodies(&read, &named).await,
        )
    }

    async fn put_named_seeds(self: &Arc<Self>, named: &[Seed], data: &mut CardData<'_>) {
        let answers = self.answers_of_seeds(named).await;
        let results = self.results_of_seeds(named).await;
        for seed in named {
            let answers = answers.iter().filter(|answer| answer.seed_id == seed.id);
            let answers: Vec<CardAnswer> = answers.map(CardAnswer::of).collect();
            let result = results.iter().find(|result| result.seed_id == seed.id);
            let shown = CardSeed {
                answers: (!answers.is_empty()).then_some(answers),
                result: result.map(|result| CardResult {
                    reader: result.reader.as_ref().map(SessionID::as_str),
                    told_at: result.told_at.as_deref(),
                }),
                ..CardSeed::of(seed)
            };
            data.put("seeds", &seed.id, shown);
        }
    }

    /// Gives the native view the answered asks that shown cards are about. `ui.ask` draws one; a script does not read
    /// them, because attn's own data documents only open asks.
    async fn put_answered_asks(&self, profile: &str, subjects: &[Value], data: &mut CardData<'_>) {
        for id in subject_names(subjects, &["ask"]) {
            let Ok(stored) = self.ask_shown_to(&id, profile).await else {
                continue;
            };
            if let Ok(shown) = self.read_ask(stored).await
                && shown.wire.reply.is_some()
            {
                data.put("asks_answered", &id, json!({"subject": shown.wire.subject}));
            }
        }
    }

    async fn put_machines(&self, facts: &ModuleFacts, data: &mut CardData<'_>) {
        data.put("machines", "local", json!({"reachable": true}));
        let hosts = facts
            .sessions
            .iter()
            .filter_map(|session| filled(&session.host));
        for host in hosts.collect::<HashSet<_>>() {
            let reachable = self.outpost_conn(host).await.is_ok();
            data.put("machines", host, json!({"reachable": reachable}));
        }
    }

    async fn put_bots(
        &self,
        facts: &ModuleFacts,
        routines: &HashMap<i64, String>,
        subjects: &[Value],
        data: &mut CardData<'_>,
    ) {
        let profile = &facts.profile[..];
        let asked_by = |session: &SessionID| {
            let asker = facts.sessions.iter().find(|s| s.id == *session)?;
            let of_routine = asker.routine.and_then(|routine| routines.get(&routine));
            (asker.bot.as_ref())
                .or(asker.worker_of.as_ref())
                .or(of_routine)
        };
        let named = subject_names(subjects, &["bot"]);
        let running = self.running_for_bots(profile).await;
        for (index, bot) in self.bots_for(profile).await.iter().enumerate() {
            let mut fields = as_fields(bot);
            fields.insert("index".into(), json!(index));
            let brought = |ask: &&Ask| asked_by(&ask.session_id) == Some(&bot.id);
            let asks = facts.asks.iter().filter(brought).count();
            fields.insert("open_asks".into(), json!(asks));
            let running = running.get(&bot.id).copied().unwrap_or_default();
            fields.insert("running".into(), json!(running));
            if named.contains(&bot.id) {
                let versions = self.store.for_profile(profile).bot_versions(&bot.id).await;
                let versions = versions.unwrap_or_else(|err| {
                    self.logf(&format!("bots: read the versions of {}: {err}", bot.id));
                    Vec::new()
                });
                fields.insert("versions".into(), json!(versions_wire(versions)));
                if let Some(chat) = self.chat_with_model(bot.session_id.as_str()).await {
                    data.put("chats", bot.session_id.as_str(), chat);
                }
                let about = |subject: &&Value| subject["bot"] == bot.id[..];
                let about: Vec<&Value> = subjects.iter().filter(about).collect();
                let changes = self.skill_changes_named(&bot.id, &about).await;
                if !changes.is_empty() {
                    fields.insert("skill_changes".into(), changes.into());
                }
                let whole_bot =
                    |subject: &&Value| subject["what"].is_null() && subject["routine"].is_null();
                if about.iter().any(whole_bot)
                    && let Ok(bot) = self.bot_named(profile, &bot.id).await
                {
                    fields.insert("skills".into(), json!(self.bot_skills_shown(&bot).await));
                }
                let of_memory = |subject: &&Value| subject["what"] == "memory";
                if (about.iter()).any(|subject| whole_bot(subject) || of_memory(subject))
                    && let Ok(bot) = self.bot_named(profile, &bot.id).await
                {
                    fields.insert("memory".into(), json!(self.bot_memory_shown(&bot).await));
                }
            }
            data.put("bots", &bot.id, fields);
        }
    }

    /// A chat with its model, in the words of the desktop app's composer. None while it names no model.
    async fn chat_with_model(&self, session: &str) -> Option<Map<String, Value>> {
        let head = async { self.open_chat_log().await?.chat(session).head().await };
        let head = head.await.inspect_err(|err| {
            self.logf(&format!(
                "Home Gateway: read the model of chat {session}: {err}"
            ));
        });
        let head = head.ok()?;
        let used = current_model(&head.desired, &head.applied)?;
        let model = used.model.as_deref()?;
        let label = match used.effort.as_deref() {
            Some(effort) => format!("{model} · {effort}"),
            None => model.into(),
        };
        let mut chat = as_fields(&used);
        chat.insert("label".into(), json!(label));
        Some(chat)
    }

    async fn skill_changes_named(&self, bot: &str, subjects: &[&Value]) -> Map<String, Value> {
        let mut changes = Map::new();
        for subject in subjects {
            let (skill, version) = (subject["skill"].as_str(), subject["version"].as_i64());
            if let (Some(skill), Some(version)) = (skill, version)
                && let Some(change) = self.bot_skill_change(bot, skill, version).await
            {
                changes.insert(format!("{skill}/{version}"), json!(change));
            }
        }
        changes
    }

    /// Returns the bot of each routine.
    async fn put_automations(
        &self,
        profile: &str,
        subjects: &[Value],
        data: &mut CardData<'_>,
    ) -> HashMap<i64, String> {
        let mut routines = HashMap::new();
        let definitions = match self.automations_asked(profile, &[]).await {
            Ok(definitions) => definitions,
            Err(err) => {
                self.logf(&format!(
                    "automations: read those of profile {profile}: {err}"
                ));
                return routines;
            }
        };
        let named = subject_names(subjects, &["automation", "routine"]);
        for definition in definitions {
            let id = definition.id;
            let mut fields = match self.automation_state(&definition).await {
                Ok(state) => {
                    routines.extend(state.bot.clone().map(|bot| (id, bot)));
                    as_fields(&state)
                }
                Err(err) => {
                    self.logf(&format!("automations: read the state of {id}: {err}"));
                    continue;
                }
            };
            if named.contains(&id.to_string()) {
                let versions = self.automation_version_views(id).await;
                let versions = versions.map(|versions| json!(versions));
                let versions = versions.unwrap_or_else(|err| {
                    self.logf(&format!("automations: read the versions of {id}: {err}"));
                    Value::Null
                });
                fields.insert("versions".into(), versions);
            }
            data.put("automations", &id.to_string(), fields);
        }
        routines
    }

    async fn put_programs(&self, profile: &str, data: &mut CardData<'_>) {
        let sources = match self.running_modules(profile).await {
            Ok(sources) => sources,
            Err(err) => return self.logf(&format!("modules of profile {profile}: {err}")),
        };
        for source in sources {
            let programs = self.module_programs_event(profile, &source).await.programs;
            for shown in programs {
                let (module, program) = (&source.name, &shown.program);
                let key = format!("{module}/{program}");
                let shown = json!({"module": module, "program": program, "state": shown.state});
                data.put("programs", &key, shown);
            }
        }
    }

    async fn put_pull_requests(&self, data: &mut CardData<'_>) {
        if let Some(off) = off_reason() {
            return data.put("pull_requests_meta", "polling_off", off);
        }
        let repos = self.store.repo_states().await.into_iter();
        let muted_repos = repos.filter(|repo| repo.muted).map(|repo| repo.repo);
        let muted_repos: HashSet<String> = muted_repos.collect();
        let authors = self.store.author_states().await.into_iter();
        let muted_authors = authors.filter(|author| author.muted);
        let muted_authors: HashSet<String> = muted_authors.map(|author| author.author).collect();
        let mut active = self.store.prs("").await;
        active.retain(|pr| {
            !pr.muted && !muted_repos.contains(&pr.repo) && !muted_authors.contains(&pr.author)
        });
        let mut hosts: HashMap<&str, HashSet<&str>> = HashMap::new();
        for pr in active.iter().filter(|pr| !pr.host.is_empty()) {
            hosts.entry(&pr.repo).or_default().insert(&pr.host);
        }
        for (index, pr) in active.iter().enumerate() {
            let names_host = hosts.get(&pr.repo[..]).is_some_and(|hosts| hosts.len() > 1);
            data.put(
                "pull_requests",
                &pr.id,
                card_pull_request(index, pr, names_host),
            );
        }
    }
}
