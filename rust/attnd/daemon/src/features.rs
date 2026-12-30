//! What each feature brings to the daemon. A feature says it once, in its own `register`; the core names each feature once.

#[cfg(debug_assertions)]
pub mod registered;

use std::collections::HashMap;
use std::sync::{Arc, Weak};

use attn_foundation::command::{Handler, Layer};
use attn_foundation::setting::Setting;
use attn_machine::jobs;
use attn_network::answers::HttpBody;
use attn_rt::CancelCtx;
use attn_rt::bus::{Handled, PreDrain};
use hyper::body::Incoming;
use hyper::{Request, Response};
use serde_json::{Map, Value};

use crate::prelude::*;
use attnd_base::daemon::features::{RELAYED, WHOLE_MACHINE, once};
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::{Features, JobKind, Sent, SettingChange};
use attnd_state::daemon::steps::Step;
use attnd_state::daemon::websocket::WsClient;

#[methods]
impl JobKind {
    pub fn handler(&self, d: Weak<Daemon>) -> jobs::Handler {
        let run = self.run.clone();
        Arc::new(move |ctx, job| match d.upgrade() {
            Some(d) => run(d, ctx, job),
            None => Box::pin(async { Err("the daemon is stopping".into()) }),
        })
    }
}

#[methods]
impl Features {
    /// The commands of the catalog.
    pub fn layer(&mut self, d: &Weak<Daemon>) -> Result<Layer, String> {
        let mut handlers: HashMap<&'static str, Handler> = HashMap::new();
        for (name, handler) in std::mem::take(&mut self.catalog) {
            once(&mut handlers, name, handler(d.clone()));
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
                    let Some(d) = d else {
                        return PreDrain::Retry(attnd_state::daemon::STOPPING.into());
                    };
                    (d.features.consumers[at].before_drain)(d.clone(), ctx, gap).await
                }
            };
            let handle = move |ctx, event| {
                let d = handling.upgrade();
                async move {
                    let Some(d) = d else {
                        return Handled::Retry(attnd_state::daemon::STOPPING.into());
                    };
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

    pub fn snapshot_is_only_news(&self, event: &str) -> bool {
        let told = self.snapshots.get(event);
        told.is_some_and(|told| told.only_news)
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
            None => Err(format!("no feature checks {key}, so it is not changed")),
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
