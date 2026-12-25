use std::collections::HashSet;
use std::sync::Arc;

use attn_foundation::protocol::PrId;
use attn_git::github::{
    Client, ClientRegistry, discover_hosts, get_token_for_host, install_hint, require_gh_version,
    upgrade_hint,
};
use attn_git::{Cause, Error};
use attn_rt::bus::Event;
use attn_rt::golang::url::Url;
use attn_rt::{CancelCtx, pausepoint};
use parking_lot::Mutex;
use tokio::sync::watch;

use super::github_polling::{env, mock_url, off_reason};
use super::pr_details::{LaunchFetch, PrDetailFetches};
use crate::daemon::Daemon;
use crate::pausepoints;

pub const NOT_AVAILABLE: &str = "GitHub client not available";
const GH_VERSION: &str = "2.81.0";
const HOST_ADDED: &str = "github.host.added";
const HOST_REMOVED: &str = "github.host.removed";

/// What the daemon keeps of GitHub while it runs.
#[derive(Default)]
pub struct GitHub {
    pub clients: ClientRegistry,
    /// True once the hosts were looked for the first time.
    hosts_known: watch::Sender<bool>,
    off_logged: Mutex<bool>,
    /// One read of every host's pull requests at a time, until what it found is stored.
    pub(super) refreshing: tokio::sync::Mutex<()>,
    pub(super) detail_fetches: PrDetailFetches,
    pub(super) launch_fetch: LaunchFetch,
}

impl GitHub {
    pub fn available(&self) -> bool {
        !self.clients.hosts().is_empty()
    }

    pub fn set_hosts_known(&self) {
        self.hosts_known.send_replace(true);
    }

    pub async fn hosts_known(&self) {
        let mut known = self.hosts_known.subscribe();
        // The sender lives as long as self.
        let _ = known.wait_for(|known| *known).await;
    }

    pub fn client_of_pr(&self, id: &str) -> Result<(Arc<Client>, PrId), String> {
        let pr = PrId::parse(id)?;
        let client = self.clients.get(&pr.host);
        let client = client.ok_or_else(|| format!("no client for host {}", pr.host))?;
        Ok((client, pr))
    }
}

fn version_warning(err: &Error) -> (&'static str, String) {
    const TOO_OLD: &str = "gh_version_too_old";
    if *err.cause() == Cause::ProgramMissing {
        let hint = install_hint();
        let message = format!("GitHub CLI not installed. PR monitoring disabled. {hint}");
        return ("gh_not_installed", message);
    }
    let hint = upgrade_hint();
    if let Cause::GhTooOld { have } = err.cause() {
        let message =
            format!("GitHub CLI v{have} needs upgrade to v{GH_VERSION}+ for PR monitoring. {hint}");
        return (TOO_OLD, message);
    }
    let message = format!("GitHub CLI needs upgrade to v{GH_VERSION}+ for PR monitoring. {hint}");
    (TOO_OLD, message)
}

impl Daemon {
    pub async fn check_github_cli(&self) -> bool {
        if mock_url().is_some() || off_reason().is_some() {
            return true;
        }
        let Err(err) = require_gh_version(GH_VERSION).await else {
            return true;
        };
        let (code, message) = version_warning(&err);
        self.logf(&format!("gh CLI unavailable (need {GH_VERSION}+): {err}"));
        self.add_warning(code, &message);
        false
    }

    pub async fn discover_github_hosts(self: &Arc<Self>, ctx: &CancelCtx, cli_usable: bool) {
        let clients = &self.repositories.github.clients;
        let before = clients.hosts();
        if let Some(url) = mock_url() {
            match self.register_mock_client(&url).await {
                Err(err) => self.logf(&format!("Mock GitHub client not available: {err}")),
                Ok(()) => self.forget_prs_of_hosts_other_than(clients.hosts()).await,
            }
            return self.publish_github_hosts(&before).await;
        }
        if let Some(reason) = off_reason() {
            if !std::mem::replace(&mut *self.repositories.github.off_logged.lock(), true) {
                self.logf(&reason);
            }
            clients.hosts().iter().for_each(|host| clients.remove(host));
            return self.publish_github_hosts(&before).await;
        }
        if !cli_usable {
            return;
        }
        pausepoint::at(pausepoints::DAEMON_GIT_HUB_HOST_DISCOVERY).await;
        let hosts = match discover_hosts(ctx).await {
            Ok(hosts) => hosts,
            Err(err) => return self.logf(&format!("GitHub host discovery failed: {err}")),
        };
        let mut reported = Vec::new();
        let mut usable = HashSet::new();
        for found in hosts {
            if ctx.err().is_some() {
                return;
            }
            let host = found.host;
            if host.is_empty() {
                continue;
            }
            reported.push(host.clone());
            if !found.usable {
                self.logf(&format!(
                    "GitHub host {host} is signed in but gh reports it unusable"
                ));
                continue;
            }
            let token = match get_token_for_host(ctx, &host).await {
                Ok(token) => token,
                Err(err) => {
                    self.logf(&format!("GitHub token fetch failed for {host}: {err}"));
                    continue;
                }
            };
            let registered = self.register_github_client(ctx, &host, &found.api_url, &token);
            if let Err(err) = registered.await {
                self.logf(&format!("GitHub client create failed for {host}: {err}"));
                continue;
            }
            usable.insert(host);
            pausepoint::at(pausepoints::DAEMON_GIT_HUB_HOST_REGISTERED).await;
        }
        if ctx.err().is_some() || self.life.ended() {
            return;
        }
        for host in clients.hosts() {
            if !usable.contains(&host) {
                clients.remove(&host);
            }
        }
        if !reported.is_empty() {
            self.forget_prs_of_hosts_other_than(reported).await;
        }
        self.publish_github_hosts(&before).await;
    }

    async fn forget_prs_of_hosts_other_than(&self, hosts: Vec<String>) {
        if self.home_context().is_err() {
            return;
        }
        let forget = async {
            let hosts = hosts.into_iter().collect();
            match self.store.forget_prs_of_hosts_other_than(hosts).await {
                Ok(forgotten) => {
                    let gone = |id: &String| Event::new("pr.disappeared", id);
                    self.publish_facts(forgotten.iter().map(gone).collect())
                        .await;
                }
                Err(err) => self.logf(&format!(
                    "Forgetting pull requests of signed-out GitHub hosts: {err}"
                )),
            }
        };
        self.life.run("forgetPRsOfHostsOtherThan", forget).await;
    }

    async fn register_github_client(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        host: &str,
        api_url: &str,
        token: &str,
    ) -> Result<(), String> {
        let d = Arc::downgrade(self);
        let logf: Arc<dyn Fn(&str) + Send + Sync> = Arc::new(move |message| {
            if let Some(d) = d.upgrade() {
                d.logf(message);
            }
        });
        let clients = &self.repositories.github.clients;
        let ensured = clients.ensure(ctx, &logf, host, api_url, token);
        ensured.map_err(|err| err.to_string())?;
        if self.home_context().is_ok()
            && let Err(err) = self.store.home().remember_github_host(host).await
        {
            self.logf(&format!("remember GitHub host {host}: {err}"));
        }
        Ok(())
    }

    async fn register_mock_client(self: &Arc<Self>, url: &str) -> Result<(), String> {
        let token = env("ATTN_MOCK_GH_TOKEN").ok_or("ATTN_MOCK_GH_TOKEN not set")?;
        let host = env("ATTN_MOCK_GH_HOST")
            .or_else(|| host_of(url))
            .unwrap_or_else(|| "mock.github.local".into());
        let clients = &self.repositories.github.clients;
        let others = clients.hosts().into_iter().filter(|other| *other != host);
        others.for_each(|other| clients.remove(&other));
        self.register_github_client(self.life.ctx(), &host, url, &token)
            .await?;
        self.logf(&format!("Mock GitHub client registered for {host} ({url})"));
        Ok(())
    }

    async fn publish_github_hosts(&self, before: &[String]) {
        let current = self.repositories.github.clients.hosts();
        let added = current.iter().filter(|host| !before.contains(host));
        let removed = before.iter().filter(|host| !current.contains(host));
        let facts = added
            .map(|host| Event::new(HOST_ADDED, host))
            .chain(removed.map(|host| Event::new(HOST_REMOVED, host)));
        self.publish_facts(facts.collect()).await;
    }
}

fn host_of(url: &str) -> Option<String> {
    let host = Url::parse(url).ok()?.host_text();
    let name = match host.strip_prefix('[') {
        Some(rest) => rest.split(']').next().unwrap_or_default(),
        None => host.split(':').next().unwrap_or_default(),
    };
    (!name.is_empty()).then(|| name.to_string())
}
