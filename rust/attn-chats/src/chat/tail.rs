use std::collections::{BTreeMap, HashMap};

use attn_harness::Error;
use attn_harness::chatlog::{
    Add, BackgroundKind, BackgroundTask, Call, CallStatus, Change, Data, End, Entry, Notice,
    NoticeEvent, Outcome, SlashCommand, SlashCommands, ToolKind,
};

use super::compaction::compaction_id;
use super::model::commands_of;
use super::{Chat, Compaction, PAGE_SIZE, Received, Step, Turn};

/// What a mapper knows of the end of its chat's log.
#[derive(Default)]
pub struct Tail {
    loaded: bool,
    seen: i64,
    last: i64,
    order: i64,
    last_end: i64,
    moved_on: i64,
    newest: Option<Entry>,
    saying: Option<Entry>,
    calls: BTreeMap<String, Call>,
    call_order: HashMap<String, i64>,
    compaction: Option<Compaction>,
    commands: Vec<SlashCommand>,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct TailOptions {
    pub open_on_output: bool,
    pub load_running_calls: bool,
    pub track_all_calls: bool,
}

/// What a mapper takes itself from the entries that its tail reads.
pub trait Watching: Send {
    /// Whether the first read goes on to older entries than this one, which it reaches past the newest run.
    fn loads_on(&mut self, _entry: &Entry) -> bool {
        false
    }

    fn observed(&mut self, _entry: &Entry, _advanced: bool, _turn: &mut Turn) {}
}

impl Watching for () {}

pub fn call_id(agent: &str, tool: &str) -> String {
    format!("c/{agent}/{tool}")
}

pub fn end_id(agent: &str, got: &Received) -> String {
    match got.exited() {
        Some(_) => format!("end/{agent}/exit"),
        None => format!("end/{agent}/{}", got.end),
    }
}

fn running(call: &Call) -> bool {
    call.status == CallStatus::RUNNING
}

impl Tail {
    pub async fn sync(
        &mut self,
        chat: &Chat,
        agent: &str,
        position: i64,
        turn: &mut Turn,
        opts: TailOptions,
        watching: &mut dyn Watching,
    ) -> Result<(), Error> {
        if !self.loaded {
            self.seen = 0;
            self.load(chat, agent, turn, opts, watching).await?;
            self.loaded = true;
            if let Some(newest) = self.newest.clone() {
                self.follow(chat, &newest).await;
            }
            return Ok(());
        }
        if position > 0 && position <= self.seen {
            return Ok(());
        }
        let read = chat.log().changed(self.seen).await?;
        let (mut ended, mut answered) = (false, false);
        for entry in &read.entries {
            self.observe(chat.h.id(), agent, entry, turn, opts, watching);
            self.follow(chat, entry).await;
            if let Data::End(End { outcome, .. }) = &*entry.data {
                ended = true;
                answered |= *outcome == Outcome::ANSWERED;
            }
        }
        self.seen = read.position;
        if answered {
            chat.host().events().replied(chat.id()).await;
        }
        if ended {
            chat.report_usage().await;
        }
        Ok(())
    }

    /// Says a message of the agent once a later entry shows that the message ended.
    async fn follow(&mut self, chat: &Chat, entry: &Entry) {
        if let Some(saying) = self.saying.take_if(|saying| entry.seq > saying.seq)
            && let Data::Assistant(said) = &*saying.data
        {
            chat.host().events().said(chat.id(), &said.text).await;
        }
        if let Data::Assistant(_) = &*entry.data {
            self.saying = Some(entry.clone());
        }
    }

    async fn load(
        &mut self,
        chat: &Chat,
        agent: &str,
        turn: &mut Turn,
        opts: TailOptions,
        watching: &mut dyn Watching,
    ) -> Result<(), Error> {
        let harness = chat.h.id();
        self.commands = commands_of(chat.log(), harness).await?;
        self.calls.clear();
        self.call_order.clear();
        self.last_end = chat.log().last_end().await?;
        self.order = self.last_end;
        self.moved_on = 0;
        if opts.load_running_calls && !agent.is_empty() {
            let calls = chat.log().entries_with_prefix(&call_id(agent, "")).await?;
            for entry in calls.entries {
                if let Data::Call(call) = &*entry.data
                    && running(call)
                {
                    self.call_order.insert(entry.id.clone(), entry.seq);
                    self.calls.insert(entry.id, (**call).clone());
                }
            }
        }
        let oldest_running = self
            .call_order
            .values()
            .copied()
            .filter(|&at| at > self.last_end)
            .min();
        let mut run: Vec<Entry> = Vec::new();
        let mut ended = false;
        let mut watching_more = false;
        let mut scan_moved = false;
        let mut before = 0;
        loop {
            let page = chat.log().page(before, PAGE_SIZE).await?;
            if before == 0 {
                self.seen = page.position;
            }
            for entry in page.entries.iter().rev() {
                if entry.is_sent_alone() {
                    continue;
                }
                if ended {
                    if scan_moved {
                        match &*entry.data {
                            Data::End(_) => {
                                self.last_end = self.last_end.max(entry.seq);
                                scan_moved = false;
                            }
                            Data::Assistant(_) | Data::Reasoning(_) => {
                                self.moved_on = self.moved_on.max(entry.seq);
                                scan_moved = false;
                            }
                            _ if oldest_running.is_some_and(|at| entry.seq <= at) => {
                                scan_moved = false;
                            }
                            _ => {}
                        }
                    }
                    if watching_more {
                        watching_more = watching.loads_on(entry);
                    }
                    if !watching_more && !scan_moved {
                        return Ok(());
                    }
                    continue;
                }
                run.push(entry.clone());
                if let Data::User(_) | Data::Attn(_) | Data::End(_) = &*entry.data {
                    self.observe_all(harness, agent, &run, turn, opts, watching);
                    watching_more = run.iter().all(|entry| watching.loads_on(entry));
                    scan_moved = !matches!(&*entry.data, Data::End(_))
                        && self.moved_on == 0
                        && oldest_running.is_some_and(|at| at < entry.seq);
                    if !watching_more && !scan_moved {
                        return Ok(());
                    }
                    ended = true;
                }
            }
            if (page.entries.len() as i64) < PAGE_SIZE {
                if !ended {
                    self.observe_all(harness, agent, &run, turn, opts, watching);
                }
                return Ok(());
            }
            before = page.entries[0].seq;
        }
    }

    fn observe_all(
        &mut self,
        harness: &str,
        agent: &str,
        newest_first: &[Entry],
        turn: &mut Turn,
        opts: TailOptions,
        watching: &mut dyn Watching,
    ) {
        for entry in newest_first.iter().rev() {
            self.observe(harness, agent, entry, turn, opts, watching);
        }
    }

    pub fn observe(
        &mut self,
        harness: &str,
        agent: &str,
        entry: &Entry,
        turn: &mut Turn,
        opts: TailOptions,
        watching: &mut dyn Watching,
    ) {
        if entry.is_sent_alone() {
            return;
        }
        if let Data::Call(call) = &*entry.data {
            if opts.track_all_calls {
                if entry.id.starts_with("c/") {
                    self.put_call(&entry.id, (**call).clone());
                    self.call_order.insert(entry.id.clone(), entry.seq);
                }
            } else if !agent.is_empty() && entry.id.starts_with(&call_id(agent, "")) {
                match running(call) {
                    true => {
                        self.put_call(&entry.id, (**call).clone());
                        self.call_order.insert(entry.id.clone(), entry.seq);
                    }
                    false => self.delete_call(&entry.id),
                }
            }
        }
        if let Some(compaction) = Compaction::recover(agent, entry) {
            self.compaction = Some(compaction);
        }
        let advanced = entry.seq > self.last;
        if advanced {
            self.last = entry.seq;
            self.order = self.order.max(entry.seq);
            match &*entry.data {
                Data::Assistant(_) | Data::Reasoning(_) => {
                    self.moved_on = self.moved_on.max(entry.seq);
                }
                Data::End(_) => {
                    self.last_end = self.last_end.max(entry.seq);
                    self.moved_on = 0;
                }
                _ => {}
            }
            self.newest = Some(entry.clone());
            turn.observe(entry, opts.open_on_output);
            if let Data::Notice(notice) = &*entry.data {
                self.learn_commands(harness, notice);
            }
        }
        watching.observed(entry, advanced, turn);
    }

    fn learn_commands(&mut self, harness: &str, notice: &Notice) {
        let of_another = |named: &str| !named.is_empty() && named != harness;
        if let Some(model) = &notice.model
            && of_another(&model.harness)
        {
            self.commands.clear();
        }
        if notice.event == NoticeEvent::COMMANDS
            && let Some(commands) = &notice.commands
            && !of_another(&commands.harness)
        {
            self.commands = commands.items.clone();
        }
    }

    pub fn last(&self) -> i64 {
        self.last
    }

    pub fn newest(&self) -> Option<&Entry> {
        self.newest.as_ref()
    }

    pub fn set_newest(&mut self, entry: Entry) {
        let at = match entry.seq > 0 {
            true => entry.seq,
            false => {
                self.order += 1;
                self.order
            }
        };
        self.order = self.order.max(at);
        match &*entry.data {
            Data::Call(_) => {
                self.call_order.entry(entry.id.clone()).or_insert(at);
            }
            Data::Assistant(_) | Data::Reasoning(_) => {
                self.moved_on = self.moved_on.max(at);
            }
            Data::End(_) => {
                self.last_end = self.last_end.max(at);
                self.moved_on = 0;
            }
            _ => {}
        }
        self.newest = Some(entry);
    }

    pub fn compaction(&self) -> Option<&Compaction> {
        self.compaction.as_ref()
    }

    pub fn set_compaction(&mut self, compaction: Option<Compaction>) {
        self.compaction = compaction;
    }

    /// The compaction that `Step::start_compaction_for` logged by that key under the agent.
    pub async fn compaction_for(
        &self,
        chat: &Chat,
        agent: &str,
        key: &str,
    ) -> Result<Option<Compaction>, Error> {
        let id = compaction_id(agent, key);
        if let Some(compaction) = self.compaction.as_ref().filter(|newest| newest.id == id) {
            return Ok(Some(compaction.clone()));
        }
        let logged = chat.log().entry(&id).await?;
        Ok(logged.and_then(|entry| Compaction::recover(agent, &entry)))
    }

    pub async fn call(&mut self, chat: &Chat, id: &str) -> Result<Option<Call>, Error> {
        if let Some(call) = self.calls.get(id) {
            return Ok(Some(call.clone()));
        }
        let Some(entry) = chat.log().entry(id).await? else {
            return Ok(None);
        };
        let Data::Call(call) = &*entry.data else {
            return Ok(None);
        };
        self.call_order.insert(entry.id, entry.seq);
        self.put_call(id, (**call).clone());
        Ok(Some((**call).clone()))
    }

    pub fn put_call(&mut self, id: &str, call: Call) {
        self.calls.insert(id.into(), call);
    }

    pub fn delete_call(&mut self, id: &str) {
        self.calls.remove(id);
        self.call_order.remove(id);
    }

    /// The running calls of the agent, by their ids in order.
    fn running_calls(&self, agent: &str) -> impl Iterator<Item = (&String, &Call)> {
        let prefix = call_id(agent, "");
        let calls = self.calls.iter();
        calls.filter(move |(id, call)| running(call) && id.starts_with(&prefix))
    }

    pub fn has_active_background(&self, agent: &str) -> bool {
        self.running_calls(agent)
            .any(|(_, call)| !call.task.is_empty())
    }

    pub fn background_tasks(&self, agent: &str, turn_open: bool) -> Vec<BackgroundTask> {
        let mut tasks: Vec<BackgroundTask> = self
            .running_calls(agent)
            .filter(|(id, call)| {
                if call.waits() {
                    return false;
                }
                if !call.task.is_empty() {
                    return true;
                }
                turn_open
                    && self
                        .call_order
                        .get(*id)
                        .is_some_and(|&at| at > self.last_end && at < self.moved_on)
            })
            .map(|(id, call)| BackgroundTask {
                id: id.clone(),
                kind: if call.tool == ToolKind::EXECUTE {
                    BackgroundKind::COMMAND
                } else if call.tool == ToolKind::AGENT {
                    BackgroundKind::AGENT
                } else {
                    BackgroundKind::OTHER
                },
                description: match call.title.is_empty() {
                    true => call.subject.clone(),
                    false => call.title.clone(),
                },
                started: call.started,
                can: Vec::new(),
            })
            .collect();
        tasks.sort_by(|a, b| a.started.cmp(&b.started).then_with(|| a.id.cmp(&b.id)));
        tasks
    }

    pub fn unreturned(&self, agent: &str) -> Vec<String> {
        self.running_calls(agent)
            .map(|(id, _)| id.clone())
            .collect()
    }

    pub fn forget_returned(&mut self) {
        self.calls.retain(|_, call| running(call));
        self.call_order.retain(|id, _| self.calls.contains_key(id));
    }

    pub fn set_commands(
        &mut self,
        st: &mut Step,
        id: String,
        harness: &str,
        commands: Vec<SlashCommand>,
        at: i64,
    ) -> bool {
        if self.commands == commands {
            return false;
        }
        let notice = Notice {
            event: NoticeEvent::COMMANDS,
            commands: Some(SlashCommands {
                harness: harness.into(),
                items: commands.clone(),
            }),
            at,
            ..Notice::default()
        };
        st.change(Change::Add(Add {
            id,
            data: Data::Notice(notice),
        }));
        self.commands = commands;
        true
    }
}
