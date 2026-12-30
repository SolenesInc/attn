use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Weak};
use std::time::Duration;

use attn_foundation::command::Handler;
use attn_foundation::setting::Setting;
use attn_links::bridge::{Conn, NewChannel};
use attn_machine::jobs::{Failure, HandlerConfig, Job};
use attn_network::answers::HttpBody;
use attn_rt::bus::{Event, Filter, Gap, Handled, PreDrain, Rules};
use attn_rt::receive::Commands;
use attn_rt::{BoxFuture, CancelCtx};
use attn_store::NotificationRecord;
use hyper::body::Incoming;
use hyper::{Request, Response};
use serde_json::{Map, Value};

use crate::daemon::Daemon;
use crate::daemon::steps::Step;
use crate::daemon::websocket::WsClient;
use crate::phones::home_gateway::PhoneConn;

pub type RunStep =
    Box<dyn Fn(Arc<Daemon>, CancelCtx) -> BoxFuture<Result<(), String>> + Send + Sync>;

pub type ReadFields =
    Box<dyn Fn(Arc<Daemon>, String) -> BoxFuture<Result<Map<String, Value>, String>> + Send + Sync>;

pub type RunCatalog = Box<dyn FnOnce(Weak<Daemon>) -> Handler + Send + Sync>;

pub type RunJob =
    Arc<dyn Fn(Arc<Daemon>, CancelCtx, Job) -> BoxFuture<Result<String, Failure>> + Send + Sync>;

pub type RenderFailure =
    Box<dyn Fn(Arc<Daemon>, Job) -> BoxFuture<NotificationRecord> + Send + Sync>;

pub type OnClient = Box<dyn Fn(Arc<Daemon>, Arc<WsClient>) -> BoxFuture<()> + Send + Sync>;

pub type OnPhone =
    Box<dyn Fn(Arc<Daemon>, Arc<PhoneConn>, &[u8]) -> BoxFuture<Result<(), String>> + Send + Sync>;

pub type OnChannel = Arc<dyn Fn(Arc<Daemon>, Conn, NewChannel) -> BoxFuture<()> + Send + Sync>;

pub type OnHttp =
    Box<dyn Fn(Arc<Daemon>, Request<Incoming>) -> BoxFuture<Response<HttpBody>> + Send + Sync>;

pub type CheckSetting =
    Box<dyn Fn(Arc<Daemon>, String, String) -> BoxFuture<Result<(), String>> + Send + Sync>;

pub type OnSetting = Box<dyn Fn(Arc<Daemon>, SettingChange) -> BoxFuture<()> + Send + Sync>;

pub type OnReset = Box<dyn Fn(&Daemon) + Send + Sync>;

pub type OnGap =
    Box<dyn Fn(Arc<Daemon>, CancelCtx, Option<Gap>) -> BoxFuture<PreDrain> + Send + Sync>;

pub type OnEvent = Box<dyn Fn(Arc<Daemon>, CancelCtx, Event) -> BoxFuture<Handled> + Send + Sync>;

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
    pub run: RunJob,
}

/// A consumer whose place in the event log outlives a restart.
pub struct Consumer {
    pub name: &'static str,
    pub filter: Filter,
    pub before_drain: OnGap,
    pub handle: OnEvent,
}

pub struct Snapshot {
    /// Clients that show no profile get it too.
    pub also_without_profile: bool,
    /// A client that shows this whole machine gets the fields that are read for WHOLE_MACHINE.
    pub of_machine: bool,
    /// A client that an outpost relays gets the fields that are read for its profile behind RELAYED.
    pub of_relayed: bool,
    /// A client that has it already as it is now is not sent it again.
    pub only_news: bool,
    pub fields: ReadFields,
}

/// What a feature puts into a client's first message, and what it does once that message is queued.
pub struct FirstPart {
    pub fields: Map<String, Value>,
    pub sent: Option<Sent>,
}

pub type Sent = Box<dyn FnOnce() + Send>;

pub type ReadFirstPart =
    Box<dyn Fn(Arc<Daemon>, Arc<WsClient>) -> BoxFuture<Result<FirstPart, String>> + Send + Sync>;

#[derive(Default)]
pub struct Features {
    pub commands: Commands<Daemon>,
    pub projections: Rules<Daemon>,
    /// What the daemon itself does about an event, whether or not a client is connected. The publisher waits for it, so it
    /// must not publish.
    pub reactions: Rules<Daemon>,
    pub catalog: HashMap<&'static str, RunCatalog>,
    pub legacy_catalog_commands: BTreeSet<&'static str>,
    pub snapshots: HashMap<&'static str, Snapshot>,
    pub first_screen: Vec<ReadFirstPart>,
    pub steps: HashMap<Step, RunStep>,
    pub jobs: Vec<JobKind>,
    pub failures: HashMap<&'static str, RenderFailure>,
    pub consumers: Vec<Consumer>,
    pub setting_checks: HashMap<&'static str, CheckSetting>,
    pub setting_changes: Vec<(Vec<&'static Setting>, OnSetting)>,
    pub gateway: HashMap<&'static str, OnPhone>,
    pub bridge_channels: HashMap<(End, &'static str), OnChannel>,
    pub http: Vec<(&'static str, OnHttp)>,
    pub client_gone: Vec<OnClient>,
    pub left_profile: Vec<OnClient>,
    pub home_reset: Vec<OnReset>,
}
