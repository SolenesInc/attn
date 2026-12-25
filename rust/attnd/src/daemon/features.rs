//! What each feature brings to the daemon. A feature says it once, in its own `register`; the core names each feature once.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Weak};
use std::time::Duration;

use attn_foundation::command::{self, Caller, Handler, HandlerError, Layer, Then};
use attn_foundation::setting::Setting;
use attn_links::bridge::{Conn, NewChannel};
use attn_machine::jobs::{self, Failure, HandlerConfig, Job};
use attn_rt::bus::{Event, Filter, Gap, Rules};
use attn_rt::receive::{Commands, Route};
use attn_rt::{BoxFuture, CancelCtx};
use attn_store::NotificationRecord;
use hyper::body::Incoming;
use hyper::{Request, Response};
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};

use super::Daemon;
use super::steps::Step;
use super::websocket::{HttpBody, WsClient};
use crate::phones::{PhoneConn, Unread, read_address, read_command};

/// What a client is told in place of a command that is not converted.
pub const COMMANDS_INSTEAD: &str = "this daemon runs only the commands it has converted";

const BOTH: &str = "both converted and left out";

/// What the Go daemon does in one feature and this one does not yet. Converting it removes the line.
#[derive(Clone, Copy)]
pub struct Unconverted {
    pub app: &'static [&'static str],
    pub socket: &'static [&'static str],
    /// The parts of commands that run on the machine they name.
    pub machine: &'static [&'static str],
    pub catalog: &'static [&'static str],
    /// What a phone sends through the Home Gateway.
    pub gateway: &'static [&'static str],
    pub bridge_channels: &'static [&'static str],
    pub http: &'static [&'static str],
    pub steps: &'static [Step],
    /// The kinds of jobs that stay queued.
    pub jobs: &'static [&'static str],
    /// Those whose check of a new value is missing.
    pub settings: &'static [&'static Setting],
    /// Smaller parts, and what this daemon does in their place.
    pub parts: &'static [(&'static str, &'static str)],
}

impl Unconverted {
    pub const NOTHING: Unconverted = Unconverted {
        app: &[],
        socket: &[],
        machine: &[],
        catalog: &[],
        gateway: &[],
        bridge_channels: &[],
        http: &[],
        steps: &[],
        jobs: &[],
        settings: &[],
        parts: &[],
    };
}

type RunStep = Box<dyn Fn(Arc<Daemon>, CancelCtx) -> BoxFuture<Result<(), String>> + Send + Sync>;
type ReadFields =
    Box<dyn Fn(Arc<Daemon>, String) -> BoxFuture<Result<Map<String, Value>, String>> + Send + Sync>;
type RunCatalog = Box<dyn FnOnce(Weak<Daemon>) -> Handler + Send + Sync>;
type RunJob =
    Arc<dyn Fn(Arc<Daemon>, CancelCtx, Job) -> BoxFuture<Result<String, Failure>> + Send + Sync>;
type RenderFailure = Box<dyn Fn(Arc<Daemon>, Job) -> BoxFuture<NotificationRecord> + Send + Sync>;
type OnClient = Box<dyn Fn(Arc<Daemon>, Arc<WsClient>) -> BoxFuture<()> + Send + Sync>;
type OnPhone =
    Box<dyn Fn(Arc<Daemon>, Arc<PhoneConn>, &[u8]) -> BoxFuture<Result<(), String>> + Send + Sync>;
type OnChannel = Arc<dyn Fn(Arc<Daemon>, Conn, NewChannel) -> BoxFuture<()> + Send + Sync>;
type OnHttp =
    Box<dyn Fn(Arc<Daemon>, Request<Incoming>) -> BoxFuture<Response<HttpBody>> + Send + Sync>;
type CheckSetting =
    Box<dyn Fn(Arc<Daemon>, String, String) -> BoxFuture<Result<(), String>> + Send + Sync>;
type OnSetting = Box<dyn Fn(Arc<Daemon>, SettingChange) -> BoxFuture<()> + Send + Sync>;
type OnReset = Box<dyn Fn(&Daemon) + Send + Sync>;
type OnGap =
    Box<dyn Fn(Arc<Daemon>, CancelCtx, Option<Gap>) -> BoxFuture<Result<(), String>> + Send + Sync>;
type OnEvent =
    Box<dyn Fn(Arc<Daemon>, CancelCtx, Event) -> BoxFuture<Result<(), String>> + Send + Sync>;

/// The end of a bridge that serves a channel.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum End {
    Home,
    Outpost,
}

/// A setting that has a new value.
#[derive(Clone, Debug)]
pub struct SettingChange {
    pub key: String,
    pub value: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Runs {
    /// On every machine whose home is not held.
    Everywhere,
    AtHome,
}

pub struct JobKind {
    pub kind: &'static str,
    pub runs: Runs,
    /// Of a kind that runs again and again. None from it leaves the kind out.
    pub every: Option<fn(&Daemon) -> Option<Duration>>,
    pub config: HandlerConfig,
    run: RunJob,
}

impl JobKind {
    pub fn handler(&self, d: Weak<Daemon>) -> jobs::Handler {
        let run = self.run.clone();
        Arc::new(move |ctx, job| match d.upgrade() {
            Some(d) => run(d, ctx, job),
            None => Box::pin(async { Err("the daemon is stopping".into()) }),
        })
    }
}

/// A consumer whose place in the event log outlives a restart.
struct Consumer {
    name: &'static str,
    filter: Filter,
    before_drain: OnGap,
    handle: OnEvent,
}

/// Stands for the profile of a client that shows a whole machine.
pub const WHOLE_MACHINE: &str = "\0machine";
pub const RELAYED: &str = "\0relayed:";

struct Snapshot {
    /// Clients that show no profile get it too.
    also_without_profile: bool,
    /// A client that shows this whole machine gets the fields that are read for WHOLE_MACHINE.
    of_machine: bool,
    /// A client that an outpost relays gets the fields that are read for its profile behind RELAYED.
    of_relayed: bool,
    fields: ReadFields,
}

/// What a feature puts into a client's first message, and what it does once that message is queued.
pub struct FirstPart {
    pub fields: Map<String, Value>,
    pub sent: Option<Sent>,
}

pub type Sent = Box<dyn FnOnce() + Send>;

type ReadFirstPart =
    Box<dyn Fn(Arc<Daemon>, Arc<WsClient>) -> BoxFuture<Result<FirstPart, String>> + Send + Sync>;

#[derive(Default)]
pub struct Features {
    pub commands: Commands<Daemon>,
    pub projections: Rules<Daemon>,
    /// What the daemon itself does about an event, whether or not a client is connected. The publisher waits for it, so it
    /// must not publish.
    pub reactions: Rules<Daemon>,
    catalog: HashMap<&'static str, RunCatalog>,
    snapshots: HashMap<&'static str, Snapshot>,
    first_screen: Vec<ReadFirstPart>,
    steps: HashMap<Step, RunStep>,
    pub jobs: Vec<JobKind>,
    failures: HashMap<&'static str, RenderFailure>,
    consumers: Vec<Consumer>,
    setting_checks: HashMap<&'static str, CheckSetting>,
    setting_changes: Vec<(Vec<&'static Setting>, OnSetting)>,
    pub gateway: HashMap<&'static str, OnPhone>,
    pub bridge_channels: HashMap<(End, &'static str), OnChannel>,
    http: Vec<(&'static str, OnHttp)>,
    client_gone: Vec<OnClient>,
    left_profile: Vec<OnClient>,
    home_reset: Vec<OnReset>,
    left_out_settings: HashSet<&'static str>,
    left_out_steps: HashSet<Step>,
    left_out_parts: Vec<(&'static str, &'static str)>,
    leaves_out_jobs: bool,
    left_out_catalog: Vec<&'static str>,
}

fn once<K: std::hash::Hash + Eq + std::fmt::Debug, V>(map: &mut HashMap<K, V>, key: K, value: V) {
    let twice = format!("{key:?} is registered twice");
    assert!(map.insert(key, value).is_none(), "{twice}");
}

impl Features {
    /// A command of the catalog, which `attn` and the agents' tools run.
    pub fn catalog<A, F>(
        &mut self,
        name: &'static str,
        run: impl Fn(Arc<Daemon>, CancelCtx, Caller, A) -> F + Send + Sync + 'static,
    ) where
        A: DeserializeOwned + Default + Send + 'static,
        F: Future<Output = Result<Then, HandlerError>> + Send + 'static,
    {
        let run = Arc::new(run);
        let handler: RunCatalog = Box::new(move |d| {
            command::typed(move |ctx, caller, args| {
                let (d, run) = (d.upgrade(), run.clone());
                async move {
                    let d = d.ok_or(super::STOPPING)?;
                    run(d, ctx, caller, args).await
                }
            })
        });
        once(&mut self.catalog, name, handler);
    }

    /// A message with the whole of something, sent again whenever it changes. The fields are read for each profile that a
    /// client shows.
    pub fn snapshot<F>(
        &mut self,
        event: &'static str,
        fields: impl Fn(Arc<Daemon>, String) -> F + Send + Sync + 'static,
    ) where
        F: Future<Output = Result<Map<String, Value>, String>> + Send + 'static,
    {
        self.add_snapshot(event, false, fields);
    }

    /// As `snapshot`, and a client that shows no profile gets the fields that are read for an empty one.
    pub fn snapshot_also_without_profile<F>(
        &mut self,
        event: &'static str,
        fields: impl Fn(Arc<Daemon>, String) -> F + Send + Sync + 'static,
    ) where
        F: Future<Output = Result<Map<String, Value>, String>> + Send + 'static,
    {
        self.add_snapshot(event, true, fields);
    }

    /// A snapshot that is the same whatever profile a client shows, also when it shows none.
    pub fn snapshot_for_all<F>(
        &mut self,
        event: &'static str,
        fields: impl Fn(Arc<Daemon>) -> F + Send + Sync + 'static,
    ) where
        F: Future<Output = Result<Map<String, Value>, String>> + Send + 'static,
    {
        self.add_snapshot(event, true, move |d, _| fields(d));
    }

    fn add_snapshot<F>(
        &mut self,
        event: &'static str,
        also_without_profile: bool,
        fields: impl Fn(Arc<Daemon>, String) -> F + Send + Sync + 'static,
    ) where
        F: Future<Output = Result<Map<String, Value>, String>> + Send + 'static,
    {
        let snapshot = Snapshot {
            also_without_profile,
            of_machine: false,
            of_relayed: false,
            fields: Box::new(move |d, profile| Box::pin(fields(d, profile))),
        };
        once(&mut self.snapshots, event, snapshot);
    }

    /// As `snapshot`, and a client that shows this whole machine gets the fields that are read for `WHOLE_MACHINE`.
    pub fn snapshot_also_of_machine<F>(
        &mut self,
        event: &'static str,
        fields: impl Fn(Arc<Daemon>, String) -> F + Send + Sync + 'static,
    ) where
        F: Future<Output = Result<Map<String, Value>, String>> + Send + 'static,
    {
        self.add_snapshot(event, false, fields);
        if let Some(snapshot) = self.snapshots.get_mut(event) {
            snapshot.of_machine = true;
        }
    }

    /// As `snapshot`, and a client that an outpost relays gets the fields that are read for its profile behind `RELAYED`.
    pub fn snapshot_also_relayed<F>(
        &mut self,
        event: &'static str,
        fields: impl Fn(Arc<Daemon>, String) -> F + Send + Sync + 'static,
    ) where
        F: Future<Output = Result<Map<String, Value>, String>> + Send + 'static,
    {
        self.add_snapshot(event, false, fields);
        if let Some(snapshot) = self.snapshots.get_mut(event) {
            snapshot.of_relayed = true;
        }
    }

    /// Fields of the first message that a client gets.
    pub fn first_screen<F>(
        &mut self,
        fields: impl Fn(Arc<Daemon>, String) -> F + Send + Sync + 'static,
    ) where
        F: Future<Output = Result<Map<String, Value>, String>> + Send + 'static,
    {
        self.first_screen_of_client(move |d, client| {
            let read = fields(d, client.selected_profile());
            async move {
                let fields = read.await?;
                Ok(FirstPart { fields, sent: None })
            }
        });
    }

    /// As `first_screen`, for a part that the client itself keeps something of.
    pub fn first_screen_of_client<F>(
        &mut self,
        part: impl Fn(Arc<Daemon>, Arc<WsClient>) -> F + Send + Sync + 'static,
    ) where
        F: Future<Output = Result<FirstPart, String>> + Send + 'static,
    {
        self.first_screen
            .push(Box::new(move |d, client| Box::pin(part(d, client))));
    }

    /// One step of the lists in `steps.rs`. An error ends the list, so a step that may fail without harm logs it instead.
    pub fn step<F>(
        &mut self,
        step: Step,
        run: impl Fn(Arc<Daemon>, CancelCtx) -> F + Send + Sync + 'static,
    ) where
        F: Future<Output = Result<(), String>> + Send + 'static,
    {
        let run: RunStep = Box::new(move |d, ctx| Box::pin(run(d, ctx)));
        once(&mut self.steps, step, run);
    }

    pub fn job<F>(
        &mut self,
        kind: &'static str,
        runs: Runs,
        config: HandlerConfig,
        run: impl Fn(Arc<Daemon>, CancelCtx, Job) -> F + Send + Sync + 'static,
    ) where
        F: Future<Output = Result<String, Failure>> + Send + 'static,
    {
        self.add_job(kind, runs, None, config, run);
    }

    /// A job that runs again and again. Without an interval it does not run.
    pub fn cron<F>(
        &mut self,
        kind: &'static str,
        runs: Runs,
        every: fn(&Daemon) -> Option<Duration>,
        config: HandlerConfig,
        run: impl Fn(Arc<Daemon>, CancelCtx, Job) -> F + Send + Sync + 'static,
    ) where
        F: Future<Output = Result<String, Failure>> + Send + 'static,
    {
        self.add_job(kind, runs, Some(every), config, run);
    }

    fn add_job<F>(
        &mut self,
        kind: &'static str,
        runs: Runs,
        every: Option<fn(&Daemon) -> Option<Duration>>,
        config: HandlerConfig,
        run: impl Fn(Arc<Daemon>, CancelCtx, Job) -> F + Send + Sync + 'static,
    ) where
        F: Future<Output = Result<String, Failure>> + Send + 'static,
    {
        self.jobs.push(JobKind {
            kind,
            runs,
            every,
            config,
            run: Arc::new(move |d, ctx, job| Box::pin(run(d, ctx, job))),
        });
    }

    /// The words of the notification for a job of this kind that failed for good.
    pub fn job_failure<F>(
        &mut self,
        kind: &'static str,
        render: impl Fn(Arc<Daemon>, Job) -> F + Send + Sync + 'static,
    ) where
        F: Future<Output = NotificationRecord> + Send + 'static,
    {
        let render: RenderFailure = Box::new(move |d, job| Box::pin(render(d, job)));
        once(&mut self.failures, kind, render);
    }

    /// `before_drain` runs before the first event, with what the log no longer holds of the consumer's events.
    pub fn consumer<B, H>(
        &mut self,
        name: &'static str,
        filter: impl Into<Filter>,
        before_drain: impl Fn(Arc<Daemon>, CancelCtx, Option<Gap>) -> B + Send + Sync + 'static,
        handle: impl Fn(Arc<Daemon>, CancelCtx, Event) -> H + Send + Sync + 'static,
    ) where
        B: Future<Output = Result<(), String>> + Send + 'static,
        H: Future<Output = Result<(), String>> + Send + 'static,
    {
        self.consumers.push(Consumer {
            name,
            filter: filter.into(),
            before_drain: Box::new(move |d, ctx, gap| Box::pin(before_drain(d, ctx, gap))),
            handle: Box::new(move |d, ctx, event| Box::pin(handle(d, ctx, event))),
        });
    }

    /// What a new value of a setting declared `Checked` must be. `check` gets the key, which a family of settings needs, and
    /// the value.
    pub fn setting_check<F: Future<Output = Result<(), String>> + Send + 'static>(
        &mut self,
        setting: &'static Setting,
        check: impl Fn(Arc<Daemon>, String, String) -> F + Send + Sync + 'static,
    ) {
        let check: CheckSetting = Box::new(move |d, key, value| Box::pin(check(d, key, value)));
        once(&mut self.setting_checks, &setting.key, check);
    }

    /// Runs after one of the settings got a new value.
    pub fn setting_changed<F: Future<Output = ()> + Send + 'static>(
        &mut self,
        settings: impl IntoIterator<Item = &'static Setting>,
        run: impl Fn(Arc<Daemon>, SettingChange) -> F + Send + Sync + 'static,
    ) {
        self.setting_changes.push((
            settings.into_iter().collect(),
            Box::new(move |d, change| Box::pin(run(d, change))),
        ));
    }

    /// What a phone sends through the Home Gateway. `unread` answers a message that does not read.
    pub fn gateway<M, F>(
        &mut self,
        cmd: &'static str,
        unread: Unread,
        run: impl Fn(Arc<Daemon>, Arc<PhoneConn>, M) -> F + Send + Sync + 'static,
    ) where
        M: DeserializeOwned + Send + 'static,
        F: Future<Output = Result<(), String>> + Send + 'static,
    {
        let run: OnPhone = Box::new(move |d, phone, frame| match read_command(cmd, frame) {
            Ok(message) => Box::pin(run(d, phone, message)),
            Err(why) => {
                d.logf(&format!(
                    "Home Gateway: phone {} sent {}, which does not decode: {why}",
                    phone.phone.id,
                    String::from_utf8_lossy(frame)
                ));
                let answer = unread(read_address(frame), why);
                Box::pin(async move {
                    match answer {
                        Some(answer) => phone.send_frame(&answer).await,
                        None => Ok(()),
                    }
                })
            }
        });
        once(&mut self.gateway, cmd, run);
    }

    /// What the machine at the other end of a bridge opens here. The next channel waits until this returns.
    pub fn bridge_channel<F: Future<Output = ()> + Send + 'static>(
        &mut self,
        end: End,
        kind: &'static str,
        run: impl Fn(Arc<Daemon>, Conn, NewChannel) -> F + Send + Sync + 'static,
    ) {
        let run: OnChannel = Arc::new(move |d, conn, channel| Box::pin(run(d, conn, channel)));
        once(&mut self.bridge_channels, (end, kind), run);
    }

    /// An HTTP path, or everything under one that ends with a slash.
    pub fn http<F: Future<Output = Response<HttpBody>> + Send + 'static>(
        &mut self,
        path: &'static str,
        run: impl Fn(Arc<Daemon>, Request<Incoming>) -> F + Send + Sync + 'static,
    ) {
        self.http
            .push((path, Box::new(move |d, request| Box::pin(run(d, request)))));
    }

    /// Runs when a client's connection has ended and its last command was handled.
    pub fn client_gone<F: Future<Output = ()> + Send + 'static>(
        &mut self,
        run: impl Fn(Arc<Daemon>, Arc<WsClient>) -> F + Send + Sync + 'static,
    ) {
        self.client_gone
            .push(Box::new(move |d, client| Box::pin(run(d, client))));
    }

    /// Runs when a client has turned to another profile.
    pub fn left_profile<F: Future<Output = ()> + Send + 'static>(
        &mut self,
        run: impl Fn(Arc<Daemon>, Arc<WsClient>) -> F + Send + Sync + 'static,
    ) {
        self.left_profile
            .push(Box::new(move |d, client| Box::pin(run(d, client))));
    }

    /// Forgets what the feature keeps in memory of the home, when this machine stops being it.
    pub fn home_reset(&mut self, forget: impl Fn(&Daemon) + Send + Sync + 'static) {
        self.home_reset.push(Box::new(forget));
    }

    /// Comes last in a feature's registration.
    pub fn left_out(&mut self, missing: &Unconverted) {
        for (route, names) in [
            (Route::App, missing.app),
            (Route::Socket, missing.socket),
            (Route::Machine, missing.machine),
        ] {
            self.commands.left_out(route, names, COMMANDS_INSTEAD);
        }
        self.left_out_catalog.extend(missing.catalog);
        self.left_out_steps.extend(missing.steps);
        for setting in missing.settings {
            let served = self.setting_checks.contains_key(&*setting.key);
            assert!(!served, "{setting}: {BOTH}");
            self.left_out_settings.insert(&setting.key);
        }
        for name in missing.gateway {
            assert!(!self.gateway.contains_key(name), "{name}: {BOTH}");
        }
        for name in missing.bridge_channels {
            let served = self.bridge_channels.keys().any(|(_, kind)| kind == name);
            assert!(!served, "{name}: {BOTH}");
        }
        for name in missing.http {
            assert!(
                !self.http.iter().any(|(path, _)| path == name),
                "{name}: {BOTH}"
            );
        }
        for name in missing.jobs {
            assert!(
                !self.jobs.iter().any(|job| job.kind == *name),
                "{name}: {BOTH}"
            );
        }
        self.leaves_out_jobs |= !missing.jobs.is_empty();
        self.left_out_parts.extend(missing.parts);
    }

    /// Whether a job in the queue can be of a kind that only the Go daemon runs. It stays queued until then, and once every
    /// kind is converted, an unknown one fails as in Go.
    pub fn leaves_out_jobs(&self) -> bool {
        self.leaves_out_jobs
    }

    pub fn left_out_parts(&self) -> &[(&'static str, &'static str)] {
        &self.left_out_parts
    }

    /// The commands of the catalog. One that is not converted refuses by name.
    pub fn layer(&mut self, d: &Weak<Daemon>) -> Result<Layer, String> {
        let mut handlers: HashMap<&'static str, Handler> = HashMap::new();
        for (name, handler) in std::mem::take(&mut self.catalog) {
            once(&mut handlers, name, handler(d.clone()));
        }
        for &name in &self.left_out_catalog {
            let refuse: Handler = Arc::new(move |_, _, _| {
                let refusal = command::Refusal {
                    code: "not_converted".into(),
                    message: format!("{name} is not converted: {COMMANDS_INSTEAD}"),
                    ..command::Refusal::default()
                };
                Box::pin(async move { Err(refusal.into()) })
            });
            once(&mut handlers, name, refuse);
        }
        Layer::new(handlers)
    }

    pub async fn answer_http(
        &self,
        d: &Arc<Daemon>,
        request: Request<Incoming>,
    ) -> Option<Response<HttpBody>> {
        let asked = request.uri().path();
        let (_, run) = self
            .http
            .iter()
            .find(|(path, _)| asked == *path || (path.ends_with('/') && asked.starts_with(path)))?;
        Some(run(d.clone(), request).await)
    }

    pub async fn run_step(
        &self,
        d: &Arc<Daemon>,
        step: Step,
        ctx: CancelCtx,
    ) -> Result<(), String> {
        match self.steps.get(&step) {
            Some(run) => run(d.clone(), ctx).await,
            None => Ok(()),
        }
    }

    /// Registers the consumers with the event log before it starts.
    pub async fn register_consumers(&self, d: &Arc<Daemon>) -> Result<(), String> {
        for (at, consumer) in self.consumers.iter().enumerate() {
            let (before, handling) = (Arc::downgrade(d), Arc::downgrade(d));
            let before_drain = move |ctx, _, gap| {
                let d = before.upgrade();
                async move {
                    let d = d.ok_or(super::STOPPING)?;
                    (d.features.consumers[at].before_drain)(d.clone(), ctx, gap).await
                }
            };
            let handle = move |ctx, event| {
                let d = handling.upgrade();
                async move {
                    let d = d.ok_or(super::STOPPING)?;
                    (d.features.consumers[at].handle)(d.clone(), ctx, event).await
                }
            };
            let filter = consumer.filter.clone();
            d.bus
                .register_with_pre_drain(consumer.name, filter, before_drain, handle)
                .await
                .map_err(|err| err.to_string())?;
        }
        Ok(())
    }

    /// What the snapshot is read for when this client gets it: its profile, also behind `RELAYED`, or `WHOLE_MACHINE`.
    pub fn snapshot_scope(&self, event: &str, client: &WsClient) -> String {
        let told = self.snapshots.get(event);
        if client.machine_link && told.is_some_and(|told| told.of_machine) {
            return WHOLE_MACHINE.into();
        }
        let profile = client.selected_profile();
        let relayed = client.relay.is_some() && told.is_some_and(|told| told.of_relayed);
        match relayed && !profile.is_empty() {
            true => format!("{RELAYED}{profile}"),
            false => profile,
        }
    }

    /// Whether a client gets the snapshot when what it tells changes. One that shows a whole machine gets none that is only
    /// about a profile.
    pub fn snapshot_reaches(&self, event: &str, client: &WsClient) -> bool {
        let told = self.snapshots.get(event);
        !client.machine_link || told.is_none_or(|told| told.of_machine || told.also_without_profile)
    }

    /// None when the snapshot is not for a client that shows this profile.
    pub async fn snapshot_fields(
        &self,
        d: &Arc<Daemon>,
        event: &str,
        profile: &str,
    ) -> Result<Option<Map<String, Value>>, String> {
        let snapshot = self.snapshots.get(event);
        let snapshot =
            snapshot.ok_or_else(|| format!("no feature registers the snapshot {event}"))?;
        if profile.is_empty() && !snapshot.also_without_profile {
            return Ok(None);
        }
        (snapshot.fields)(d.clone(), profile.to_string())
            .await
            .map(Some)
    }

    pub async fn first_screen_fields(
        &self,
        d: &Arc<Daemon>,
        client: &Arc<WsClient>,
    ) -> (Map<String, Value>, Vec<Sent>) {
        let mut fields = Map::new();
        let mut sent = Vec::new();
        for read in &self.first_screen {
            match read(d.clone(), client.clone()).await {
                Ok(part) => {
                    fields.extend(part.fields);
                    sent.extend(part.sent);
                }
                Err(err) => d.logf(&format!("initial state: {err}")),
            }
        }
        (fields, sent)
    }

    pub async fn check_setting(
        &self,
        d: &Arc<Daemon>,
        setting: &Setting,
        key: &str,
        value: &str,
    ) -> Result<(), String> {
        match self.setting_checks.get(&*setting.key) {
            Some(check) => check(d.clone(), key.into(), value.into()).await,
            None => Err(format!(
                "{key} is not converted: this daemon does not change it"
            )),
        }
    }

    pub async fn tell_setting_changed(
        &self,
        d: &Arc<Daemon>,
        setting: &Setting,
        change: &SettingChange,
    ) {
        for (settings, run) in &self.setting_changes {
            if settings.iter().any(|named| named.key == setting.key) {
                run(d.clone(), change.clone()).await;
            }
        }
    }

    pub async fn job_failure_words(
        &self,
        d: &Arc<Daemon>,
        job: &Job,
    ) -> Option<NotificationRecord> {
        let render = self.failures.get(job.kind.as_str())?;
        Some(render(d.clone(), job.clone()).await)
    }

    pub async fn tell_client_gone(&self, d: &Arc<Daemon>, client: &Arc<WsClient>) {
        for run in &self.client_gone {
            run(d.clone(), client.clone()).await;
        }
    }

    pub async fn tell_left_profile(&self, d: &Arc<Daemon>, client: &Arc<WsClient>) {
        for run in &self.left_profile {
            run(d.clone(), client.clone()).await;
        }
    }

    pub fn reset_home(&self, d: &Daemon) {
        for forget in &self.home_reset {
            forget(d);
        }
    }
}

/// Every feature, each named once. Rules for one event run in this order.
pub fn all() -> Features {
    let mut f = Features::default();
    super::register(&mut f);
    crate::terminals::register(&mut f);
    crate::sessions::register(&mut f);
    crate::conversations::register(&mut f);
    crate::monitor::register(&mut f);
    crate::agents::register(&mut f);
    crate::plugins::register(&mut f);
    crate::repositories::register(&mut f);
    crate::machines::register(&mut f);
    crate::garden::register(&mut f);
    crate::asks::register(&mut f);
    crate::documents::register(&mut f);
    crate::modules::register(&mut f);
    crate::desktops_files::register(&mut f);
    crate::crew::register(&mut f);
    crate::delegation::register(&mut f);
    crate::phones::register(&mut f);
    crate::home::register(&mut f);
    f.commands.account_for(attn_protocol::COMMANDS);
    f
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};
    use std::sync::Weak;

    use attn_foundation::setting;
    use serde_json::Value;

    use super::super::steps;

    #[derive(serde::Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct Printed {
        call: [Value; 2],
        answer: [Value; 2],
    }

    /// The value without what a machine of either build reads as nothing.
    fn said(value: &Value) -> Value {
        let nothing = |value: &Value| match value {
            Value::Null => true,
            Value::Bool(yes) => !yes,
            Value::Number(number) => number.as_f64() == Some(0.0),
            Value::String(text) => text.is_empty(),
            Value::Array(items) => items.is_empty(),
            Value::Object(fields) => fields.is_empty(),
        };
        match value {
            Value::Object(fields) => {
                let fields = fields
                    .iter()
                    .map(|(name, value)| (name.clone(), said(value)));
                Value::Object(fields.filter(|(_, value)| !nothing(value)).collect())
            }
            Value::Array(items) => items.iter().map(said).collect(),
            other => other.clone(),
        }
    }

    #[test]
    fn a_machine_of_the_go_build_and_this_one_read_each_others_commands() {
        const PRINTED: &str = include_str!("../../testdata/machine_commands.json");
        let printed: BTreeMap<String, Printed> = serde_json::from_str(PRINTED).unwrap();
        let commands = super::all().commands;
        let mut wrong = Vec::new();
        let here: BTreeSet<&str> = commands.parts().collect();
        let both = printed
            .iter()
            .filter(|(cmd, _)| here.contains(cmd.as_str()));
        for (cmd, Printed { call, answer }) in both {
            for (call, answer) in call.iter().zip(answer) {
                match commands.reread_part(cmd, &call.to_string(), &answer.to_string()) {
                    Err(err) => wrong.push(format!("{cmd}: {err}")),
                    Ok(reread) => {
                        for (go, rust) in [(call, reread.0), (answer, reread.1)] {
                            if said(go) != said(&rust) {
                                wrong.push(format!("{cmd}: Go {go}\n  this build {rust}"));
                            }
                        }
                    }
                }
            }
        }
        let go: BTreeSet<&str> = printed.keys().map(String::as_str).collect();
        for cmd in here.difference(&go) {
            wrong.push(format!(
                "{cmd}: only this build runs it for another machine"
            ));
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    #[test]
    fn every_command_and_step_is_converted_or_left_out_by_one_feature() {
        let mut features = super::all();
        for step in steps::all() {
            let converted = features.steps.contains_key(&step);
            let left_out = features.left_out_steps.contains(&step);
            assert!(
                converted != left_out,
                "{step:?}: converted {converted}, left out {left_out}"
            );
        }
        for setting in setting::all().filter(|setting| setting.kind == setting::Kind::Checked) {
            let converted = features.setting_checks.contains_key(&*setting.key);
            let left_out = features.left_out_settings.contains(&*setting.key);
            assert!(
                converted != left_out,
                "{setting}: converted {converted}, left out {left_out}"
            );
        }
        if let Err(problems) = features.layer(&Weak::new()) {
            panic!("{problems}");
        }
    }
}
