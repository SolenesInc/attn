use std::sync::Arc;
use std::time::Duration;

use attn_foundation::command;
use attn_foundation::command::{Caller, CommandError, HandlerError, RefusalCode, Then};
use attn_foundation::setting::Setting;
use attn_links::bridge::{Conn, NewChannel};
use attn_machine::jobs::{Failure, HandlerConfig, Job};
use attn_network::answers::HttpBody;
use attn_rt::CancelCtx;
use attn_rt::bus::{Event, Filter, Gap, Handled, PreDrain};
use attn_store::NotificationRecord;
use hyper::body::Incoming;
use hyper::{Request, Response};
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};

use crate::prelude::*;
use attnd_base::daemon::features::once;
use attnd_base::phones::home_gateway_commands::{Unread, read_address, read_command};
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::{
    CheckSetting, Consumer, End, Features, FirstPart, JobKind, OnChannel, OnPhone, RenderFailure,
    RunCatalog, RunStep, Runs, SettingChange, Snapshot,
};
use attnd_state::daemon::steps::Step;
use attnd_state::daemon::websocket::WsClient;
use attnd_state::phones::home_gateway::PhoneConn;

#[methods]
impl Features {
    /// A command of the catalog, which `attn` and the agents' tools run.
    pub fn catalog<A, F>(
        &mut self,
        name: &'static str,
        run: impl Fn(Arc<Daemon>, CancelCtx, Caller, A) -> F + Send + Sync + 'static,
    ) where
        A: DeserializeOwned + Default + Send + 'static,
        F: Future<Output = Result<Then, CommandError>> + Send + 'static,
    {
        let run = Arc::new(run);
        let handler: RunCatalog = Box::new(move |d| {
            command::typed(move |ctx, caller, args| {
                let (d, run) = (d.upgrade(), run.clone());
                async move {
                    let Some(d) = d else {
                        return Err(CommandError::retryable(
                            RefusalCode::Unclassified,
                            attnd_state::daemon::STOPPING,
                            None,
                        ));
                    };
                    run(d, ctx, caller, args).await
                }
            })
        });
        once(&mut self.catalog, name, handler);
    }

    /// A legacy catalog command accepting untyped [`HandlerError`], locked by the shrinking allowlist.
    pub fn catalog_legacy<A, F>(
        &mut self,
        name: &'static str,
        run: impl Fn(Arc<Daemon>, CancelCtx, Caller, A) -> F + Send + Sync + 'static,
    ) where
        A: DeserializeOwned + Default + Send + 'static,
        F: Future<Output = Result<Then, HandlerError>> + Send + 'static,
    {
        let run = Arc::new(run);
        let handler: RunCatalog = Box::new(move |d| {
            command::typed_legacy(move |ctx, caller, args| {
                let (d, run) = (d.upgrade(), run.clone());
                async move {
                    let d = d.ok_or(attnd_state::daemon::STOPPING)?;
                    run(d, ctx, caller, args).await
                }
            })
        });
        once(&mut self.catalog, name, handler);
        self.legacy_catalog_commands.insert(name);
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

    /// As `snapshot_for_all`, and a client that has the fields already as they are now is not sent them again.
    pub fn snapshot_of_news_for_all<F>(
        &mut self,
        event: &'static str,
        fields: impl Fn(Arc<Daemon>) -> F + Send + Sync + 'static,
    ) where
        F: Future<Output = Result<Map<String, Value>, String>> + Send + 'static,
    {
        self.snapshot_for_all(event, fields);
        if let Some(snapshot) = self.snapshots.get_mut(event) {
            snapshot.only_news = true;
        }
    }

    /// As `snapshot`, and a client that has the fields already as they are now is not sent them again.
    pub fn snapshot_of_news<F>(
        &mut self,
        event: &'static str,
        fields: impl Fn(Arc<Daemon>, String) -> F + Send + Sync + 'static,
    ) where
        F: Future<Output = Result<Map<String, Value>, String>> + Send + 'static,
    {
        self.snapshot(event, fields);
        if let Some(snapshot) = self.snapshots.get_mut(event) {
            snapshot.only_news = true;
        }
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
            only_news: false,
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
        B: Future<Output = PreDrain> + Send + 'static,
        H: Future<Output = Handled> + Send + 'static,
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

    pub async fn job_failure_words(
        &self,
        d: &Arc<Daemon>,
        job: &Job,
    ) -> Option<NotificationRecord> {
        let render = self.failures.get(job.kind.as_str())?;
        Some(render(d.clone(), job.clone()).await)
    }
}
