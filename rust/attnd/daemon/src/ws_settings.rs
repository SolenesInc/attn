//! Reading and changing settings, and what follows a change.

use std::collections::BTreeMap;
use std::sync::Arc;

use attn_foundation::setting;
use attn_foundation::setting::{Kind, Scope, Setting};
use attn_harness::headless;
use attn_protocol::{
    Command, GetSettingsMessage, ProfileID, ProfileRef, ReadSecretMessage, SecretValue, SessionID,
    SetSettingMessage, SettingEntry, SettingsListResult, SettingsReadResultMessage,
    SettingsUpdatedMessage,
};
use attn_rt::bus::Event;
use attn_rt::receive::{Denied, From, PartError, Recovery, Refusal, Rules, Way, within_profile};
use attn_rt::{CancelCtx, golang, pausepoint};

use crate::prelude::*;
use crate::settings_registry::{narrowest_tile_cols, sidebar_width, writable_setting};
use attnd_base::daemon::command_scope::profile_asked;
use attnd_base::daemon::ephemeral_fact::EphemeralFact;
use attnd_base::daemon::facts::{BACKUP_WRITTEN, OUTPOST_CHANGED, SETTING_CHANGED};
use attnd_base::daemon::settings_registry::lookup_setting;
use attnd_base::monitor::activity_settings::ActivityIntervals;
use attnd_base::monitor::calls::{
    DEFAULT_AUTO_SETTLE_ARM_SECONDS, DEFAULT_AUTO_SETTLE_COUNTDOWN_SECONDS, auto_settle_seconds,
};
use attnd_base::pausepoints;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::{Features, SettingChange};
use attnd_state::daemon::steps::Step;
use attnd_state::daemon::websocket::WsClient;

pub fn register(f: &mut Features) {
    f.commands.app(
        Daemon::get_settings,
        |_: &Daemon, asked: &GetSettingsMessage| match asked.machine.as_deref() {
            None | Some("") => Way::Holds,
            Some(_) => Way::Beside,
        },
        within_profile(|d: &Daemon, selected, asked: &GetSettingsMessage| {
            let (profile, session) = (&asked.profile_id, &asked.source_session_id);
            Box::pin(d.require_settings_caller(selected, profile, session))
        }),
        Recovery::Refused,
        Rules {
            refuses_after_reading: Some(|d, client, asked, refusal| {
                Box::pin(d.refuse_settings(
                    client,
                    GetSettingsMessage::CMD,
                    &asked.request_id,
                    None,
                    refusal,
                ))
            }),
            ..Rules::default()
        },
    );
    f.commands.app(
        Daemon::set_setting_from_app,
        |_: &Daemon, asked: &SetSettingMessage| {
            if lookup_setting(&asked.key).is_some_and(|spec| spec.kind == Kind::Secret) {
                Way::InOrderBeside(asked.key.clone())
            } else {
                Way::Holds
            }
        },
        within_profile(|d: &Daemon, selected, asked: &SetSettingMessage| {
            let (profile, session) = (&asked.profile_id, &asked.source_session_id);
            Box::pin(d.require_settings_caller(selected, profile, session))
        }),
        Recovery::Refused,
        Rules {
            refuses_after_reading: Some(|d, client, asked, refusal| {
                Box::pin(d.refuse_settings(
                    client,
                    SetSettingMessage::CMD,
                    &asked.request_id,
                    Some(&asked.key),
                    refusal,
                ))
            }),
            ..Rules::default()
        },
    );
    f.commands.machine(false, Daemon::apply_setting);
    f.commands.machine(true, Daemon::read_settings);
    f.commands.machine(true, Daemon::read_secret);
    f.setting_changed([&setting::HEADLESS_CONTEXT_WINDOW_CAP], |d, _| async move {
        d.apply_headless_context_window_cap()
    });
    f.setting_changed([&setting::HEADLESS_TASKS_ENABLED], |d, _| async move {
        d.apply_headless_tasks_mode()
    });
    f.step(Step::ApplyHeadlessContextWindowCap, |d, _| async move {
        d.apply_headless_context_window_cap();
        Ok(())
    });
    f.step(Step::ApplyHeadlessTasksMode, |d, _| async move {
        d.apply_headless_tasks_mode();
        pausepoint::at(pausepoints::DAEMON_ENROLLMENT_LOADED).await;
        Ok(())
    });
    f.projections.on([BACKUP_WRITTEN], |d, _| async move {
        d.project_settings_updated("").await
    });
    f.projections.on([SETTING_CHANGED], |d, event| async move {
        d.project_settings_updated(&event.subject).await
    });
}

fn on_or_off(on: bool) -> String {
    if on { "on" } else { "off" }.into()
}

#[methods]
impl Daemon {
    async fn require_settings_caller(
        &self,
        selected: &str,
        profile: &Option<ProfileRef>,
        session: &Option<SessionID>,
    ) -> Result<(), Denied> {
        let session = session.as_ref().map(SessionID::as_str);
        self.require_client_profile(selected, profile_asked(profile))
            .await?;
        self.require_session_in_profile(selected, session.unwrap_or_default())
            .await
    }

    /// The app gets the settings with the refusal, to show again what it had before.
    async fn refuse_settings(
        &self,
        client: &Arc<WsClient>,
        cmd: &str,
        request_id: &Option<String>,
        changed_key: Option<&str>,
        refusal: &Refusal,
    ) {
        let Refusal::Denied(denied) = refusal else {
            return self.send_command_error(client, cmd, refusal.reason());
        };
        let selected = client.selected_profile();
        let answer = SettingsUpdatedMessage {
            request_id: request_id.clone(),
            changed_key: changed_key.map(String::from),
            success: Some(false),
            error: Some(denied.reason.clone()),
            settings: Some(self.settings_snapshot(&selected).await),
            profile_id: Some(ProfileID::new(selected)),
            ..SettingsUpdatedMessage::new()
        };
        self.send_to_client(client, &answer);
    }

    async fn get_settings(self: Arc<Self>, from: From<Daemon>, asked: GetSettingsMessage) {
        let request_id = asked.request_id.clone();
        if let Some(machine) = asked.machine.clone().filter(|machine| !machine.is_empty()) {
            let read = self.call::<_, SettingsListResult>(self.life.ctx(), asked);
            let (settings, error) = match read.await {
                Ok(settings) => (Some(settings), None),
                Err(err) => (None, Some(err.to_string())),
            };
            let result = SettingsReadResultMessage {
                request_id: request_id.unwrap_or_default(),
                machine,
                success: settings.is_some(),
                settings,
                error,
                ..SettingsReadResultMessage::new()
            };
            self.send_to_client(&from.client, &result);
            return;
        }
        self.logf("Getting settings");
        let profile = from.client.selected_profile();
        let settings = SettingsUpdatedMessage {
            request_id,
            settings: Some(self.settings_snapshot(&profile).await),
            profile_id: Some(ProfileID::new(profile)),
            ..SettingsUpdatedMessage::new()
        };
        self.send_to_client(&from.client, &settings);
        self.send_harness_catalog(&from.client).await;
    }

    async fn set_setting_from_app(
        self: Arc<Self>,
        from: From<Daemon>,
        mut asked: SetSettingMessage,
    ) {
        let (key, request_id) = (asked.key.clone(), asked.request_id.clone());
        let spec = lookup_setting(&key);
        self.logf(&match spec {
            Some(spec) => format!("Setting {key} = {}", spec.shown(&asked.value)),
            None => format!("Setting unknown {key}"),
        });
        let selected = from.client.selected_profile();
        let unnamed = profile_asked(&asked.profile_id).is_empty();
        if unnamed && spec.is_some_and(|spec| spec.scope == Scope::PerProfile) {
            asked.profile_id = Some(ProfileRef::new(&selected));
        }
        let set = self.set_setting(self.life.ctx(), asked).await;
        let mut answer = SettingsUpdatedMessage {
            request_id,
            changed_key: Some(key),
            success: Some(set.is_ok()),
            ..SettingsUpdatedMessage::new()
        };
        match set {
            Ok(entry) => answer.notice = entry.notice,
            Err(err) => {
                self.logf(&format!("Setting validation failed: {err}"));
                answer.error = Some(err.to_string());
                answer.settings = Some(self.settings_snapshot(&selected).await);
                answer.profile_id = Some(ProfileID::new(selected));
            }
        }
        if answer.error.is_some() || answer.request_id.is_some() {
            self.send_to_client(&from.client, &answer);
        }
    }

    async fn read_settings(
        self: Arc<Self>,
        _: CancelCtx,
        asked: GetSettingsMessage,
    ) -> Result<SettingsListResult, PartError> {
        match asked.key.as_deref().filter(|key| !key.is_empty()) {
            None => {
                let all = asked.all.unwrap_or_default();
                self.settings_list(&asked, all).await
            }
            Some(key) => Ok(SettingsListResult {
                entries: vec![self.settings_entry(&asked, key).await?],
                ..SettingsListResult::default()
            }),
        }
    }

    /// Changes a setting where it is kept: here, at the home or on the machine that the message names.
    pub async fn set_setting(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        asked: SetSettingMessage,
    ) -> Result<SettingEntry, PartError> {
        let folder = (asked.key == setting::PROJECTS_DIRECTORY.key).then(|| asked.value.clone());
        let machine = asked.machine.clone().unwrap_or_default();
        let entry = self.call(ctx, asked).await?;
        if let Some(folder) = folder {
            self.learn_projects_directory_set(&machine, &folder).await;
        }
        Ok(entry)
    }

    async fn learn_projects_directory_set(&self, machine: &str, folder: &str) {
        let on = self.machine_for(machine);
        let host = on.outpost();
        if host.is_empty() {
            return;
        }
        let fact = vec![Event::new(OUTPOST_CHANGED, host)];
        let learned = self
            .store
            .set_outpost_projects_directory(host, folder, fact);
        if let Err(err) = learned.await {
            self.logf(&format!("outpost {host} projects directory: {err}"));
            return;
        }
        self.announce_committed().await;
    }

    async fn apply_setting(
        self: Arc<Self>,
        ctx: CancelCtx,
        mut asked: SetSettingMessage,
    ) -> Result<SettingEntry, PartError> {
        let spec = writable_setting(&asked.key)?;
        self.check_setting(spec, &asked.key, &asked.value).await?;
        self.refuse_nested_notebook_setting(&asked).await?;
        let mut notice = None;
        if spec.key == setting::ATTN_STACK_ENABLED.key {
            let on = setting::parse_bool(&asked.value);
            notice = self.sync_attn_stack(on).await?;
        }
        if spec.kind == Kind::Bool && !asked.value.trim().is_empty() {
            asked.value = setting::parse_bool(&asked.value).to_string();
        }
        if spec.scope == Scope::PerProfile {
            return self.apply_profile_setting(spec, &asked).await;
        }
        let turns_analytics_on =
            spec.key == setting::ANALYTICS_ENABLED.key && setting::parse_bool(&asked.value);
        if turns_analytics_on {
            self.start_analytics().await?;
        }
        if spec.kind == Kind::Secret {
            if !asked.value.is_empty() {
                let machine = self.name_of_this_machine().await;
                for (_, _, adapter) in self.harnesses().adapters() {
                    if let Some(accounts) = adapter.accounts()
                        && let Some(check) =
                            accounts.check_key(&ctx, &asked.key, &asked.value, &machine)
                    {
                        notice = check.await?;
                        break;
                    }
                }
            }
            let entry = self.apply_secret(spec, &asked.value).await?;
            return Ok(SettingEntry { notice, ..entry });
        }
        let fact = vec![Event::new(SETTING_CHANGED, &asked.key)];
        let stored = self.stored_setting_key(&asked.key);
        if let Err(err) = self.store.set_setting(&stored, &asked.value, fact).await {
            if turns_analytics_on {
                self.configure_analytics().await;
            }
            return Err(err.into());
        }
        pausepoint::at(pausepoints::SETTING_COMMITTED).await;
        self.apply_setting_change(&asked.key, &asked.value, true)
            .await;
        let value = self.setting_value(spec, &asked.key, None, "");
        let entry = self.setting_entry(spec, &asked.key, value.await);
        Ok(SettingEntry { notice, ..entry })
    }

    /// The value of a secret, from the machine that keeps it.
    pub async fn secret(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        of: &Setting,
    ) -> Result<String, PartError> {
        let asked = ReadSecretMessage {
            key: of.key.to_string(),
            ..ReadSecretMessage::new()
        };
        let kept: SecretValue = self.call(ctx, asked).await?;
        Ok(kept.value)
    }

    async fn read_secret(
        self: Arc<Self>,
        _: CancelCtx,
        asked: ReadSecretMessage,
    ) -> Result<SecretValue, PartError> {
        if setting::lookup(&asked.key).is_none_or(|spec| spec.kind != Kind::Secret) {
            return Err(format!("{} is no secret setting", asked.key).into());
        }
        let value = self.secrets.secret(&asked.key).await?;
        Ok(SecretValue { value })
    }

    async fn apply_secret(
        self: &Arc<Self>,
        spec: &Setting,
        value: &str,
    ) -> Result<SettingEntry, PartError> {
        let shown = self.secrets.set_secret(&spec.key, value).await?;
        self.apply_setting_change(&spec.key, &shown, false).await;
        Ok(self.setting_entry(spec, &spec.key, shown))
    }

    async fn apply_profile_setting(
        self: &Arc<Self>,
        spec: &Setting,
        asked: &SetSettingMessage,
    ) -> Result<SettingEntry, PartError> {
        let session = asked.source_session_id.as_ref().map(SessionID::as_str);
        let profile = self
            .settings_profile(session, profile_asked(&asked.profile_id))
            .await?;
        let fact = vec![Event::new(SETTING_CHANGED, &asked.key)];
        let settings = self.store.for_profile(profile.id.as_str());
        settings
            .set_setting(&asked.key, asked.value.trim(), fact)
            .await?;
        if asked.key == setting::NOTEBOOK_ROOT.key || asked.key == setting::PROFILE_INSTRUCTIONS.key
        {
            self.notebook_folders_changed().await;
        }
        self.announce_committed().await;
        let value = self.setting_value(spec, &asked.key, None, profile.id.as_str());
        Ok(self.setting_entry(spec, &asked.key, value.await))
    }

    /// Has every feature follow the new value. `committed` when the fact of it is in the log with the value.
    pub async fn apply_setting_change(self: &Arc<Self>, key: &str, value: &str, committed: bool) {
        if let Some(spec) = setting::lookup(key) {
            let change = SettingChange {
                key: key.into(),
                value: value.into(),
            };
            self.features
                .tell_setting_changed(self, spec, &change)
                .await;
        }
        match committed {
            true => self.announce_committed().await,
            false => {
                self.publish_ephemeral(EphemeralFact::RuntimeSettingChanged { key: key.into() })
                    .await
            }
        }
        self.tell_adapters_setting_changed(key).await;
    }

    /// Follows the settings that a new copy of the home's changed. `restated` names those that were sent again.
    pub async fn refresh_changed_settings(
        self: &Arc<Self>,
        before: &BTreeMap<String, String>,
        restated: &[&str],
    ) {
        let mut after = self.setting_values();
        for key in before.keys() {
            after.entry(key.clone()).or_default();
        }
        let stack = &*setting::ATTN_STACK_ENABLED.key;
        if before.get(stack) != after.get(stack) || restated.contains(&stack) {
            self.follow_attn_stack_setting().await;
        }
        for (key, value) in &after {
            if before.get(key).map_or("", String::as_str) != value {
                self.apply_setting_change(key, value, false).await;
            } else if restated.contains(&key.as_str())
                && setting::lookup(key).is_some_and(|s| s.kind == Kind::Secret)
            {
                self.tell_adapters_setting_changed(key).await;
            }
        }
    }

    pub async fn project_settings_updated(self: &Arc<Self>, changed_key: &str) {
        let (d, changed) = (Arc::downgrade(self), changed_key.to_string());
        self.snapshots
            .send(&format!("settings:{changed_key}"), move || async move {
                if let Some(d) = d.upgrade() {
                    d.send_settings_updated(&changed).await;
                }
            })
            .await;
    }

    async fn send_settings_updated(&self, changed_key: &str) {
        let base = self.daemon_settings_snapshot().await;
        let changed_key = match changed_key.trim().is_empty() {
            true => None,
            false => Some(self.wire_setting_key(changed_key)),
        };
        self.hub
            .send_each_shown_profile(
                |profile| {
                    let base = base.clone();
                    let changed_key = changed_key.clone();
                    async move {
                        let settings = self.with_profile_settings(base, &profile).await;
                        Some(SettingsUpdatedMessage {
                            settings: Some(settings),
                            profile_id: Some(ProfileID::new(profile)),
                            changed_key,
                            ..SettingsUpdatedMessage::new()
                        })
                    }
                },
                |client, message| {
                    self.send_to_client(client, message);
                },
            )
            .await;
    }

    /// What the settings say to a client that shows the profile.
    pub async fn settings_snapshot(&self, profile: &str) -> BTreeMap<String, String> {
        let base = self.daemon_settings_snapshot().await;
        self.with_profile_settings(base, profile).await
    }

    async fn with_profile_settings(
        &self,
        mut settings: BTreeMap<String, String>,
        profile: &str,
    ) -> BTreeMap<String, String> {
        let own = self.profile_notebook_root(profile).await;
        if !own.is_empty() {
            settings.insert(setting::NOTEBOOK_ROOT.key.to_string(), own);
        }
        let profile_store = self.store.for_profile(profile);
        for stored in [
            &setting::SIDEBAR_SCREEN,
            &setting::SHELF_SCREEN,
            &setting::DIALOG_SCREEN,
            &setting::FILE_OPENERS,
            &setting::MODULE_KEYS,
            &setting::BROWSER_FAVORITES,
            &setting::PROFILE_INSTRUCTIONS,
        ] {
            let value = profile_store.setting(&stored.key).await;
            settings.insert(stored.key.to_string(), value);
        }
        let fold = self.queue_folds(profile).await;
        settings.insert(setting::QUEUE_FOLD.key.to_string(), fold.to_string());
        let rules = self.phone_push_rules(profile).await;
        let own_comments = self.pull_request_own_comments(profile).await;
        for (of, value) in [
            (
                &setting::PULL_REQUEST_OWN_COMMENTS,
                own_comments.as_str().into(),
            ),
            (
                &setting::GARDEN_TENDER_RESUME,
                on_or_off(self.tender_resume_on(profile).await),
            ),
            (
                &setting::FILE_OPENERS_EFFECTIVE,
                self.file_openers_setting(profile).await,
            ),
            (&setting::PHONE_PUSH_ROLES, rules.roles_value()),
            (
                &setting::PHONE_PUSH_ASKS_ALWAYS,
                on_or_off(rules.asks_always),
            ),
        ] {
            settings.insert(of.key.to_string(), value);
        }
        if let Ok(root) = self.notebook_root(profile).await {
            settings.insert(setting::NOTEBOOK_ROOT_EFFECTIVE.key.to_string(), root);
        }
        if let Ok(file) = self.profile_instructions_file(profile).await {
            settings.insert(setting::PROFILE_INSTRUCTIONS_FILE.key.to_string(), file);
        }
        settings
    }

    async fn daemon_settings_snapshot(&self) -> BTreeMap<String, String> {
        let mut settings = self.setting_values();
        let stored = |of: &Setting| settings.get(&*of.key).cloned().unwrap_or_default();
        let switches = setting::all().filter(|of| of.kind == Kind::Bool && !of.is_family());
        let mut shown: Vec<(&Setting, String)> = switches
            .map(|of| (of, setting::parse_bool(&stored(of)).to_string()))
            .collect();
        let (sync_state, sync_error) = self.notebook_sync_settings();
        let (outpost_state, outpost_home, outpost_error) = self.outpost_settings();
        shown.extend([
            (&setting::NOTEBOOK_SYNC_STATE, sync_state),
            (&setting::NOTEBOOK_SYNC_LAST_ERROR, sync_error),
            (&setting::NEW_CHAT_HARNESS, self.new_chat_harness().await),
            (
                &setting::NARROWEST_TILE_COLS,
                narrowest_tile_cols(&stored(&setting::NARROWEST_TILE_COLS)).to_string(),
            ),
            (
                &setting::SIDEBAR_WIDTH,
                sidebar_width(&stored(&setting::SIDEBAR_WIDTH)).to_string(),
            ),
            (
                &setting::AUTO_SETTLE_ARM_SECONDS,
                auto_settle_seconds(
                    &stored(&setting::AUTO_SETTLE_ARM_SECONDS),
                    DEFAULT_AUTO_SETTLE_ARM_SECONDS,
                )
                .to_string(),
            ),
            (
                &setting::AUTO_SETTLE_COUNTDOWN_SECONDS,
                auto_settle_seconds(
                    &stored(&setting::AUTO_SETTLE_COUNTDOWN_SECONDS),
                    DEFAULT_AUTO_SETTLE_COUNTDOWN_SECONDS,
                )
                .to_string(),
            ),
            (
                &setting::OPEN_SENT_FILES_ENABLED,
                self.open_sent_files_enabled().to_string(),
            ),
            (
                &setting::HEADLESS_TASKS_ENABLED,
                headless::enabled().to_string(),
            ),
            (
                &setting::HEADLESS_TASKS_ENABLED_STORED,
                self.headless_tasks_stored().to_string(),
            ),
            (
                &setting::HEADLESS_CONTEXT_WINDOW_CAP,
                context_window_cap(&stored(&setting::HEADLESS_CONTEXT_WINDOW_CAP)).to_string(),
            ),
            (
                &setting::ACTIVITY_PRESENCE_IDLE_SECONDS,
                self.presence_idle_limit().as_secs().to_string(),
            ),
            (&setting::OUTPOST_STATE, outpost_state),
            (&setting::OUTPOST_HOME, outpost_home),
            (&setting::OUTPOST_LAST_ERROR, outpost_error),
            (&setting::BROUT_STATE, self.brout_endpoint_state()),
            (
                &setting::BROUT_ENDPOINT_STATE,
                self.brout_endpoint_state_json(),
            ),
        ]);
        if let Some(at) = self.last_backup_at() {
            shown.push((&setting::DB_LAST_BACKUP_AT, golang::rfc3339(at)));
        }
        if let Some(raw) = headless::environment_override() {
            shown.push((&setting::HEADLESS_TASKS_ENABLED_OVERRIDE, raw));
        }
        if let Some(intervals) = activity_intervals(&stored(&setting::ACTIVITY_INTERVALS)) {
            shown.push((&setting::ACTIVITY_INTERVALS, intervals));
        }
        shown.extend(self.update_settings());
        for hidden in [
            &setting::ANALYTICS_SUBJECT_SECRET,
            &setting::ANALYTICS_CLEARED_AT,
        ] {
            settings.remove(&*hidden.key);
        }
        settings.extend(
            shown
                .into_iter()
                .map(|(of, value)| (of.key.to_string(), value)),
        );
        settings
    }

    pub fn default_terminal_model(&self, agent: &str) -> String {
        self.setting_of_agent(&setting::DEFAULT_TERMINAL_MODEL, agent)
    }

    pub fn default_terminal_effort(&self, agent: &str) -> String {
        self.setting_of_agent(&setting::DEFAULT_TERMINAL_EFFORT, agent)
    }

    fn setting_of_agent(&self, family: &Setting, agent: &str) -> String {
        let agent = golang::text::to_lower(agent);
        self.setting(&family.named(agent.trim())).trim().into()
    }

    /// The most tokens that a session's conversation may hold, or 0 when nothing says.
    pub async fn launch_context_window_cap(&self, session: &str, agent: &str) -> i64 {
        let session = session.trim();
        if self.kind_of(session).await != attn_harness::harness::Kind::Terminal {
            return 0;
        }
        let known = self
            .store
            .across_profiles("launch reads the session's configured context window cap")
            .session(session)
            .await;
        let own = known.and_then(|session| session.context_window_cap);
        own.filter(|cap| *cap > 0).unwrap_or_else(|| {
            let cap = self.setting_of_agent(&setting::DEFAULT_TERMINAL_CONTEXT_CAP, agent);
            cap.parse().ok().filter(|cap| *cap > 0).unwrap_or(0)
        })
    }

    fn apply_headless_context_window_cap(&self) {
        let stored = self.setting(&setting::HEADLESS_CONTEXT_WINDOW_CAP);
        headless::set_context_window_cap(context_window_cap(&stored));
    }

    fn headless_tasks_stored(&self) -> bool {
        headless::parse_switch(&self.setting(&setting::HEADLESS_TASKS_ENABLED)).unwrap_or(true)
    }

    fn apply_headless_tasks_mode(&self) {
        headless::set_stored_enabled(self.headless_tasks_stored());
        self.logf(&format!("headless tasks: {}", headless::describe()));
    }
}

fn activity_intervals(stored: &str) -> Option<String> {
    let intervals = ActivityIntervals::read(stored).ok()?;
    serde_json::to_string(&intervals).ok()
}

fn context_window_cap(stored: &str) -> i64 {
    let cap = stored.trim().parse().ok().filter(|cap| *cap > 0);
    cap.unwrap_or(headless::DEFAULT_CONTEXT_WINDOW_CAP)
}
