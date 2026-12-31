use std::time::SystemTime;

use attn_documents::bot::{Bot, Maker, Version};
use attn_foundation::protocol::Delegate;
use attn_foundation::who::{Address, Party};
use attn_garden::inbox::Item;
use attn_protocol::ProfileErrorCode;
use attn_protocol::{
    ApprovalRule, AskReply, AttachmentOwner, ModelCall, NoticeRunCost, ProfileID,
    QuickCaptureRecord, QuickCaptureSendMessage, TaskCost,
};
use attn_rt::bus::Event;
use attn_rt::docstore::Written;
use attn_rt::gojson;

use crate::analytics::AnalyticsPage;
use crate::artifacts::{Artifact, ArtifactOwner};
use crate::asks::{Ask, AskAmendment, NoteBeside};
use crate::attachments::StoredAttachment;
use crate::automation_guards::AutomationGuardCheck;
use crate::automations::{
    AutomationDefinition, AutomationProvenanceRecord, AutomationRun, AutomationRunWithOccurrenceKey,
};
use crate::bots::{BotChange, BotSaved};
use crate::clients::Client;
use crate::command_usage::CommandUsage;
use crate::crew_members::CrewIdentity;
use crate::delegation_operations::DelegationOperationRecord;
use crate::error::Result;
use crate::launch_desktops::LaunchDesktopSetting;
use crate::model_calls::ModelCallFilter;
use crate::module_command_runs::ModuleCommandRun;
use crate::notifications::NotificationRecord;
use crate::phone_pairings::PhonePairing;
use crate::phone_push_bells::PhonePushBell;
use crate::profile_store::{ProfileStore, another_profiles};
use crate::profiles::refused;
use crate::vents::Vent;

/// The profile's asks and the waits that its people tend.
impl ProfileStore {
    async fn ask_owner_profile(&self, ask: &Ask) -> ProfileID {
        if !ask.session_id.is_empty()
            && let Some(owner) = self.session_owner(ask.session_id.as_str()).await
        {
            return owner;
        }
        if let Some(session) = ask.to.as_session()
            && let Some(owner) = self.session_owner(session).await
        {
            return owner;
        }
        if let Some(member) = ask.to.as_member()
            && let Ok(owner) = self.store.crew_profile(&member.to_string()).await
        {
            return ProfileID::new(owner);
        }
        ProfileID::default()
    }

    async fn session_owner(&self, id: &str) -> Option<ProfileID> {
        if let Some(session) = self.store.session(id).await {
            return Some(session.profile_id);
        }
        let owner = self.store.session_profile_id(id).await.ok();
        owner.filter(|owner| !owner.is_empty())
    }

    async fn require_ask(&self, ask: &Ask) -> Result<()> {
        let owner = self.ask_owner_profile(ask).await;
        match owner.is_empty() || owner == self.profile_id {
            true => Ok(()),
            false => Err(another_profiles("ask", &ask.id)),
        }
    }

    pub async fn get_ask(&self, id: &str) -> Result<Ask> {
        self.required()?;
        let ask = self.store.get_ask(id).await?;
        self.require_ask(&ask).await?;
        Ok(ask)
    }

    pub async fn get_open_ask(&self, id: &str) -> Result<Ask> {
        self.required()?;
        let ask = self.store.get_open_ask(id).await?;
        self.require_ask(&ask).await?;
        Ok(ask)
    }

    pub async fn open_asks_from(&self, session: &str) -> Result<Vec<Ask>> {
        self.require_session(session).await?;
        self.store
            .open_asks_from(&attn_protocol::SessionID::new(session))
            .await
    }

    pub async fn reply_to_ask(
        &self,
        id: &str,
        reply: AskReply,
        answer: Option<Item>,
        at: SystemTime,
        facts: Vec<Event>,
    ) -> Result<()> {
        self.get_open_ask(id).await?;
        self.store
            .reply_to_ask(self.profile_id.as_str(), id, reply, answer, at, facts)
            .await
    }

    pub async fn reply_to_ask_with_note(
        &self,
        id: &str,
        reply: AskReply,
        answer: Option<Item>,
        note: NoteBeside,
        extra: Vec<Event>,
    ) -> Result<(Written, Vec<i64>)> {
        self.get_open_ask(id).await?;
        self.store
            .reply_to_ask_with_note(self.profile_id.as_str(), id, reply, answer, note, extra)
            .await
    }

    pub async fn close_ask(&self, id: &str, facts: Vec<Event>) -> Result<()> {
        self.get_open_ask(id).await?;
        self.store.close_ask(id, facts).await
    }

    pub async fn amend_ask(
        &self,
        id: &str,
        amendment: AskAmendment,
        facts: Vec<Event>,
    ) -> Result<()> {
        self.get_open_ask(id).await?;
        self.store.amend_ask(id, amendment, facts).await
    }

    pub async fn open_waits_tended_by(&self, tender: &Party) -> Result<Vec<String>> {
        let profile = self.required()?;
        self.store.open_waits_tended_by(profile, tender).await
    }
}

/// The profile's automations and their runs. Those of another profile are not there to read.
impl ProfileStore {
    pub async fn automation_definitions(&self) -> Result<Vec<AutomationDefinition>> {
        let profile = self.required()?;
        let mut definitions = self.store.automation_definitions().await?;
        definitions.retain(|definition| definition.profile_id == profile);
        Ok(definitions)
    }

    pub async fn automation_definition(&self, id: i64) -> Result<Option<AutomationDefinition>> {
        let profile = self.required()?;
        let found = self.store.automation_definition(id).await?;
        Ok(found.filter(|definition| definition.profile_id == profile))
    }

    pub async fn automation_definition_including_deleted(
        &self,
        id: i64,
    ) -> Result<Option<AutomationDefinition>> {
        let profile = self.required()?;
        let found = self.store.automation_definition_including_deleted(id);
        Ok(found.await?.filter(|found| found.profile_id == profile))
    }

    fn require_automation(&self, id: i64, definition: &AutomationDefinition) -> Result<()> {
        match definition.profile_id == self.profile_id.as_str() {
            true => Ok(()),
            false => Err(another_profiles("automation", &id.to_string())),
        }
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "signature carries all fields of the domain operation"
    )]
    pub async fn upsert_automation_definition_with_launch(
        &self,
        id: i64,
        name: &str,
        spec_json: &str,
        now: SystemTime,
        launch: Option<LaunchDesktopSetting>,
        restore: bool,
        changed_by: &str,
        changed_fact: &str,
    ) -> Result<AutomationDefinition> {
        let profile = self.required()?;
        if id != 0 {
            let existing = self.store.automation_definition_including_deleted(id);
            if let Some(existing) = existing.await? {
                self.require_automation(id, &existing)?;
            }
        }
        if let Some(launch) = &launch {
            let mut current = String::new();
            if id != 0
                && let Ok(item) = self
                    .launch_desktop_item("automation", &id.to_string())
                    .await
            {
                current = item.desktop_id;
            }
            self.require_launch_desktop(&current, launch).await?;
        }
        self.store
            .upsert_automation_definition_with_launch(
                id,
                name,
                spec_json,
                profile,
                now,
                launch,
                restore,
                changed_by,
                changed_fact,
            )
            .await
    }

    /// The definition and whether this changed it. None when there is none.
    pub async fn set_automation_enabled(
        &self,
        id: i64,
        enabled: bool,
        now: SystemTime,
        facts: Vec<Event>,
    ) -> Result<(Option<AutomationDefinition>, bool)> {
        self.required()?;
        let Some(existing) = self.store.automation_definition(id).await? else {
            return Ok((None, false));
        };
        self.require_automation(id, &existing)?;
        self.store
            .set_automation_enabled(id, enabled, now, facts)
            .await
    }

    pub async fn automation_runs_with_occurrence_keys(
        &self,
        definition_id: i64,
        limit: i64,
    ) -> Result<Vec<AutomationRunWithOccurrenceKey>> {
        let definition = self.automation_definition_including_deleted(definition_id);
        if definition.await?.is_none() {
            return Ok(Vec::new());
        }
        self.store
            .automation_runs_with_occurrence_keys(definition_id, limit)
            .await
    }

    pub async fn automation_run(&self, id: &str) -> Result<Option<AutomationRun>> {
        let profile = self.required()?;
        let found = self.store.automation_run(id).await?;
        Ok(found.filter(|run| run.profile_id == profile))
    }

    pub async fn automation_provenance_record(
        &self,
        run_id: &str,
    ) -> Result<Option<AutomationProvenanceRecord>> {
        match self.automation_run(run_id).await? {
            Some(_) => self.store.automation_provenance_record(run_id).await,
            None => Ok(None),
        }
    }

    pub async fn automation_guard_check(
        &self,
        definition_id: i64,
    ) -> Result<Option<AutomationGuardCheck>> {
        match self.automation_definition(definition_id).await? {
            Some(_) => self.store.automation_guard_check(definition_id).await,
            None => Ok(None),
        }
    }

    pub async fn automation_schedule_cursor(
        &self,
        definition_id: i64,
    ) -> Result<Option<SystemTime>> {
        match self.automation_definition(definition_id).await? {
            Some(_) => self.store.automation_schedule_cursor(definition_id).await,
            None => Ok(None),
        }
    }
}

/// The profile's crew, the records of what ran for it, and its update requests.
impl ProfileStore {
    pub async fn create_crew_member(&self, identity: CrewIdentity) -> Result<()> {
        let identity = CrewIdentity {
            profile_id: self.required()?.into(),
            ..identity
        };
        let now = self.store.0.clock.wall();
        self.store
            .create_crew_member(identity, Vec::new(), now, Vec::new())
            .await
    }

    pub async fn record_command_usage(&self, command_id: &str) -> Result<()> {
        let profile = self.required()?;
        self.store.record_command_usage(profile, command_id).await
    }

    pub async fn command_usage(&self) -> Result<Vec<CommandUsage>> {
        self.store.command_usage(self.required()?).await
    }

    pub async fn model_calls(&self, filter: ModelCallFilter) -> Result<Vec<ModelCall>> {
        self.store.model_calls(self.required()?, filter).await
    }

    pub async fn task_costs(&self, since: SystemTime) -> Result<Vec<TaskCost>> {
        self.store.task_costs(self.required()?, since).await
    }

    pub async fn notice_run_cost(&self, since: SystemTime) -> Result<NoticeRunCost> {
        self.store.notice_run_cost(self.required()?, since).await
    }

    pub async fn analytics_records(
        &self,
        stream: &str,
        before_id: i64,
        limit: i64,
    ) -> Result<AnalyticsPage> {
        let profile = self.required()?;
        self.store
            .analytics_records(profile, stream, before_id, limit)
            .await
    }

    pub async fn decline_pending_update_requests(&self) -> Result<()> {
        let profile = self.required()?;
        self.store.decline_pending_update_requests(profile).await
    }

    pub async fn module_command_run(&self, run_id: &str) -> Result<Option<ModuleCommandRun>> {
        let profile = self.required()?;
        self.store.module_command_run(profile, run_id).await
    }
}

/// The profile's phones, their bells, and its paired senders.
impl ProfileStore {
    pub async fn phone_pairings(&self) -> Result<Vec<PhonePairing>> {
        self.store
            .phone_pairings_for_profile(self.required()?)
            .await
    }

    pub async fn active_phone_pairings(&self, now: SystemTime) -> Result<Vec<PhonePairing>> {
        let profile = self.required()?;
        self.store
            .active_phone_pairings_for_profile(profile, now)
            .await
    }

    pub async fn set_phone_pairing_push_prefs(
        &self,
        phone_id: &str,
        default_level: &str,
        paused: bool,
        paused_until: Option<SystemTime>,
        facts: Vec<Event>,
    ) -> Result<bool> {
        let profile = self.required()?;
        self.store
            .set_phone_pairing_push_prefs(
                phone_id,
                profile,
                default_level,
                paused,
                paused_until,
                facts,
            )
            .await
    }

    pub async fn remove_phone_pairing(&self, phone_id: &str, facts: Vec<Event>) -> Result<bool> {
        let profile = self.required()?;
        self.store
            .remove_phone_pairing(phone_id, profile, facts)
            .await
    }

    pub async fn set_phone_push_bell(&self, bell: PhonePushBell, facts: Vec<Event>) -> Result<()> {
        let bell = PhonePushBell {
            profile_id: self.required()?.into(),
            ..bell
        };
        self.store.set_phone_push_bell(bell, facts).await
    }

    pub async fn clear_phone_push_bell(
        &self,
        phone_id: &str,
        session_id: &str,
        facts: Vec<Event>,
    ) -> Result<bool> {
        let profile = self.required()?;
        self.store
            .clear_phone_push_bell(profile, phone_id, session_id, facts)
            .await
    }

    pub async fn live_phone_push_bells(&self, now: SystemTime) -> Result<Vec<PhonePushBell>> {
        self.store
            .live_phone_push_bells(self.required()?, now)
            .await
    }

    pub async fn live_session_phone_push_bells(
        &self,
        session_id: &str,
        now: SystemTime,
    ) -> Result<Vec<PhonePushBell>> {
        let profile = self.required()?;
        self.store
            .live_session_phone_push_bells(profile, session_id, now)
            .await
    }

    pub async fn clients(&self, kind: &str) -> Result<Vec<Client>> {
        self.store.clients(self.required()?, kind).await
    }

    pub async fn add_client(
        &self,
        client: Client,
        token_hash: &str,
        facts: Vec<Event>,
    ) -> Result<()> {
        let client = Client {
            profile_id: self.required()?.into(),
            ..client
        };
        self.store.add_client(client, token_hash, facts).await
    }

    pub async fn client_name_taken(&self, name: &str) -> Result<bool> {
        self.store.client_name_taken(self.required()?, name).await
    }

    pub async fn revoke_client(
        &self,
        id_or_name: &str,
        kind: &str,
        facts: Vec<Event>,
    ) -> Result<bool> {
        let profile = self.required()?;
        self.store
            .revoke_client(profile, id_or_name, kind, facts)
            .await
    }

    pub async fn revoke_all_clients(&self, kind: &str, facts: Vec<Event>) -> Result<usize> {
        self.store
            .revoke_all_clients(self.required()?, kind, facts)
            .await
    }

    pub async fn delete_client(&self, id: &str, facts: Vec<Event>) -> Result<bool> {
        self.store.delete_client(self.required()?, id, facts).await
    }
}

/// The profile's bots, notifications and approval rules.
impl ProfileStore {
    pub async fn bots(&self) -> Result<Vec<Bot>> {
        self.store.bots(self.required()?).await
    }

    async fn owns_bot(&self, id: &str) -> Result<()> {
        let profile = self.required()?;
        let all = self.store.all_bots().await?;
        let anothers = |found: &Bot| found.id == id && found.profile_id != profile;
        match all.iter().any(anothers) {
            true => Err(another_profiles("bot", id)),
            false => Ok(()),
        }
    }

    pub async fn set_bot(
        &self,
        id: &str,
        change: BotChange,
        facts: Vec<Event>,
    ) -> Result<BotSaved> {
        self.owns_bot(id).await?;
        self.store.set_bot(id, change, facts).await
    }

    pub async fn revert_bot(
        &self,
        id: &str,
        what: &str,
        only: i64,
        by: Option<Maker>,
        facts: Vec<Event>,
    ) -> Result<(Bot, Version)> {
        self.owns_bot(id).await?;
        self.store.revert_bot(id, what, only, by, facts).await
    }

    pub async fn bot_versions(&self, id: &str) -> Result<Vec<Version>> {
        self.owns_bot(id).await?;
        self.store.bot_versions(id).await
    }

    pub async fn notifications(&self) -> Result<Vec<NotificationRecord>> {
        self.store.notifications(self.required()?).await
    }

    pub async fn unread_notification_count(&self) -> Result<i64> {
        self.store.unread_notification_count(self.required()?).await
    }

    pub async fn unread_critical_notifications(&self) -> Result<(i64, String)> {
        self.store
            .unread_critical_notifications(self.required()?)
            .await
    }

    pub async fn mark_notification_read(
        &self,
        id: &str,
        now: SystemTime,
        read_fact: &str,
    ) -> Result<bool> {
        let profile = self.required()?;
        self.store
            .mark_notification_read(profile, id, now, read_fact)
            .await
    }

    pub async fn mark_all_notifications_read(
        &self,
        now: SystemTime,
        read_fact: &str,
    ) -> Result<Vec<String>> {
        let profile = self.required()?;
        self.store
            .mark_all_notifications_read(profile, now, read_fact)
            .await
    }

    pub async fn approval_rules(&self) -> Result<Vec<ApprovalRule>> {
        self.store.approval_rules(self.required()?).await
    }

    pub async fn revoke_approval_rule(&self, id: &str) -> Result<()> {
        let profile = self.required()?;
        self.store.revoke_approval_rule(profile, id).await
    }
}

/// The profile's vents and quick captures.
impl ProfileStore {
    /// A vent of no profile is every profile's.
    pub async fn vent(&self, id: &str) -> Result<Vent> {
        let profile = self.required()?;
        let vent = self.store.vent(id).await?;
        match vent.profile_id.is_empty() || vent.profile_id == profile {
            true => Ok(vent),
            false => Err(another_profiles("vent", id)),
        }
    }

    pub async fn delete_dismissed_vents(&self, changed_fact: &str) -> Result<Vec<Vent>> {
        let profile = self.required()?;
        self.store
            .delete_dismissed_vents(profile, changed_fact)
            .await
    }

    pub async fn set_vent_dismissed(
        &self,
        id: &str,
        dismissed: bool,
        at: SystemTime,
        facts: Vec<Event>,
    ) -> Result<bool> {
        self.vent(id).await?;
        self.store
            .set_vent_dismissed(id, dismissed, at, facts)
            .await
    }

    pub async fn set_vent_kind(&self, id: &str, kind: &str, facts: Vec<Event>) -> Result<bool> {
        self.vent(id).await?;
        self.store.set_vent_kind(id, kind, facts).await
    }

    pub async fn set_vent_planted(
        &self,
        id: &str,
        seed_id: &str,
        facts: Vec<Event>,
    ) -> Result<bool> {
        self.vent(id).await?;
        self.store.set_vent_planted(id, seed_id, facts).await
    }

    pub async fn clear_vent_planted(
        &self,
        id: &str,
        seed_id: &str,
        facts: Vec<Event>,
    ) -> Result<bool> {
        self.vent(id).await?;
        self.store.clear_vent_planted(id, seed_id, facts).await
    }

    pub async fn quick_capture_replay(&self, msg: QuickCaptureSendMessage) -> Result<bool> {
        let profile = self.required()?;
        self.store.quick_capture_replay(profile, msg).await
    }

    pub async fn save_quick_capture(
        &self,
        msg: QuickCaptureSendMessage,
        to: Address,
        at: SystemTime,
    ) -> Result<()> {
        let profile = self.required()?;
        self.store.save_quick_capture(profile, msg, to, at).await
    }

    pub async fn quick_capture(&self, id: &str) -> Result<QuickCaptureRecord> {
        self.store.quick_capture(self.required()?, id).await
    }

    pub async fn quick_captures(
        &self,
        limit: i64,
        cursor: &str,
    ) -> Result<(Vec<QuickCaptureRecord>, Option<String>)> {
        let profile = self.required()?;
        self.store.quick_captures(profile, limit, cursor).await
    }
}

/// The profile's attachments, artifacts and delegations.
impl ProfileStore {
    pub async fn attachment(&self, id: &str) -> Result<Option<StoredAttachment>> {
        let profile = self.required()?;
        let found = self.store.attachment(id).await?;
        if found.as_ref().is_some_and(|a| a.profile_id != profile) {
            let reason = format!("attachment {id} belongs to another owner");
            return Err(refused(ProfileErrorCode::CrossProfile, reason));
        }
        Ok(found)
    }

    pub async fn save_attachment(&self, saved: StoredAttachment) -> Result<()> {
        let saved = StoredAttachment {
            profile_id: self.required()?.into(),
            ..saved
        };
        self.store.save_attachment(saved).await
    }

    /// Does nothing when there is no such attachment.
    pub async fn give_attachment(&self, id: &str, owner: &AttachmentOwner) -> Result<()> {
        match self.attachment(id).await? {
            Some(_) => self.store.give_attachment(id, owner).await,
            None => Ok(()),
        }
    }

    pub async fn attachments_owned_by(
        &self,
        owner: &AttachmentOwner,
    ) -> Result<Vec<StoredAttachment>> {
        let profile = self.required()?;
        self.store.attachments_owned_by(profile, owner).await
    }

    pub async fn live_artifact(&self, owner: &ArtifactOwner, name: &str) -> Result<Artifact> {
        let profile = self.required()?;
        self.store.live_artifact(profile, owner, name).await
    }

    pub async fn live_artifacts(&self) -> Result<Vec<Artifact>> {
        self.store.live_artifacts(self.required()?).await
    }

    /// An artifact of no profile is every profile's.
    pub async fn artifact(&self, id: &str) -> Result<Artifact> {
        let profile = self.required()?;
        let artifact = self.store.artifact(id).await?;
        match artifact.profile_id.is_empty() || artifact.profile_id == profile {
            true => Ok(artifact),
            false => Err(another_profiles("artifact", id)),
        }
    }

    /// None for an operation of another profile. One that does not exist is `Kind::NoRows`.
    pub async fn delegation_operation(
        &self,
        id: &str,
    ) -> Result<Option<DelegationOperationRecord>> {
        let profile = self.required()?;
        let record = self.store.delegation_operation(id).await?;
        let owner = self.delegation_owner(&record).await;
        Ok((owner.is_empty() || owner.as_str() == profile).then_some(record))
    }

    async fn delegation_owner(&self, record: &DelegationOperationRecord) -> ProfileID {
        let request = gojson::parse::<Delegate>(record.request_json.as_bytes());
        let named = request.ok().and_then(|request| request.0.profile_id);
        let mut owner = named
            .map(|id| id.as_str().trim().to_string())
            .unwrap_or_default();
        for session in [
            record.operation.session_id.as_str(),
            record.chief_session_id.as_str(),
        ] {
            if owner.is_empty() && !session.is_empty() {
                owner = self
                    .session_owner(session)
                    .await
                    .unwrap_or_default()
                    .into_inner();
            }
        }
        ProfileID::new(owner)
    }

    pub async fn set_delegation_session_routing(
        &self,
        operation_id: &str,
        session_id: &str,
        routing: &str,
    ) -> Result<()> {
        let record = self.delegation_operation(operation_id).await?;
        if record.is_none_or(|record| record.operation.session_id.as_str() != session_id) {
            return Err(another_profiles("delegation", operation_id));
        }
        self.store
            .set_session_routing(session_id, routing, Vec::new())
            .await
    }
}
