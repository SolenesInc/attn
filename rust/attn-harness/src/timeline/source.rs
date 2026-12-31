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
use super::project::{Hiding, RunStart, author};
use super::rows::run_before;
use super::{
    Options, Timeline, WINDOW_MAX, WINDOW_MIN, change, conversation, diff, nonzero, rows, start,
};
use crate::Error;
use crate::chat_commands::is_builtin_command;
use crate::chatlog::{
    self, Applied, BackgroundTask, Chat, CompactTrigger, Data, Desired, End, Entry, Failure, Input,
    Notice, NoticeEvent, Outcome, Read, SlashCommands, TreeAt, Usage,
};
use crate::harness::TurnUse;

/// How many entries one read of the log takes when the timeline pages through it.
pub(super) const READ_PAGE: i64 = 256;

/// From a harness, its model and the size of its context to the size at which it compacts.
pub type CompactThreshold = Arc<dyn Fn(&str, &str, i64) -> i64 + Send + Sync>;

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
    pub weekly_limits: Option<WeeklyLimits>,
    /// Whether the state leaves out all that an app goes back in the chat with.
    pub hides_branches: bool,
}

/// From a harness to whether its agent writes about the turns that a chat leaves. None for a harness that attn does not know.
pub type WritesNotes = Arc<dyn Fn(&str) -> Option<bool> + Send + Sync>;

/// The weekly limit of each harness that said how much of it is used.
pub type WeeklyLimits = watch::Receiver<HashMap<String, ChatLimit>>;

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

async fn changed(limits: Option<&mut WeeklyLimits>) {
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
        let view = View::open(&self.chat, &self.session, harnesses).await?;
        let timeline = view.timeline(&self.chat).await?;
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
                () = changed(view.harnesses.weekly_limits.as_mut()) => {}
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
    size: i64,
    compacts_at: i64,
    compacting: Option<Compacting>,
    run: RunStart,
    window_run: RunStart,
    desired: Desired,
    applied: Applied,
    applied_agent_runs: bool,
    background: Vec<BackgroundTask>,
    stops: Vec<(i64, i64)>,
    tree: TreeAt,
    commands_harness: String,
    harness_commands: Vec<ChatSlashCommand>,
    commands: Arc<[ChatSlashCommand]>,
    pick_failure: Option<Failure>,
}

struct Compacting {
    seq: i64,
    since: i64,
    cause: CompactTrigger,
}

impl View {
    async fn open(chat: &Chat, session: &str, harnesses: Harnesses) -> Result<View, Error> {
        let newest = chat.page(0, 1).await?;
        let mut view = View {
            conversation: conversation(session, newest.turned_at),
            turned_at: newest.turned_at,
            harnesses,
            position: newest.position,
            newest: newest.entries.last().map_or(0, |entry| entry.seq),
            desired: newest.desired,
            applied: newest.applied,
            applied_agent_runs: newest.applied_agent_runs,
            background: newest.background,
            tree: newest.tree,
            pick_failure: newest.pick_failure,
            ..View::default()
        };
        if view.turned_at != 0 {
            for entry in chat.every_end().await?.entries {
                view.count(&entry);
            }
        }
        for entry in chat.marks(view.newest + 1).await?.entries {
            view.learn(&entry);
        }
        view.refresh_commands();
        view.run = run_before(chat, view.newest + 1).await?;
        view.open_window(chat).await?;
        view.window_run = run_before(chat, view.before + 1).await?;
        Ok(view)
    }

    /// Reads back to the newest WINDOW_MIN entries that show. It holds every entry of an open run that shows nothing yet,
    /// because one word makes them all show.
    async fn open_window(&mut self, chat: &Chat) -> Result<(), Error> {
        let mut back = Backwards {
            open: true,
            ..Backwards::default()
        };
        let mut silent = self.run.speech.waits();
        let (mut next, mut size) = (self.newest + 1, WINDOW_MIN as i64);
        'reading: while next > 1 {
            let page = chat.page(next, size).await?;
            size = READ_PAGE;
            let Some(oldest) = page.entries.first() else {
                break;
            };
            next = oldest.seq;
            for entry in page.entries.into_iter().rev() {
                if let Data::End(end) = &*entry.data {
                    back.close_run();
                    silent = end.outcome == Outcome::NO_REPLY;
                }
                if back.showing >= WINDOW_MIN {
                    self.before = entry.seq;
                    break 'reading;
                }
                if silent {
                    back.run.push(entry);
                } else {
                    back.window.push(entry);
                    back.showing += 1;
                }
            }
        }
        back.close_run();
        back.window.reverse();
        self.window = back.window;
        Ok(())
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
        let threshold = self.harnesses.compact_threshold.as_ref();
        self.size = size;
        self.compacts_at = threshold.map_or(0, |at| at(&end.harness, self.ran(end), size));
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
        let options = Options {
            live: true,
            run: self.window_run.clone(),
            bots_own: self.desired.bot,
            hides: Hiding::of(&self.run.speech),
            ..Options::default()
        };
        Ok(Timeline {
            conversation: self.conversation.clone(),
            rows: rows(&self.window, &options),
            before: self.before,
            state: self.state(inputs),
            commands: self.commands.clone(),
        })
    }

    fn state(&self, inputs: Vec<Input>) -> ChatState {
        let working = self.run.entry != 0;
        let mut state = ChatState {
            status: ChatStatus::Idle,
            tokens: nonzero(self.tokens.values().sum()),
            model: current_model(&self.desired, &self.applied),
            bot: truthy(self.desired.bot),
            contextWindow: nonzero(self.size),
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
        if let Some(limits) = &self.harnesses.weekly_limits {
            state.weeklyLimit = limits.borrow().get(self.active_harness()).cloned();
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

/// The entries read so far of a window, newest first.
#[derive(Default)]
struct Backwards {
    window: Vec<Entry>,
    showing: usize,
    /// The entries of the silent run that is being read.
    run: Vec<Entry>,
    /// Whether that run is the open one.
    open: bool,
}

impl Backwards {
    fn close_run(&mut self) {
        self.run.reverse();
        let shows = chatlog::shown(&self.run);
        self.showing += shows.len();
        if !self.open {
            self.run = shows;
        }
        self.window.extend(self.run.drain(..).rev());
        self.open = false;
    }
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
