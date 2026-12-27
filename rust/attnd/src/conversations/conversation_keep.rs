//! The copies that attn keeps of the conversations of agents, so that a session can be opened again after its harness
//! deleted the transcript.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::io::ErrorKind;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use attn_foundation::{config, toolhome};
use attn_garden::crew::{Member, handoff_session};
use attn_garden::garden::{Seed, closed};
use attn_git::Error;
use attn_git::worktree_maintenance::CLEANUP_PREEMPTED;
use attn_harness::harness::{Adapter, Availability, ConversationRef, KeptFile, Kind};
use attn_machine::jobs::{CRON_KEY, EnqueueOptions, HandlerConfig, Runner};
use attn_protocol::{
    KeptConversation as WireKept, KeptConversationCrewLetter, KeptConversationSeed,
};
use attn_rt::bus::Event;
use attn_rt::golang::filepath;
use attn_rt::{CancelCtx, files, golang};
use attn_store::{ConversationPin, KeptConversation, NotificationRecord, NotificationSeverity};
use serde_json::json;
use sha2::{Digest, Sha256};

use attn_store::conversation_archive::Archive;
pub use attn_store::conversation_archive::path_of;

use crate::crew::{crew_handoff_time, validate_crew_handoffs_dir, validate_crew_letter_path};
use crate::daemon::facts::NOTIFICATION_CREATED;
use crate::daemon::{Daemon, Features, Runs, Step};

pub const CONVERSATION_KEEP_KIND: &str = "conversation_keep";
const TICK_KIND: &str = "conversation_keep_tick";
pub const CONVERSATION_KEPT_CHANGED: &str = "conversation.kept.changed";
const KEPT_CONVERSATIONS_CHANGED: &str = "kept_conversations_changed";
const DEFAULT_GRACE_DAYS: u64 = 14;
const DAY: Duration = Duration::from_hours(24);

pub fn register(f: &mut Features) {
    let one = HandlerConfig {
        max_concurrent: 1,
        ..HandlerConfig::default()
    };
    f.job(
        CONVERSATION_KEEP_KIND,
        Runs::AtHome,
        one,
        |d, _, _| async move {
            d.keep_conversations(d.clock.wall()).await;
            Ok(String::new())
        },
    );
    f.cron(
        TICK_KIND,
        Runs::AtHome,
        |_| Some(keep_interval()),
        HandlerConfig::default(),
        |d, _, _| async move {
            d.keep_conversations(d.clock.wall()).await;
            Ok(String::new())
        },
    );
    f.step(Step::KeepConversations, |d, _| async move {
        d.keep_conversations(d.clock.wall()).await;
        Ok(())
    });
    f.projections
        .on([CONVERSATION_KEPT_CHANGED], |d, event| async move {
            d.project_kept_conversations_changed(&event).await;
            d.project_garden_seeds().await;
        });
}

/// How long a copy outlives the last thing that pointed at it.
pub fn keep_grace() -> Duration {
    let days = config::trimmed_env("ATTN_CONVERSATION_KEEP_GRACE_DAYS").parse::<i64>();
    let days = days.ok().and_then(|days| u64::try_from(days).ok());
    DAY.saturating_mul(days.map_or(DEFAULT_GRACE_DAYS as u32, |days| {
        u32::try_from(days).unwrap_or(u32::MAX)
    }))
}

/// How long the conversation of a session that is open must have been quiet before it is copied.
pub fn keep_quiet() -> Duration {
    let quiet = golang::parse_duration(&config::env("ATTN_CONVERSATION_KEEP_QUIET"));
    quiet.unwrap_or(DAY)
}

fn keep_interval() -> Duration {
    let interval = golang::parse_duration(&config::env("ATTN_CONVERSATION_KEEP_INTERVAL"));
    let interval = interval.filter(|interval| !interval.is_zero());
    interval.unwrap_or(Duration::from_hours(1))
}

/// The session whose conversation an open seed goes on from.
fn conversation_reference(seed: &Seed) -> &str {
    match closed(&seed.status) {
        true => "",
        false => &seed.last_execution_id,
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ConversationKey {
    pub agent: String,
    pub resume_id: String,
}

impl ConversationKey {
    pub fn new(agent: &str, resume_id: &str) -> ConversationKey {
        ConversationKey {
            agent: agent.into(),
            resume_id: resume_id.into(),
        }
    }

    pub fn of(kept: &KeptConversation) -> ConversationKey {
        ConversationKey::new(&kept.agent, &kept.resume_id)
    }

    fn archive_path(&self) -> String {
        path_of(&self.agent, &self.resume_id)
    }
}

impl std::fmt::Display for ConversationKey {
    fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(to, "{}/{}", self.agent, self.resume_id)
    }
}

pub type SeedReferences = HashMap<ConversationKey, Vec<KeptConversationSeed>>;
pub type LetterReferences = HashMap<ConversationKey, Vec<KeptConversationCrewLetter>>;

/// What the letters of the crew point at, and why some of them could not be read.
pub struct CrewLetters {
    pub referenced: LetterReferences,
    pub unreadable: Option<String>,
}

struct References {
    keys: BTreeSet<ConversationKey>,
    unreadable: Option<String>,
}

struct Letter {
    filename: String,
    session: String,
    filed_at: SystemTime,
}

/// The letters up to the first one that cannot be read.
fn letters_in(
    fs: &files::Fs,
    data_root: &str,
    member: &Member,
) -> (Vec<Letter>, Result<(), String>) {
    let mut letters = Vec::new();
    let dir = &match validate_crew_handoffs_dir(fs, data_root, member) {
        Err(err) => return (letters, Err(err)),
        Ok(dir) => dir,
    };
    let entries = match fs.read_dir(dir) {
        Err(err) if err.kind() == ErrorKind::NotFound => return (letters, Ok(())),
        Err(err) => {
            let err = golang::text::PathError::new("open", dir, err);
            let failed = format!("crew letter references for {}: {err}", member.id);
            return (letters, Err(failed));
        }
        Ok(entries) => entries,
    };
    for entry in entries {
        let filename = entry.file_name().to_string_lossy().into_owned();
        let is_dir = entry.file_type().is_ok_and(|kind| kind.is_dir());
        if is_dir || !filename.ends_with(".md") {
            continue;
        }
        let path = filepath::join(&[dir, &filename]);
        let read = || {
            validate_crew_letter_path(fs, data_root, member, &path)?;
            validate_crew_letter_path(fs, data_root, member, &format!("{path}.json"))?;
            let session = handoff_session(fs, &path)?;
            if session.is_empty() {
                return Ok(None);
            }
            Ok(Some((session, crew_handoff_time(&filename)?)))
        };
        match read() {
            Err(err) => return (letters, Err(err)),
            Ok(None) => {}
            Ok(Some((session, filed_at))) => letters.push(Letter {
                filename,
                session,
                filed_at,
            }),
        }
    }
    (letters, Ok(()))
}

fn stamp(at: SystemTime) -> String {
    golang::rfc3339_nano(at)
}

pub fn wire_kept(kept: &KeptConversation, pins: &[ConversationPin]) -> WireKept {
    let mut out = WireKept {
        bytes: kept.stored_bytes,
        copied_at: stamp(kept.copied_at.unwrap_or_else(golang::zero_time)),
        ..WireKept::default()
    };
    if let Some(deleted_at) = kept.deleted_at {
        out.deleted_at = Some(stamp(deleted_at));
        out.deleted_by = Some(kept.deleted_by.clone()).filter(|by| !by.is_empty());
        return out;
    }
    let pin = pins
        .iter()
        .find(|pin| pin.agent == kept.agent && pin.resume_id == kept.resume_id);
    out.pinned_at = pin.map(|pin| stamp(pin.pinned_at.unwrap_or_else(golang::zero_time)));
    if out.pinned_at.is_none() {
        let expires = kept
            .released_at
            .and_then(|released| released.checked_add(keep_grace()));
        out.delete_after = expires.map(stamp);
    }
    out
}

/// Removes a copy. One that is not there is removed already.
pub async fn remove_archive(path: String) -> Result<(), String> {
    files::run(move |fs| match fs.remove_file(&path) {
        Err(err) if err.kind() != ErrorKind::NotFound => {
            Err(golang::text::PathError::new("remove", &path, err).to_string())
        }
        _ => Ok(()),
    })
    .await
}

impl Daemon {
    /// The adapter that knows the files of the harness's conversations. None for a harness that keeps them itself.
    pub fn keeper_of(&self, agent: &str) -> Option<Arc<dyn Adapter>> {
        let adapter = self.adapter(agent, Kind::Terminal).ok()?;
        adapter.keeper().is_some().then_some(adapter)
    }

    /// None for a harness that keeps its conversations itself.
    fn archive_of(&self, key: &ConversationKey) -> Result<Option<Archive>, String> {
        let Some(adapter) = self.keeper_of(&key.agent) else {
            return Ok(None);
        };
        let id = key.resume_id.clone();
        Ok(Some(Archive {
            agent: key.agent.clone(),
            resume_id: key.resume_id.clone(),
            path: key.archive_path(),
            home: toolhome::dir()?,
            classify: Box::new(move |name| {
                let keeper = adapter.keeper();
                keeper.map_or(KeptFile::None, |keeper| keeper.classify_file(&id, name))
            }),
        }))
    }

    /// Queues a look at the conversations that wait to be kept.
    pub async fn keep_conversations_at_start(&self, runner: &Runner) {
        let options = EnqueueOptions {
            unique_key: CRON_KEY.into(),
            run_now: true,
            ..EnqueueOptions::default()
        };
        if let Err(err) = runner.enqueue(TICK_KIND, options).await {
            self.logf(&format!("conversation keep: enqueue startup: {err}"));
        }
    }

    pub async fn queue_conversation_keep_for(&self, profile: &str) {
        let Some(jobs) = self.jobs.runner() else {
            return;
        };
        let unique_key = match profile.trim() {
            "" => "all",
            profile => profile,
        };
        let options = EnqueueOptions {
            unique_key: unique_key.into(),
            ..EnqueueOptions::default()
        };
        if let Err(err) = jobs.enqueue(CONVERSATION_KEEP_KIND, options).await {
            self.logf(&format!("conversation keep: enqueue: {err}"));
        }
    }

    pub async fn queue_conversation_keep_if_reference_moved(&self, before: &Seed, after: &Seed) {
        if conversation_reference(before) == conversation_reference(after) {
            return;
        }
        let profile = match after.profile_id.as_str() {
            "" => &before.profile_id,
            profile => profile,
        };
        self.queue_conversation_keep_for(profile).await;
    }

    async fn project_kept_conversations_changed(self: &Arc<Self>, event: &Event) {
        let Ok(sessions) = self.store.conversation_sessions(&event.subject).await else {
            return;
        };
        let profiles: BTreeSet<String> = sessions.into_iter().map(|of| of.profile_id).collect();
        for profile in profiles.into_iter().filter(|profile| !profile.is_empty()) {
            let key = format!("{KEPT_CONVERSATIONS_CHANGED}:{profile}");
            let d = Arc::downgrade(self);
            let send = move || async move {
                if let Some(d) = d.upgrade() {
                    let changed = json!({"event": KEPT_CONVERSATIONS_CHANGED});
                    #[expect(
                        clippy::disallowed_methods,
                        reason = "it is a projection: the fact came first"
                    )]
                    d.publish_to_profile(&profile, &changed);
                }
            };
            self.snapshots.send(&key, send).await;
        }
    }

    /// The conversations that open seeds go on from. Fails when a seed cannot be read, since what nothing points at is
    /// deleted.
    pub async fn conversation_seed_references(&self) -> Result<SeedReferences, String> {
        let mut referenced = SeedReferences::new();
        let all = self
            .remembered_garden_seeds()
            .await
            .map_err(|err| err.to_string())?;
        if let Some(unreadable) = all.first_unreadable() {
            return Err(unreadable.into());
        }
        for seed in &all.seeds {
            let session = conversation_reference(seed);
            if session.is_empty() {
                continue;
            }
            let Some(entry) = self.store.session_ledger_entry(session).await else {
                continue;
            };
            let place = self.session_place(&entry.id).await;
            if !place.outpost().is_empty() || self.garden_dispatch(&entry.id).await.is_none() {
                continue;
            }
            let resume_id = self.store.resume_session_id(&entry.id).await;
            if resume_id.is_empty() {
                continue;
            }
            let key = ConversationKey::new(&entry.agent, &resume_id);
            let seeds = referenced.entry(key).or_default();
            seeds.push(KeptConversationSeed {
                id: seed.id.clone(),
                slug: seed.step_slug.clone(),
                title: seed.title.clone(),
            });
        }
        for seeds in referenced.values_mut() {
            seeds.sort_by(|a, b| a.id.cmp(&b.id));
        }
        Ok(referenced)
    }

    pub async fn crew_letter_references(&self) -> Result<CrewLetters, String> {
        let mut referenced = LetterReferences::new();
        let mut unreadable = Vec::new();
        let roster = self
            .read_crew_members()
            .await
            .map_err(|err| err.to_string())?;
        for member in roster.members {
            let added = self.add_crew_letter_references(&mut referenced, member);
            if let Err(err) = added.await {
                unreadable.push(err);
            }
        }
        Ok(CrewLetters {
            referenced,
            unreadable: (!unreadable.is_empty()).then(|| unreadable.join("\n")),
        })
    }

    async fn add_crew_letter_references(
        &self,
        referenced: &mut LetterReferences,
        member: Member,
    ) -> Result<(), String> {
        let data_root = self.data_root.to_string_lossy().into_owned();
        let id = member.id.clone();
        let read = files::outside(move |fs| letters_in(fs, &data_root, &member));
        let (letters, whole) = read.await;
        for letter in letters {
            let entry = self.store.session_ledger_entry(&letter.session).await;
            let resume_id = self.store.resume_session_id(&letter.session).await;
            let Some(entry) = entry.filter(|_| !resume_id.is_empty()) else {
                continue;
            };
            let key = ConversationKey::new(&entry.agent, &resume_id);
            let letters = referenced.entry(key).or_default();
            letters.push(KeptConversationCrewLetter {
                member: id.clone(),
                filename: letter.filename,
                occurred_at: stamp(letter.filed_at),
            });
        }
        whole
    }

    async fn referenced_conversations(&self) -> Result<References, String> {
        let seeds = self.conversation_seed_references().await?;
        let letters = self.crew_letter_references().await?;
        let mut keys: BTreeSet<_> = seeds.into_keys().collect();
        keys.extend(letters.referenced.into_keys());
        let pins = self.store.conversation_pins().await;
        for pin in pins.map_err(|err| err.to_string())? {
            let place = self.session_place(&pin.session_id).await;
            if place.outpost().is_empty() {
                keys.insert(ConversationKey::new(&pin.agent, &pin.resume_id));
            }
        }
        Ok(References {
            keys,
            unreadable: letters.unreadable,
        })
    }

    /// Copies what has grown since its last copy, and deletes the copies that nothing has pointed at for long enough.
    pub async fn keep_conversations(self: &Arc<Self>, now: SystemTime) {
        let _keeping = self.conversations.keeping.lock().await;
        let referenced = match self.referenced_conversations().await {
            Ok(referenced) => referenced,
            Err(err) => {
                return self.logf(&format!("conversation keep: read references: {err}"));
            }
        };
        if let Some(cause) = &referenced.unreadable {
            self.notify_conversation_references_incomplete(cause).await;
        }
        let mut live = HashSet::new();
        for session in self.store.sessions("").await {
            let resume_id = self.store.resume_session_id(&session.id).await;
            live.insert(ConversationKey::new(&session.agent, &resume_id));
        }
        let mut transcripts = self.conversation_files(&referenced.keys).await;
        let mut changed = BTreeSet::new();
        for key in referenced.keys {
            let files = transcripts.remove(&key).unwrap_or_default();
            let quiet_since = live.contains(&key).then(|| now.checked_sub(keep_quiet()));
            let kept = self.keep_conversation_copy(&key, files, quiet_since.flatten(), now);
            if kept.await {
                changed.insert(key);
            }
        }
        let all = match self.store.kept_conversations().await {
            Ok(all) => all,
            Err(err) => return self.logf(&format!("conversation keep: read kept rows: {err}")),
        };
        for kept in all.iter().filter(|kept| kept.deleted_at.is_some()) {
            let key = ConversationKey::of(kept);
            if let Err(err) = remove_archive(key.archive_path()).await {
                self.logf(&format!("conversation keep: delete {key}: {err}"));
            }
        }
        self.retire_conversations(&all, &mut changed, now).await;
        let facts = changed.into_iter();
        let facts = facts.map(|key| Event::new(CONVERSATION_KEPT_CHANGED, &key.resume_id));
        #[expect(
            clippy::disallowed_methods,
            reason = "one fact for each conversation, after all the writes that changed it"
        )]
        self.publish_facts(facts.collect()).await;
    }

    async fn conversation_files(
        &self,
        keys: &BTreeSet<ConversationKey>,
    ) -> HashMap<ConversationKey, Vec<String>> {
        let mut by_agent: BTreeMap<&str, Vec<String>> = BTreeMap::new();
        for key in keys {
            let ids = by_agent.entry(&key.agent).or_default();
            ids.push(key.resume_id.clone());
        }
        let mut found = HashMap::new();
        for (agent, ids) in by_agent {
            let Some(adapter) = self.keeper_of(agent) else {
                continue;
            };
            let read = files::outside(move |fs| {
                let keeper = adapter.keeper();
                keeper.map(|keeper| keeper.conversation_files(fs, &ids))
            });
            let files = read.await.unwrap_or_default().into_iter();
            found.extend(files.map(|(id, files)| (ConversationKey::new(agent, &id), files)));
        }
        found
    }

    /// Whether what attn keeps of the conversation changed. `quiet_since` is there for an open session: a transcript that
    /// was written later is left for a later pass.
    async fn keep_conversation_copy(
        &self,
        key: &ConversationKey,
        files: Vec<String>,
        quiet_since: Option<SystemTime>,
        now: SystemTime,
    ) -> bool {
        let ConversationKey { agent, resume_id } = key;
        let failed = |doing: &str, err: String| {
            self.logf(&format!("conversation keep: {doing}: {err}"));
        };
        let mut changed = false;
        let mut kept = self.store.kept_conversation(agent, resume_id).await;
        if kept.is_none() {
            match self.read_kept_archive(key).await {
                Err(err) => {
                    failed(&format!("read {key} archive"), err);
                    return false;
                }
                Ok(None) => {}
                Ok(Some(archived)) => {
                    let put = self.store.put_kept_conversation(archived.clone()).await;
                    if let Err(err) = put {
                        failed(&format!("register {key} archive"), err.to_string());
                        return false;
                    }
                    kept = Some(archived);
                    changed = true;
                }
            }
        }
        let kept = kept.filter(|kept| kept.deleted_at.is_none());
        if kept.is_some() {
            changed |= self.store.retain_kept_conversation(agent, resume_id).await;
        }
        let Some(transcript) = files.first().cloned() else {
            return changed;
        };
        let archive_path = key.archive_path();
        let looked = files::outside(move |fs| {
            let about = fs.metadata(&transcript).ok()?;
            let written = about.modified().ok()?;
            Some((
                about.len() as i64,
                written,
                fs.metadata(&archive_path).is_ok(),
            ))
        });
        let Some((bytes, written, has_archive)) = looked.await else {
            return changed;
        };
        if quiet_since.is_some_and(|since| written > since)
            || has_archive && kept.is_some_and(|kept| bytes <= kept.bytes)
        {
            return changed;
        }
        match self.read_kept_archive(key).await {
            Err(err) => {
                failed(&format!("read {key} archive before replacing"), err);
                return changed;
            }
            Ok(Some(archived)) if bytes <= archived.bytes => {
                let put = self.store.put_kept_conversation(archived).await;
                if let Err(err) = put {
                    let doing = format!("refresh {key} archive metadata");
                    failed(&doing, err.to_string());
                    return changed;
                }
                return true;
            }
            Ok(_) => {}
        }
        match self.copy_conversation(key, files, bytes, now).await {
            Ok(()) => true,
            Err(err) => {
                failed(&format!("copy {key}"), err);
                changed
            }
        }
    }

    async fn read_kept_archive(
        &self,
        key: &ConversationKey,
    ) -> Result<Option<KeptConversation>, String> {
        let Some(archive) = self.archive_of(key)? else {
            return Ok(None);
        };
        files::run(move |fs| archive.read(fs)).await
    }

    /// The first file is the transcript, which had that many bytes.
    async fn copy_conversation(
        &self,
        key: &ConversationKey,
        files: Vec<String>,
        bytes: i64,
        now: SystemTime,
    ) -> Result<(), String> {
        let archive = self
            .archive_of(key)?
            .ok_or_else(|| format!("{} keeps no conversations", key.agent))?;
        let source_path = files.first().cloned().unwrap_or_default();
        let packed = files::outside(move |fs| archive.pack(fs, &files)).await?;
        let put = self.store.put_kept_conversation(KeptConversation {
            resume_id: key.resume_id.clone(),
            agent: key.agent.clone(),
            source_path,
            bytes,
            stored_bytes: packed.stored_bytes,
            copied_at: Some(now),
            ..KeptConversation::default()
        });
        let Err(err) = put.await else {
            files::run(move |fs| packed.settle(fs)).await;
            return Ok(());
        };
        match files::run(move |fs| packed.undo(fs)).await {
            Ok(()) => Err(err.to_string()),
            Err(undone) => Err(format!("{err}\n{undone}")),
        }
    }

    async fn notify_conversation_references_incomplete(&self, cause: &str) {
        self.logf(&format!(
            "conversation keep: incomplete references: {cause}"
        ));
        let impact = "attn keeps copying conversations, but expiry is paused because some crew letters could not be read. Restore the homes or letters listed below to resume expiry.";
        let digest: String = Sha256::digest(cause.as_bytes())
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        let record = NotificationRecord {
            id: format!("conversation-references-incomplete:{digest}"),
            kind: "conversation_references_incomplete".into(),
            severity: NotificationSeverity::Warning,
            title: "Conversation expiry is paused".into(),
            body: impact.into(),
            detail: cause.into(),
            trigger: "attn checked which conversations to keep.".into(),
            impact: impact.into(),
            cause: cause.into(),
            source_kind: "task".into(),
            source_id: CONVERSATION_KEEP_KIND.into(),
            ..NotificationRecord::default()
        };
        let ensured =
            self.store
                .ensure_notification(record, self.clock.wall(), NOTIFICATION_CREATED);
        match ensured.await {
            Ok((_, true)) => self.announce_committed().await,
            Ok((_, false)) => {}
            Err(err) => self.logf(&format!(
                "notifications: add incomplete conversation references: {err}"
            )),
        }
    }

    async fn retire_conversations(
        self: &Arc<Self>,
        all: &[KeptConversation],
        changed: &mut BTreeSet<ConversationKey>,
        now: SystemTime,
    ) {
        if all.is_empty() {
            return;
        }
        let _seeds_stay = self.lock_garden_roles().await;
        let d = Arc::downgrade(self);
        let when_idle = move || {
            let Some(d) = d.upgrade() else {
                return;
            };
            let queueing = d.clone();
            d.life.go("conversation keep", async move {
                queueing.queue_conversation_keep_for("").await;
            });
        };
        let maintenance = &self.repositories.maintenance;
        let background = CancelCtx::background();
        let retired = maintenance.try_background_removal(&background, when_idle, |_protection| {
            self.retire_unreferenced(all, now)
        });
        match retired.await {
            Ok(retired) => changed.extend(retired),
            Err(err) if err.ended_by(CLEANUP_PREEMPTED) => {
                self.logf("conversation keep: retiring copies waits for worktree work to finish")
            }
            Err(err) => self.logf(&format!("conversation keep: retire copies: {err}")),
        }
    }

    async fn retire_unreferenced(
        &self,
        all: &[KeptConversation],
        now: SystemTime,
    ) -> Result<Vec<ConversationKey>, Error> {
        let referenced = self.referenced_conversations().await.map_err(Error::new)?;
        if let Some(unreadable) = referenced.unreadable {
            return Err(Error::new(unreadable));
        }
        let mut changed = Vec::new();
        for kept in all.iter().filter(|kept| kept.deleted_at.is_none()) {
            let key = ConversationKey::of(kept);
            let (agent, resume_id) = (&key.agent, &key.resume_id);
            let retired = if referenced.keys.contains(&key) {
                self.store.retain_kept_conversation(agent, resume_id).await
            } else if let Some(released_at) = kept.released_at {
                let expires = released_at.checked_add(keep_grace());
                expires.is_some_and(|expires| now >= expires)
                    && self.delete_expired_copy(&key, now).await
            } else {
                let released = self.store.release_kept_conversation(agent, resume_id, now);
                released.await
            };
            if retired {
                changed.push(key);
            }
        }
        Ok(changed)
    }

    async fn delete_expired_copy(&self, key: &ConversationKey, now: SystemTime) -> bool {
        if let Err(err) = remove_archive(key.archive_path()).await {
            self.logf(&format!("conversation keep: delete {key}: {err}"));
            return false;
        }
        let (agent, resume_id) = (&key.agent, &key.resume_id);
        let deleted = self
            .store
            .tombstone_kept_conversation(agent, resume_id, now, "sweep");
        match deleted.await {
            Ok(()) => true,
            Err(err) => {
                self.logf(&format!("conversation keep: tombstone {key}: {err}"));
                false
            }
        }
    }

    /// Whether a resume could pick the conversation up, from the harness's own files, which `resumable` looks at, or from
    /// attn's copy.
    pub async fn stored_conversation(
        &self,
        agent: &str,
        resumable: impl Future<Output = bool> + Send,
        resume_id: &str,
    ) -> Availability {
        if self.conversation_known(agent, resumable, resume_id).await {
            return Availability {
                resumable: true,
                ..Availability::default()
            };
        }
        Availability {
            reason: self.gone_conversation_reason(agent, resume_id).await,
            ..Availability::default()
        }
    }

    async fn gone_conversation_reason(&self, agent: &str, resume_id: &str) -> String {
        let gone = format!("conversation {resume_id} is no longer in {agent}'s storage");
        let kept = self.store.kept_conversation(agent, resume_id).await;
        let Some((kept, deleted_at)) = kept.and_then(|kept| {
            let deleted_at = kept.deleted_at?;
            Some((kept, deleted_at))
        }) else {
            return gone;
        };
        let civil = golang::civil_utc(deleted_at);
        let on = format!("{:04}-{:02}-{:02}", civil.year, civil.month, civil.day);
        if kept.deleted_by == "user" {
            return format!("{gone}; you deleted attn's copy of conversation {resume_id} on {on}");
        }
        let days = keep_grace().as_secs() / DAY.as_secs();
        format!(
            "{gone}; attn deleted its copy of conversation {resume_id} on {on}, {days} days after no open seed pointed at it"
        )
    }

    async fn conversation_known(
        &self,
        agent: &str,
        resumable: impl Future<Output = bool> + Send,
        resume_id: &str,
    ) -> bool {
        if resume_id.is_empty() {
            return false;
        }
        if resumable.await {
            return true;
        }
        let kept = self.store.kept_conversation(agent, resume_id).await;
        if kept.is_none_or(|kept| kept.deleted_at.is_some() || kept.agent != agent) {
            return false;
        }
        let path = path_of(agent, resume_id);
        files::run(move |fs| fs.metadata(path).is_ok()).await
    }

    /// Whether a resume can pick the conversation up now. Puts it back where the harness looks for it when it can.
    pub async fn conversation_ready(&self, agent: &str, resume_id: &str) -> bool {
        if resume_id.trim().is_empty() {
            return false;
        }
        let conversation = ConversationRef {
            harness: agent.into(),
            id: resume_id.into(),
            ..ConversationRef::default()
        };
        let conversations = self.conversations_of(&conversation).await;
        let prepared = conversations.prepare(self.life.ctx(), &conversation).await;
        prepared.unwrap_or_default()
    }

    /// As `conversation_ready`, for a harness whose conversations are files. `resumable` looks at them after attn's copy is
    /// back.
    pub async fn conversation_ready_in(
        &self,
        agent: &str,
        resumable: impl Future<Output = bool> + Send,
        resume_id: &str,
    ) -> bool {
        if resume_id.is_empty() {
            return false;
        }
        let kept = self.store.kept_conversation(agent, resume_id).await;
        if kept.is_some_and(|kept| kept.deleted_at.is_none() && kept.agent == agent) {
            let key = ConversationKey::new(agent, resume_id);
            if let Err(err) = self.restore_conversation(&key).await {
                self.logf(&format!("conversation keep: restore {key}: {err}"));
                return false;
            }
        }
        resumable.await
    }

    async fn restore_conversation(&self, key: &ConversationKey) -> Result<(), String> {
        let archive = self
            .archive_of(key)?
            .ok_or_else(|| format!("{} keeps no conversations", key.agent))?;
        let now = self.clock.wall();
        files::outside(move |fs| archive.restore(fs, now)).await
    }

    pub async fn kept_conversation_for_session(&self, session: &str) -> Option<WireKept> {
        if !self.session_place(session).await.outpost().is_empty() {
            return None;
        }
        let entry = self.store.session_ledger_entry(session).await?;
        let resume_id = self.store.resume_session_id(session).await;
        let kept = self
            .store
            .kept_conversation(&entry.agent, &resume_id)
            .await?;
        let pins = self.store.conversation_pins().await;
        let pins = pins.unwrap_or_else(|err| {
            self.logf(&format!("conversation keep: read pins: {err}"));
            Vec::new()
        });
        Some(wire_kept(&kept, &pins))
    }
}
