use std::collections::HashMap;
use std::time::SystemTime;

use attn_garden::layouttree::TileWindow;
use attn_garden::profiles::{Desktop, Placement, Profile};
use attn_protocol::{
    ProfileErrorCode, ProfileID, RecentLocation, Session, SessionID, SessionLedgerEntry,
    TerminalExit,
};
use attn_rt::bus::Event;

use crate::activity::SessionActivity;
use crate::attndoc::{AttnDocSidecar, AttnDocSidecarOp};
use crate::conversation::SessionConversation;
use crate::error::{Kind, Result, StoreError};
use crate::file_activity::FileActivity;
use crate::launch_desktops::{LaunchDesktopItem, LaunchDesktopSetting};
use crate::profile_settings::ProfileSettingChange;
use crate::profiles::{ArrangementCursor, DesktopMove, LeafMove, LeafMoveRequest, refused};
use crate::saved_checkouts::SavedCheckout;
use crate::session_exit_screens::SessionExitScreen;
use crate::session_ledger::{SessionLedgerPage, SessionLedgerQuery};
use crate::store::Store;

/// The store as one profile sees it. What belongs to another profile is refused, or not there.
#[derive(Clone)]
pub struct ProfileStore {
    pub(crate) store: Store,
    pub(crate) profile_id: ProfileID,
}

/// The store across every profile, returned by [`Store::across_profiles`].
#[derive(Clone, Copy)]
pub struct AllProfilesStore<'a>(pub(crate) &'a Store);

impl Store {
    pub fn for_profile(&self, profile_id: &str) -> ProfileStore {
        ProfileStore {
            store: self.clone(),
            profile_id: ProfileID::new(profile_id.trim()),
        }
    }

    /// The store of every profile, for daemon-wide tasks and the few requests that must read past
    /// the caller's own: `why` says why cross-profile access is needed.
    ///
    /// Profile-scoped methods are not public directly on [`Store`]; callers must scope through
    /// [`Store::for_profile`] or opt into cross-profile access with [`Store::across_profiles`]:
    ///
    /// ```compile_fail,E0624
    /// # async fn check(store: &attn_store::Store) {
    /// let _ = store.session("s-1").await;
    /// # }
    /// ```
    ///
    /// ```compile_fail,E0624
    /// # async fn check(store: &attn_store::Store) {
    /// let _ = store.sessions("").await;
    /// # }
    /// ```
    ///
    /// ```no_run
    /// # async fn check(store: &attn_store::Store) {
    /// let _ = store.for_profile("p-1").session("s-1").await;
    /// let _ = store.across_profiles("daemon-wide check").session("s-1").await;
    /// # }
    /// ```
    pub fn across_profiles(&self, _why: &'static str) -> AllProfilesStore<'_> {
        AllProfilesStore(self)
    }
}

pub(crate) fn another_profiles(what: &str, id: &str) -> StoreError {
    let reason = format!("{what} {id} belongs to another profile");
    refused(ProfileErrorCode::CrossProfile, reason)
}

/// What every method asks first. A later module's methods ask the same.
impl ProfileStore {
    pub(crate) fn valid(&self) -> bool {
        !self.profile_id.is_empty()
    }

    /// The profile's id, or a refusal when there is none.
    pub(crate) fn required(&self) -> Result<&str> {
        match self.valid() {
            true => Ok(self.profile_id.as_str()),
            false => Err(StoreError::of(
                Kind::ProfileRequired,
                "profile_id is required",
            )),
        }
    }

    /// Refuses a session of another profile, and one that does not exist. No id passes.
    pub(crate) async fn require_session(&self, id: &str) -> Result<()> {
        let profile = self.required()?;
        let id = id.trim();
        if id.is_empty() {
            return Ok(());
        }
        let owner = match self.store.session(id).await {
            Some(session) => session.profile_id,
            None => match self.store.session_profile_id(id).await? {
                owner if owner.is_empty() => return Ok(()),
                owner => owner,
            },
        };
        match owner.as_str() == profile {
            true => Ok(()),
            false => Err(another_profiles("session", id)),
        }
    }

    /// Refuses a desktop of another profile, and one that does not exist. No id passes.
    pub(crate) async fn require_desktop(&self, id: &str) -> Result<()> {
        let profile = self.required()?;
        let id = id.trim();
        if id.is_empty() {
            return Ok(());
        }
        match self.store.get_desktop(id).await?.profile_id.as_str() == profile {
            true => Ok(()),
            false => Err(another_profiles("desktop", id)),
        }
    }

    /// Refuses a tile of another profile. One that is on no desktop passes, and so does no id.
    pub(crate) async fn require_tile(&self, id: &str) -> Result<()> {
        let profile = self.required()?;
        let id = id.trim();
        let owner = self.store.tile_profile_id(id).await?;
        match owner.is_empty() || owner.as_str() == profile {
            true => Ok(()),
            false => Err(another_profiles("tile", id)),
        }
    }

    pub(crate) async fn require_launch_desktop(
        &self,
        current: &str,
        setting: &LaunchDesktopSetting,
    ) -> Result<()> {
        self.required()?;
        let id = setting.desktop_id.trim();
        if setting.own || !setting.desktop_name.trim().is_empty() || id == current {
            return Ok(());
        }
        self.require_desktop(id).await
    }
}

impl ProfileStore {
    pub fn profile_id(&self) -> &str {
        self.profile_id.as_str()
    }

    pub async fn owns_session(&self, id: &str) -> bool {
        let id = id.trim();
        if !self.valid() || id.is_empty() {
            return false;
        }
        if let Some(session) = self.store.session(id).await {
            return session.profile_id == self.profile_id;
        }
        let owner = self.store.session_profile_id(id).await;
        owner.is_ok_and(|owner| owner == self.profile_id)
    }

    pub async fn sessions(&self, state: &str) -> Vec<Session> {
        self.store
            .sessions_of_profile(self.profile_id.as_str(), state)
            .await
    }

    pub async fn session(&self, id: &str) -> Option<Session> {
        if !self.valid() {
            return None;
        }
        let session = self.store.session(id).await;
        session.filter(|session| session.profile_id == self.profile_id)
    }

    pub async fn session_ledger(&self, query: SessionLedgerQuery) -> Result<SessionLedgerPage> {
        let profile_id = ProfileID::new(self.required()?);
        let query = SessionLedgerQuery {
            profile_id,
            ..query
        };
        self.store.session_ledger(query).await
    }

    pub async fn session_ledger_entry(&self, id: &str) -> Option<SessionLedgerEntry> {
        let entry = match self.valid() {
            true => self.store.session_ledger_entry(id).await,
            false => None,
        };
        entry.filter(|entry| entry.profile_id == self.profile_id)
    }

    pub async fn closed_sessions_named(
        &self,
        reference: &str,
        limit: usize,
    ) -> Result<Vec<SessionLedgerEntry>> {
        let profile = self.required()?;
        self.store
            .closed_sessions_named(reference, profile, limit)
            .await
    }

    pub async fn update_session_label(
        &self,
        id: &str,
        label: &str,
        facts: Vec<Event>,
    ) -> Result<()> {
        self.require_session(id).await?;
        self.store.update_session_label(id, label, facts).await
    }

    pub async fn set_session_priority(&self, id: &str, priority: bool) -> bool {
        self.owns_session(id).await && self.store.set_session_priority(id, priority).await
    }

    pub async fn set_session_context_window_cap(
        &self,
        id: &str,
        cap: i64,
        facts: Vec<Event>,
    ) -> bool {
        self.owns_session(id).await
            && self
                .store
                .set_session_context_window_cap(id, cap, facts)
                .await
    }

    pub async fn set_session_memory_limit(&self, id: &str, limit: &str) -> bool {
        self.owns_session(id).await && self.store.set_session_memory_limit(id, limit).await
    }

    pub async fn set_session_routing(
        &self,
        id: &str,
        routing: &str,
        facts: Vec<Event>,
    ) -> Result<()> {
        self.require_session(id).await?;
        self.store.set_session_routing(id, routing, facts).await
    }

    /// Of the open sessions.
    pub async fn session_focus_times(&self) -> Result<HashMap<SessionID, String>> {
        let profile = self.required()?;
        let mut all = self.store.session_focus_times().await?;
        let sessions = self.store.sessions_of_profile(profile, "").await;
        let owned = sessions.into_iter();
        Ok(owned
            .filter_map(|session| all.remove_entry(&session.id))
            .collect())
    }

    pub async fn record_session_focus(&self, id: &str, at: SystemTime) -> Result<()> {
        self.require_session(id).await?;
        self.store.record_session_focus(id, at).await
    }

    pub async fn session_placement(&self, id: &str) -> Result<Option<Placement>> {
        self.require_session(id).await?;
        self.store.session_placement(id).await
    }

    pub async fn session_exit_screen(&self, id: &str) -> Option<SessionExitScreen> {
        match self.owns_session(id).await {
            true => self.store.session_exit_screen(id).await,
            false => None,
        }
    }

    pub async fn session_exit(&self, id: &str) -> Option<TerminalExit> {
        match self.owns_session(id).await {
            true => self.store.session_exit(id).await,
            false => None,
        }
    }

    pub async fn session_activity(&self, id: &str) -> SessionActivity {
        match self.owns_session(id).await {
            true => self.store.session_activity(id).await,
            false => SessionActivity::default(),
        }
    }

    pub async fn session_conversation(&self, id: &str) -> SessionConversation {
        match self.owns_session(id).await {
            true => self.store.session_conversation(id).await,
            false => SessionConversation::default(),
        }
    }

    pub async fn started_conversation_directories(&self) -> Vec<String> {
        match self.valid() {
            true => {
                let profile = &self.profile_id;
                self.store
                    .started_conversation_directories(profile.as_str())
                    .await
            }
            false => Vec::new(),
        }
    }

    pub async fn started_repository_origins(&self) -> Vec<String> {
        match self.valid() {
            true => {
                let profile = &self.profile_id;
                self.store
                    .started_repository_origins(profile.as_str())
                    .await
            }
            false => Vec::new(),
        }
    }

    pub async fn open_session_holding(&self, native_id: &str) -> SessionID {
        if !self.valid() {
            return SessionID::default();
        }
        self.store
            .open_session_holding(self.profile_id.as_str(), native_id)
            .await
    }

    pub async fn open_session_holding_on_host(&self, host: &str, native_id: &str) -> SessionID {
        if !self.valid() {
            return SessionID::default();
        }
        self.store
            .open_session_holding_on_host(self.profile_id.as_str(), host, native_id)
            .await
    }

    pub async fn open_session_holding_outside(&self, native_id: &str) -> SessionID {
        if !self.valid() {
            return SessionID::default();
        }
        self.store
            .open_session_holding_outside(self.profile_id.as_str(), native_id)
            .await
    }

    pub async fn recent_files(&self) -> Vec<attn_protocol::FileActivity> {
        match self.valid() {
            true => self.store.recent_files(self.profile_id.as_str()).await,
            false => Vec::new(),
        }
    }

    pub async fn record_file_activity(&self, activity: FileActivity) {
        if self.valid() {
            let activity = self.own(activity);
            self.store.record_file_activity(activity).await;
        }
    }

    pub async fn catch_up_file_activity(&self, activity: FileActivity) {
        if self.valid() {
            let activity = self.own(activity);
            self.store.catch_up_file_activity(activity).await;
        }
    }

    fn own(&self, activity: FileActivity) -> FileActivity {
        FileActivity {
            profile_id: self.profile_id.to_string(),
            ..activity
        }
    }

    pub async fn delete_file_activity(&self, host: &str, paths: Vec<String>) {
        if self.valid() {
            let profile = &self.profile_id;
            self.store
                .delete_file_activity(profile.as_str(), host, paths)
                .await;
        }
    }

    pub async fn upsert_recent_location(&self, host: &str, path: &str, repo_root: &str) {
        if self.valid() {
            self.store
                .upsert_recent_location(self.profile_id.as_str(), host, path, repo_root)
                .await;
        }
    }

    pub async fn recent_locations(&self, limit: usize, home_only: bool) -> Vec<RecentLocation> {
        if !self.valid() {
            return Vec::new();
        }
        self.store
            .recent_locations(self.profile_id.as_str(), limit, home_only)
            .await
    }
}

/// The profile's desktops and what they show.
impl ProfileStore {
    pub async fn arrangement(&self) -> Result<(Profile, Vec<Desktop>)> {
        self.store.profile_arrangement(self.required()?).await
    }

    pub async fn arrangement_seq(&self) -> Result<(Profile, Vec<Desktop>, ArrangementCursor)> {
        self.store.profile_arrangement_seq(self.required()?).await
    }

    pub async fn home_desktop(&self) -> Result<Desktop> {
        self.store.home_desktop(self.required()?).await
    }

    pub async fn reset_home_desktop(&self) -> Result<Vec<Desktop>> {
        self.store.reset_home_desktop(self.required()?).await
    }

    pub async fn create_desktop(
        &self,
        name: &str,
        shortcut_slot: i64,
        take_free_slot: bool,
    ) -> Result<(Profile, Desktop)> {
        self.store
            .create_desktop(self.required()?, name, shortcut_slot, take_free_slot)
            .await
    }

    pub async fn get_desktop(&self, id: &str) -> Result<Desktop> {
        let profile = self.required()?;
        let desktop = self.store.get_desktop(id).await?;
        match desktop.profile_id.as_str() == profile {
            true => Ok(desktop),
            false => Err(another_profiles("desktop", id)),
        }
    }

    pub async fn rename_desktop(&self, id: &str, name: &str) -> Result<Desktop> {
        self.require_desktop(id).await?;
        self.store.rename_desktop(id, name).await
    }

    pub async fn reorder_desktop(
        &self,
        id: &str,
        previous_id: &str,
        next_id: &str,
    ) -> Result<Desktop> {
        for id in [id, previous_id, next_id] {
            self.require_desktop(id).await?;
        }
        self.store.reorder_desktop(id, previous_id, next_id).await
    }

    pub async fn set_desktop_order(&self, ids: Vec<String>) -> Result<Vec<Desktop>> {
        let profile = self.required()?;
        for id in &ids {
            self.require_desktop(id).await?;
        }
        self.store.set_desktop_order(profile, ids).await
    }

    pub async fn close_desktop(&self, id: &str, expected_revision: i64) -> Result<Profile> {
        self.require_desktop(id).await?;
        self.store.close_desktop(id, expected_revision).await
    }

    pub async fn set_current_desktop(&self, desktop_id: &str) -> Result<Profile> {
        self.require_desktop(desktop_id).await?;
        self.store
            .set_current_desktop(self.profile_id.as_str(), desktop_id)
            .await
    }

    pub async fn set_active_tile(
        &self,
        desktop_id: &str,
        tile_id: &str,
    ) -> Result<(Profile, Desktop)> {
        self.require_desktop(desktop_id).await?;
        self.store.set_active_pane(desktop_id, tile_id).await
    }

    pub async fn show_tile(
        &self,
        desktop_id: &str,
        tile_id: &str,
    ) -> Result<(Profile, Desktop, String)> {
        self.require_desktop(desktop_id).await?;
        self.require_tile(tile_id).await?;
        self.store.show_leaf(desktop_id, tile_id).await
    }

    pub async fn show_session(
        &self,
        session_id: &str,
        beside: Option<Placement>,
    ) -> Result<(Profile, Desktop, String)> {
        self.require_session(session_id).await?;
        self.store.show_session(session_id, beside).await
    }

    pub async fn edit_desktop_arrangement<E: Into<StoreError>>(
        &self,
        id: &str,
        edit: impl FnOnce(Desktop) -> std::result::Result<Desktop, E> + Send + 'static,
    ) -> Result<Desktop> {
        self.require_desktop(id).await?;
        self.store.edit_desktop_arrangement(id, edit).await
    }

    pub async fn remove_tile(&self, desktop_id: &str, tile_id: &str) -> Result<Desktop> {
        self.require_desktop(desktop_id).await?;
        self.store.remove_leaf(desktop_id, tile_id).await
    }

    pub async fn set_desktop_wanted_width(
        &self,
        desktop_id: &str,
        tile_id: &str,
        cols: i64,
        area_cols: i64,
    ) -> Result<Desktop> {
        self.require_desktop(desktop_id).await?;
        self.store
            .set_desktop_wanted_width(desktop_id, tile_id, cols, area_cols)
            .await
    }

    pub async fn set_desktop_accordion(
        &self,
        desktop_id: &str,
        tile_id: &str,
        on: bool,
    ) -> Result<Desktop> {
        self.require_desktop(desktop_id).await?;
        self.store
            .set_desktop_accordion(desktop_id, tile_id, on)
            .await
    }

    pub async fn set_desktop_narrowest_cols(&self, id: &str, cols: i64) -> Result<Desktop> {
        self.require_desktop(id).await?;
        self.store.set_desktop_narrowest_cols(id, cols).await
    }

    pub async fn pop_out_tile(
        &self,
        desktop_id: &str,
        tile_id: &str,
        frame: TileWindow,
    ) -> Result<Desktop> {
        self.require_desktop(desktop_id).await?;
        self.store.pop_out_leaf(desktop_id, tile_id, frame).await
    }

    pub async fn bring_back_tile(&self, desktop_id: &str, tile_id: &str) -> Result<Desktop> {
        self.require_desktop(desktop_id).await?;
        self.store.bring_back_leaf(desktop_id, tile_id).await
    }

    pub async fn set_desktop_split_ratio(
        &self,
        desktop_id: &str,
        split_id: &str,
        ratio: f64,
    ) -> Result<Desktop> {
        self.require_desktop(desktop_id).await?;
        self.store
            .set_desktop_split_ratio(desktop_id, split_id, ratio)
            .await
    }

    pub async fn move_tile_in_stack(
        &self,
        desktop_id: &str,
        tile_id: &str,
        down: bool,
    ) -> Result<Desktop> {
        self.require_desktop(desktop_id).await?;
        self.store
            .move_leaf_in_stack(desktop_id, tile_id, down)
            .await
    }

    pub async fn move_tile_group(
        &self,
        request: LeafMoveRequest,
        dispatchers: HashMap<String, String>,
    ) -> Result<LeafMove> {
        self.require_desktop(&request.source_desktop_id).await?;
        self.require_desktop(&request.target_desktop_id).await?;
        self.store.move_leaf_group(request, dispatchers).await
    }

    /// Takes the tile beside the active one of the target, and makes a numbered target that is not there.
    pub async fn move_tile_to_desktop(
        &self,
        source_desktop_id: &str,
        tile_id: &str,
        target_desktop_id: &str,
    ) -> Result<DesktopMove> {
        self.require_desktop(source_desktop_id).await?;
        self.store
            .move_tile_to_desktop(source_desktop_id, tile_id, target_desktop_id)
            .await
    }

    pub async fn launch_desktop_items(&self) -> Result<Vec<LaunchDesktopItem>> {
        self.store.launch_desktop_items(self.required()?).await
    }

    pub async fn launch_desktop_item(&self, kind: &str, id: &str) -> Result<LaunchDesktopItem> {
        let profile = self.required()?;
        let item = self.store.launch_desktop_item(kind, id).await?;
        match item.profile_id == profile {
            true => Ok(item),
            false => Err(another_profiles(kind, id)),
        }
    }

    pub async fn launch_desktop_choices(
        &self,
        kind: &str,
        id: &str,
    ) -> Result<(LaunchDesktopItem, Vec<Desktop>)> {
        let profile = self.required()?;
        let (item, desktops) = self.store.launch_desktop_choices(kind, id).await?;
        match item.profile_id == profile {
            true => Ok((item, desktops)),
            false => Err(another_profiles(kind, id)),
        }
    }

    pub async fn set_launch_desktop(
        &self,
        kind: &str,
        id: &str,
        setting: LaunchDesktopSetting,
        facts: Vec<Event>,
    ) -> Result<()> {
        let item = self.launch_desktop_item(kind, id).await?;
        self.require_launch_desktop(&item.desktop_id, &setting)
            .await?;
        self.store
            .set_launch_desktop(kind, id, setting, facts)
            .await
    }
}

/// The profile's settings, its attn documents' sidecars, and the saved checkouts that it may see.
impl ProfileStore {
    /// Empty when it is not set.
    pub async fn setting(&self, key: &str) -> String {
        match self.valid() {
            true => {
                self.store
                    .profile_setting(self.profile_id.as_str(), key)
                    .await
            }
            false => String::new(),
        }
    }

    pub async fn set_setting(&self, key: &str, value: &str, facts: Vec<Event>) -> Result<()> {
        self.store
            .set_profile_setting(self.required()?, key, value, facts)
            .await
    }

    pub async fn set_settings(
        &self,
        changes: Vec<ProfileSettingChange>,
        facts: Vec<Event>,
    ) -> Result<()> {
        self.store
            .set_profile_settings(self.required()?, changes, facts)
            .await
    }

    pub async fn attndoc_sidecar(&self, doc: &str) -> Result<Option<AttnDocSidecar>> {
        self.store.attndoc_sidecar(self.required()?, doc).await
    }

    pub async fn save_attndoc_sidecar(&self, doc: &str, rev: i64, state: &str) -> Result<()> {
        self.store
            .save_attndoc_sidecar(self.required()?, doc, rev, state)
            .await
    }

    pub async fn append_attndoc_sidecar_op(
        &self,
        doc: &str,
        op: AttnDocSidecarOp,
        state: &str,
    ) -> Result<()> {
        self.store
            .append_attndoc_sidecar_op(self.required()?, doc, op, state)
            .await
    }

    pub async fn attndoc_sidecar_ops_since(
        &self,
        doc: &str,
        rev: i64,
    ) -> Result<Vec<AttnDocSidecarOp>> {
        self.store
            .attndoc_sidecar_ops_since(self.required()?, doc, rev)
            .await
    }

    pub async fn find_attndoc_sidecar_op(
        &self,
        doc: &str,
        op_id: &str,
    ) -> Result<Option<AttnDocSidecarOp>> {
        self.store
            .find_attndoc_sidecar_op(self.required()?, doc, op_id)
            .await
    }

    pub async fn delete_attndoc_sidecar(&self, doc: &str) -> Result<()> {
        self.store
            .delete_attndoc_sidecar(self.required()?, doc)
            .await
    }

    /// The profile's, and those of no profile.
    pub async fn saved_checkouts(&self, main_repo: &str) -> Result<Vec<SavedCheckout>> {
        let profile = self.required()?;
        let mut saved = self.store.saved_checkouts(main_repo).await?;
        saved.retain(|checkout| checkout.owner.is_empty() || checkout.owner == profile);
        Ok(saved)
    }

    pub async fn saved_checkouts_for(
        &self,
        main_repo: &str,
        path: &str,
        branch: &str,
    ) -> Result<Vec<SavedCheckout>> {
        let profile = self.required()?;
        let found = self.store.saved_checkouts_for(main_repo, path, branch);
        let mut saved = found.await?;
        saved.retain(|checkout| checkout.owner.is_empty() || checkout.owner == profile);
        Ok(saved)
    }
}
