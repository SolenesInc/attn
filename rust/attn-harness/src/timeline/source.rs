use std::collections::HashMap;
use std::sync::Arc;

use attn_machine::courier::{self, Load};
use attn_protocol::{
    ChatBackgroundKind, ChatBackgroundTask, ChatCompactionCause, ChatLimit, ChatModelSelection,
    ChatPermission, ChatQueuedInput, ChatSlashCommand, ChatState, ChatStatus, ChatStopTarget,
};
use attn_rt::CancelCtx;
use tokio::sync::{Mutex, watch};

use super::present::{optional, truthy};
use super::project::{Hiding, MetaEntry, RunStart, TextsMeta, author, offered, shown_silent_meta};
use super::{
    Options, Timeline, WINDOW_MAX, WINDOW_MIN, change, conversation, diff, nonzero, rows, start,
};
use crate::Error;
use crate::chat_commands::{changes_the_model, is_builtin_command};
use crate::chatlog::{
    self, Applied, BackgroundTask, Card, Chat, CompactTrigger, Data, Desired, End, Entry,
    EntryMeta, Failure, Input, Kind, NEWEST, Notice, NoticeEvent, Outcome, PageView, Read,
    SlashCommands, Speech, TreeAt, Usage,
};
use crate::harness::TurnUse;

/// What ran a chat: a harness and its model.
#[derive(Clone, Copy)]
pub struct Ran<'a> {
    pub harness: &'a str,
    pub model: &'a str,
}

/// From what ran, the size of its context and what the chat's agent said of itself to the size at which it compacts.
pub type CompactThreshold = Arc<dyn Fn(Ran<'_>, i64, &str) -> i64 + Send + Sync>;

/// From a harness and the mode the person picked to the mode it runs in and those it has.
pub type Permission = Arc<dyn Fn(&str, &str) -> Option<ChatPermission> + Send + Sync>;

/// From a harness and its active model to attn's built-in chat slash commands.
pub type BuiltinCommands = Arc<dyn Fn(&str, &str) -> Vec<ChatSlashCommand> + Send + Sync>;

/// Answers what the timeline shows of a harness and its log does not hold.
#[derive(Clone, Default)]
pub struct Harnesses {
    pub compact_threshold: Option<CompactThreshold>,
    pub permission: Option<Permission>,
    pub writes_notes: Option<WritesNotes>,
    pub builtin_commands: Option<BuiltinCommands>,
    pub plan_limits: Option<PlanLimits>,
    /// Whether the state leaves out all that an app goes back in the chat with.
    pub hides_branches: bool,
}

/// From a harness to whether its agent writes about the turns that a chat leaves. None for a harness that attn does not know.
pub type WritesNotes = Arc<dyn Fn(&str) -> Option<bool> + Send + Sync>;

/// The limits of the plan behind each harness that said how much of them is used, shortest period first.
pub type PlanLimits = watch::Receiver<HashMap<String, Vec<ChatLimit>>>;

/// The chat's timeline as a stream of loads. The context ends the wait for more of the log. A read that has begun runs to
/// its end.
pub fn source(chat: Chat, session: &str, harnesses: Harnesses) -> courier::Source {
    let source = Arc::new(Mutex::new(Source {
        chat,
        session: session.into(),
        harnesses,
        shown: None,
    }));
    Box::new(move |ctx| {
        let source = source.clone();
        Box::pin(async move {
            let load = source.lock().await.pull(&ctx).await;
            load.map_err(|err| err.to_string())
        })
    })
}

async fn changed(limits: Option<&mut PlanLimits>) {
    let sent = match limits {
        Some(limits) => limits.changed().await.is_ok(),
        None => false,
    };
    if !sent {
        std::future::pending::<()>().await;
    }
}

struct Source {
    chat: Chat,
    session: String,
    harnesses: Harnesses,
    /// What the loads until now show, once there was one.
    shown: Option<(View, Timeline)>,
}

impl Source {
    async fn open(&mut self) -> Result<Load, Error> {
        let harnesses = self.harnesses.clone();
        let (view, stored) = View::open(&self.chat, &self.session, harnesses).await?;
        let timeline = view.timeline_with(stored);
        let bytes = start(&timeline)?;
        self.shown = Some((view, timeline));
        Ok(Load { bytes, fresh: true })
    }

    async fn pull(&mut self, ctx: &CancelCtx) -> Result<Load, Error> {
        let Some((view, held)) = &mut self.shown else {
            return self.open().await;
        };
        loop {
            let position = view.position;
            tokio::select! {
                further = self.chat.wait(ctx, position) => {
                    further?;
                }
                () = changed(view.harnesses.plan_limits.as_mut()) => {}
            }
            let read = self.chat.changed(view.position).await?;
            if read.turned_at != view.turned_at {
                return self.open().await;
            }
            view.apply(read);
            let timeline = view.timeline(&self.chat).await?;
            let ops = diff(held, &timeline);
            *held = timeline;
            if !ops.is_empty() {
                return Ok(Load {
                    bytes: change(&ops)?,
                    fresh: false,
                });
            }
        }
    }
}

/// What the timeline shows of the log up to a position.
#[derive(Default)]
struct View {
    conversation: String,
    turned_at: i64,
    harnesses: Harnesses,
    position: i64,
    window: Vec<Entry>,
    before: i64,
    newest: i64,
    /// The tokens that each run spent, by its end.
    tokens: HashMap<i64, i64>,
    context: i64,
    context_at: i64,
    compacted_at: i64,
    sized: Option<ContextSize>,
    compacts_at: i64,
    compacting: Option<Compacting>,
    run: RunStart,
    window_run: RunStart,
    desired: Desired,
    applied: Applied,
    applied_agent_runs: bool,
    agent_config: String,
    background: Vec<BackgroundTask>,
    stops: Vec<(i64, i64)>,
    tree: TreeAt,
    commands_harness: String,
    harness_commands: Vec<ChatSlashCommand>,
    commands: Arc<[ChatSlashCommand]>,
    pick_failure: Option<Failure>,
}

/// The size of the context that the newest run told, and what ran it.
struct ContextSize {
    harness: String,
    model: String,
    size: i64,
}

struct Compacting {
    seq: i64,
    since: i64,
    cause: CompactTrigger,
}

struct OpenPlan {
    turned_at: i64,
    position: i64,
    newest: i64,
    desired: Desired,
    applied: Applied,
    applied_agent_runs: bool,
    agent_config: String,
    background: Vec<BackgroundTask>,
    tree: TreeAt,
    pick_failure: Option<Failure>,
    tokens: HashMap<i64, i64>,
    context: i64,
    context_at: i64,
    compacted_at: i64,
    sized_end: Option<(i64, i64)>,
    compacting: Option<Compacting>,
    stops: Vec<(i64, i64)>,
    commands_notice: Option<i64>,
    run: RunPlan,
    window: Vec<(i64, bool)>,
    before: i64,
    window_run: RunPlan,
}

struct RunPlan {
    entry: i64,
    at: i64,
    speech: Speech,
    texts: TextsMeta,
}

impl RunPlan {
    fn from_view(view: &PageView<'_>, before: i64, bots_own: bool) -> RunPlan {
        let (entry, at) = match view.run_start(before) {
            Some((seq, _, _, meta)) => (seq, meta.started_at()),
            None => (0, 0),
        };
        let speech = view.speech_before(before);
        let mut texts = TextsMeta::of(bots_own);
        if bots_own {
            for (seq, _, kind, meta) in view.run(before) {
                if matches!(kind, Kind::Assistant | Kind::Card | Kind::User) {
                    texts.hear(seq, meta, false);
                }
            }
        }
        RunPlan {
            entry,
            at,
            speech,
            texts,
        }
    }

    fn into_run_start(self, entries: &HashMap<i64, Entry>) -> RunStart {
        RunStart {
            entry: self.entry,
            at: self.at,
            speech: self.speech,
            texts: self.texts.into_texts(entries),
        }
    }
}

impl View {
    async fn open(
        chat: &Chat,
        session: &str,
        harnesses: Harnesses,
    ) -> Result<(View, Vec<Input>), Error> {
        let (plan, entries, stored) = chat
            .load_selected_with_stored(move |page| {
                let head = page.head();
                let newest = page.before(NEWEST).next().map_or(0, |(seq, _, _, _)| seq);
                let desired = head.desired.clone();
                let applied = head.applied.clone();
                let active_harness = match desired.harness.is_empty() {
                    true => applied.harness.as_str(),
                    false => desired.harness.as_str(),
                };
                let left = |harness: &str| {
                    !active_harness.is_empty() && !harness.is_empty() && active_harness != harness
                };

                let mut tokens = HashMap::new();
                if head.turned_at != 0 {
                    for (seq, meta) in page.all_ends() {
                        if let EntryMeta::End { spent, .. } = meta {
                            tokens.insert(seq, *spent);
                        }
                    }
                }

                let mut stops = Vec::new();
                let mut context = 0i64;
                let mut context_at = 0i64;
                let mut compacted_at = 0i64;
                let mut sized_end: Option<(i64, i64)> = None;
                let mut compacting: Option<Compacting> = None;
                let mut commands_notice: Option<i64> = None;
                for (seq, _, _, meta) in page.after(0) {
                    if seq > newest {
                        break;
                    }
                    match meta {
                        EntryMeta::End {
                            spent,
                            context_used,
                            context_size,
                            ..
                        } => {
                            tokens.insert(seq, *spent);
                            stops.clear();
                            if let (Some(used), Some(size)) = (*context_used, *context_size)
                                && seq >= context_at
                            {
                                (context, context_at) = (used, seq);
                                if size > 0 {
                                    sized_end = Some((seq, size));
                                }
                            }
                        }
                        EntryMeta::Notice(notice) => {
                            if notice.compacting
                                && let Some(cause) = &notice.compaction_trigger
                            {
                                compacting = Some(Compacting {
                                    seq,
                                    since: notice.at,
                                    cause: cause.clone(),
                                });
                            } else {
                                compacting.take_if(|c| c.seq == seq);
                                if notice.event == NoticeEvent::COMPACTED && seq >= compacted_at {
                                    compacted_at = seq;
                                    if notice.compaction_after > 0 && seq >= context_at {
                                        (context, context_at) = (notice.compaction_after, seq);
                                    }
                                }
                            }
                            if notice.is_stop {
                                stops.push((seq, notice.at));
                            }
                            if let Some(harness) = &notice.commands_harness
                                && !left(harness)
                            {
                                commands_notice = Some(seq);
                            }
                        }
                        _ => {}
                    }
                }

                let run = RunPlan::from_view(page, newest + 1, desired.bot);

                let mut window: Vec<(i64, bool)> = Vec::with_capacity(WINDOW_MIN);
                let mut silent_run: Vec<MetaEntry<'_>> = Vec::new();
                let mut showing = 0usize;
                let mut open = true;
                let mut silent = run.speech.waits();
                let mut before = 0i64;
                let close_silent = |silent_run: &mut Vec<MetaEntry<'_>>,
                                    window: &mut Vec<(i64, bool)>,
                                    showing: &mut usize,
                                    open: &mut bool| {
                    silent_run.reverse();
                    let shows = shown_silent_meta(silent_run);
                    *showing += shows.len();
                    if *open {
                        for entry in silent_run.drain(..).rev() {
                            window.push((entry.seq, false));
                        }
                    } else {
                        silent_run.clear();
                        for entry in shows.into_iter().rev() {
                            window.push((entry.seq, entry.strip_card_run));
                        }
                    }
                    *open = false;
                };
                for (seq, id, kind, meta) in page.before(newest + 1) {
                    if let EntryMeta::End { outcome, .. } = meta {
                        close_silent(&mut silent_run, &mut window, &mut showing, &mut open);
                        silent = *outcome == Outcome::NO_REPLY;
                    }
                    if showing >= WINDOW_MIN {
                        before = seq;
                        break;
                    }
                    if silent {
                        silent_run.push(MetaEntry {
                            seq,
                            id,
                            kind,
                            meta,
                            strip_card_run: false,
                        });
                    } else {
                        window.push((seq, false));
                        showing += 1;
                    }
                }
                close_silent(&mut silent_run, &mut window, &mut showing, &mut open);
                window.reverse();

                let window_run = RunPlan::from_view(page, before + 1, desired.bot);

                let mut needed = Vec::with_capacity(window.len() + 6);
                for &(seq, _) in &window {
                    needed.push(seq);
                }
                if let Some((seq, _)) = sized_end {
                    needed.push(seq);
                }
                if let Some(seq) = commands_notice {
                    needed.push(seq);
                }
                run.texts.needed_seqs(&mut needed);
                window_run.texts.needed_seqs(&mut needed);

                let plan = OpenPlan {
                    turned_at: head.turned_at,
                    position: head.position,
                    newest,
                    desired,
                    applied,
                    applied_agent_runs: page.applied_agent_runs(),
                    agent_config: head.agent_config.clone(),
                    background: head.background.clone(),
                    tree: page.tree_at(),
                    pick_failure: head.pick_failure.clone(),
                    tokens,
                    context,
                    context_at,
                    compacted_at,
                    sized_end,
                    compacting,
                    stops,
                    commands_notice,
                    run,
                    window,
                    before,
                    window_run,
                };
                (plan, needed)
            })
            .await?;

        let window: Vec<Entry> = plan
            .window
            .into_iter()
            .filter_map(|(seq, strip_card_run)| {
                let mut entry = entries.get(&seq)?.clone();
                if strip_card_run && let Data::Card(card) = &*entry.data {
                    entry.data = Arc::new(Data::Card(Card {
                        run: String::new(),
                        ..card.clone()
                    }));
                }
                Some(entry)
            })
            .collect();

        let mut view = View {
            conversation: conversation(session, plan.turned_at),
            turned_at: plan.turned_at,
            harnesses,
            position: plan.position,
            window,
            before: plan.before,
            newest: plan.newest,
            tokens: plan.tokens,
            context: plan.context,
            context_at: plan.context_at,
            compacted_at: plan.compacted_at,
            compacting: plan.compacting,
            run: plan.run.into_run_start(&entries),
            window_run: plan.window_run.into_run_start(&entries),
            desired: plan.desired,
            applied: plan.applied,
            applied_agent_runs: plan.applied_agent_runs,
            agent_config: plan.agent_config,
            background: plan.background,
            stops: plan.stops,
            tree: plan.tree,
            pick_failure: plan.pick_failure,
            ..View::default()
        };
        if let Some((seq, size)) = plan.sized_end
            && let Some(entry) = entries.get(&seq)
            && let Data::End(end) = &*entry.data
        {
            view.sized(end, size);
        }
        if let Some(seq) = plan.commands_notice
            && let Some(entry) = entries.get(&seq)
            && let Data::Notice(notice) = &*entry.data
            && let Some(commands) = &notice.commands
        {
            view.apply_commands(commands);
        }
        view.refresh_commands();
        Ok((view, stored))
    }

    fn count(&mut self, entry: &Entry) {
        if let Data::End(end) = &*entry.data {
            self.tokens.insert(entry.seq, spent(end.usage.as_ref()));
        }
    }

    fn learn(&mut self, entry: &Entry) {
        self.run.learn(entry);
        self.count(entry);
        match &*entry.data {
            Data::End(end) => {
                self.stops.clear();
                if let Some(context) = end.context
                    && entry.seq >= self.context_at
                {
                    (self.context, self.context_at) = (context.used, entry.seq);
                    self.sized(end, context.size);
                }
            }
            Data::Notice(notice) => self.notice(entry, notice),
            _ => {}
        }
    }

    fn sized(&mut self, end: &End, size: i64) {
        if size <= 0 {
            return;
        }
        self.sized = Some(ContextSize {
            harness: end.harness.clone(),
            model: self.ran(end).into(),
            size,
        });
        self.place_compaction();
    }

    fn place_compaction(&mut self) {
        let (Some(sized), Some(at)) = (&self.sized, &self.harnesses.compact_threshold) else {
            return;
        };
        let ran = Ran {
            harness: &sized.harness,
            model: &sized.model,
        };
        self.compacts_at = at(ran, sized.size, &self.agent_config);
    }

    /// The model of the run by the id that the chat chose it by, which names its provider too where two offer one model.
    fn ran<'a>(&'a self, end: &'a End) -> &'a str {
        let chosen = &self.applied.model;
        let provider = chosen.strip_suffix(&end.model);
        let is_that = !end.model.is_empty()
            && self.applied.harness == end.harness
            && provider.is_some_and(|provider| provider.ends_with('/'));
        if is_that { chosen } else { &end.model }
    }

    fn notice(&mut self, entry: &Entry, notice: &Notice) {
        self.compaction(entry.seq, notice);
        if entry.id.starts_with("stop/")
            && notice.event == NoticeEvent::INTERRUPTED
            && notice.text.is_empty()
        {
            self.stops.push((entry.seq, notice.at));
        }
        if let Some(commands) = &notice.commands
            && notice.event == NoticeEvent::COMMANDS
        {
            self.apply_commands(commands);
        }
    }

    fn compaction(&mut self, seq: i64, notice: &Notice) {
        if let Some(compaction) = &notice.compaction
            && notice.compacting()
        {
            self.compacting = Some(Compacting {
                seq,
                since: notice.at,
                cause: compaction.trigger.clone(),
            });
            return;
        }
        self.compacting.take_if(|compacting| compacting.seq == seq);
        if notice.event != NoticeEvent::COMPACTED || seq < self.compacted_at {
            return;
        }
        self.compacted_at = seq;
        let after = notice.compaction.as_ref().map_or(0, |to| to.after);
        if after > 0 && seq >= self.context_at {
            (self.context, self.context_at) = (after, seq);
        }
    }

    fn active_harness(&self) -> &str {
        match self.desired.harness.is_empty() {
            true => &self.applied.harness,
            false => &self.desired.harness,
        }
    }

    fn active_model(&self) -> &str {
        let applies =
            self.applied.harness == self.desired.harness || self.desired.harness.is_empty();
        let desired = match self.desired.harness.is_empty() {
            true => "",
            false => self.desired.model.id(),
        };
        if !desired.is_empty() {
            desired
        } else if applies {
            &self.applied.model
        } else {
            ""
        }
    }

    /// Whether another harness than that runs the chat, when both are known.
    fn left(&self, harness: &str) -> bool {
        let active = self.active_harness();
        !active.is_empty() && !harness.is_empty() && active != harness
    }

    fn apply_commands(&mut self, commands: &SlashCommands) {
        if self.left(&commands.harness) {
            return;
        }
        self.commands_harness = commands.harness.clone();
        let wire = commands.items.iter().map(|command| ChatSlashCommand {
            name: command.name.clone(),
            kind: (!command.kind.is_empty()).then(|| command.kind.clone()),
            description: optional(&command.description),
            hint: optional(&command.hint),
        });
        self.harness_commands = wire.collect();
    }

    fn refresh_commands(&mut self) {
        let merged = match &self.harnesses.builtin_commands {
            Some(builtin) => {
                let mut merged = builtin(self.active_harness(), self.active_model());
                if self.desired.bot {
                    merged.retain(|command| !changes_the_model(&command.name));
                }
                merged.extend(
                    self.harness_commands
                        .iter()
                        .filter(|cmd| !is_builtin_command(&cmd.name))
                        .cloned(),
                );
                merged
            }
            None => self.harness_commands.clone(),
        };
        if !same_commands(&self.commands, &merged) {
            self.commands = merged.into();
        }
    }

    /// Counts the newest entries of the window that belong to an open run that shows nothing yet.
    fn unseen(&self) -> usize {
        match self.run.speech.waits() {
            true => self.window.len() - self.find(self.run.entry).unwrap_or_else(|place| place),
            false => 0,
        }
    }

    fn find(&self, seq: i64) -> Result<usize, usize> {
        self.window.binary_search_by_key(&seq, |entry| entry.seq)
    }

    fn apply(&mut self, read: Read) {
        self.position = read.position;
        self.desired = read.desired;
        self.applied = read.applied;
        self.applied_agent_runs = read.applied_agent_runs;
        let told = std::mem::replace(&mut self.agent_config, read.agent_config);
        if told != self.agent_config {
            self.place_compaction();
        }
        self.background = read.background;
        self.tree = read.tree;
        self.pick_failure = read.pick_failure;
        if self.left(&self.commands_harness) {
            self.commands_harness.clear();
            self.harness_commands.clear();
        }
        for entry in read.entries {
            if entry.seq <= self.newest {
                self.change(entry);
                continue;
            }
            self.newest = entry.seq;
            self.learn(&entry);
            let silent = matches!(&*entry.data, Data::End(end) if end.outcome == Outcome::NO_REPLY);
            self.window.push(entry);
            if silent {
                let (window, cut) = chatlog::without_silent_runs(&self.window);
                self.window = window;
                if cut {
                    self.window_run = RunStart::default();
                }
            }
        }
        self.refresh_commands();
        let seen = self.window.len() - self.unseen();
        if seen > WINDOW_MAX {
            for entry in self.window.drain(..seen - WINDOW_MIN) {
                self.before = entry.seq;
                self.window_run.learn(&entry);
            }
        }
    }

    fn change(&mut self, entry: Entry) {
        self.count(&entry);
        if let Data::Notice(notice) = &*entry.data {
            self.notice(&entry, notice);
        }
        if self.run.entry != 0 && entry.seq > self.run.entry {
            self.run.speech.hear(&entry.data);
        }
        if let Ok(place) = self.find(entry.seq) {
            self.window[place] = entry;
        }
    }

    async fn timeline(&self, chat: &Chat) -> Result<Timeline, Error> {
        let inputs = chat.stored().await?;
        Ok(self.timeline_with(inputs))
    }

    fn timeline_with(&self, inputs: Vec<Input>) -> Timeline {
        let options = Options {
            live: true,
            run: self.window_run.clone(),
            bots_own: self.desired.bot,
            hides: Hiding::of(&self.run.speech),
            ..Options::default()
        };
        Timeline {
            conversation: self.conversation.clone(),
            rows: rows(&self.window, &options),
            before: self.before,
            state: self.state(inputs),
            commands: self.commands.clone(),
        }
    }

    fn state(&self, inputs: Vec<Input>) -> ChatState {
        let working = self.run.entry != 0;
        let mut state = ChatState {
            status: ChatStatus::Idle,
            tokens: nonzero(self.tokens.values().sum()),
            model: current_model(&self.desired, &self.applied),
            bot: truthy(self.desired.bot),
            contextWindow: nonzero(self.sized.as_ref().map_or(0, |sized| sized.size)),
            compactThreshold: nonzero(self.compacts_at),
            ..ChatState::default()
        };
        let mut stops = None;
        if let Some(compacting) = &self.compacting {
            state.status = ChatStatus::Compacting;
            state.since = nonzero(compacting.since);
            state.compaction = Some(ChatCompactionCause::from_wire(compacting.cause.as_str()));
            stops = Some(compacting.seq);
        } else if working {
            state.status = ChatStatus::Working;
            state.since = nonzero(self.run.at);
            state.silent = truthy(self.run.speech.unseen());
        }
        let run_start = working
            .then_some(self.run.entry)
            .into_iter()
            .chain(self.compacting.as_ref().map(|compacting| compacting.seq))
            .min();
        if let Some(start) = run_start
            && let Some(&(_, at)) = self.stops.iter().find(|&&(seq, _)| seq > start)
        {
            state.stoppingSince = nonzero(at);
        }
        if working {
            stops = Some(self.run.entry);
        }
        state.stopTarget = stops.map(|entry| ChatStopTarget {
            conversation: self.conversation.clone(),
            entry,
        });
        if !self.harnesses.hides_branches {
            state.place = Some(self.tree.place);
            state.branches = Some(self.tree.branches);
            if let Some(writes) = &self.harnesses.writes_notes {
                state.writesNotes = writes(self.active_harness());
            }
        }
        if let Some(permission) = &self.harnesses.permission {
            state.permission =
                permission(self.active_harness(), self.desired.permission_mode.as_str());
        }
        if let Some(limits) = &self.harnesses.plan_limits {
            let provider = self.active_model().split_once('/').map(|(id, _)| id);
            let pays = |limit: &&ChatLimit| {
                let serves = &limit.serves;
                limit.minutes.is_some()
                    && (serves.is_empty() || serves.iter().any(|id| Some(&**id) == provider))
            };
            let known = limits.borrow();
            let known = known.get(self.active_harness()).into_iter().flatten();
            let known: Vec<ChatLimit> = known.filter(pays).cloned().collect();
            state.weeklyLimit = known.iter().find(|limit| limit.name == "weekly").cloned();
            state.limits = some(known);
        }
        if self.context_at >= self.compacted_at && self.context > 0 {
            state.context = Some(self.context);
        }
        let queued = inputs.into_iter().filter(|input| input.compact.is_empty());
        let queued = queued.map(|input| ChatQueuedInput {
            input: optional(&input.id),
            author: author(Some(&input.author)),
            text: match input.shown.is_empty() {
                true => input.text,
                false => input.shown,
            },
            pictures: some(input.pictures),
            from: input.from,
            steer: working && input.turn == TurnUse::Steer,
        });
        state.inbox = some(queued.collect());
        let call_of = |task_id: &str| {
            self.window
                .iter()
                .rev()
                .find_map(|entry| match &*entry.data {
                    Data::Call(call)
                        if entry.id == task_id
                            || (!call.task.is_empty() && call.task == task_id) =>
                    {
                        Some(entry.id.clone())
                    }
                    _ => None,
                })
        };
        let seen = self.background.iter().filter(|_| !self.desired.bot);
        let tasks = seen.map(|task| ChatBackgroundTask {
            id: task.id.clone(),
            call: call_of(&task.id),
            kind: ChatBackgroundKind::from_wire(task.kind.as_str()),
            description: optional(&task.description),
            since: nonzero(task.started),
            can: offered(&task.can),
        });
        state.background = some(tasks.collect());
        state.pick_failure = self.pick_failure.as_ref().map(Failure::wire);
        state
    }
}

fn same_commands(a: &[ChatSlashCommand], b: &[ChatSlashCommand]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).all(|(left, right)| {
            left.name == right.name
                && left.kind == right.kind
                && left.description == right.description
                && left.hint == right.hint
        })
}

fn some<T>(list: Vec<T>) -> Option<Vec<T>> {
    (!list.is_empty()).then_some(list)
}

/// The harness, model and effort that a chat uses, as its composer shows them.
pub fn current_model(desired: &Desired, applied: &Applied) -> Option<ChatModelSelection> {
    let applies = applied.harness == desired.harness || desired.harness.is_empty();
    let (harness, mut model, mut effort) = match desired.harness.is_empty() {
        true => (&applied.harness, "", ""),
        false => (&desired.harness, desired.model.id(), &desired.effort[..]),
    };
    if applies {
        let same_model = model.is_empty() || model == applied.model;
        if model.is_empty() {
            model = &applied.model;
        }
        if effort.is_empty() && same_model {
            effort = &applied.effort;
        }
    }
    (!harness.is_empty()).then(|| ChatModelSelection {
        harness: harness.clone(),
        model: optional(model),
        effort: optional(effort),
    })
}

fn spent(usage: Option<&Usage>) -> i64 {
    usage.map_or(0, |usage| {
        usage.input + usage.output + usage.cached_read + usage.cached_write
    })
}
