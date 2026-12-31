use std::collections::{HashMap, VecDeque};
use std::hash::{BuildHasher, RandomState};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use attn_rt::{CancelCtx, CancelGuard, Lifetime};
use parking_lot::Mutex;
use tokio::sync::{oneshot, watch};
use tokio::time::Instant;

use super::mcp::McpInstances;
use super::process::{Running, exec, make_parking_folder, read_process};
use super::spare::CloseOnDrop;
use super::spawn_task;
use super::{Prompt, Warm};
use crate::claudesdk::*;

pub struct Params {
    pub prompt: Prompt,
    pub options: Options,
    /// The environment the CLI inherits when Options.env is None; None is this process's own.
    pub host_env: Option<Vec<String>>,
    /// Starts the CLI when Options.spawn_claude_code_process is None; None starts the process itself.
    pub spawn: Option<SpawnClaudeCodeProcess>,
}

#[derive(Default)]
pub struct StartupParams {
    pub options: Options,
    pub initialize_timeout: Option<Duration>,
    pub host_env: Option<Vec<String>>,
    pub spawn: Option<SpawnClaudeCodeProcess>,
}

/// The order a callback was asked in, and how many messages the query yielded before it.
#[derive(Debug, Clone, Copy)]
pub struct Asked {
    pub order: usize,
    pub yielded_before: usize,
}

tokio::task_local! {
    static ASKED: Asked;
}

/// Inside a callback, when the query asked for it.
pub fn ask_order() -> Option<Asked> {
    ASKED.try_with(|asked| *asked).ok()
}

/// One running query. It keeps reading the CLI and answering its requests while its caller is not reading messages.
#[derive(Clone)]
pub struct Query {
    pub(super) inner: Arc<Inner>,
}

pub(super) struct Inner {
    pub(super) life: Lifetime,
    pub(super) ctx: CancelCtx,
    pub(super) options: Options,
    clock: WallClock,
    pub(super) process: Option<Running>,
    pub(super) shared: Mutex<Shared>,
    changed: watch::Sender<()>,
    pub(super) issued: watch::Sender<u64>,
    due: watch::Sender<i64>,
    callbacks: Arc<watch::Sender<usize>>,
    pub(super) gone: CancelCtx,
    pub(super) done: CancelCtx,
    pub(super) settled: CancelCtx,
    pub(super) end_signal: Option<CancelGuard>,
}

#[derive(Default)]
pub(super) struct Shared {
    pub(super) state: State,
    pub(super) rest: Rest,
}

#[derive(Default)]
pub(super) struct Rest {
    out: VecDeque<Message>,
    pub(super) refs: u64,
    pub(super) waiting: HashMap<String, oneshot::Sender<Resolve>>,
    pub(super) asks: HashMap<String, CancelGuard>,
    pub(super) instances: McpInstances,
    asked: usize,
    yielded: usize,
    taken: usize,
    reading: bool,
    pub(super) aborted: bool,
    pub(super) ending: bool,
    pub(super) ended: bool,
    pub(super) err: Option<Error>,
}

/// Nanoseconds since the epoch that advance with the runtime's clock, so a paused test clock drives them too.
#[derive(Clone, Copy)]
struct WallClock {
    epoch: i64,
    base: Instant,
}

impl WallClock {
    fn new() -> WallClock {
        #[expect(
            clippy::disallowed_methods,
            reason = "the SDK follows the runtime's clock, which its tests pause"
        )]
        let epoch = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default();
        #[expect(
            clippy::disallowed_methods,
            reason = "the SDK follows the runtime's clock, which its tests pause"
        )]
        let base = Instant::now();
        WallClock {
            epoch: epoch.as_nanos() as i64,
            base,
        }
    }

    fn now(&self) -> i64 {
        self.epoch
            .wrapping_add(self.base.elapsed().as_nanos() as i64)
    }
}

pub(super) fn random() -> u64 {
    RandomState::new().hash_one(0u8)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Entry {
    Query,
    Startup,
    Prewarm,
}

/// Starts the CLI and sends it the prompt. Cancelling ctx aborts the query, as the SDK's abortController does.
pub async fn start(life: &Lifetime, ctx: &CancelCtx, p: Params) -> Result<Query, Error> {
    if ctx.err().is_some() {
        return match p.prompt {
            Prompt::Text(_) => Err(Error::Aborted),
            prompt => Ok(Query::aborted_before_start(life, ctx, prompt)),
        };
    }
    let beginning = Beginning {
        string_prompt: matches!(p.prompt, Prompt::Text(_)),
        ..Beginning::default()
    };
    let launching = Launching {
        options: p.options,
        host_env: p.host_env,
        spawn: p.spawn,
        beginning,
        entry: Entry::Query,
        waits: Vec::new(),
        prompt: Some(p.prompt),
    };
    launch(life, ctx, launching).await
}

pub async fn startup(life: &Lifetime, ctx: &CancelCtx, p: StartupParams) -> Result<Warm, Error> {
    let (initialized, answer) = oneshot::channel();
    let launching = Launching {
        options: p.options,
        host_env: p.host_env,
        spawn: p.spawn,
        beginning: startup_beginning(p.initialize_timeout),
        entry: Entry::Startup,
        waits: vec![(INITIALIZE_REF, initialized)],
        prompt: None,
    };
    let q = launch(life, ctx, launching).await?;
    let abandoned = CloseOnDrop(Some(q.clone()));
    q.await_initialize(answer).await?;
    abandoned.disarm();
    Ok(Warm::new(q))
}

pub(super) fn startup_beginning(initialize_timeout: Option<Duration>) -> Beginning {
    Beginning {
        startup: true,
        initialize_timeout: initialize_timeout
            .filter(|limit| !limit.is_zero())
            .map(|limit| limit.as_nanos() as i64),
        ..Beginning::default()
    }
}

pub(super) struct Launching {
    pub(super) options: Options,
    pub(super) host_env: Option<Vec<String>>,
    pub(super) spawn: Option<SpawnClaudeCodeProcess>,
    pub(super) beginning: Beginning,
    pub(super) entry: Entry,
    pub(super) waits: Vec<(&'static str, oneshot::Sender<Resolve>)>,
    /// Sent before the CLI's first line is read, so no line comes between the start and a string prompt.
    pub(super) prompt: Option<Prompt>,
}

fn process_env() -> Vec<String> {
    std::env::vars_os()
        .map(|(key, value)| format!("{}={}", key.to_string_lossy(), value.to_string_lossy()))
        .collect()
}

pub(super) async fn launch(
    life: &Lifetime,
    ctx: &CancelCtx,
    launching: Launching,
) -> Result<Query, Error> {
    let host = launching.host_env.unwrap_or_else(process_env);
    let o = launching.options;
    let mut l = match launching.entry {
        Entry::Query => prepare(o.clone(), &host).await?,
        Entry::Startup => prepare_startup(o.clone(), &host).await?,
        Entry::Prewarm => prepare_prewarm(o.clone(), &host).await?,
    };
    let mut parking = None;
    if launching.entry == Entry::Prewarm && l.dir.is_empty() {
        let folder = make_parking_folder(l.env.clone()).await?;
        l.dir = folder.path().to_string();
        parking = Some(folder);
    }
    let (signal, end_signal) = CancelCtx::background().with_cancel();
    let spawn = o.spawn_claude_code_process.clone().or(launching.spawn);
    let options = SpawnOptions {
        command: l.command.clone(),
        args: l.args.clone(),
        cwd: l.dir.clone(),
        env: l.env.clone(),
        signal,
    };
    let spawned = match spawn {
        Some(spawn) => spawn(options).await?,
        None => exec(options).await?,
    };
    let (running, process) = Running::new(life, spawned);
    let mut rest = Rest::default();
    if let Some(servers) = &o.mcp_servers {
        rest.instances.add(servers);
    }
    rest.waiting = launching
        .waits
        .into_iter()
        .map(|(reference, answer)| (reference.to_string(), answer))
        .collect();
    let inner = Arc::new(Inner::new(
        life,
        ctx,
        o,
        Some(running),
        Some(end_signal),
        rest,
    ));
    let q = Query { inner };
    let mut beginning = launching.beginning;
    beginning.at = q.now();
    beginning.seed = random();
    {
        let mut shared = q.inner.shared.lock();
        let mut fx = Effector {
            q: &q,
            rest: &mut shared.rest,
        };
        shared.state = begin(&l, beginning, &mut fx);
        q.schedule_tick(&shared);
    }
    if let Some(prompt) = launching.prompt {
        q.send(prompt);
    }
    spawn_task(life, "claude sdk ticks", q.clone().tick());
    spawn_task(
        life,
        "claude sdk reader",
        read_process(q.clone(), process, parking),
    );
    spawn_task(life, "claude sdk abort", q.clone().abort_with_ctx());
    Ok(q)
}

impl Inner {
    fn new(
        life: &Lifetime,
        ctx: &CancelCtx,
        options: Options,
        process: Option<Running>,
        end_signal: Option<CancelGuard>,
        rest: Rest,
    ) -> Inner {
        Inner {
            life: life.clone(),
            ctx: ctx.clone(),
            options,
            clock: WallClock::new(),
            process,
            shared: Mutex::new(Shared {
                state: State::default(),
                rest,
            }),
            changed: watch::Sender::new(()),
            issued: watch::Sender::new(0),
            due: watch::Sender::new(0),
            callbacks: Arc::new(watch::Sender::new(0)),
            gone: CancelCtx::background(),
            done: CancelCtx::background(),
            settled: CancelCtx::background(),
            end_signal,
        }
    }
}

struct Calling(Arc<watch::Sender<usize>>);

impl Drop for Calling {
    fn drop(&mut self) {
        self.0.send_modify(|running| *running -= 1);
    }
}

type Callback = Box<dyn FnOnce(CancelCtx, Raw) -> Answered<Option<Raw>> + Send>;

/// Carries out what Step decides. Step calls it with the query's lock held.
struct Effector<'a> {
    q: &'a Query,
    rest: &'a mut Rest,
}

impl Effects for Effector<'_> {
    fn write(&mut self, write: Write) {
        if let Some(process) = &self.q.inner.process {
            process.stdin.write(write.line);
        }
    }

    fn yield_message(&mut self, yielded: Yield) {
        self.rest.out.push_back(yielded.message);
        self.rest.yielded += 1;
        self.q.broadcast();
    }

    fn ask(&mut self, ask: Ask) {
        let name = ask.request.callback();
        let Some(callback) = self.q.callback(name) else {
            let q = self.q.clone();
            spawn_task(&self.q.inner.life, "claude sdk callback", async move {
                q.step(Event::Answer(Answer {
                    at: q.now(),
                    id: ask.id,
                    ..Answer::default()
                }));
            });
            return;
        };
        let asked = (name != "mcpMessage").then(|| {
            self.rest.asked += 1;
            Asked {
                order: self.rest.asked,
                yielded_before: self.rest.yielded,
            }
        });
        let (ctx, guard) = self.q.inner.ctx.with_cancel();
        self.rest.asks.insert(ask.id.clone(), guard);
        let before = self.rest.yielded;
        self.q.inner.callbacks.send_modify(|running| *running += 1);
        let calling = Calling(self.q.inner.callbacks.clone());
        let q = self.q.clone();
        let input = ask.request.input();
        let id = ask.id;
        spawn_task(&self.q.inner.life, "claude sdk callback", async move {
            let _calling = calling;
            q.wait_until_reader_took(before).await;
            let answering = async move { callback(ctx, input).await };
            let answered = match asked {
                Some(asked) => ASKED.scope(asked, answering).await,
                None => answering.await,
            };
            let (result, error) = match answered {
                Ok(result) => (result, String::new()),
                Err(error) => (None, error),
            };
            q.answered(Answer {
                at: q.now(),
                id,
                result,
                error,
            });
        });
    }

    fn cancel(&mut self, cancel: Cancel) {
        if let Some(guard) = self.rest.asks.get(&cancel.id) {
            guard.cancel();
        }
    }

    fn resolve(&mut self, resolve: Resolve) {
        if let Some(answer) = self.rest.waiting.remove(&resolve.reference) {
            let _ = answer.send(resolve);
        }
    }

    fn run_opened(&mut self, _: RunOpened) {}

    fn run_ended(&mut self, _: RunEnded) {}

    fn close_input(&mut self) {
        if let Some(process) = &self.q.inner.process {
            process.stdin.close();
        }
    }

    fn refused(&mut self, refused: Refused) {
        self.q.end(self.rest, Some(refused.error));
    }

    fn ended(&mut self, ended: Ended) {
        if !self.rest.ending {
            self.rest.ending = true;
            let q = self.q.clone();
            let life = &self.q.inner.life;
            if ended.no_grace {
                spawn_task(life, "claude sdk stop", q.stop_after_stdin_ends());
            } else {
                spawn_task(life, "claude sdk stop", q.finish());
            }
        }
        self.q.end(self.rest, ended.error);
    }
}

impl Query {
    fn aborted_before_start(life: &Lifetime, ctx: &CancelCtx, prompt: Prompt) -> Query {
        let inner = Inner::new(life, ctx, Options::default(), None, None, Rest::default());
        let q = Query {
            inner: Arc::new(inner),
        };
        q.inner.gone.cancel();
        q.end(&mut q.inner.shared.lock().rest, Some(Error::Aborted));
        prompt.drain(life);
        q
    }

    /// The messages the CLI writes for the caller, then the error that ended the query, if any. Dropping it before
    /// that closes the query, as returning from the SDK's message loop does.
    pub fn messages(&self) -> Messages {
        Messages {
            changed: self.inner.changed.subscribe(),
            q: self.clone(),
            finished: false,
        }
    }

    /// Ready once the query ended, every callback returned and the CLI is gone.
    pub async fn settled(&self) {
        self.inner.settled.done().await;
    }

    /// The error that ended the query, None before it ended and after a clean end.
    pub fn err(&self) -> Option<Error> {
        self.inner.shared.lock().rest.err.clone()
    }

    pub(super) fn now(&self) -> i64 {
        self.inner.clock.now()
    }

    /// Steps the core under the lock the caller holds.
    pub(super) fn drive(
        &self,
        shared: &mut Shared,
        advance: impl FnOnce(State, &mut dyn Effects) -> State,
    ) {
        let state = std::mem::take(&mut shared.state);
        let mut fx = Effector {
            q: self,
            rest: &mut shared.rest,
        };
        shared.state = advance(state, &mut fx);
        self.schedule_tick(shared);
    }

    pub(super) fn step(&self, event: Event) {
        self.step_together([event]);
    }

    /// Steps the events with no CLI line between them.
    pub(super) fn step_together(&self, events: impl IntoIterator<Item = Event>) {
        let mut shared = self.inner.shared.lock();
        for event in events {
            self.drive(&mut shared, |state, fx| step(state, event, fx));
        }
    }

    fn schedule_tick(&self, shared: &Shared) {
        if shared.rest.ended {
            return;
        }
        let due = shared.state.due();
        self.inner
            .due
            .send_if_modified(|at| std::mem::replace(at, due) != due);
    }

    async fn tick(self) {
        let mut due = self.inner.due.subscribe();
        loop {
            let at = *due.borrow_and_update();
            let fire = async {
                match at {
                    0 => std::future::pending().await,
                    at => {
                        let wait =
                            Duration::from_nanos(at.saturating_sub(self.now()).max(0) as u64);
                        #[expect(
                            clippy::disallowed_methods,
                            reason = "the SDK follows the runtime's clock, which its tests pause"
                        )]
                        tokio::time::sleep(wait).await;
                    }
                }
            };
            tokio::select! {
                biased;
                _ = self.inner.done.done() => return,
                changed = due.changed() => if changed.is_err() { return },
                () = fire => {
                    self.step(Event::Tick { at: self.now() });
                    tokio::select! {
                        biased;
                        _ = self.inner.done.done() => return,
                        changed = due.changed() => if changed.is_err() { return },
                    }
                }
            }
        }
    }

    fn broadcast(&self) {
        self.inner.changed.send_replace(());
    }

    async fn wait_until_reader_took(&self, count: usize) {
        let mut changed = self.inner.changed.subscribe();
        loop {
            {
                let shared = self.inner.shared.lock();
                if !(shared.rest.reading && shared.rest.taken < count) {
                    return;
                }
            }
            if changed.changed().await.is_err() {
                return;
            }
        }
    }

    fn answered(&self, answer: Answer) {
        let mut shared = self.inner.shared.lock();
        drop(shared.rest.asks.remove(&answer.id));
        self.drive(&mut shared, |state, fx| {
            step(state, Event::Answer(answer), fx)
        });
    }

    fn end(&self, rest: &mut Rest, err: Option<Error>) {
        if rest.ended {
            return;
        }
        rest.ended = true;
        rest.err = err;
        self.broadcast();
        self.inner.done.cancel();
        let q = self.clone();
        let mut callbacks = self.inner.callbacks.subscribe();
        spawn_task(&self.inner.life, "claude sdk settle", async move {
            let _ = callbacks.wait_for(|running| *running == 0).await;
            q.inner.gone.done().await;
            q.inner.settled.cancel();
        });
    }

    fn callback(&self, name: &str) -> Option<Callback> {
        match name {
            "canUseTool" => Some(self.can_use_tool()),
            "hooks" => Some(self.hook_callback()),
            "onElicitation" => self
                .inner
                .options
                .on_elicitation
                .clone()
                .map(|answer| Box::new(move |ctx, input| answer(ctx, input)) as Callback),
            "onUserDialog" => self
                .inner
                .options
                .on_user_dialog
                .clone()
                .map(|answer| Box::new(move |ctx, input| answer(ctx, input)) as Callback),
            "mcpMessage" => Some(self.mcp_message()),
            _ => None,
        }
    }

    fn hook_callback(&self) -> Callback {
        let mut by_id = hook_callbacks(&self.inner.options);
        Box::new(move |ctx, input| {
            #[derive(serde::Deserialize)]
            struct Call {
                #[serde(rename = "callbackId", default)]
                callback_id: String,
                input: Option<Raw>,
                #[serde(rename = "toolUseID")]
                tool_use_id: Option<String>,
            }
            let call: Call = match parse(input.get()) {
                Ok(call) => call,
                Err(e) => return failed(e.to_string()),
            };
            let Some(hook) = by_id.remove(&call.callback_id) else {
                let unknown = Error::UnknownHookCallback {
                    callback_id: call.callback_id,
                };
                return failed(unknown.to_string());
            };
            let input = call.input.unwrap_or_else(null_raw);
            hook(ctx, input, call.tool_use_id)
        })
    }

    fn can_use_tool(&self) -> Callback {
        let can = self.inner.options.can_use_tool.clone();
        Box::new(move |ctx, input| {
            let Some(can) = can else {
                return failed("claudesdk: canUseTool callback is not provided".to_string());
            };
            #[derive(serde::Deserialize)]
            struct Args {
                #[serde(rename = "toolName", default)]
                tool_name: String,
                input: Option<Raw>,
                #[serde(default)]
                options: ToolPermissionOptions,
            }
            let args: Args = match parse(input.get()) {
                Ok(args) => args,
                Err(e) => return failed(e.to_string()),
            };
            let tool_input = args.input.unwrap_or_else(null_raw);
            let answer = can(ctx, args.tool_name, tool_input, args.options);
            Box::pin(async move { Ok(Some(to_raw(&answer.await?))) })
        })
    }
}

fn failed(error: String) -> Answered<Option<Raw>> {
    Box::pin(std::future::ready(Err(error)))
}

/// The reader of a query's messages.
pub struct Messages {
    q: Query,
    changed: watch::Receiver<()>,
    finished: bool,
}

struct Reading<'a> {
    q: &'a Query,
    woke: bool,
}

impl Drop for Reading<'_> {
    fn drop(&mut self) {
        self.q.inner.shared.lock().rest.reading = false;
        if !self.woke {
            self.q.broadcast();
        }
    }
}

impl Messages {
    /// Cancel safe: a message is taken only by the call that returns it.
    pub async fn next(&mut self) -> Option<Result<Message, Error>> {
        if self.finished {
            return None;
        }
        loop {
            self.changed.borrow_and_update();
            {
                let mut shared = self.q.inner.shared.lock();
                if let Some(message) = shared.rest.out.pop_front() {
                    shared.rest.taken += 1;
                    drop(shared);
                    self.q.broadcast();
                    return Some(Ok(message));
                }
                if shared.rest.ended {
                    self.finished = true;
                    return shared.rest.err.clone().map(Err);
                }
                shared.rest.reading = true;
            }
            let mut reading = Reading {
                q: &self.q,
                woke: false,
            };
            let changed = self.changed.changed().await;
            reading.woke = true;
            drop(reading);
            if changed.is_err() {
                return None;
            }
        }
    }
}

impl Drop for Messages {
    fn drop(&mut self) {
        if !self.finished {
            self.q.begin_close();
        }
    }
}
