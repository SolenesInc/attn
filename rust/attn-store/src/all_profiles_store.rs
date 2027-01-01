use std::collections::HashMap;
use std::time::SystemTime;

use attn_documents::bot::{Bot, Maker, Version};
use attn_foundation::who::{Address, Party};
use attn_garden::inbox::Item;
use attn_garden::layouttree::TileWindow;
use attn_garden::profiles::{Desktop, Placement, Profile};
use attn_protocol::{
    ApprovalRule, AskReply, AttachmentOwner, ModelCall, NoticeRunCost, QuickCaptureRecord,
    QuickCaptureSendMessage, RecentLocation, Session, SessionID, SessionLedgerEntry, TaskCost,
    TerminalExit,
};
use attn_rt::bus::Event;
use attn_rt::docstore::{Write, Written};

use crate::activity::SessionActivity;
use crate::analytics::AnalyticsPage;
use crate::artifacts::{Artifact, ArtifactOwner};
use crate::asks::{Ask, AskAmendment, NoteBeside};
use crate::attachments::StoredAttachment;
use crate::attndoc::{AttnDocSidecar, AttnDocSidecarOp};
use crate::automation_guards::AutomationGuardCheck;
use crate::automations::{
    AutomationDefinition, AutomationProvenanceRecord, AutomationRun, AutomationRunWithOccurrenceKey,
};
use crate::bots::{BotChange, BotSaved};
use crate::clients::Client;
use crate::command_usage::CommandUsage;
use crate::conversation::SessionConversation;
use crate::crew_members::CrewIdentity;
use crate::delegation_operations::DelegationOperationRecord;
use crate::error::{Result, StoreError};
use crate::file_activity::FileActivity;
use crate::launch_desktops::{LaunchDesktopItem, LaunchDesktopSetting};
use crate::model_calls::ModelCallFilter;
use crate::module_command_runs::ModuleCommandRun;
use crate::notifications::NotificationRecord;
use crate::phone_pairings::PhonePairing;
use crate::phone_push_bells::PhonePushBell;
use crate::profile_settings::ProfileSettingChange;
use crate::profile_store::AllProfilesStore;
use crate::profiles::{ArrangementCursor, LeafMove, LeafMoveRequest};
use crate::saved_checkouts::SavedCheckout;
use crate::session_exit_screens::SessionExitScreen;
use crate::session_ledger::{SessionLedgerPage, SessionLedgerQuery};
use crate::vents::Vent;

impl AllProfilesStore<'_> {
    pub async fn active_phone_pairings(self, now: SystemTime) -> Result<Vec<PhonePairing>> {
        self.0.active_phone_pairings(now).await
    }

    pub async fn active_phone_pairings_for_profile(
        self,
        profile_id: &str,
        now: SystemTime,
    ) -> Result<Vec<PhonePairing>> {
        self.0
            .active_phone_pairings_for_profile(profile_id, now)
            .await
    }

    pub async fn add_client(
        self,
        client: Client,
        token_hash: &str,
        facts: Vec<Event>,
    ) -> Result<()> {
        self.0.add_client(client, token_hash, facts).await
    }

    pub async fn amend_ask(
        self,
        id: &str,
        amendment: AskAmendment,
        facts: Vec<Event>,
    ) -> Result<()> {
        self.0.amend_ask(id, amendment, facts).await
    }

    pub async fn analytics_records(
        self,
        profile: &str,
        stream: &str,
        before_id: i64,
        limit: i64,
    ) -> Result<AnalyticsPage> {
        self.0
            .analytics_records(profile, stream, before_id, limit)
            .await
    }

    pub async fn append_attndoc_sidecar_op(
        self,
        profile: &str,
        doc: &str,
        op: AttnDocSidecarOp,
        state: &str,
    ) -> Result<()> {
        self.0
            .append_attndoc_sidecar_op(profile, doc, op, state)
            .await
    }

    pub async fn approval_rules(self, profile: &str) -> Result<Vec<ApprovalRule>> {
        self.0.approval_rules(profile).await
    }

    pub async fn artifact(self, id: &str) -> Result<Artifact> {
        self.0.artifact(id).await
    }

    pub async fn attachment(self, id: &str) -> Result<Option<StoredAttachment>> {
        self.0.attachment(id).await
    }

    pub async fn attachments_owned_by(
        self,
        profile: &str,
        owner: &AttachmentOwner,
    ) -> Result<Vec<StoredAttachment>> {
        self.0.attachments_owned_by(profile, owner).await
    }

    pub async fn attndoc_sidecar(self, profile: &str, doc: &str) -> Result<Option<AttnDocSidecar>> {
        self.0.attndoc_sidecar(profile, doc).await
    }

    pub async fn attndoc_sidecar_ops_since(
        self,
        profile: &str,
        doc: &str,
        rev: i64,
    ) -> Result<Vec<AttnDocSidecarOp>> {
        self.0.attndoc_sidecar_ops_since(profile, doc, rev).await
    }

    pub async fn automation_definition(self, id: i64) -> Result<Option<AutomationDefinition>> {
        self.0.automation_definition(id).await
    }

    pub async fn automation_definition_including_deleted(
        self,
        id: i64,
    ) -> Result<Option<AutomationDefinition>> {
        self.0.automation_definition_including_deleted(id).await
    }

    pub async fn automation_definitions(self) -> Result<Vec<AutomationDefinition>> {
        self.0.automation_definitions().await
    }

    pub async fn automation_guard_check(
        self,
        definition_id: i64,
    ) -> Result<Option<AutomationGuardCheck>> {
        self.0.automation_guard_check(definition_id).await
    }

    pub async fn automation_provenance_record(
        self,
        run_id: &str,
    ) -> Result<Option<AutomationProvenanceRecord>> {
        self.0.automation_provenance_record(run_id).await
    }

    pub async fn automation_run(self, id: &str) -> Result<Option<AutomationRun>> {
        self.0.automation_run(id).await
    }

    pub async fn automation_runs_with_occurrence_keys(
        self,
        definition_id: i64,
        limit: i64,
    ) -> Result<Vec<AutomationRunWithOccurrenceKey>> {
        self.0
            .automation_runs_with_occurrence_keys(definition_id, limit)
            .await
    }

    pub async fn automation_schedule_cursor(
        self,
        definition_id: i64,
    ) -> Result<Option<SystemTime>> {
        self.0.automation_schedule_cursor(definition_id).await
    }

    pub async fn bot_versions(self, id: &str) -> Result<Vec<Version>> {
        self.0.bot_versions(id).await
    }

    pub async fn bots(self, profile: &str) -> Result<Vec<Bot>> {
        self.0.bots(profile).await
    }

    pub async fn bring_back_leaf(self, desktop_id: &str, leaf_id: &str) -> Result<Desktop> {
        self.0.bring_back_leaf(desktop_id, leaf_id).await
    }

    pub async fn catch_up_file_activity(self, activity: FileActivity) {
        self.0.catch_up_file_activity(activity).await
    }

    pub async fn clear_phone_push_bell(
        self,
        profile_id: &str,
        device_id: &str,
        session_id: &str,
        facts: Vec<Event>,
    ) -> Result<bool> {
        self.0
            .clear_phone_push_bell(profile_id, device_id, session_id, facts)
            .await
    }

    pub async fn clear_vent_planted(self, id: &str, seed: &str, facts: Vec<Event>) -> Result<bool> {
        self.0.clear_vent_planted(id, seed, facts).await
    }

    pub async fn client_name_taken(self, profile_id: &str, name: &str) -> Result<bool> {
        self.0.client_name_taken(profile_id, name).await
    }

    pub async fn clients(self, profile_id: &str, kind: &str) -> Result<Vec<Client>> {
        self.0.clients(profile_id, kind).await
    }

    pub async fn close_ask(self, id: &str, facts: Vec<Event>) -> Result<()> {
        self.0.close_ask(id, facts).await
    }

    pub async fn close_desktop(self, id: &str, expected_revision: i64) -> Result<Profile> {
        self.0.close_desktop(id, expected_revision).await
    }

    pub async fn closed_sessions_named(
        self,
        reference: &str,
        profile_id: &str,
        limit: usize,
    ) -> Result<Vec<SessionLedgerEntry>> {
        self.0
            .closed_sessions_named(reference, profile_id, limit)
            .await
    }

    pub async fn command_usage(self, profile: &str) -> Result<Vec<CommandUsage>> {
        self.0.command_usage(profile).await
    }

    pub async fn create_crew_member(
        self,
        identity: CrewIdentity,
        record: Vec<Write>,
        now: SystemTime,
        facts: Vec<Event>,
    ) -> Result<()> {
        self.0
            .create_crew_member(identity, record, now, facts)
            .await
    }

    pub async fn create_desktop(
        self,
        profile_id: &str,
        name: &str,
        shortcut_slot: i64,
        take_free_slot: bool,
    ) -> Result<(Profile, Desktop)> {
        self.0
            .create_desktop(profile_id, name, shortcut_slot, take_free_slot)
            .await
    }

    pub async fn decline_pending_update_requests(self, profile_id: &str) -> Result<()> {
        self.0.decline_pending_update_requests(profile_id).await
    }

    pub async fn delegation_operation(self, id: &str) -> Result<DelegationOperationRecord> {
        self.0.delegation_operation(id).await
    }

    pub async fn delete_attndoc_sidecar(self, profile: &str, doc: &str) -> Result<()> {
        self.0.delete_attndoc_sidecar(profile, doc).await
    }

    pub async fn delete_client(
        self,
        profile_id: &str,
        id: &str,
        facts: Vec<Event>,
    ) -> Result<bool> {
        self.0.delete_client(profile_id, id, facts).await
    }

    pub async fn delete_dismissed_vents(
        self,
        profile: &str,
        changed_fact: &str,
    ) -> Result<Vec<Vent>> {
        self.0.delete_dismissed_vents(profile, changed_fact).await
    }

    pub async fn delete_file_activity(self, profile: &str, host: &str, paths: Vec<String>) {
        self.0.delete_file_activity(profile, host, paths).await
    }

    pub async fn edit_desktop_arrangement<E: Into<StoreError>>(
        self,
        id: &str,
        edit: impl FnOnce(Desktop) -> std::result::Result<Desktop, E> + Send + 'static,
    ) -> Result<Desktop> {
        self.0.edit_desktop_arrangement(id, edit).await
    }

    pub async fn find_attndoc_sidecar_op(
        self,
        profile: &str,
        doc: &str,
        op_id: &str,
    ) -> Result<Option<AttnDocSidecarOp>> {
        self.0.find_attndoc_sidecar_op(profile, doc, op_id).await
    }

    pub async fn get_ask(self, id: &str) -> Result<Ask> {
        self.0.get_ask(id).await
    }

    pub async fn get_desktop(self, id: &str) -> Result<Desktop> {
        self.0.get_desktop(id).await
    }

    pub async fn get_open_ask(self, id: &str) -> Result<Ask> {
        self.0.get_open_ask(id).await
    }

    pub async fn give_attachment(self, id: &str, owner: &AttachmentOwner) -> Result<()> {
        self.0.give_attachment(id, owner).await
    }

    pub async fn home_desktop(self, profile_id: &str) -> Result<Desktop> {
        self.0.home_desktop(profile_id).await
    }

    pub async fn launch_desktop_choices(
        self,
        kind: &str,
        id: &str,
    ) -> Result<(LaunchDesktopItem, Vec<Desktop>)> {
        self.0.launch_desktop_choices(kind, id).await
    }

    pub async fn launch_desktop_item(self, kind: &str, id: &str) -> Result<LaunchDesktopItem> {
        self.0.launch_desktop_item(kind, id).await
    }

    pub async fn launch_desktop_items(self, profile_id: &str) -> Result<Vec<LaunchDesktopItem>> {
        self.0.launch_desktop_items(profile_id).await
    }

    pub async fn live_artifact(
        self,
        profile: &str,
        owner: &ArtifactOwner,
        name: &str,
    ) -> Result<Artifact> {
        self.0.live_artifact(profile, owner, name).await
    }

    pub async fn live_artifacts(self, profile: &str) -> Result<Vec<Artifact>> {
        self.0.live_artifacts(profile).await
    }

    pub async fn live_phone_push_bells(
        self,
        profile_id: &str,
        now: SystemTime,
    ) -> Result<Vec<PhonePushBell>> {
        self.0.live_phone_push_bells(profile_id, now).await
    }

    pub async fn live_session_phone_push_bells(
        self,
        profile_id: &str,
        session_id: &str,
        now: SystemTime,
    ) -> Result<Vec<PhonePushBell>> {
        self.0
            .live_session_phone_push_bells(profile_id, session_id, now)
            .await
    }

    pub async fn mark_all_notifications_read(
        self,
        profile_id: &str,
        now: SystemTime,
        read_fact: &str,
    ) -> Result<Vec<String>> {
        self.0
            .mark_all_notifications_read(profile_id, now, read_fact)
            .await
    }

    pub async fn mark_notification_read(
        self,
        profile_id: &str,
        id: &str,
        now: SystemTime,
        read_fact: &str,
    ) -> Result<bool> {
        self.0
            .mark_notification_read(profile_id, id, now, read_fact)
            .await
    }

    pub async fn model_calls(
        self,
        profile: &str,
        filter: ModelCallFilter,
    ) -> Result<Vec<ModelCall>> {
        self.0.model_calls(profile, filter).await
    }

    pub async fn module_command_run(
        self,
        profile: &str,
        run_id: &str,
    ) -> Result<Option<ModuleCommandRun>> {
        self.0.module_command_run(profile, run_id).await
    }

    pub async fn move_leaf(self, request: LeafMoveRequest) -> Result<LeafMove> {
        self.0.move_leaf(request).await
    }

    pub async fn move_leaf_group(
        self,
        request: LeafMoveRequest,
        dispatchers: HashMap<String, String>,
    ) -> Result<LeafMove> {
        self.0.move_leaf_group(request, dispatchers).await
    }

    pub async fn move_leaf_in_stack(
        self,
        desktop_id: &str,
        leaf_id: &str,
        down: bool,
    ) -> Result<Desktop> {
        self.0.move_leaf_in_stack(desktop_id, leaf_id, down).await
    }

    pub async fn notice_run_cost(self, profile: &str, since: SystemTime) -> Result<NoticeRunCost> {
        self.0.notice_run_cost(profile, since).await
    }

    pub async fn notifications(self, profile_id: &str) -> Result<Vec<NotificationRecord>> {
        self.0.notifications(profile_id).await
    }

    pub async fn open_asks_from(self, session: &SessionID) -> Result<Vec<Ask>> {
        self.0.open_asks_from(session).await
    }

    pub async fn open_session_holding(self, profile_id: &str, native_id: &str) -> SessionID {
        self.0.open_session_holding(profile_id, native_id).await
    }

    pub async fn open_session_holding_on_host(
        self,
        profile_id: &str,
        host: &str,
        native_id: &str,
    ) -> SessionID {
        self.0
            .open_session_holding_on_host(profile_id, host, native_id)
            .await
    }

    pub async fn open_session_holding_outside(
        self,
        profile_id: &str,
        native_id: &str,
    ) -> SessionID {
        self.0
            .open_session_holding_outside(profile_id, native_id)
            .await
    }

    pub async fn open_waits_tended_by(
        self,
        profile_id: &str,
        tender: &Party,
    ) -> Result<Vec<String>> {
        self.0.open_waits_tended_by(profile_id, tender).await
    }

    pub async fn phone_pairings(self) -> Result<Vec<PhonePairing>> {
        self.0.phone_pairings().await
    }

    pub async fn phone_pairings_for_profile(self, profile_id: &str) -> Result<Vec<PhonePairing>> {
        self.0.phone_pairings_for_profile(profile_id).await
    }

    pub async fn pop_out_leaf(
        self,
        desktop_id: &str,
        leaf_id: &str,
        frame: TileWindow,
    ) -> Result<Desktop> {
        self.0.pop_out_leaf(desktop_id, leaf_id, frame).await
    }

    pub async fn profile_arrangement(self, id: &str) -> Result<(Profile, Vec<Desktop>)> {
        self.0.profile_arrangement(id).await
    }

    pub async fn profile_arrangement_seq(
        self,
        id: &str,
    ) -> Result<(Profile, Vec<Desktop>, ArrangementCursor)> {
        self.0.profile_arrangement_seq(id).await
    }

    pub async fn profile_setting(self, profile_id: &str, key: &str) -> String {
        self.0.profile_setting(profile_id, key).await
    }

    pub async fn quick_capture(self, profile: &str, id: &str) -> Result<QuickCaptureRecord> {
        self.0.quick_capture(profile, id).await
    }

    pub async fn quick_capture_replay(
        self,
        profile: &str,
        msg: QuickCaptureSendMessage,
    ) -> Result<bool> {
        self.0.quick_capture_replay(profile, msg).await
    }

    pub async fn quick_captures(
        self,
        profile: &str,
        limit: i64,
        cursor: &str,
    ) -> Result<(Vec<QuickCaptureRecord>, Option<String>)> {
        self.0.quick_captures(profile, limit, cursor).await
    }

    pub async fn recent_files(self, profile: &str) -> Vec<attn_protocol::FileActivity> {
        self.0.recent_files(profile).await
    }

    pub async fn recent_locations(
        self,
        profile: &str,
        limit: usize,
        home_only: bool,
    ) -> Vec<RecentLocation> {
        self.0.recent_locations(profile, limit, home_only).await
    }

    pub async fn record_command_usage(self, profile: &str, command: &str) -> Result<()> {
        self.0.record_command_usage(profile, command).await
    }

    pub async fn record_file_activity(self, activity: FileActivity) {
        self.0.record_file_activity(activity).await
    }

    pub async fn record_session_focus(self, id: &str, at: SystemTime) -> Result<()> {
        self.0.record_session_focus(id, at).await
    }

    pub async fn remove_leaf(self, desktop_id: &str, leaf_id: &str) -> Result<Desktop> {
        self.0.remove_leaf(desktop_id, leaf_id).await
    }

    pub async fn remove_phone_pairing(
        self,
        phone_id: &str,
        profile_id: &str,
        facts: Vec<Event>,
    ) -> Result<bool> {
        self.0
            .remove_phone_pairing(phone_id, profile_id, facts)
            .await
    }

    pub async fn rename_desktop(self, id: &str, name: &str) -> Result<Desktop> {
        self.0.rename_desktop(id, name).await
    }

    pub async fn reorder_desktop(
        self,
        id: &str,
        previous_id: &str,
        next_id: &str,
    ) -> Result<Desktop> {
        self.0.reorder_desktop(id, previous_id, next_id).await
    }

    pub async fn reply_to_ask(
        self,
        profile: &str,
        id: &str,
        reply: AskReply,
        answer: Option<Item>,
        at: SystemTime,
        facts: Vec<Event>,
    ) -> Result<()> {
        self.0
            .reply_to_ask(profile, id, reply, answer, at, facts)
            .await
    }

    pub async fn reply_to_ask_with_note(
        self,
        profile: &str,
        id: &str,
        reply: AskReply,
        answer: Option<Item>,
        note: NoteBeside,
        extra: Vec<Event>,
    ) -> Result<(Written, Vec<i64>)> {
        self.0
            .reply_to_ask_with_note(profile, id, reply, answer, note, extra)
            .await
    }

    pub async fn reset_home_desktop(self, profile_id: &str) -> Result<Vec<Desktop>> {
        self.0.reset_home_desktop(profile_id).await
    }

    pub async fn revert_bot(
        self,
        id: &str,
        what: &str,
        only: i64,
        by: Option<Maker>,
        facts: Vec<Event>,
    ) -> Result<(Bot, Version)> {
        self.0.revert_bot(id, what, only, by, facts).await
    }

    pub async fn revoke_all_clients(
        self,
        profile_id: &str,
        kind: &str,
        facts: Vec<Event>,
    ) -> Result<usize> {
        self.0.revoke_all_clients(profile_id, kind, facts).await
    }

    pub async fn revoke_approval_rule(self, profile: &str, id: &str) -> Result<()> {
        self.0.revoke_approval_rule(profile, id).await
    }

    pub async fn revoke_client(
        self,
        profile_id: &str,
        id_or_name: &str,
        kind: &str,
        facts: Vec<Event>,
    ) -> Result<bool> {
        self.0
            .revoke_client(profile_id, id_or_name, kind, facts)
            .await
    }

    pub async fn save_attachment(self, saved: StoredAttachment) -> Result<()> {
        self.0.save_attachment(saved).await
    }

    pub async fn save_attndoc_sidecar(
        self,
        profile: &str,
        doc: &str,
        rev: i64,
        state: &str,
    ) -> Result<()> {
        self.0.save_attndoc_sidecar(profile, doc, rev, state).await
    }

    pub async fn save_quick_capture(
        self,
        profile: &str,
        msg: QuickCaptureSendMessage,
        to: Address,
        at: SystemTime,
    ) -> Result<()> {
        self.0.save_quick_capture(profile, msg, to, at).await
    }

    pub async fn saved_checkouts(self, main_repo: &str) -> Result<Vec<SavedCheckout>> {
        self.0.saved_checkouts(main_repo).await
    }

    pub async fn saved_checkouts_for(
        self,
        main_repo: &str,
        path: &str,
        branch: &str,
    ) -> Result<Vec<SavedCheckout>> {
        self.0.saved_checkouts_for(main_repo, path, branch).await
    }

    pub async fn session(self, id: &str) -> Option<Session> {
        self.0.session(id).await
    }

    pub async fn session_activity(self, id: &str) -> SessionActivity {
        self.0.session_activity(id).await
    }

    pub async fn session_conversation(self, id: &str) -> SessionConversation {
        self.0.session_conversation(id).await
    }

    pub async fn session_exit(self, id: &str) -> Option<TerminalExit> {
        self.0.session_exit(id).await
    }

    pub async fn session_exit_screen(self, id: &str) -> Option<SessionExitScreen> {
        self.0.session_exit_screen(id).await
    }

    pub async fn session_focus_times(self) -> Result<HashMap<SessionID, String>> {
        self.0.session_focus_times().await
    }

    pub async fn session_ledger(self, query: SessionLedgerQuery) -> Result<SessionLedgerPage> {
        self.0.session_ledger(query).await
    }

    pub async fn session_ledger_entry(self, id: &str) -> Option<SessionLedgerEntry> {
        self.0.session_ledger_entry(id).await
    }

    pub async fn session_placement(self, session_id: &str) -> Result<Option<Placement>> {
        self.0.session_placement(session_id).await
    }

    pub async fn sessions(self, state: &str) -> Vec<Session> {
        self.0.sessions(state).await
    }

    pub async fn sessions_of_profile(self, profile_id: &str, state: &str) -> Vec<Session> {
        self.0.sessions_of_profile(profile_id, state).await
    }

    pub async fn set_active_pane(
        self,
        desktop_id: &str,
        pane_id: &str,
    ) -> Result<(Profile, Desktop)> {
        self.0.set_active_pane(desktop_id, pane_id).await
    }

    pub async fn set_automation_enabled(
        self,
        id: i64,
        enabled: bool,
        now: SystemTime,
        facts: Vec<Event>,
    ) -> Result<(Option<AutomationDefinition>, bool)> {
        self.0.set_automation_enabled(id, enabled, now, facts).await
    }

    pub async fn set_bot(self, id: &str, change: BotChange, facts: Vec<Event>) -> Result<BotSaved> {
        self.0.set_bot(id, change, facts).await
    }

    pub async fn set_current_desktop(self, profile_id: &str, desktop_id: &str) -> Result<Profile> {
        self.0.set_current_desktop(profile_id, desktop_id).await
    }

    pub async fn set_desktop_accordion(
        self,
        desktop_id: &str,
        leaf_id: &str,
        on: bool,
    ) -> Result<Desktop> {
        self.0.set_desktop_accordion(desktop_id, leaf_id, on).await
    }

    pub async fn set_desktop_narrowest_cols(self, id: &str, cols: i64) -> Result<Desktop> {
        self.0.set_desktop_narrowest_cols(id, cols).await
    }

    pub async fn set_desktop_order(
        self,
        profile_id: &str,
        ids: Vec<String>,
    ) -> Result<Vec<Desktop>> {
        self.0.set_desktop_order(profile_id, ids).await
    }

    pub async fn set_desktop_split_ratio(
        self,
        desktop_id: &str,
        split_id: &str,
        ratio: f64,
    ) -> Result<Desktop> {
        self.0
            .set_desktop_split_ratio(desktop_id, split_id, ratio)
            .await
    }

    pub async fn set_desktop_wanted_width(
        self,
        desktop_id: &str,
        leaf_id: &str,
        cols: i64,
        area_cols: i64,
    ) -> Result<Desktop> {
        self.0
            .set_desktop_wanted_width(desktop_id, leaf_id, cols, area_cols)
            .await
    }

    pub async fn set_launch_desktop(
        self,
        kind: &str,
        id: &str,
        setting: LaunchDesktopSetting,
        facts: Vec<Event>,
    ) -> Result<()> {
        self.0.set_launch_desktop(kind, id, setting, facts).await
    }

    pub async fn set_phone_pairing_push_prefs(
        self,
        phone_id: &str,
        profile_id: &str,
        default_level: &str,
        paused: bool,
        paused_until: Option<SystemTime>,
        facts: Vec<Event>,
    ) -> Result<bool> {
        self.0
            .set_phone_pairing_push_prefs(
                phone_id,
                profile_id,
                default_level,
                paused,
                paused_until,
                facts,
            )
            .await
    }

    pub async fn set_phone_push_bell(self, bell: PhonePushBell, facts: Vec<Event>) -> Result<()> {
        self.0.set_phone_push_bell(bell, facts).await
    }

    pub async fn set_profile_setting(
        self,
        profile_id: &str,
        key: &str,
        value: &str,
        facts: Vec<Event>,
    ) -> Result<()> {
        self.0
            .set_profile_setting(profile_id, key, value, facts)
            .await
    }

    pub async fn set_profile_settings(
        self,
        profile_id: &str,
        changes: Vec<ProfileSettingChange>,
        facts: Vec<Event>,
    ) -> Result<()> {
        self.0
            .set_profile_settings(profile_id, changes, facts)
            .await
    }

    pub async fn set_session_context_window_cap(
        self,
        id: &str,
        cap: i64,
        facts: Vec<Event>,
    ) -> bool {
        self.0.set_session_context_window_cap(id, cap, facts).await
    }

    pub async fn set_session_priority(self, id: &str, priority: bool) -> bool {
        self.0.set_session_priority(id, priority).await
    }

    pub async fn set_session_memory_limit(self, id: &str, limit: &str) -> bool {
        self.0.set_session_memory_limit(id, limit).await
    }

    pub async fn set_session_routing(
        self,
        session: &str,
        routing: &str,
        facts: Vec<Event>,
    ) -> Result<()> {
        self.0.set_session_routing(session, routing, facts).await
    }

    pub async fn set_vent_dismissed(
        self,
        id: &str,
        dismissed: bool,
        at: SystemTime,
        facts: Vec<Event>,
    ) -> Result<bool> {
        self.0.set_vent_dismissed(id, dismissed, at, facts).await
    }

    pub async fn set_vent_kind(self, id: &str, kind: &str, facts: Vec<Event>) -> Result<bool> {
        self.0.set_vent_kind(id, kind, facts).await
    }

    pub async fn set_vent_planted(self, id: &str, seed: &str, facts: Vec<Event>) -> Result<bool> {
        self.0.set_vent_planted(id, seed, facts).await
    }

    pub async fn show_leaf(
        self,
        desktop_id: &str,
        leaf_id: &str,
    ) -> Result<(Profile, Desktop, String)> {
        self.0.show_leaf(desktop_id, leaf_id).await
    }

    pub async fn show_session(
        self,
        session_id: &str,
        beside: Option<Placement>,
    ) -> Result<(Profile, Desktop, String)> {
        self.0.show_session(session_id, beside).await
    }

    pub async fn started_conversation_directories(self, profile_id: &str) -> Vec<String> {
        self.0.started_conversation_directories(profile_id).await
    }

    pub async fn started_repository_origins(self, profile_id: &str) -> Vec<String> {
        self.0.started_repository_origins(profile_id).await
    }

    pub async fn task_costs(self, profile: &str, since: SystemTime) -> Result<Vec<TaskCost>> {
        self.0.task_costs(profile, since).await
    }

    pub async fn unread_critical_notifications(self, profile_id: &str) -> Result<(i64, String)> {
        self.0.unread_critical_notifications(profile_id).await
    }

    pub async fn unread_notification_count(self, profile_id: &str) -> Result<i64> {
        self.0.unread_notification_count(profile_id).await
    }

    pub async fn update_session_label(
        self,
        id: &str,
        label: &str,
        facts: Vec<Event>,
    ) -> Result<()> {
        self.0.update_session_label(id, label, facts).await
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "signature carries all fields of the domain operation"
    )]
    pub async fn upsert_automation_definition_with_launch(
        self,
        id: i64,
        name: &str,
        spec_json: &str,
        profile_id: &str,
        now: SystemTime,
        launch: Option<LaunchDesktopSetting>,
        restore: bool,
        changed_by: &str,
        changed_fact: &str,
    ) -> Result<AutomationDefinition> {
        self.0
            .upsert_automation_definition_with_launch(
                id,
                name,
                spec_json,
                profile_id,
                now,
                launch,
                restore,
                changed_by,
                changed_fact,
            )
            .await
    }

    pub async fn upsert_recent_location(
        self,
        profile: &str,
        host: &str,
        path: &str,
        repo_root: &str,
    ) {
        self.0
            .upsert_recent_location(profile, host, path, repo_root)
            .await
    }

    pub async fn vent(self, id: &str) -> Result<Vent> {
        self.0.vent(id).await
    }
}
