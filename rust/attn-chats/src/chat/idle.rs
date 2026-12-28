use std::ops::ControlFlow;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use attn_foundation::setting::{
    self, CHAT_IDLE_COMPACTION, CHAT_IDLE_COMPACTION_BEFORE_CACHE_EXPIRES,
    CHAT_IDLE_COMPACTION_ENABLED, CHAT_IDLE_COMPACTION_ON_RETURN,
};
use attn_harness::Error;
use attn_harness::chatlog::{self, Batch, CompactTrigger, Data, End, Input, InputChange};
use attn_harness::harness::{CHAT_COMPACT_TIMER, TurnUse};
use attn_rt::CancelCtx;
use attn_rt::clock::FuncTimer;

use super::model::from_model;
use super::{Chat, PAGE_SIZE, State, at_millis, attn_author};

/// The least context size for idle compaction and compaction before a stale message.
/// Receipt: T3 COMPACTION_SUGGESTION_MIN_TOKENS (packages/shared/src/claudeCompaction.ts), matching Claude Code's
/// idleCompaction default of 200,000 tokens.
const IDLE_COMPACT_MIN_TOKENS: i64 = 200_000;

/// How long before cache expiry attn compacts an idle chat.
/// Receipt: T3 LEAD_MS (IdleCompaction.ts); attn's agent restart takes about 0.49 s (IDLE_AFTER receipt), so 2 minutes
/// is a tripwire margin that resumes and compacts while the cache is still warm.
const IDLE_COMPACT_LEAD: Duration = Duration::from_mins(2);

#[derive(Clone, Debug, Default)]
pub(super) struct IdleFacts {
    pub end: End,
    pub compacted: bool,
    pub idle: bool,
    pub model: String,
}

impl IdleFacts {
    /// When the prompt cache of a chat worth compacting expires.
    fn cache_expires(&self) -> Option<SystemTime> {
        let used = self.end.context.map_or(0, |context| context.used);
        let compacts = self.idle
            && !self.compacted
            && self.end.outcome.completed()
            && used >= IDLE_COMPACT_MIN_TOKENS
            && self.end.cache_expires_at > 0;
        compacts.then(|| at_millis(self.end.cache_expires_at))
    }
}

pub(super) fn idle_compaction(
    facts: &IdleFacts,
    mode: &str,
    now: SystemTime,
) -> Option<SystemTime> {
    let switched =
        !facts.model.is_empty() && !facts.end.model.is_empty() && facts.model != facts.end.model;
    if mode != CHAT_IDLE_COMPACTION_BEFORE_CACHE_EXPIRES || switched {
        return None;
    }
    let expires = facts.cache_expires().filter(|expires| *expires > now)?;
    Some((expires - IDLE_COMPACT_LEAD).max(now))
}

fn compacts_on_return(mode: &str) -> bool {
    mode == CHAT_IDLE_COMPACTION_BEFORE_CACHE_EXPIRES || mode == CHAT_IDLE_COMPACTION_ON_RETURN
}

pub(super) fn return_compaction(facts: &IdleFacts, mode: &str, now: SystemTime) -> bool {
    let expires = facts.cache_expires();
    compacts_on_return(mode) && expires.is_some_and(|expires| expires <= now)
}

#[derive(Default)]
struct IdleRead {
    facts: IdleFacts,
    end_seq: i64,
}

/// The timer that compacts a chat before its cache expires, for the run that ended at that entry.
pub(super) struct CompactTimer {
    timer: FuncTimer,
    end_seq: i64,
    at: SystemTime,
}

/// The newest end of a run, with its entry, unless a run is open.
#[derive(Default)]
pub(super) struct IdleEnd {
    pub end: End,
    pub seq: i64,
    pub open: bool,
    pub compacted: bool,
}

pub(super) async fn last_idle_end(log: &chatlog::Chat) -> Result<IdleEnd, Error> {
    let mut last = IdleEnd::default();
    let mut found = false;
    let mut compacted_before = false;
    let mut before = 0;
    loop {
        let page = log.page(before, PAGE_SIZE).await?;
        let read = page.entries.iter().rev().try_for_each(|entry| {
            match &*entry.data {
                _ if entry.is_sent_alone() => {}
                Data::End(end) if !found => {
                    (last.end, last.seq, found) = (end.clone(), entry.seq, true);
                }
                Data::Notice(notice) if !found => last.compacted |= notice.compaction.is_some(),
                data if !found => {
                    if data.in_run() {
                        last.open = true;
                        return ControlFlow::Break(());
                    }
                }
                Data::End(_) => {
                    last.compacted |= compacted_before;
                    return ControlFlow::Break(());
                }
                Data::User(_) | Data::Attn(_) => return ControlFlow::Break(()),
                Data::Notice(notice) => compacted_before |= notice.compaction.is_some(),
                _ => {}
            }
            ControlFlow::Continue(())
        });
        if read.is_break() {
            return Ok(last);
        }
        if (page.entries.len() as i64) < PAGE_SIZE {
            last.compacted |= compacted_before;
            return Ok(last);
        }
        before = page.entries[0].seq;
    }
}

impl State {
    pub(super) fn stop_compact_timer(&mut self) {
        self.compact_gen += 1;
        if let Some(armed) = self.compact.take() {
            armed.timer.stop();
        }
    }
}

impl Chat {
    async fn idle_mode(&self) -> String {
        let host = self.host();
        if !setting::parse_bool(&host.setting(&CHAT_IDLE_COMPACTION_ENABLED).await) {
            return String::new();
        }
        host.setting(&CHAT_IDLE_COMPACTION).await
    }

    async fn read_idle_facts(self: &Arc<Self>) -> Result<IdleRead, Error> {
        {
            let state = self.state.lock().await;
            if state.closing || (state.follows.is_some() && !state.idle) {
                return Ok(IdleRead::default());
            }
        }
        let id = self.h.id();
        let head = self.log.head().await?;
        let elsewhere = !head.harness.is_empty() && head.harness != *id;
        if head.taken_from(id) || self.leaves_for(&head).is_some() || elsewhere {
            return Ok(IdleRead::default());
        }
        let stored = self.log.stored().await?;
        let held = self.log.held().await?;
        let mut last = last_idle_end(&self.log).await?;
        if !last.end.harness.is_empty() && last.end.harness != *id {
            return Ok(IdleRead::default());
        }
        let mapper = self.mapper();
        if !last.end.model.is_empty() {
            last.end.model = mapper.resolve_model(&head.agent_config, &last.end.model);
        }
        let mut current = String::new();
        let mut switched = false;
        if let Some(model) = from_model(&head) {
            switched = !model.harness.is_empty() && model.harness != *id;
            if !switched && !model.id.is_empty() {
                current = mapper.resolve_model(&head.agent_config, &model.id);
            }
        }
        let idle = !last.open && stored.is_empty() && held.is_empty() && !switched;
        Ok(IdleRead {
            facts: IdleFacts {
                end: last.end,
                compacted: last.compacted,
                idle,
                model: current,
            },
            end_seq: last.seq,
        })
    }

    pub(super) async fn sync_compact_timer(self: &Arc<Self>, ctx: &CancelCtx) {
        if ctx.err().is_some() {
            return;
        }
        let mode = self.idle_mode().await;
        if mode != CHAT_IDLE_COMPACTION_BEFORE_CACHE_EXPIRES {
            self.disarm_compact_timer().await;
            return;
        }
        let Ok(read) = self.read_idle_facts().await else {
            return;
        };
        let now = self.host().clock().now();
        match idle_compaction(&read.facts, &mode, now) {
            Some(at) => self.arm_compact_timer(read.end_seq, at, now).await,
            None => self.disarm_compact_timer().await,
        }
    }

    async fn arm_compact_timer(self: &Arc<Self>, end_seq: i64, at: SystemTime, now: SystemTime) {
        let mut state = self.state.lock().await;
        let armed = state.compact.as_ref();
        if state.closing || armed.is_some_and(|armed| armed.end_seq == end_seq && armed.at == at) {
            return;
        }
        state.stop_compact_timer();
        state.compact_gen += 1;
        let armed = state.compact_gen;
        let delay = at.duration_since(now).unwrap_or_default();
        let (host, chat) = (self.host(), self.clone());
        let compact = move || -> attn_rt::BoxFuture<()> {
            Box::pin(async move { chat.on_compact_timer(armed).await })
        };
        let life = host.life();
        let timer = life.after_func(host.clock(), CHAT_COMPACT_TIMER, delay, compact);
        state.compact = Some(CompactTimer { timer, end_seq, at });
    }

    pub(super) async fn disarm_compact_timer(&self) {
        self.state.lock().await.stop_compact_timer();
    }

    async fn on_compact_timer(self: Arc<Self>, armed: u64) {
        {
            let mut state = self.state.lock().await;
            if state.compact_gen != armed || state.closing {
                return;
            }
            state.compact = None;
        }
        let host = self.host();
        let ctx = host.life().ctx();
        if ctx.err().is_some() {
            return;
        }
        let mode = self.idle_mode().await;
        let Ok(read) = self.read_idle_facts().await else {
            return;
        };
        if idle_compaction(&read.facts, &mode, host.clock().now()).is_none() {
            return;
        }
        let compact = Input {
            id: format!("idle/{}", read.end_seq),
            author: attn_author(),
            turn: TurnUse::Queue,
            compact: CompactTrigger::IDLE,
            ..Input::default()
        };
        let batch = Batch {
            inputs: vec![InputChange::Take(Box::new(compact))],
            ..Batch::default()
        };
        if let Err(err) = self.commit(ctx, batch).await {
            self.logf(&format!("commit idle compaction: {err}"));
            return;
        }
        if self
            .log
            .stored()
            .await
            .is_ok_and(|stored| !stored.is_empty())
        {
            let _ = self.serve(ctx).await;
        }
    }

    pub(super) async fn should_compact_before_send(self: &Arc<Self>) -> bool {
        let mode = self.idle_mode().await;
        if !compacts_on_return(&mode) {
            return false;
        }
        let read = self.read_idle_facts().await;
        let now = self.host().clock().now();
        read.is_ok_and(|read| return_compaction(&read.facts, &mode, now))
    }
}
