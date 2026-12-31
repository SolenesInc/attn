//! Which Codex is installed, which one runs, and which is the latest.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::time::Duration;

use attn_foundation::setting::CODEX_TERMINAL_EXECUTABLE;
use attn_harness::harness::{Kind, PLUGIN_CONFIG_CHANGED_KEY, ProfileSnapshot, TerminalID};
use attn_harness::{Error, RawJson};
use attn_network::json::Raw;
use attn_protocol::{ProfileID, SharedCodexChangedMessage, SharedCodexRestart, SharedCodexState};
use attn_rt::golang::filepath::eval_symlinks;
use attn_rt::golang::{self, quote, rfc3339_nano, tolerant_text};
use attn_rt::{CancelCtx, files, gojson, pausepoint};

use super::harness::{CODEX_ID, facts};
use super::restart::restart_owed;
use super::shared::{CodexShared, CodexView, Link};
use crate::release::{older, released};
use crate::server::{self, RestartState, Server, Spec};

pub const UPDATE_CHECK_KIND: &str = "codex_update_check";
pub const UPDATE_CHECK_INTERVAL: Duration = Duration::from_hours(24);
const VERSION_LIMIT: Duration = Duration::from_secs(5);
const SHARED_CODEX_CHANGED_FACT: &str = "shared_codex.changed";
const SHARED_CODEX_SNAPSHOT: &str = "shared_codex_changed";
const INITIAL_RESTART_READ: &str = "codex-initial-restart-read";

gojson::from_json! {
    struct Initialize {
        #[serde(rename = "clientInfo")]
        client: Told,
    }

    struct Told {
        version: String,
    }

    struct Doctor {
        checks: BTreeMap<String, Check>,
    }

    struct Check {
        details: BTreeMap<String, gojson::Raw>,
    }
}

/// How the server of a profile and its restart stood at one moment.
#[derive(Default)]
pub struct RestartSeen {
    link: Option<Link>,
    applied: Spec,
    restart: RestartState,
}

pub(super) async fn resolved_binary(path: &str) -> String {
    let path = path.to_string();
    files::outside(move |fs| eval_symlinks(fs, &path).unwrap_or(path)).await
}

fn known(version: &str) -> Option<String> {
    (!version.is_empty()).then(|| version.into())
}

impl CodexShared {
    pub(super) fn snapshot(self: &Arc<Self>) -> ProfileSnapshot {
        let (first, later) = (self.clone(), self.clone());
        ProfileSnapshot {
            fact: SHARED_CODEX_CHANGED_FACT.into(),
            snapshot: SHARED_CODEX_SNAPSHOT.into(),
            initial: Arc::new(move |profile, mut message| {
                let shared = first.clone();
                Box::pin(async move {
                    let seen = shared.see_restart(&profile);
                    pausepoint::at(INITIAL_RESTART_READ).await;
                    message.shared_codex = shared.state_from(&profile, seen).await;
                    message
                })
            }),
            changed: Arc::new(move |profile| {
                let shared = later.clone();
                Box::pin(async move {
                    let message = SharedCodexChangedMessage {
                        shared_codex: shared.wire_state(&profile).await,
                        profile_id: ProfileID::new(profile),
                        ..SharedCodexChangedMessage::default()
                    };
                    RawJson::new(golang::json(&message).unwrap_or_default())
                })
            }),
        }
    }

    pub async fn binary(&self, configured: &str) -> Result<String, Error> {
        let named = facts().executable;
        self.host
            .executable(CODEX_ID, Kind::Terminal, &named, configured)
            .await
    }

    async fn installed_version(&self, ctx: &CancelCtx) -> Result<String, Error> {
        let binary = self.binary("").await?;
        self.version_of(ctx, &binary).await
    }

    async fn version_of(&self, ctx: &CancelCtx, binary: &str) -> Result<String, Error> {
        let (ctx, _limit) = ctx.with_timeout(VERSION_LIMIT);
        let ran = self
            .host
            .run_binary(&ctx, binary, &["--version"], &[])
            .await;
        ran.ended?;
        let printed = tolerant_text(&ran.output);
        let printed = printed.trim();
        match printed.strip_prefix("codex-cli ") {
            Some(version) if released(version) => Ok(version.into()),
            _ => Err(format!(
                "{binary} --version printed {}, not codex-cli <version>",
                quote(printed)
            )
            .into()),
        }
    }

    /// Asks the terminal of a server that attn did not start itself which Codex it runs.
    pub(super) async fn recall_binary(&self, ctx: &CancelCtx, link: &Link) {
        if !link.applied().binary.is_empty() {
            return;
        }
        match self
            .host
            .terminals()
            .info(ctx, link.terminal.as_str())
            .await
        {
            Ok(Some(info)) if !info.executable.is_empty() => {
                link.update_applied(|applied| applied.binary = info.executable);
            }
            Ok(_) => {}
            Err(err) => self.logf(&format!(
                "reading which Codex the app-server of profile {} runs: {err}",
                link.profile
            )),
        }
    }

    /// The Codex that a new terminal runs: the server's own one while that is still what it says it is.
    pub(super) async fn terminal_binary(&self, profile: &str, installed: &str) -> String {
        let link = self.servers.get(profile);
        let applied = link.map(|link| link.applied()).unwrap_or_default();
        let (binary, running) = (applied.binary, applied.version);
        if binary.is_empty() || running.is_empty() || binary == resolved_binary(installed).await {
            return installed.into();
        }
        let version = self.version_of(self.host.life().ctx(), &binary).await;
        let same = version.and_then(|version| match version == running {
            true => Ok(()),
            false => Err(format!("it reports Codex {version}").into()),
        });
        if let Err(err) = same {
            self.logf(&format!("new terminals of profile {profile} run {installed}, not the app-server's Codex {running} at {binary}: {err}"));
            return installed.into();
        }
        self.logf(&format!("a new terminal of profile {profile} runs the app-server's Codex at {binary} instead of {installed}"));
        binary
    }

    pub async fn refresh_installed(self: &Arc<Self>) {
        let _probing = self.probing.lock().await;
        let version = self.installed_version(self.host.life().ctx()).await;
        let version = version.unwrap_or_else(|err| {
            self.logf(&format!("reading the installed version: {err}"));
            String::new()
        });
        self.learn(Some(version), None).await;
    }

    pub(super) fn refresh_installed_soon(self: &Arc<Self>) {
        let shared = self.clone();
        let refreshing = async move { shared.refresh_installed().await };
        self.host.life().go("codexInstalledVersion", refreshing);
    }

    pub(super) async fn learn_tui(&self, view: &CodexView, params: &Raw) {
        let Ok(Initialize { client }) = params.read_object() else {
            return;
        };
        let before = std::mem::replace(&mut view.seen.lock().version, client.version.clone());
        if before != client.version {
            self.versions_changed(&[&view.profile]).await;
        }
    }

    pub async fn terminal_moved(&self, terminal: &str, profile: &str) {
        if self.view(terminal).is_some() {
            self.versions_changed(&[profile]).await;
        }
    }

    async fn learn(self: &Arc<Self>, installed: Option<String>, latest: Option<String>) {
        let (moved, changed) = {
            let mut known = self.known.lock();
            let moved = installed.filter(|installed| *installed != known.installed);
            let newer = latest.filter(|latest| *latest != known.latest);
            let told = (moved.is_some(), moved.is_some() || newer.is_some());
            if let Some(installed) = moved {
                known.installed = installed;
            }
            if let Some(latest) = newer {
                known.latest = latest;
            }
            told
        };
        if changed {
            self.offer_update().await;
            self.versions_changed(&[]).await;
        }
        if moved {
            server::reconcile_all_when_quiet(self).await;
        }
    }

    pub async fn run_update_check(self: &Arc<Self>, ctx: &CancelCtx) -> Result<(), Error> {
        let binary = match self.binary("").await {
            Ok(binary) => binary,
            Err(err) => {
                self.logf(&format!("no update check: {err}"));
                return Ok(());
            }
        };
        let args = ["doctor", "--json"];
        let ran = self.host.run_binary(ctx, &binary, &args, &[]).await;
        let report: Doctor = match (gojson::parse(&ran.output), ran.ended) {
            (Ok(report), _) => report,
            (Err(_), Err(err)) => return Err(format!("codex doctor --json: {err}").into()),
            (Err(err), Ok(())) => return Err(format!("codex doctor --json: {err}").into()),
        };
        self.refresh_installed().await;
        let updates = report.checks.get("updates.status");
        let latest = updates.and_then(|updates| updates.details.get("latest version"));
        let latest: String = latest.and_then(gojson::Raw::read).unwrap_or_default();
        if !released(&latest) {
            let latest = quote(&latest);
            return Err(format!("codex doctor --json reported no latest version: {latest}").into());
        }
        self.learn(None, Some(latest)).await;
        Ok(())
    }

    /// Tells the apps of the profiles, or of all when none is named.
    pub(super) async fn versions_changed(&self, profiles: &[&str]) {
        if let Some(changed) = self.snapshot_changed.get() {
            changed(profiles.iter().map(ToString::to_string).collect()).await;
        }
    }

    pub async fn setting_changed(self: &Arc<Self>, key: &str) {
        if key == CODEX_TERMINAL_EXECUTABLE.key {
            self.refresh_installed_soon();
            if let Some(enqueue) = self.update_check.get() {
                enqueue().await;
            }
        } else if key == PLUGIN_CONFIG_CHANGED_KEY {
            server::reconcile_all_when_quiet(self).await;
        }
    }

    pub(super) async fn version_label(&self, ctx: &CancelCtx) -> String {
        match self.installed_version(ctx).await {
            Ok(version) if !version.is_empty() => format!("Codex {version}"),
            _ => "Codex version unknown".into(),
        }
    }

    fn see_restart(&self, profile: &str) -> RestartSeen {
        let Some(link) = self.servers.get(profile) else {
            return RestartSeen::default();
        };
        let (applied, restart) = link.observed();
        RestartSeen {
            link: Some(link),
            applied,
            restart,
        }
    }

    pub async fn wire_state(&self, profile: &str) -> Option<SharedCodexState> {
        self.state_from(profile, self.see_restart(profile)).await
    }

    async fn state_from(&self, profile: &str, seen: RestartSeen) -> Option<SharedCodexState> {
        if profile.is_empty() {
            return None;
        }
        let RestartSeen {
            link,
            applied,
            restart,
        } = seen;
        let (installed, latest, screens) = {
            let known = self.known.lock();
            let views = known.views.values().filter(|view| view.profile == profile);
            let screens =
                views.map(|view| (view.terminal.clone(), view.seen.lock().version.clone()));
            let screens: HashMap<TerminalID, String> = screens.collect();
            (known.installed.clone(), known.latest.clone(), screens)
        };
        let desired = self.desired_spec(profile).await;
        let running = &applied.version;
        let refused = !restart.refusal.is_empty()
            && restart.refused_on == Server::refusal_key(self, &desired);
        let standing = if restart.swapping {
            SharedCodexRestart::Restarting
        } else if refused {
            SharedCodexRestart::Failed
        } else if !running.is_empty() && restart_owed(&applied, &desired, &restart) {
            SharedCodexRestart::Pending
        } else {
            SharedCodexRestart::None
        };
        let blockers = match &link {
            Some(link)
                if matches!(
                    standing,
                    SharedCodexRestart::Pending | SharedCodexRestart::Restarting
                ) =>
            {
                self.waiting_on(link).await.0
            }
            _ => Vec::new(),
        };
        let sessions = self.host.sessions();
        let outdated = screens
            .iter()
            .filter(|(_, version)| older(version, running))
            .filter_map(|(terminal, _)| sessions.showing(terminal.as_str()));
        let mut stale: Vec<_> = outdated.collect();
        stale.sort();
        stale.dedup();
        Some(SharedCodexState {
            blockers: (!blockers.is_empty()).then_some(blockers),
            error: (standing == SharedCodexRestart::Failed).then_some(restart.refusal),
            force_at: restart.force_at.map(rfc3339_nano),
            installed_version: known(&installed),
            latest_version: known(&latest),
            restart: standing,
            running_version: known(running),
            stale_sessions: (!stale.is_empty()).then_some(stale),
        })
    }
}
