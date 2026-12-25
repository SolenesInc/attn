use std::collections::HashMap;

use attn_adapters::builtinfacts;
use attn_foundation::command::HandlerError;
use attn_foundation::protocol::RefusedError;
use attn_foundation::who::{MemberKey, Party};
use attn_garden::crew::{
    self, CHIEF_ALIAS, COLLECTION_MEMBERS, HARNESS_DEFAULT_MODEL, HOMES_DIR_NAME, Member, NAMESPACE,
};
use attn_harness::harness::Kind;
use attn_protocol::go_values::{CREW_KEY_REF_PREFIX, DOC_MAX_LIMIT, REFUSAL_NOT_FOUND};
use attn_protocol::{CrewMember, SessionID, session_id};
use attn_rt::bus::Event;
use attn_rt::docstore::{CREATED_AT, Change, DocError, EXPECT_ABSENT, Query, Sort, Write};
use attn_rt::files;
use attn_rt::golang::text::equal_fold;
use attn_rt::golang::{filepath, quote};
use attn_store::{CrewIdentity, LaunchDesktopSetting, StoreError};
use serde_json::{Map, Value, json};

use super::crew_paths::require_crew_files;
use super::launch_desktops::wire_launch_setting;
use crate::daemon::facts::*;
use crate::daemon::{Daemon, Features, Step};

const CREW_UPDATED_EVENT: &str = "crew_updated";
const UPDATE_ATTEMPTS: usize = 3;

pub type RosterError = HandlerError;

pub fn register(f: &mut Features) {
    f.step(Step::EnsureCrewCollections, |d, _| async move {
        d.ensure_crew_collections().await;
        Ok(())
    });
    f.step(Step::ImportCrewHomes, |d, _| async move {
        d.import_crew_homes().await;
        Ok(())
    });
    f.first_screen(|d, profile| async move {
        let crew = d.crew_for_profile(&profile).await;
        let shown = (!crew.is_empty()).then(|| ("crew".into(), json!(crew)));
        Ok(shown.into_iter().collect())
    });
    f.snapshot(CREW_UPDATED_EVENT, |d, profile| async move {
        let members = json!(d.crew_for_profile(&profile).await);
        Ok(Map::<String, Value>::from_iter([(
            "members".into(),
            members,
        )]))
    });
    f.projections.on(["crew.*"], |d, _| async move {
        d.project_snapshot(CREW_UPDATED_EVENT).await
    });
    f.projections
        .on([SESSION_REGISTERED], |d, event| async move {
            if d.crew_member_bound_to_session(&event.subject)
                .await
                .is_some()
            {
                d.project_snapshot(CREW_UPDATED_EVENT).await;
            }
        });
    f.projections.on([SETTING_CHANGED], |d, event| async move {
        if crate::daemon::setting_shapes_crew_launch(&event.subject) {
            d.project_snapshot(CREW_UPDATED_EVENT).await;
        }
    });
}

/// The members of every profile, and the revision of each one's record by its id.
#[derive(Default)]
pub struct Roster {
    pub members: Vec<Member>,
    pub revisions: HashMap<String, i64>,
}

impl Roster {
    pub(super) fn revision(&self, member: &Member) -> i64 {
        self.revisions.get(&member.id).copied().unwrap_or_default()
    }
}

/// Whether the roster could not be read because nothing declared it, as before the home was ever here.
pub fn undeclared(err: &RosterError) -> bool {
    let cause = err.downcast_ref::<DocError>();
    matches!(cause, Some(DocError::Undeclared { .. }))
}

fn no_member_with_key(key: &str) -> RosterError {
    let key = quote(key);
    RefusedError::new(
        REFUSAL_NOT_FOUND,
        format!("no crew member has the key {key}; {{attn crew list}} names the roster"),
    )
    .into()
}

/// Who asks about the crew: a session, or the profile that a client or a caller names.
#[derive(Clone, Default)]
pub struct CrewAsker {
    pub session: String,
    pub profile: String,
}

impl Daemon {
    pub(super) fn data_root_text(&self) -> String {
        self.data_root.to_string_lossy().into_owned()
    }

    async fn ensure_crew_collections(&self) {
        let schema = crew::members_schema();
        match self.documents.define(schema).await {
            Ok(true) => self.announce_committed().await,
            Ok(false) => {}
            Err(err) => self.logf(&format!(
                "crew: declaring {NAMESPACE}/{COLLECTION_MEMBERS}: {err}"
            )),
        }
    }

    async fn import_crew_homes(&self) {
        self.register_crew_homes().await;
        self.assign_crew_profiles().await;
        if let Err(err) = self.store.finish_pending_profile_migration().await {
            self.logf(&format!("finishing the profile migration: {err}"));
        }
    }

    async fn register_crew_homes(&self) {
        let data_root = self.data_root_text();
        let (scanned, warnings) = files::run(move |fs| {
            let mut warnings = Vec::new();
            let homes = filepath::join(&[&data_root, HOMES_DIR_NAME]);
            let members = crew::scan_homes(fs, &homes, |warning| warnings.push(warning));
            let checked = members.map(|members| {
                let check = |member: Member| {
                    let checked = require_crew_files(fs, &data_root, &member);
                    (member, checked)
                };
                members.into_iter().map(check).collect::<Vec<_>>()
            });
            (checked, warnings)
        })
        .await;
        for warning in warnings {
            self.logf(&warning);
        }
        let scanned = match scanned {
            Ok(scanned) => scanned,
            Err(err) => return self.logf(&format!("crew: {err}")),
        };
        if let Err(err) = self
            .documents
            .collection(NAMESPACE, COLLECTION_MEMBERS)
            .await
        {
            return self.logf(&format!("crew: importing homes: {err}"));
        }
        for (member, checked) in scanned {
            let id = &member.id;
            if let Err(err) = checked {
                self.logf(&format!("crew: import refused member {id}: {err}"));
                continue;
            }
            let registered = vec![Event::new(CREW_REGISTERED, id)];
            match self
                .write_crew_member(&member, EXPECT_ABSENT, registered)
                .await
            {
                Ok(_) => self.logf(&format!(
                    "crew: imported member {id} from {}",
                    member.home_dir(&self.data_root_text())
                )),
                Err(err) if err.is(attn_store::Kind::Conflict) => {}
                Err(err) => self.logf(&format!("crew: importing {id}: {err}")),
            }
        }
    }

    async fn assign_crew_profiles(&self) {
        let members = match self.read_crew_members().await {
            Ok(roster) => roster.members,
            Err(err) if undeclared(&err) => return,
            Err(err) => {
                return self.logf(&format!(
                    "crew: reading members to give them a profile: {err}"
                ));
            }
        };
        if members.is_empty() {
            return;
        }
        let profile = match self.store.most_recently_used_profile().await {
            Ok(profile) => profile,
            Err(err) => {
                return self.logf(&format!(
                    "crew: members need a profile and none can be given: {err}"
                ));
            }
        };
        for Member { id, .. } in members.iter().filter(|member| member.profile_id.is_empty()) {
            match self.store.ensure_crew_member(id, &profile.id).await {
                Ok(CrewIdentity {
                    name, profile_id, ..
                }) => {
                    self.logf(&format!(
                        "crew: member {id} is {name} in profile {profile_id}"
                    ));
                }
                Err(err) => self.logf(&format!(
                    "crew: giving member {id} a profile and a name: {err}"
                )),
            }
        }
    }

    pub async fn crew_profile_id(&self, key: &MemberKey) -> String {
        let profile = self.store.crew_profile(key.as_str()).await;
        profile.unwrap_or_else(|err| {
            self.logf(&format!("crew: reading the profile of {key}: {err}"));
            String::new()
        })
    }

    pub(super) async fn write_crew_member(
        &self,
        member: &Member,
        expected: i64,
        extra: Vec<Event>,
    ) -> Result<i64, StoreError> {
        let revision = self
            .commit_crew_member(member, expected, None, extra)
            .await?;
        self.announce_committed().await;
        Ok(revision)
    }

    /// Writes the member's record without telling of it: the caller announces, after what has to come first.
    pub(super) async fn commit_crew_member(
        &self,
        member: &Member,
        expected: i64,
        setting: Option<LaunchDesktopSetting>,
        extra: Vec<Event>,
    ) -> Result<i64, StoreError> {
        let write = Write {
            namespace: NAMESPACE.into(),
            collection: COLLECTION_MEMBERS.into(),
            id: member.id.clone(),
            change: Change::Put(member.encode()?),
            expected: Some(expected),
        };
        let mut facts = vec![Event::new(CREW_UPDATED, &member.id)];
        facts.extend(extra);
        let now = self.clock.wall();
        let commit = async {
            match setting {
                Some(setting) => {
                    let written = self.store.commit_crew_settings(write, now, setting, facts);
                    Ok(written.await?.rev)
                }
                None => {
                    let written = self
                        .documents
                        .commit_one_with(write, facts, now, |_| Ok(false));
                    Ok(written.await?.0.rev)
                }
            }
        };
        self.changing_garden_roles(commit).await
    }

    /// The member with this key, and the revision of its record.
    pub async fn crew_member_record(&self, key: &str) -> Result<(Member, i64), RosterError> {
        let roster = self.read_crew_members().await?;
        let member = crew::keyed(key, &roster.members).ok_or_else(|| no_member_with_key(key))?;
        Ok((member.clone(), roster.revision(member)))
    }

    pub async fn crew_member(&self, key: &str) -> Result<Member, RosterError> {
        Ok(self.crew_member_record(key).await?.0)
    }

    pub async fn crew_member_in(
        &self,
        profile: &str,
        named: &str,
    ) -> Result<Option<Member>, RosterError> {
        let mut members = self.read_crew_members().await?.members;
        members.retain(|member| member.profile_id == profile);
        let chief = members.iter().find(|member| member.chief);
        let chief = chief.filter(|_| equal_fold(named.trim(), CHIEF_ALIAS));
        Ok(chief.or_else(|| crew::resolve(named, &members)).cloned())
    }

    async fn crew_member_named(&self, profile: &str, named: &str) -> Result<Member, RosterError> {
        if let Some(member) = self.crew_member_in(profile, named).await? {
            return Ok(member);
        }
        let profile = self.store.get_profile(profile).await?;
        let refusal = format!(
            "no crew member named {} in profile {}; {{attn crew list}} names the roster",
            quote(named.trim()),
            quote(&profile.name)
        );
        Err(RefusedError::new(REFUSAL_NOT_FOUND, refusal).into())
    }

    pub(super) async fn crew_asker_profile(
        &self,
        asker: &CrewAsker,
    ) -> Result<String, RosterError> {
        let profile = self.resolve_garden_profile(&asker.session, &asker.profile, "");
        Ok(profile.await?.id)
    }

    pub(super) async fn crew_asked_member(
        &self,
        asker: &CrewAsker,
        named: &str,
    ) -> Result<Member, RosterError> {
        let profile = self.crew_asker_profile(asker).await?;
        self.crew_member_named(&profile, named).await
    }

    pub async fn read_crew_members(&self) -> Result<Roster, RosterError> {
        let mut identities = self.store.crew_identities().await?;
        let query = Query {
            namespace: NAMESPACE.into(),
            collection: COLLECTION_MEMBERS.into(),
            sort: Some(Sort {
                field: CREATED_AT.into(),
                desc: false,
            }),
            limit: DOC_MAX_LIMIT,
            ..Query::default()
        };
        let mut roster = Roster::default();
        for document in self.documents.query(query).await?.documents {
            let id = document.id;
            let mut member = match Member::decode(document.body.as_bytes()) {
                Ok(member) => member,
                Err(err) => {
                    self.logf(&format!(
                        "crew: member {id} has an unreadable record: {err}"
                    ));
                    continue;
                }
            };
            let valid = crew::validate_id(&member.id);
            if valid.is_err() || member.id != id {
                let why = valid
                    .err()
                    .unwrap_or_else(|| "it is another member's".into());
                self.logf(&format!(
                    "crew: member {id} has an invalid identity {}: {why}",
                    quote(&member.id)
                ));
                continue;
            }
            match MemberKey::parse(&member.id) {
                Ok(key) => member.key = Some(key),
                Err(err) => {
                    self.logf(&format!("crew: member {id} has an invalid key: {err}"));
                    continue;
                }
            }
            let identity = identities.remove(&id).unwrap_or_default();
            member.name = match identity.name.is_empty() {
                true => crew::name_from_key(&id),
                false => identity.name,
            };
            member.profile_id = identity.profile_id;
            (member.retired, member.chief) = (identity.retired, identity.chief);
            roster.members.push(member);
            roster.revisions.insert(id, document.rev);
        }
        Ok(roster)
    }

    /// Changes the member's record and tells of it. `change` runs again when another write came first, and says whether there
    /// is anything to write.
    #[expect(dead_code, reason = "no command that changes a member is converted")]
    pub(super) async fn update_crew_member(
        &self,
        key: &str,
        change: impl FnMut(&mut Member) -> bool,
    ) -> Result<Member, RosterError> {
        let (member, written) = self.commit_crew_update(key, change, Vec::new()).await?;
        if written {
            self.announce_committed().await;
        }
        Ok(member)
    }

    async fn commit_crew_update(
        &self,
        key: &str,
        mut change: impl FnMut(&mut Member) -> bool,
        extra: Vec<Event>,
    ) -> Result<(Member, bool), RosterError> {
        for _ in 0..UPDATE_ATTEMPTS {
            let roster = self.read_crew_members().await?;
            let member = crew::keyed(key, &roster.members);
            let mut member = member
                .ok_or_else(|| format!("no crew member has the key {}", quote(key)))?
                .clone();
            if !change(&mut member) {
                return Ok((member, false));
            }
            let revision = roster.revision(&member);
            match self
                .commit_crew_member(&member, revision, None, extra.clone())
                .await
            {
                Ok(_) => return Ok((member, true)),
                Err(err) if err.is(attn_store::Kind::Conflict) => {}
                Err(err) => return Err(err.into()),
            }
        }
        Err(format!(
            "the registry record for {} was rewritten under all {UPDATE_ATTEMPTS} attempts to update it; try again",
            quote(key)
        )
        .into())
    }

    pub async fn crew_binding_live(&self, member: &Member) -> bool {
        !member.binding_session.is_empty() && self.session_exists(&member.binding_session).await
    }

    /// Whether the session is open, or a delegation holds its id for one that it starts.
    pub async fn session_exists(&self, session: &SessionID) -> bool {
        self.store.session(session).await.is_some()
            || self.store.delegation_session_reserved(session).await
    }

    /// The open session of a party: a session itself, or the one that a member is in.
    pub async fn live_session_of(&self, party: &Party) -> Option<SessionID> {
        if let Some(key) = party.as_member() {
            let member = self.crew_member(key.as_str()).await.ok()?;
            let live = self.crew_binding_live(&member).await;
            return live.then_some(member.binding_session);
        }
        let session = party.as_session()?;
        Some(self.store.session(session).await?.id)
    }

    /// Puts the member in the session, and out of any that has ended. Refused while it is in another that is open.
    #[expect(dead_code, reason = "no member starts yet")]
    pub(super) async fn claim_crew_binding(
        &self,
        key: &str,
        session: &SessionID,
    ) -> Result<String, RosterError> {
        for _ in 0..UPDATE_ATTEMPTS {
            let roster = self.read_crew_members().await?;
            let mut member = crew::keyed(key, &roster.members)
                .ok_or_else(|| no_member_with_key(key))?
                .clone();
            if member.binding_session == *session {
                return Ok(member.id);
            }
            if self.crew_binding_live(&member).await {
                return Err(format!(
                    "{} is already in session {}; two agents with the same identity never run at once — wait for that session to end, or start another member",
                    member.name,
                    session_id::short(&member.binding_session)
                )
                .into());
            }
            self.release_crew_bindings_except(&roster, &member.id, session)
                .await;
            member.binding_session = session.clone();
            let bound = vec![Event::new(CREW_BOUND, &member.id)];
            match self
                .commit_crew_member(&member, roster.revision(&member), None, bound)
                .await
            {
                Ok(_) => {
                    self.invalidate_garden_seed_parties("crew bind").await;
                    self.announce_committed().await;
                    self.logf(&format!("crew: session {session} bound as {}", member.name));
                    return Ok(member.id);
                }
                Err(err) if err.is(attn_store::Kind::Conflict) => {}
                Err(err) => return Err(err.into()),
            }
        }
        Err(format!(
            "the registry record for {} was rewritten under all {UPDATE_ATTEMPTS} attempts to bind it; try again",
            quote(key)
        )
        .into())
    }

    #[expect(dead_code, reason = "the close of an agent is not converted")]
    pub async fn release_crew_binding_if_session(&self, session: &str) {
        if session.trim().is_empty() {
            return;
        }
        match self.read_crew_members().await {
            Ok(roster) => {
                self.release_crew_bindings_except(&roster, "", session)
                    .await
            }
            Err(err) if undeclared(&err) => {}
            Err(err) => self.logf(&format!("crew: reading roster to release {session}: {err}")),
        }
    }

    /// Whether the member was in the session, which it then no longer is.
    pub(super) async fn release_crew_binding(
        &self,
        key: &str,
        session: &str,
    ) -> Result<bool, RosterError> {
        let release = |member: &mut Member| {
            let bound = member.binding_session == session;
            if bound {
                member.binding_session.clear();
            }
            bound
        };
        let released = vec![Event::new(CREW_RELEASED, key)];
        let (_, released) = self.commit_crew_update(key, release, released).await?;
        if released {
            self.invalidate_garden_seed_parties("crew release").await;
            self.announce_committed().await;
            self.logf(&format!("crew: session {session} released {key}'s binding"));
        }
        Ok(released)
    }

    /// For a session whose program ended by itself: the member's next start names it.
    #[expect(dead_code, reason = "no agent runs, so none ends by itself")]
    pub async fn release_exited_crew_binding(&self, session: &str) {
        if self.life.done().is_cancelled() {
            return;
        }
        let Some(member) = self.crew_member_for_session(session).await else {
            return;
        };
        match self.release_crew_binding(&member.id, session).await {
            Ok(true) => self.note_crew_exited_session(&member.id, session),
            Ok(false) => {}
            Err(err) => self.logf(&format!(
                "crew: releasing exited session {session} from {}: {err}",
                member.name
            )),
        }
    }

    pub(super) fn note_crew_exited_session(&self, key: &str, session: &str) {
        self.crew.exited.lock().insert(key.into(), session.into());
    }

    #[expect(dead_code, reason = "no member starts yet")]
    pub(super) fn take_crew_exited_session(&self, key: &str) -> Option<SessionID> {
        self.crew.exited.lock().remove(key)
    }

    async fn release_crew_bindings_except(&self, roster: &Roster, keep: &str, session: &str) {
        let bound = roster.members.iter();
        let bound = bound.filter(|member| member.binding_session == session && member.id != keep);
        for member in bound {
            let revision = roster.revision(member);
            let released = vec![Event::new(CREW_RELEASED, &member.id)];
            let member = Member {
                binding_session: SessionID::new(),
                ..member.clone()
            };
            let name = &member.name;
            if let Err(err) = self
                .commit_crew_member(&member, revision, None, released)
                .await
            {
                self.logf(&format!(
                    "crew: releasing {name}'s binding for session {session}: {err}"
                ));
                continue;
            }
            self.invalidate_garden_seed_parties("crew release").await;
            self.announce_committed().await;
            self.logf(&format!(
                "crew: session {session} released {name}'s binding"
            ));
        }
    }

    /// The roster, or nothing when it cannot be read, which the log then says.
    async fn crew_members_or_log(&self, reading: &str) -> Roster {
        self.read_crew_members().await.unwrap_or_else(|err| {
            if !undeclared(&err) {
                self.logf(&format!("crew: reading roster {reading}: {err}"));
            }
            Roster::default()
        })
    }

    /// The members that are in an open session, by the session.
    #[expect(dead_code, reason = "the agents of a session are not converted")]
    pub async fn crew_members_by_session(&self) -> HashMap<SessionID, Member> {
        let mut by_session = HashMap::new();
        for member in self.crew_members_or_log("for broadcast").await.members {
            if self.crew_binding_live(&member).await {
                by_session.insert(member.binding_session.clone(), member);
            }
        }
        by_session
    }

    pub async fn crew_member_bound_to_session(&self, session: &str) -> Option<Member> {
        if session.trim().is_empty() {
            return None;
        }
        let roster = self
            .crew_members_or_log(&format!("for session {session}"))
            .await;
        for member in roster.members {
            if member.binding_session == session && self.crew_binding_live(&member).await {
                return Some(member);
            }
        }
        None
    }

    #[expect(
        dead_code,
        reason = "the calls of the crew into other features are not converted"
    )]
    pub async fn crew_session_bound_to(&self, key: &str) -> Result<Option<SessionID>, RosterError> {
        if key.trim().is_empty() {
            return Ok(None);
        }
        let members = self.read_crew_members().await?.members;
        let Some(member) = crew::keyed(key, &members) else {
            return Ok(None);
        };
        let live = self.crew_binding_live(member).await;
        Ok(live.then(|| member.binding_session.clone()))
    }

    /// The member whose record names the session, whether or not the session is still open.
    #[expect(dead_code, reason = "no member runs yet")]
    pub(super) async fn crew_member_for_session(&self, session: &str) -> Option<Member> {
        if session.is_empty() {
            return None;
        }
        let roster = self
            .crew_members_or_log(&format!("for session {session}"))
            .await;
        let mut members = roster.members.into_iter();
        members.find(|member| member.binding_session == session)
    }

    pub(super) async fn crew_member_wire(&self, member: &Member, revision: i64) -> CrewMember {
        fn filled(text: &str) -> Option<String> {
            Some(text.to_string()).filter(|text| !text.is_empty())
        }
        let data_root = self.data_root_text();
        let (harness, kind) = (member.harness(), member.session_kind());
        let mut wire = CrewMember {
            id: member.id.clone(),
            name: member.name.clone(),
            retired: member.retired,
            profile_id: member.profile_id.clone(),
            revision,
            charter_path: member.charter_path(&data_root),
            home_dir: member.home_dir(&data_root),
            chief: member.chief.then_some(true),
            cwd: filled(&member.cwd),
            kind: filled(&member.kind),
            agent: filled(&member.agent),
            model: filled(&member.model),
            effort: filled(&member.effort),
            resolved_model: self.crew_start_model(member, &harness, kind),
            resolved_effort: self.crew_start_effort(member, &harness, kind),
            resolved_agent: harness,
            awareness_dirs: member.awareness_dirs.clone(),
            icon: filled(&member.icon),
            icon_svg: filled(&member.icon_svg),
            ..CrewMember::default()
        };
        match self.store.launch_desktop_item("crew", &member.id).await {
            Ok(item) => {
                wire.launch_desktop = Some(wire_launch_setting(&item));
                wire.profile_name = Some(item.profile_name);
            }
            Err(err) => self.logf(&format!("crew launch desktop {}: {err}", member.id)),
        }
        if self.crew_binding_live(member).await {
            wire.binding_session = Some(member.binding_session.clone());
            let due = self.crew_switch_due(member, &member.binding_session).await;
            wire.switch_pending = due.then_some(true);
        }
        wire
    }

    /// Whether the member's session still runs on another harness than the one it was asked to switch to.
    pub(super) async fn crew_switch_due(&self, member: &Member, session: &str) -> bool {
        if member.switching_session != session || member.retired {
            return false;
        }
        let session = self.store.session(session).await;
        session.is_some_and(|session| !equal_fold(session.agent.trim(), &member.harness()))
    }

    pub async fn crew_for_profile(&self, profile: &str) -> Vec<CrewMember> {
        if profile.is_empty() {
            return Vec::new();
        }
        let roster = self.crew_members_or_log("for broadcast").await;
        let shown = roster.members.iter();
        let shown = shown.filter(|member| !member.retired && member.profile_id == profile);
        let mut crew = Vec::new();
        for member in shown {
            crew.push(self.crew_member_wire(member, roster.revision(member)).await);
        }
        crew
    }

    #[expect(dead_code, reason = "the garden that names members is not converted")]
    pub async fn crew_member_name(&self, key: &str) -> String {
        let identities = self.store.crew_identities().await;
        let mut identities = identities.unwrap_or_else(|err| {
            self.logf(&format!("crew: reading the name of {key}: {err}"));
            HashMap::new()
        });
        let known = identities.remove(key);
        known.map_or_else(|| crew::name_from_key(key), |identity| identity.name)
    }

    #[expect(dead_code, reason = "no member starts yet")]
    pub async fn record_member_session(&self, key: &str, session: &SessionID) {
        if let Err(err) = self.store.record_member_session(key, session).await {
            self.logf(&format!(
                "crew: recording session {session} as {key}'s: {err}"
            ));
        }
    }

    pub async fn crew_member_keyed(&self, named: &str) -> Option<Member> {
        let members = self.read_crew_members().await.ok()?.members;
        let named = named.trim();
        let key = named.strip_prefix(CREW_KEY_REF_PREFIX).unwrap_or(named);
        crew::keyed(key, &members).cloned()
    }

    pub(super) fn crew_start_model(
        &self,
        member: &Member,
        agent: &str,
        kind: &str,
    ) -> Option<String> {
        let own = crew_runs_own(member, agent, kind);
        let chosen = member.model.trim();
        if own && !chosen.is_empty() && chosen != HARNESS_DEFAULT_MODEL {
            return Some(chosen.into());
        }
        let default = match Kind::read(kind) {
            Some(Kind::Terminal) => self.default_terminal_model(agent),
            _ => String::new(),
        };
        if !default.is_empty() {
            return Some(default);
        }
        if own && chosen == HARNESS_DEFAULT_MODEL {
            return None;
        }
        let facts = builtinfacts::adapter(agent, Kind::read(kind)?)?;
        Some(facts.crew_model).filter(|model| !model.is_empty())
    }

    pub(super) fn crew_start_effort(
        &self,
        member: &Member,
        agent: &str,
        kind: &str,
    ) -> Option<String> {
        let chosen = member.effort.trim();
        if crew_runs_own(member, agent, kind) && !chosen.is_empty() {
            return Some(chosen.into());
        }
        let default = match Kind::read(kind) {
            Some(Kind::Terminal) => self.default_terminal_effort(agent),
            _ => String::new(),
        };
        Some(default).filter(|effort| !effort.is_empty())
    }
}

fn crew_runs_own(member: &Member, agent: &str, kind: &str) -> bool {
    equal_fold(agent.trim(), &member.harness()) && kind == member.session_kind()
}
