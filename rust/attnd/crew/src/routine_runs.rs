use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use attn_asks::automation::{WorkRequest, Zone};
use attn_documents::bot::{Bot, INSTRUCTIONS};
use attn_foundation::command::HandlerError;
use attn_foundation::statemarker;
use attn_garden::garden::closed;
use attn_harness::chatlog::{
    Chat, Data, Entry, HANDED_ENTRY, InputState, Log, NEWEST, NoticeEvent, Outcome,
};
use attn_harness::harness::{Choice, Kind, Refused};
use attn_protocol::{
    ChatFrom, ProfileID, SessionID, SessionKind, SessionState, SpawnSessionMessage,
};
use attn_rt::bus::Event;
use attn_rt::{BoxFuture, CancelCtx, gojson, pausepoint};
use attn_session_monitor::{Delivery, InputError, Placement, ROUTINE_RESULT, ROUTINE_RUN, Stage};
use attn_store::{
    AUTOMATION_CANCEL_REASON_ROUTINE_CHAT_BUSY, AutomationRun, RoutineChat, SkippedRuns, StoreError,
};
use attn_transcript::prompts::render_text;
use serde::Deserialize;
use uuid::Uuid;

use crate::automations_broadcast::automation_changed;
use crate::bots::{BOT_CHANGE_SCREEN, BOTS_MODULE};
use crate::joined;
use crate::prelude::*;
use crate::routine_cards::RunFailure;
use crate::routines::home_zone;
use attnd_base::crew::filled;
use attnd_base::crew::routine_cards::could_not_finish;
use attnd_base::crew::routine_runs::EndedRun;
use attnd_base::daemon::facts::{AUTOMATION_CHANGED, SESSION_STATE_CHANGED};
use attnd_base::pausepoints;
use attnd_base::sessions::spawn_pipeline::SpawnPolicy;
use attnd_macros::methods;
use attnd_state::crew::routine_runs::RoutineHandoffs;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;
use attnd_state::daemon::steps::Step;

const TALK_PAGE: i64 = 64;

const EXCERPT_MARKER: &str = "…";

// OpenBot hands a routine the same 40 messages, 8,000 characters and 2,000 per message
// (src/backend/agent/handoff-history.ts:12-13 at 90d4bb5d61b8). The excerpts measured in the trial of the run's prompt
// were 0 to 1,380 characters long.
const EXCERPT_MESSAGES: usize = 40;

const EXCERPT_CHARS: usize = 8_000;

const EXCERPT_MESSAGE_CHARS: usize = 2_000;

const HANDOFF_TIMER: &str = "routineHandoff";

/// The routines to settle: those of a chat, those of a bot, or all.
enum Settled {
    InChat(SessionID),
    OfBot(String),
    All,
}

impl Settled {
    pub fn holds(&self, chat: &RoutineChat) -> bool {
        match self {
            Settled::InChat(session) => chat.session == *session,
            Settled::OfBot(bot) => chat.bot == *bot,
            Settled::All => true,
        }
    }
}

pub fn register(f: &mut Features) {
    f.reactions
        .on([SESSION_STATE_CHANGED], |d, event| async move {
            d.settle_changed_chat(&event).await;
        });
    f.step(Step::SettleAllRoutines, |d, _| async move {
        let settling = d.clone().settle_routines(Settled::All);
        d.life.go("settleAllRoutines", settling);
        Ok(())
    });
}

/// A line in the list of a routine's runs.
pub enum RunLine {
    Ran(AutomationRun),
    Skipped(SkippedRuns),
}

pub(super) const SKIPPED: &str = "skipped";

pub(super) fn skipped_words(count: i64) -> String {
    let times = match count {
        1 => String::new(),
        count => format!(" {count} times"),
    };
    format!("Skipped{times}: the previous run hadn't finished")
}

fn routine_prompt(run: &str) -> String {
    format!("{ROUTINE_RUN}/{run}")
}

fn routine_source(routine: i64, name: &str) -> ChatFrom {
    ChatFrom {
        kind: attn_protocol::ChatFromKind::Automation,
        id: Some(routine.to_string()),
        name: name.into(),
        session: None,
    }
}

/// An instant that an entry holds in milliseconds.
pub(super) fn said_time(millis: i64) -> SystemTime {
    let since = Duration::from_millis(millis.unsigned_abs());
    match millis < 0 {
        true => UNIX_EPOCH - since,
        false => UNIX_EPOCH + since,
    }
}

/// Words of a chat, or a note on them, at the place of an entry.
#[derive(Clone, Default)]
pub struct TalkPart {
    pub seq: i64,
    pub text: String,
}

/// The newest part of a bot's chat, newest first, and the entry of each change's card that it passes by the version of the
/// instructions that the change made.
#[derive(Default)]
struct Talk {
    said: Vec<TalkPart>,
    instructions: HashMap<i64, i64>,
}

impl Talk {
    /// The version of the bot's instructions when the oldest message was said, None when no change came after it.
    fn instructions_at_start(&self) -> Option<i64> {
        let oldest = self.said.last()?.seq;
        let later = self.instructions.iter().filter(|(_, seq)| **seq > oldest);
        later.map(|(version, _)| version - 1).min()
    }
}

/// What was said in the bot's chat after `since`, as far as a run's prompt takes it.
async fn newest_talk(bot_chat: &Chat, since: i64) -> Result<Talk, HandlerError> {
    let mut talk = Talk::default();
    let mut held = bot_chat.speech().await?.holds_words();
    let mut texts = bot_chat.open_texts().await?;
    let (mut room, mut before) = (EXCERPT_CHARS, NEWEST);
    loop {
        let page = bot_chat.page(before, TALK_PAGE).await?;
        for entry in page.entries.iter().rev() {
            let at = said_at(&entry.data);
            if at > 0 && at <= since {
                return Ok(talk);
            }
            if let Some(version) = instructions_version(&entry.data) {
                talk.instructions.insert(version, entry.seq);
            }
            if let Data::End(_) = &*entry.data {
                held = false;
                texts = bot_chat.texts_until(entry).await?;
            }
            let text = talk_line(&entry.data);
            let folds = held || !texts.message(entry);
            if text.is_empty() || folds && matches!(*entry.data, Data::Assistant(_)) {
                continue;
            }
            let size = text.chars().count() + 1;
            if talk.said.len() == EXCERPT_MESSAGES || size > room {
                return Ok(talk);
            }
            room -= size;
            talk.said.push(TalkPart {
                seq: entry.seq,
                text,
            });
        }
        match page.entries.first() {
            Some(oldest) if page.entries.len() as i64 == TALK_PAGE => before = oldest.seq,
            _ => return Ok(talk),
        }
    }
}

/// The version of the bot's instructions that the change of a card made.
fn instructions_version(data: &Data) -> Option<i64> {
    #[derive(Default, Deserialize)]
    #[serde(default)]
    struct Changed {
        what: String,
        version: i64,
    }
    let Data::Card(card) = data else {
        return None;
    };
    if card.module != BOTS_MODULE || card.screen != BOT_CHANGE_SCREEN {
        return None;
    }
    let changed: Changed = gojson::parse(card.subject.text().as_bytes()).ok()?;
    (changed.what == INSTRUCTIONS).then_some(changed.version)
}

/// 0 for what is not said.
fn said_at(data: &Data) -> i64 {
    match data {
        Data::User(said) => said.at,
        Data::Attn(said) => said.at,
        Data::Assistant(said) => said.at,
        Data::End(end) => end.at,
        _ => 0,
    }
}

fn talk_line(data: &Data) -> String {
    let (speaker, text) = match data {
        Data::User(said) => ("User: ", said.text.clone()),
        Data::Assistant(said) => ("You: ", statemarker::strip(&said.text)),
        _ => return String::new(),
    };
    let text = text.trim();
    if text.is_empty() {
        return String::new();
    }
    if text.chars().count() <= EXCERPT_MESSAGE_CHARS {
        return format!("{speaker}{text}");
    }
    let kept = EXCERPT_MESSAGE_CHARS - EXCERPT_MARKER.chars().count();
    let kept: String = text.chars().take(kept).collect();
    format!("{speaker}{kept}{EXCERPT_MARKER}")
}

/// The parts that say something, oldest first.
fn in_place(parts: impl Iterator<Item = TalkPart>) -> String {
    let mut parts: Vec<TalkPart> = parts.filter(|part| !part.text.is_empty()).collect();
    parts.sort_by_key(|part| part.seq);
    let texts: Vec<String> = parts.into_iter().map(|part| part.text).collect();
    texts.join("\n")
}

#[methods]
impl EndedRun {
    /// Whether the run reported in an earlier turn and this one, such as after a worker's result, only brought no news.
    fn adds_nothing_to(&self, earlier: &[EndedRun]) -> bool {
        let earlier = earlier.iter().find(|other| other.run.id == self.run.id);
        let had = earlier.map_or(self.run.outcome.as_str(), |other| other.outcome.as_str());
        self.outcome == Outcome::NO_REPLY && had == Outcome::ANSWERED.as_str()
    }

    fn newly_failed(&self) -> bool {
        let announced = &self.run.outcome;
        let unannounced = announced.is_empty() || announced == Outcome::INTERRUPTED.as_str();
        unannounced && could_not_finish(&self.outcome)
    }

    fn failure(&self, home: &Zone) -> RunFailure {
        match self.never_began {
            true => RunFailure::NotStarted(self.end.said().into()),
            false => RunFailure::CouldNotFinish(self.line(home)),
        }
    }
}

/// What a run reported to its bot, and its last words.
async fn said_in_run(record: &Chat, end: i64) -> Result<(String, String), HandlerError> {
    let (mut report, mut words, mut before) = (String::new(), String::new(), end);
    loop {
        let page = record.page(before, TALK_PAGE).await?;
        for entry in page.entries.iter().rev() {
            match &*entry.data {
                Data::End(_) => return Ok((report, words)),
                Data::Notice(notice) if notice.event == NoticeEvent::REPORTED => {
                    report = notice.text.clone();
                }
                Data::Assistant(said) if words.is_empty() => {
                    words = statemarker::strip(&said.text).trim().into();
                }
                _ => {}
            }
        }
        match page.entries.first() {
            Some(oldest) if page.entries.len() as i64 == TALK_PAGE => before = oldest.seq,
            _ => return Ok((report, words)),
        }
    }
}

fn failed_to_start(entry: Option<&Entry>) -> bool {
    let end = entry.map(|entry| &*entry.data);
    matches!(end, Some(Data::End(end)) if end.not_started && end.outcome == Outcome::FAILED)
}

#[methods]
impl Daemon {
    /// Gives the run's prompt to the chat of its routine, which it starts when the routine has none.
    pub(super) async fn deliver_routine_run(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        run: &AutomationRun,
        request: &WorkRequest,
    ) -> Result<(), HandlerError> {
        self.bots_refusal()?;
        self.refuse_disabled_automation(request.definition_id)
            .await?;
        let definition = self
            .store
            .for_profile(&run.profile_id)
            .automation_definition(request.definition_id)
            .await?;
        let definition = definition.ok_or("the routine was removed")?;
        let bot = self.bot_with_id(&request.bot).await?;
        let bot = bot.ok_or("the bot was removed")?;
        let log = self.open_chat_log().await?;
        let (session, open) = self.routine_chat_for(run).await?;
        let record = log.chat(session.as_str());
        let placed = record.inputs_with_prefix(&routine_prompt(&run.id)).await?;
        if !placed.is_empty() {
            return self.routine_run_delivered(run).await;
        }
        if open && self.routine_run_goes_on(&session).await {
            return self.cancel_routine_run(run).await;
        }
        let now = self.clock.now();
        self.store
            .set_automation_run_session(&run.id, &session, now)
            .await?;
        if open {
            self.match_bot_chat(ctx, &log, &session, &bot.session_id)
                .await?;
        } else if let Err(err) = self
            .start_routine_chat(&log, &session, &bot, &definition.name)
            .await
        {
            let (nowhere, now) = (SessionID::default(), self.clock.now());
            let taken_back = self
                .store
                .set_automation_run_session(&run.id, &nowhere, now)
                .await;
            let mut failures = vec![err];
            failures.extend(taken_back.err().map(HandlerError::from));
            return joined(failures);
        }
        let (talk, instructions) = self
            .talk_since_last_run(&log, session.as_str(), definition.id)
            .await?;
        let due = self.routine_run_due(run).await;
        let text = render_text(
            "automation",
            "routine-run",
            &[
                ("definition", &definition.name),
                ("due", &home_zone().await.due_text(due)),
                ("newest", &talk),
                ("brief", request.prompt.trim()),
            ],
        );
        let mut prompt =
            Delivery::maintenance(ROUTINE_RUN, &run.id, &text, Placement::AtTurnBoundary);
        prompt.from = Some(routine_source(definition.id, &definition.name));
        prompt.bot_instructions = Some(instructions);
        let attempt = self.place_delivery(ctx, session.as_str(), &prompt).await;
        if attempt.stage == Stage::Placed {
            pausepoint::at(pausepoints::ROUTINE_PROMPT_PLACED).await;
            return self.routine_run_delivered(run).await;
        }
        match attempt.err {
            Some(InputError::SessionStopped(_) | InputError::SessionClosing) => {
                self.cancel_routine_run(run).await
            }
            Some(err) if err.is_target_running_turn() => self.cancel_routine_run(run).await,
            Some(err) => Err(err.into()),
            None => Ok(()),
        }
    }

    /// Whether the newest run of the chat goes on: a turn is under way there, or an open worker has a seed to finish.
    async fn routine_run_goes_on(&self, chat: &SessionID) -> bool {
        if self.chat_works(chat.as_str()).await {
            return true;
        }
        let dispatches = self.dispatches().await;
        for worker in self.open_workers_below(chat.as_str()).await {
            let Some(seed) = dispatches.records.crowns.get(&worker) else {
                continue;
            };
            match self.read_seed(seed).await {
                Ok((seed, _)) if !closed(&seed.status) => return true,
                Ok(_) => {}
                Err(err) => self.logf(&format!("routines: read the seed of {worker}: {err}")),
            }
        }
        false
    }

    /// The newest `limit` runs of a routine that started or failed, newest first, with the skipped times between them.
    pub(super) async fn routine_run_lines(
        &self,
        routine: i64,
        limit: i64,
    ) -> Result<Vec<RunLine>, StoreError> {
        let mut skipped = self
            .store
            .skipped_routine_runs(routine, limit)
            .await?
            .into_iter()
            .peekable();
        let mut runs = self.store.routine_runs(routine, limit).await?;
        if let Some(newest) = runs.first_mut()
            && self.routine_run_goes_on(&newest.session_id).await
        {
            newest.outcome.clear();
            newest.line.clear();
        }
        let mut lines = Vec::new();
        for (newer, run) in runs.into_iter().enumerate() {
            lines.extend(
                skipped
                    .next_if(|times| times.below == newer)
                    .map(RunLine::Skipped),
            );
            lines.push(RunLine::Ran(run));
        }
        lines.extend(skipped.map(RunLine::Skipped));
        Ok(lines)
    }

    async fn routine_run_delivered(&self, run: &AutomationRun) -> Result<(), HandlerError> {
        let now = self.clock.now();
        self.store
            .mark_automation_run_delivered(&run.id, now, automation_changed(run.definition_id))
            .await?;
        self.announce_committed().await;
        Ok(())
    }

    async fn cancel_routine_run(self: &Arc<Self>, run: &AutomationRun) -> Result<(), HandlerError> {
        let why = "the previous run hadn't finished";
        self.cancel_automation_run(run, AUTOMATION_CANCEL_REASON_ROUTINE_CHAT_BUSY, why)
            .await
    }

    /// The chat that takes the run, and whether it is open.
    async fn routine_chat_for(
        &self,
        run: &AutomationRun,
    ) -> Result<(SessionID, bool), HandlerError> {
        let store = self.store.for_profile(&run.profile_id);
        if !run.session_id.is_empty() {
            let open = store.session(run.session_id.as_str()).await.is_some();
            return Ok((run.session_id.clone(), open));
        }
        if let Some(chat) = self.store.routine_chat_of(run.definition_id).await?
            && store.session(chat.session.as_str()).await.is_some()
        {
            return Ok((chat.session, true));
        }
        Ok((SessionID::new(Uuid::new_v4().to_string()), false))
    }

    async fn start_routine_chat(
        self: &Arc<Self>,
        log: &Log,
        session: &SessionID,
        bot: &Bot,
        name: &str,
    ) -> Result<(), HandlerError> {
        let desired = log.chat(&bot.session_id).head().await?.desired;
        let agent = match desired.harness.is_empty() {
            true => self.agent_of(&bot.session_id).await,
            false => desired.harness.to_string(),
        };
        let effort = match self.facts_or_none(&agent, Kind::Chat).options.effort_pin {
            true => filled(&desired.effort),
            false => None,
        };
        let message = SpawnSessionMessage {
            id: session.clone(),
            cwd: self.bot_folder(bot).await,
            profile_id: ProfileID::new(&bot.profile_id),
            kind: Some(SessionKind::Chat),
            agent,
            effort,
            cols: 80,
            rows: 24,
            label: Some(name.into()),
            ..SpawnSessionMessage::default()
        };
        let policy = SpawnPolicy {
            off_desktop: true,
            recorded_model: desired.model,
            ..SpawnPolicy::default()
        };
        Box::pin(self.run_spawn_pipeline(message, policy, None)).await?;
        self.clone().push_monitor_policies().await;
        Ok(())
    }

    /// Gives the routine's chat the harness, the model and the effort that the bot's own chat has.
    async fn match_bot_chat(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        log: &Log,
        session: &SessionID,
        bot_chat: &str,
    ) -> Result<(), HandlerError> {
        self.sync_chat_desired(session.as_str(), Refused::StartsAgain)
            .await;
        let mut chosen = Vec::new();
        for chat in [bot_chat, session.as_str()] {
            let desired = log.chat(chat).head().await?.desired;
            chosen.push(Choice {
                harness: desired.harness,
                model: desired.model.into(),
                effort: desired.effort,
            });
        }
        let (current, mut wanted) = (chosen.remove(1), chosen.remove(0));
        if wanted.harness.is_empty() {
            return Ok(());
        }
        if !self
            .facts_or_none(&wanted.harness, Kind::Chat)
            .options
            .effort_pin
        {
            wanted.effort.clear();
        }
        if wanted == current {
            return Ok(());
        }
        self.match_chat_model(ctx, session.as_str(), wanted.clone())
            .await?;
        self.switch_chat(ctx, session.as_str(), &wanted).await
    }

    /// The newest part of the bot chat, with what others changed in the routine and in the bot's instructions, and the
    /// version of the instructions that it tells of.
    async fn talk_since_last_run(
        &self,
        log: &Log,
        routine_chat: &str,
        routine: i64,
    ) -> Result<(String, i64), HandlerError> {
        let bot = self.bot_running(routine_chat).await;
        let bot = bot.ok_or("the bot was removed")?;
        let (runs, bot_chat) = (log.chat(routine_chat), log.chat(&bot.session_id));
        let handed = format!("{HANDED_ENTRY}{ROUTINE_RUN}/");
        let (mut since, mut had) = (0, None);
        if let Some(last) = runs.entry_before(NEWEST, &handed).await? {
            since = said_at(&last.data);
            had = runs.bot_told(Some(last.seq)).await?.instructions;
        }
        let talk = newest_talk(&bot_chat, since).await?;
        let changed = self
            .others_changed_routine(&bot_chat, routine, since)
            .await?;
        let had = had.or_else(|| talk.instructions_at_start());
        let (text, newest) = self.others_changed_instructions(&bot, had).await?;
        let seq = talk.instructions.get(&newest).copied().unwrap_or_default();
        let notes = [changed, TalkPart { seq, text }];
        let parts = talk.said.into_iter().chain(notes);
        Ok((in_place(parts), bot.instructions_version))
    }

    async fn settle_changed_chat(self: &Arc<Self>, event: &Event) {
        let session = SessionID::new(&event.subject);
        let policy = self.policy_of(session.as_str());
        if policy.routine {
            let core = self.session_event_core(event).await;
            if core.is_some_and(|core| core.state == SessionState::Working) {
                let (starting, started) = (self.clone(), session.clone());
                self.life.go("routineAgentStarted", async move {
                    starting.routine_agent_started(started.as_str()).await;
                });
            }
            let settling = self.clone().settle_routines(Settled::InChat(session));
            self.life.go("settleRoutineChat", settling);
        } else if policy.bot {
            let settling = self.clone();
            self.life.go("settleBotRoutines", async move {
                if let Some(bot) = settling.bot_of_session(session.as_str()).await {
                    settling.settle_routines(Settled::OfBot(bot.id)).await;
                }
            });
        }
    }

    fn settle_routines(self: Arc<Self>, which: Settled) -> BoxFuture<()> {
        Box::pin(async move {
            if !self.role.active() {
                return;
            }
            let mut handoffs = self.crew.handoffs.lock().await;
            let chats = match self.store.routine_chats().await {
                Ok(chats) => chats,
                Err(err) => {
                    self.logf(&format!("routines: read the routine chats: {err}"));
                    return;
                }
            };
            for chat in chats.iter().filter(|chat| which.holds(chat)) {
                if let Err(err) = self.settle_routine(&mut handoffs, chat).await {
                    let routine = chat.routine;
                    self.logf(&format!("routines: settle the runs of {routine}: {err}"));
                }
            }
        })
    }

    /// Hands the bot the result of each run that ended in the chat, tells of the failed ones and saves how they ended. The
    /// chat is settled up to the first result that the bot has still to take.
    async fn settle_routine(
        self: &Arc<Self>,
        handoffs: &mut RoutineHandoffs,
        chat: &RoutineChat,
    ) -> Result<(), HandlerError> {
        let ctx = self.life.ctx();
        let log = self.open_chat_log().await?;
        let record = log.chat(chat.session.as_str());
        let mut settled = handoffs
            .settled
            .get(&chat.session)
            .copied()
            .unwrap_or_default();
        let ends = record.ends(settled).await?.entries;
        if ends.is_empty() {
            return Ok(());
        }
        let bot = self.bot_with_id(&chat.bot).await?;
        let mut newest: Vec<EndedRun> = Vec::new();
        let mut owing = false;
        for entry in &ends {
            if let Some(ended) = self.ended_run_at(&record, entry).await? {
                if let Some(bot) = bot.as_ref().filter(|_| !ended.report.is_empty()) {
                    let handed = self
                        .hand_routine_result(ctx, handoffs, &log, chat, bot, &ended)
                        .await?;
                    owing |= !handed;
                }
                if !ended.adds_nothing_to(&newest) {
                    newest.retain(|other| other.run.id != ended.run.id);
                    newest.push(ended);
                }
            }
            if !owing {
                settled = entry.seq;
            }
        }
        let home = home_zone().await;
        for ended in newest.iter().filter(|ended| ended.newly_failed()) {
            let Some(bot) = &bot else {
                break;
            };
            pausepoint::at(pausepoints::ROUTINE_RUN_FAILING).await;
            let failure = ended.failure(&home);
            self.announce_failed_run(bot, &ended.definition, &ended.run, failure)
                .await?;
            pausepoint::at(pausepoints::ROUTINE_RUN_ANNOUNCED).await;
        }
        self.record_routine_outcomes(&newest, &home).await?;
        handoffs.settled.insert(chat.session.clone(), settled);
        Ok(())
    }

    /// The run of a routine that ended at the entry, or None for the end of anything else.
    async fn ended_run_at(
        &self,
        record: &Chat,
        entry: &Entry,
    ) -> Result<Option<EndedRun>, HandlerError> {
        let Data::End(end) = &*entry.data else {
            return Ok(None);
        };
        let started = format!("{HANDED_ENTRY}{ROUTINE_RUN}/");
        let Some(prompt) = record.entry_before(entry.seq, &started).await? else {
            return Ok(None);
        };
        let id = prompt.id.strip_prefix(&started).unwrap_or(&prompt.id);
        let Some(run) = self
            .store
            .across_profiles("look up ended routine run from chat log entry")
            .automation_run(id)
            .await?
        else {
            return Ok(None);
        };
        let definition = self
            .store
            .for_profile(&run.profile_id)
            .automation_definition_including_deleted(run.definition_id)
            .await?;
        let Some(definition) = definition else {
            return Ok(None);
        };
        let never_began =
            end.not_started && failed_to_start(record.ends(prompt.seq).await?.entries.first());
        let (report, words) = said_in_run(record, entry.seq).await?;
        let outcome = match end.outcome.completed() {
            true if report.is_empty() => Outcome::NO_REPLY,
            true => Outcome::ANSWERED,
            false => end.outcome.clone(),
        };
        Ok(Some(EndedRun {
            run,
            definition,
            end: end.clone(),
            outcome,
            report,
            words,
            never_began,
        }))
    }

    async fn record_routine_outcomes(
        &self,
        newest: &[EndedRun],
        home: &Zone,
    ) -> Result<(), HandlerError> {
        let mut written = false;
        for ended in newest {
            let (run, at) = (&ended.run, said_time(ended.end.at));
            if !run.outcome.is_empty() && run.ended_at == Some(at) {
                continue;
            }
            let (outcome, line) = (ended.outcome.as_str(), ended.line(home));
            let facts = vec![Event::new(
                AUTOMATION_CHANGED,
                &run.definition_id.to_string(),
            )];
            self.store
                .set_automation_run_outcome(&run.id, outcome, &line, at, self.clock.now(), facts)
                .await?;
            written = true;
        }
        if written {
            self.announce_committed().await;
        }
        Ok(())
    }

    /// Whether the bot has the result. One that it has not taken yet is offered again when its chat changes.
    async fn hand_routine_result(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        handoffs: &mut RoutineHandoffs,
        log: &Log,
        chat: &RoutineChat,
        bot: &Bot,
        ended: &EndedRun,
    ) -> Result<bool, HandlerError> {
        let key = format!("{}/{}/", ended.run.id, ended.end.at);
        let offered = log
            .chat(&bot.session_id)
            .inputs_with_prefix(&format!("{ROUTINE_RESULT}/{key}"))
            .await?;
        for note in &offered {
            if note.state == InputState::STORED {
                return Ok(false);
            }
            if note.state != InputState::WITHDRAWN {
                return Ok(true);
            }
        }
        pausepoint::at(pausepoints::ROUTINE_RESULT_HANDING).await;
        let due = self.routine_run_due(&ended.run).await;
        let text = render_text(
            "automation",
            "routine-result",
            &[
                ("definition", &chat.name),
                ("at", &home_zone().await.clock(due)),
                ("session", chat.session.as_str()),
                ("report", &ended.report),
            ],
        );
        let key = format!("{key}{}", offered.len() + 1);
        let mut note =
            Delivery::maintenance(ROUTINE_RESULT, &key, &text, Placement::AtTurnBoundary);
        note.from = Some(ChatFrom {
            session: Some(chat.session.clone()),
            ..routine_source(chat.routine, &chat.name)
        });
        let attempt = self.place_delivery(ctx, &bot.session_id, &note).await;
        pausepoint::at(pausepoints::ROUTINE_RESULT_PLACED).await;
        if let Some(delay) = attempt.err.as_ref().and_then(InputError::retry_delay) {
            self.settle_routines_after(handoffs, &bot.id, delay);
        }
        if attempt.stage == Stage::Failed {
            let (run, name) = (&ended.run.id, &bot.name);
            let why = attempt.err.map(|err| err.to_string()).unwrap_or_default();
            return Err(format!("hand the result of run {run} to {name}: {why}").into());
        }
        Ok(false)
    }

    fn settle_routines_after(
        self: &Arc<Self>,
        handoffs: &mut RoutineHandoffs,
        bot: &str,
        delay: Duration,
    ) {
        let settling = self.clone();
        let which = Settled::OfBot(bot.into());
        let retry = self
            .life
            .after_func(&self.clock, HANDOFF_TIMER, delay, move || {
                settling.settle_routines(which)
            });
        handoffs.retries.insert(bot.into(), retry);
    }
}
