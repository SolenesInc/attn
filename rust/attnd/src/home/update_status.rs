//! Which attn this is, how it gets a new version, and whether a newer release waits.

use std::time::{Duration, SystemTime};

use attn_foundation::buildinfo;
use attn_foundation::config;
use attn_foundation::setting::{self, Setting};
use attn_links::selfupdate::{Facts, Install, Kind, find_latest, is_newer};
use attn_protocol::{Response, UpdateStatus};
use attn_rt::golang::rfc3339;
use attn_store::{NotificationAction, NotificationRecord, NotificationSeverity};

use super::update_run::START_UPDATE;
use crate::daemon::Daemon;
use crate::daemon::facts::{NOTIFICATION_CREATED, NOTIFICATION_READ, SETTING_CHANGED};

const RELEASE_CHECK_TIMER: &str = "daemon-release-check";
// Go's own numbers, unmeasured there too.
const RELEASE_CHECK_INTERVAL: Duration = Duration::from_secs(6 * 60 * 60);
const RELEASE_LOOKUP_TIMEOUT: Duration = Duration::from_secs(30);

const RELEASE_AVAILABLE: &str = "update_available";

/// What the last look for a release found.
#[derive(Default)]
pub struct Availability {
    version: String,
    url: String,
    checked_at: Option<SystemTime>,
    last_error: String,
}

fn filled(text: &str) -> Option<String> {
    Some(text.to_string()).filter(|text| !text.is_empty())
}

impl Daemon {
    /// Looks for a newer release now and again and again.
    pub async fn run_release_check_loop(&self) {
        self.check_latest_release().await;
        self.every(RELEASE_CHECK_TIMER, RELEASE_CHECK_INTERVAL, || {
            self.check_latest_release()
        })
        .await;
    }

    async fn check_latest_release(&self) {
        if !self.install().gets_releases() {
            return;
        }
        let build = buildinfo::get();
        let (ctx, _limit) = self.life.ctx().with_timeout(RELEASE_LOOKUP_TIMEOUT);
        let latest = find_latest(&ctx, &build.release_source).await;
        let failed = latest.as_ref().err().cloned();
        let available = {
            let mut known = self.home.updates.releases.lock();
            known.checked_at = Some(self.clock.wall());
            known.last_error = failed.clone().unwrap_or_default();
            if let Ok(latest) = latest {
                (known.version, known.url) = match is_newer(&build.version, &latest.version) {
                    true => (latest.version, latest.url),
                    false => Default::default(),
                };
            }
            known.version.clone()
        };
        if let Some(err) = failed {
            self.logf(&format!("release check: {err}"));
        }
        self.offer_release(&available).await;
        let key = &setting::UPDATE_AVAILABLE_VERSION.key;
        #[expect(
            clippy::disallowed_methods,
            reason = "the known release is kept in memory"
        )]
        self.publish_fact(SETTING_CHANGED, key).await;
    }

    async fn offer_release(&self, offered: &str) {
        let running = &buildinfo::get().version;
        let existing = match self.store.notifications("").await {
            Ok(existing) => existing,
            Err(err) => {
                return self.logf(&format!("release offer: list notifications: {err}"));
            }
        };
        for note in existing {
            let version = &note.source_id;
            let reached = !is_newer(running, version);
            let replaced = !offered.is_empty() && is_newer(version, offered);
            if note.kind != RELEASE_AVAILABLE || !(reached || replaced) {
                continue;
            }
            let now = self.clock.wall();
            let resolved = self
                .store
                .resolve_notification(&note.id, now, NOTIFICATION_READ);
            match resolved.await {
                Ok(true) => self.announce_committed().await,
                Ok(false) => {}
                Err(err) => self.logf(&format!(
                    "release offer: resolve the {version} offer: {err}"
                )),
            }
        }
        if offered.is_empty() {
            return;
        }
        let impact =
            format!("Update installs attn {offered} and restarts attn. Your agents keep running.");
        let offer = NotificationRecord {
            id: format!("{RELEASE_AVAILABLE}:{offered}"),
            kind: RELEASE_AVAILABLE.into(),
            severity: NotificationSeverity::Info,
            title: format!("attn {offered} is available"),
            body: impact.clone(),
            trigger: format!(
                "attn's release check found {offered}, newer than the installed {running}."
            ),
            impact,
            actions: Some(vec![NotificationAction {
                kind: START_UPDATE.into(),
                label: "Update".into(),
                ..NotificationAction::default()
            }]),
            source_kind: "update".into(),
            source_id: offered.into(),
            ..NotificationRecord::default()
        };
        let now = self.clock.wall();
        let offer = self
            .store
            .ensure_notification(offer, now, NOTIFICATION_CREATED);
        match offer.await {
            Ok((_, true)) => self.announce_committed().await,
            Ok((_, false)) => {}
            Err(err) => self.logf(&format!("release offer: offer {offered}: {err}")),
        }
    }

    pub(super) fn install(&self) -> Install {
        let executable = config::executable();
        if executable.is_none() {
            self.logf("update status: locate this executable");
        }
        let build = buildinfo::get();
        Install::detect(Facts {
            channel: build.channel.clone(),
            fingerprint: build.source_fingerprint.clone(),
            repository: build.repository_path.clone(),
            instance: config::instance(),
            enrolled: self.enrollment_status().is_outpost(),
            executable: executable.unwrap_or_default().into(),
        })
    }

    pub(super) fn update_status(&self) -> UpdateStatus {
        let (install, build) = (self.install(), buildinfo::get());
        let known = self.home.updates.releases.lock();
        UpdateStatus {
            kind: install.kind.as_str().into(),
            channel: build.channel.clone(),
            version: build.version.clone(),
            commit: build.git_commit.clone(),
            build_time: build.build_time.clone(),
            dirty: build.dirty,
            refusal: (install.kind == Kind::Unknown).then(|| install.refusal_naming_channel()),
            available_version: filled(&known.version),
            available_url: filled(&known.url).filter(|_| !known.version.is_empty()),
            checked_at: known.checked_at.map(rfc3339),
            check_error: filled(&known.last_error),
            fleet_platforms: None,
            home_kind: None,
            outpost: None,
            run: None,
        }
    }

    /// What the settings say about this build and a newer one.
    pub fn update_settings(&self) -> [(&'static Setting, String); 7] {
        let status = self.update_status();
        [
            (&setting::UPDATE_INSTALL_KIND, status.kind),
            (&setting::UPDATE_CURRENT_VERSION, status.version),
            (&setting::UPDATE_CURRENT_COMMIT, status.commit),
            (
                &setting::UPDATE_AVAILABLE_VERSION,
                status.available_version.unwrap_or_default(),
            ),
            (
                &setting::UPDATE_AVAILABLE_URL,
                status.available_url.unwrap_or_default(),
            ),
            (
                &setting::UPDATE_CHECKED_AT,
                status.checked_at.unwrap_or_default(),
            ),
            (
                &setting::UPDATE_CHECK_ERROR,
                status.check_error.unwrap_or_default(),
            ),
        ]
    }

    /// `asker` is the outpost that asks through its bridge, or nothing for a program of this machine.
    pub(super) async fn answer_update_status(&self, asker: Option<String>) -> Response {
        let mut status = self.whole_update_status().await;
        if asker.is_some() {
            status.home_kind = Some(std::mem::replace(
                &mut status.kind,
                Kind::Outpost.as_str().into(),
            ));
            status.outpost = asker;
        }
        status_response(status)
    }

    pub(super) async fn whole_update_status(&self) -> UpdateStatus {
        UpdateStatus {
            run: self.latest_update_run_for_app().await,
            fleet_platforms: Some(self.fleet_platforms().await),
            ..self.update_status()
        }
    }
}

pub(super) fn status_response(status: UpdateStatus) -> Response {
    Response {
        ok: true,
        update_status: Some(status),
        ..Response::default()
    }
}
