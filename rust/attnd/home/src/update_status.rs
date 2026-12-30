//! Which attn this is, how it gets a new version, and whether a newer release waits.

use std::time::Duration;

use attn_foundation::setting::Setting;
use attn_foundation::{buildinfo, config, setting};
use attn_links::selfupdate::{Facts, Install, Kind, Line, find_latest, is_newer};
use attn_protocol::{Response, UpdateStatus};
use attn_rt::golang::rfc3339;
use attn_store::{NotificationAction, NotificationRecord, NotificationSeverity};

use crate::prelude::*;
use crate::update_run::START_UPDATE;
use attnd_base::daemon::facts::{NOTIFICATION_CREATED, NOTIFICATION_READ, SETTING_CHANGED};
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;
use attnd_state::home::update_status::Availability;

const RELEASE_CHECK_TIMER: &str = "daemon-release-check";

// Go's own numbers, unmeasured there too.
const RELEASE_CHECK_INTERVAL: Duration = Duration::from_secs(6 * 60 * 60);

const RELEASE_LOOKUP_TIMEOUT: Duration = Duration::from_secs(30);

const RELEASE_AVAILABLE: &str = "update_available";

fn filled(text: &str) -> Option<String> {
    Some(text.to_string()).filter(|text| !text.is_empty())
}

pub fn register(f: &mut Features) {
    f.setting_check(&setting::UPDATE_CHANNEL, |_, _, value| async move {
        match &value[..] {
            "" | "release" | "nightly" => Ok(()),
            _ => Err(format!(
                "invalid update channel: {value} (must be release or nightly, or empty for the kind of the installed version)"
            )),
        }
    });
    f.setting_changed([&setting::UPDATE_CHANNEL], |d, _| async move {
        let generation = d.reset_release_availability();
        let checking = d.clone();
        d.life.go("checkLatestOfChannel", async move {
            checking.check_latest_release(Some(generation)).await
        });
    });
}

#[methods]
impl Daemon {
    /// Looks for a newer release now and again and again.
    pub async fn run_release_check_loop(&self) {
        self.check_latest_release(None).await;
        self.every(RELEASE_CHECK_TIMER, RELEASE_CHECK_INTERVAL, || {
            self.check_latest_release(None)
        })
        .await;
    }

    fn reset_release_availability(&self) -> u64 {
        let mut known = self.home.updates.releases.lock();
        let generation = known.generation + 1;
        *known = Availability {
            generation,
            ..Availability::default()
        };
        generation
    }

    /// Which versions this install gets.
    pub(super) fn update_line(&self) -> Line {
        let chosen = self.setting(&setting::UPDATE_CHANNEL);
        Line::followed(&chosen, &buildinfo::get().version)
    }

    async fn check_latest_release(&self, expected_generation: Option<u64>) {
        if !self.install().gets_releases() {
            return;
        }
        let build = buildinfo::get();
        let (ctx, _limit) = self.life.ctx().with_timeout(RELEASE_LOOKUP_TIMEOUT);
        let (line, generation) = {
            let known = self.home.updates.releases.lock();
            if expected_generation.is_some_and(|expected| expected != known.generation) {
                return;
            }
            (self.update_line(), known.generation)
        };
        let latest = find_latest(&ctx, &build.release_source, line).await;
        let _applying = self.home.updates.release_apply.lock().await;
        let (available, next, failed) = {
            let known = self.home.updates.releases.lock();
            if known.generation != generation || self.update_line() != line {
                return;
            }
            match latest {
                Ok(latest) => {
                    let newer = latest
                        .filter(|latest| is_newer(&build.version, &latest.version))
                        .unwrap_or_default();
                    (
                        newer.version.clone(),
                        Some((newer.version, newer.url)),
                        None,
                    )
                }
                Err(err) => (known.version.clone(), None, Some(err)),
            }
        };
        if let Some(err) = &failed {
            self.logf(&format!("release check: {err}"));
        }
        self.offer_release(&available, line).await;
        {
            let mut known = self.home.updates.releases.lock();
            if known.generation != generation || self.update_line() != line {
                return;
            }
            known.checked_at = Some(self.clock.wall());
            known.last_error = failed.unwrap_or_default();
            known.line = Some(line);
            if let Some((version, url)) = next {
                (known.version, known.url) = (version, url);
            }
        }
        drop(_applying);
        let key = &setting::UPDATE_AVAILABLE_VERSION.key;
        #[expect(
            clippy::disallowed_methods,
            reason = "the known release is kept in memory"
        )]
        self.publish_fact(SETTING_CHANGED, key).await;
    }

    async fn offer_release(&self, offered: &str, line: Line) {
        let running = &buildinfo::get().version;
        let existing = match self
            .store
            .across_profiles("release offer checks existing release notifications across profiles")
            .notifications("")
            .await
        {
            Ok(existing) => existing,
            Err(err) => {
                return self.logf(&format!("release offer: list notifications: {err}"));
            }
        };
        for note in existing {
            let version = &note.source_id;
            let reached = !is_newer(running, version);
            let replaced = !offered.is_empty() && is_newer(version, offered);
            let not_followed = Line::of_version(version) != line;
            if note.kind != RELEASE_AVAILABLE || !(reached || replaced || not_followed) {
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
        let (install, build, line) = (self.install(), buildinfo::get(), self.update_line());
        let known = self.home.updates.releases.lock();
        let current = known.line == Some(line);
        UpdateStatus {
            kind: install.kind.as_str().into(),
            channel: build.channel.clone(),
            version: build.version.clone(),
            commit: build.git_commit.clone(),
            build_time: build.build_time.clone(),
            dirty: build.dirty,
            refusal: (install.kind == Kind::Unknown).then(|| install.refusal_naming_channel()),
            available_version: current.then(|| filled(&known.version)).flatten(),
            available_url: current
                .then(|| filled(&known.url).filter(|_| !known.version.is_empty()))
                .flatten(),
            checked_at: current.then_some(known.checked_at).flatten().map(rfc3339),
            check_error: current.then(|| filled(&known.last_error)).flatten(),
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
