use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::io::ErrorKind;
use std::sync::Arc;

use attn_foundation::command::Caller;
use attn_garden::crew::HANDOFFS_DIR_NAME;
use attn_git::worktree_maintenance::CLEANUP_PREEMPTED;
use attn_harness::harness::{ConversationRef, Kind};
use attn_protocol::{
    KeptConversationCrewLetter, KeptConversationForgetMessage, KeptConversationForgetResult,
    KeptConversationKeepMessage, KeptConversationListMessage, KeptConversationListResult,
    KeptConversationRow, ProfileID, Response, SessionID, WebSocketEvent,
};
use attn_rt::bus::Event;
use attn_rt::golang::text::PathError;
use attn_rt::golang::{filepath, quote};
use attn_rt::receive::{
    Denied, From, Holds, Recovery, Refusal, Rules, Scope, SocketCaller, own_view, within_profile,
};
use attn_rt::{CancelCtx, files, golang};
use attn_store::ConversationSession;
use attn_store::conversation_archive::path_of;

use crate::conversation_keep::{
    CONVERSATION_KEPT_CHANGED, LetterReferences, SeedReferences, keep_quiet, remove_archive,
    wire_kept,
};
use crate::prelude::*;
use attnd_base::conversations::conversation_keep::ConversationKey;
use attnd_base::conversations::conversation_ledger::Named;
use attnd_base::sessions::session_resolve::NotOneSession;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;
use attnd_state::daemon::websocket::WsClient;

pub fn register(f: &mut Features) {
    const SERVED: Recovery = Recovery::Served;
    let c = &mut f.commands;
    c.app(
        Daemon::answer_kept_conversation_list,
        Holds,
        own_view(),
        SERVED,
        Rules::default(),
    );
    c.app(
        Daemon::answer_kept_conversation_keep,
        Holds,
        of_kept_conversation(|m: &KeptConversationKeepMessage| &m.session_id),
        SERVED,
        Rules {
            refuses: Some(|d, client, m, refusal| {
                let of = "kept_conversation_keep_result";
                d.refuse_kept_conversation(client, of, &m.request_id, refusal);
            }),
            ..Rules::default()
        },
    );
    c.app(
        Daemon::answer_kept_conversation_forget,
        Holds,
        of_kept_conversation(|m: &KeptConversationForgetMessage| &m.session_id),
        SERVED,
        Rules {
            refuses: Some(|d, client, m, refusal| {
                let of = "kept_conversation_forget_result";
                d.refuse_kept_conversation(client, of, &m.request_id, refusal);
            }),
            ..Rules::default()
        },
    );
    c.socket(Daemon::serve_kept_conversation_list, own_view(), SERVED);
    c.socket(
        Daemon::serve_kept_conversation_keep,
        of_kept_conversation(|m: &KeptConversationKeepMessage| &m.session_id),
        SERVED,
    );
    c.socket(
        Daemon::serve_kept_conversation_forget,
        of_kept_conversation(|m: &KeptConversationForgetMessage| &m.session_id),
        SERVED,
    );
}

fn of_kept_conversation<M: Sync + 'static>(named: fn(&M) -> &str) -> Scope<Daemon, M> {
    within_profile(move |d: &Daemon, profile, m: &M| {
        Box::pin(d.require_kept_conversation_in_profile(profile, named(m)))
    })
}

struct Forgotten {
    key: ConversationKey,
    unlinked: Vec<KeptConversationCrewLetter>,
    unlinking: bool,
    forgotten: bool,
}

/// Why attn finds no conversation that it may keep.
pub enum Unresolved {
    NothingToKeep(String),
    Because(String),
}

impl Unresolved {
    fn text(self) -> String {
        match self {
            Unresolved::NothingToKeep(why) | Unresolved::Because(why) => why,
        }
    }
}

impl std::convert::From<String> for Unresolved {
    fn from(err: String) -> Unresolved {
        Unresolved::Because(err)
    }
}

/// The result goes with the error, since letters that were unlinked stay unlinked.
type Forget = (Option<KeptConversationForgetResult>, Result<(), String>);

fn belongs_to_profile(sessions: &[ConversationSession], profile: &str) -> bool {
    sessions.iter().any(|of| of.profile_id == profile)
}

fn letter_names(letters: &[KeptConversationCrewLetter]) -> Vec<String> {
    let names = letters.iter();
    let names = names.map(|letter| format!("{} {}", letter.member, letter.filename));
    names.collect()
}

fn why_pending(
    seeds: &SeedReferences,
    letters: &LetterReferences,
    key: &ConversationKey,
    pinned: bool,
    live: bool,
) -> String {
    let seeds = seeds.get(key).into_iter().flatten();
    let mut names: Vec<String> = seeds
        .map(|seed| format!("open seed {}", seed.slug))
        .collect();
    let letters = letters.get(key).map(|letters| letter_names(letters));
    let letters = letters.into_iter().flatten();
    names.extend(letters.map(|letter| format!("crew letter {letter}")));
    names.sort();
    if pinned {
        names.push("pinned".into());
    }
    let quiet = keep_quiet();
    names.push(match live {
        false => "copying on the next pass".into(),
        true if quiet.as_secs() == 24 * 60 * 60 => "copy once quiet for a day".into(),
        true => format!("copy once quiet for {}", golang::duration_string(quiet)),
    });
    names.join("; ")
}

#[methods]
impl Daemon {
    async fn require_kept_conversation_in_profile(
        &self,
        selected: &str,
        named: &str,
    ) -> Result<(), Denied> {
        let named = named.trim();
        if named.is_empty() {
            return Ok(());
        }
        let (_, id) = Named::split(named);
        let sessions = self.store.conversation_sessions(id).await;
        let sessions = sessions.unwrap_or_default();
        if sessions.is_empty() {
            self.require_session_in_profile(selected, id).await?;
            return match self.resolve_session(id, "").await {
                Ok(found) => self.require_session_in_profile(selected, &found.id).await,
                Err(_) => Ok(()),
            };
        }
        let own = |of: &ConversationSession| [selected, ""].contains(&&of.profile_id[..]);
        if sessions.iter().any(own) {
            return Ok(());
        }
        Err(Denied {
            reason: format!("conversation {named} belongs to another profile"),
            refusal: None,
        })
    }

    /// The one conversation that the user named, and the session they reach it by, or "" when none is known.
    async fn resolve_kept_conversation(
        &self,
        named: &str,
    ) -> Result<(ConversationKey, SessionID), Unresolved> {
        let (scope, id) = Named::split(named);
        if let Some(found) = self.kept_conversation_named(scope, id).await? {
            return Ok(found);
        }
        if scope != Named::Conversation {
            match self.resolve_session(id, "").await {
                Ok(found) if found.id != id => {
                    let found = self.kept_conversation_named(Named::Session, &found.id);
                    if let Some(found) = found.await? {
                        return Ok(found);
                    }
                }
                Err(NotOneSession::Ambiguous) => {
                    return Err(format!(
                        "{} matches more than one session; give more of the full id",
                        quote(id.trim())
                    )
                    .into());
                }
                _ => {}
            }
        }
        let none = format!("no session or conversation {}", quote(id));
        Err(Unresolved::NothingToKeep(none))
    }

    async fn kept_conversation_named(
        &self,
        scope: Named,
        id: &str,
    ) -> Result<Option<(ConversationKey, SessionID)>, Unresolved> {
        let mut matches: HashMap<ConversationKey, SessionID> = HashMap::new();
        let sessions = self.store.conversation_sessions(id).await;
        for of in sessions.map_err(|err| err.to_string())? {
            let by_session = scope != Named::Conversation && of.id.as_str() == id;
            if !by_session && (scope == Named::Session || of.resume_id != id) {
                continue;
            }
            if of.resume_id.is_empty() {
                let none = format!("session {} has no conversation yet", of.id);
                return Err(Unresolved::NothingToKeep(none));
            }
            let key = ConversationKey::new(&of.agent, &of.resume_id);
            matches.entry(key).or_insert(of.id);
        }
        if scope != Named::Session {
            let pins = self.store.conversation_pins().await;
            for pin in pins.map_err(|err| err.to_string())? {
                if pin.resume_id == id {
                    let key = ConversationKey::new(&pin.agent, id);
                    matches.entry(key).or_insert(pin.session_id);
                }
            }
            let copies = self.store.kept_conversations().await;
            for kept in copies.map_err(|err| err.to_string())? {
                if kept.resume_id == id {
                    matches.entry(ConversationKey::of(&kept)).or_default();
                }
            }
        }
        if matches.len() > 1 {
            let names = matches.iter().map(|(key, session)| {
                let ConversationKey { agent, resume_id } = key;
                format!("{agent} conversation {resume_id} (session {session})")
            });
            let mut names: Vec<String> = names.collect();
            names.sort();
            return Err(format!(
                "ambiguous identifier {}: {}; use session:<id> or conversation:<id> to choose",
                quote(id),
                names.join(", ")
            )
            .into());
        }
        let Some((key, session)) = matches.into_iter().next() else {
            return Ok(None);
        };
        if self.keeper_of(&key.agent).is_none() {
            return Err(Unresolved::NothingToKeep(format!(
                "{} keeps its own conversations; attn has nothing to keep",
                key.agent
            )));
        }
        Ok(Some((key, session)))
    }

    async fn kept_conversation_list(
        &self,
        include_deleted: bool,
        profile: &str,
    ) -> Result<KeptConversationListResult, String> {
        let _keeping = self.conversations.keeping.lock().await;
        let copies = self.store.kept_conversations().await;
        let copies = copies.map_err(|err| err.to_string())?;
        let pins = self.store.conversation_pins().await;
        let pins = pins.map_err(|err| err.to_string())?;
        let mut seeds = self.conversation_seed_references().await?;
        let mut letters = self.crew_letter_references().await?.referenced;
        let known = self.store.conversation_sessions("").await;
        let mut sessions: HashMap<ConversationKey, Vec<ConversationSession>> = HashMap::new();
        for of in known.map_err(|err| err.to_string())? {
            let key = ConversationKey::new(&of.agent, &of.resume_id);
            sessions.entry(key).or_default().push(of);
        }
        let mut rows: HashMap<ConversationKey, KeptConversationRow> = HashMap::new();
        for copy in &copies {
            if include_deleted || copy.deleted_at.is_none() {
                let row = rows.entry(ConversationKey::of(copy)).or_default();
                row.source_bytes = Some(copy.bytes);
                row.kept = Some(wire_kept(copy, &pins));
            }
        }
        let caller = Caller {
            profile: profile.into(),
            ..Caller::default()
        };
        let mut live = HashSet::new();
        for session in self.sessions_for_caller(&caller).await {
            let resume_id = self.store.resume_session_id(session.id.as_str()).await;
            live.insert(ConversationKey::new(&session.agent, &resume_id));
        }
        for pin in &pins {
            let key = ConversationKey::new(&pin.agent, &pin.resume_id);
            let pinned_at = pin.pinned_at.unwrap_or_else(golang::zero_time);
            rows.entry(key).or_default().pinned_at = Some(golang::rfc3339_nano(pinned_at));
        }
        let references: BTreeSet<_> = seeds.keys().chain(letters.keys()).cloned().collect();
        for key in &references {
            if self.keeper_of(&key.agent).is_none() {
                continue;
            }
            rows.entry(key.clone()).or_default();
            if !sessions.contains_key(key) {
                let named = self.store.conversation_sessions(&key.resume_id).await;
                let mut named = named.map_err(|err| err.to_string())?;
                named.retain(|of| of.agent == key.agent && of.resume_id == key.resume_id);
                sessions.insert(key.clone(), named);
            }
        }
        let mut result = KeptConversationListResult::default();
        for (key, mut row) in rows {
            let sessions = sessions.remove(&key).unwrap_or_default();
            if !profile.is_empty() && !belongs_to_profile(&sessions, profile) {
                continue;
            }
            let live_copy = row.kept.as_ref().filter(|kept| kept.deleted_at.is_none());
            if let Some(kept) = live_copy {
                result.count += 1;
                result.stored_bytes += kept.bytes;
                if let Some(date) = &kept.delete_after {
                    let next = &mut result.next_delete_after;
                    if next.as_ref().is_none_or(|next| date < next) {
                        *next = Some(date.clone());
                    }
                }
            } else if row.pinned_at.is_some() || references.contains(&key) {
                let pinned = row.pinned_at.is_some();
                let pending = why_pending(&seeds, &letters, &key, pinned, live.contains(&key));
                row.pending_reason = Some(pending);
                (row.kept, row.source_bytes) = (None, None);
                result.pending_count += 1;
            }
            let label = sessions.first().map(|of| of.label.clone());
            let label = label.filter(|label| !label.is_empty());
            row.title = label.unwrap_or_else(|| key.resume_id.clone());
            row.session_ids = sessions.into_iter().map(|of| of.id).collect();
            row.seeds = seeds.remove(&key).unwrap_or_default();
            row.crew_letters = letters.remove(&key);
            (row.agent, row.resume_id) = (key.agent, key.resume_id);
            result.rows.push(row);
        }
        result.rows.sort_by(|a, b| {
            let place = |row: &KeptConversationRow| {
                (row.title.clone(), row.agent.clone(), row.resume_id.clone())
            };
            place(a).cmp(&place(b))
        });
        Ok(result)
    }

    async fn keep_conversation(&self, named: &str, keep: bool) -> Result<(), String> {
        let _keeping = self.conversations.keeping.lock().await;
        let found = self.resolve_kept_conversation(named).await;
        let (key, session) = found.map_err(Unresolved::text)?;
        let ConversationKey { agent, resume_id } = &key;
        let facts = vec![Event::new(CONVERSATION_KEPT_CHANGED, resume_id)];
        let changed = if keep {
            let place = self.session_place(session.as_str()).await;
            if !place.outpost().is_empty() {
                let outpost = self.outpost_name(place.outpost()).await;
                return Err(format!(
                    "outpost limit: conversations on {outpost} are not kept"
                ));
            }
            let conversation = ConversationRef {
                harness: agent.clone(),
                session: session.clone(),
                id: resume_id.clone(),
                ..ConversationRef::default()
            };
            let kind = self.kind_of(session.as_str()).await;
            let keepable = kind != Kind::Chat
                && !resume_id.is_empty()
                && self
                    .conversation_resumable(conversation, kind)
                    .await
                    .resumable;
            if !keepable {
                return Err(format!(
                    "nothing left to keep: {agent} no longer has conversation {resume_id} and attn has no copy"
                ));
            }
            let now = self.clock.wall();
            let pinned =
                self.store
                    .pin_conversation(agent, resume_id, session.as_str(), now, facts);
            pinned.await
        } else {
            self.store.unpin_conversation(agent, resume_id, facts).await
        };
        changed.map_err(|err| err.to_string())?;
        self.announce_committed().await;
        let profile = self.session_profile_owner(session.as_str()).await;
        self.queue_conversation_keep_for(&profile).await;
        Ok(())
    }

    /// The sessions of the profile whose words go with what the user named: every one that was in the conversation.
    async fn sessions_forgotten_with(
        &self,
        named: &str,
        profile: &str,
    ) -> Result<Vec<(SessionID, ProfileID)>, String> {
        let (scope, id) = Named::split(named);
        let known = async |id: &str| {
            let known = self.store.conversation_sessions(id).await;
            known.map_err(|err| err.to_string())
        };
        let mut meant = known(id).await?;
        meant.retain(|of| match scope {
            Named::Session => of.id.as_str() == id,
            Named::Conversation => of.resume_id == id,
            _ => true,
        });
        if meant.is_empty()
            && scope != Named::Conversation
            && let Ok(found) = self.resolve_session(id, profile).await
        {
            meant = known(&found.id).await?;
        }
        let mut sessions = BTreeMap::new();
        for of in meant {
            if !of.resume_id.is_empty() {
                let mut beside = known(&of.resume_id).await?;
                beside.retain(|other| other.agent == of.agent && other.resume_id == of.resume_id);
                sessions.extend(beside.into_iter().map(|of| (of.id, of.profile_id)));
            }
            sessions.insert(of.id, of.profile_id);
        }
        sessions.retain(|_, of| profile.is_empty() || of == profile);
        let sessions = sessions.into_iter();
        Ok(sessions.map(|(id, of)| (id, ProfileID::new(of))).collect())
    }

    /// Deletes the messages that are saved for the search. None when attn saves none and has none.
    async fn forget_said(&self, named: &str, profile: &str) -> Result<Option<usize>, String> {
        let said = self.store.said();
        if !self.tells_of_messages() && !said.exists().await {
            return Ok(None);
        }
        let sessions = self.sessions_forgotten_with(named, profile).await?;
        if sessions.is_empty() {
            return Ok(None);
        }
        let deleted = said.forget(sessions, self.clock.wall()).await;
        let deleted = deleted.map_err(|err| format!("delete the saved messages: {err}"))?;
        Ok((deleted > 0 || self.tells_of_messages()).then_some(deleted))
    }

    /// Deletes the saved messages first, so that they go also when something keeps attn's copy of the conversation.
    async fn forget_conversation(
        self: &Arc<Self>,
        named: &str,
        unlink_letters: bool,
        profile: &str,
    ) -> Forget {
        let _keeping = self.conversations.keeping.lock().await;
        let found = match self.resolve_kept_conversation(named).await {
            Err(Unresolved::Because(err)) => return (None, Err(err)),
            found => found,
        };
        let deleted = match self.forget_said(named, profile).await {
            Ok(deleted) => deleted,
            Err(err) => return (None, Err(err)),
        };
        let (result, outcome) = match found {
            Ok((key, session)) => self.forget_copy(key, &session, unlink_letters).await,
            Err(none) => (None, Err(Refused::NoCopy(none.text()))),
        };
        let mut result = result.or_else(|| deleted.map(|_| Default::default()));
        if let Some(result) = &mut result {
            result.deleted_messages = deleted.and_then(|deleted| i64::try_from(deleted).ok());
            result.had_no_copy = matches!(outcome, Err(Refused::NoCopy(_))).then_some(true);
        }
        let outcome = match (outcome, deleted) {
            (Ok(()), _) => Ok(()),
            (Err(Refused::NoCopy(_)), Some(_)) => Ok(()),
            (Err(err), Some(deleted)) if deleted > 0 => Err(format!(
                "{}; its messages are deleted from the search",
                err.text()
            )),
            (Err(err), _) => Err(err.text()),
        };
        (result, outcome)
    }

    async fn forget_copy(
        self: &Arc<Self>,
        key: ConversationKey,
        session: &SessionID,
        unlink_letters: bool,
    ) -> (Option<KeptConversationForgetResult>, Result<(), Refused>) {
        let profile = self.session_profile_owner(session.as_str()).await;
        let mut done = Forgotten {
            key,
            unlinked: Vec::new(),
            unlinking: false,
            forgotten: false,
        };
        let outcome = self.forget_kept_copy(&mut done, unlink_letters).await;
        if done.forgotten || !done.unlinked.is_empty() {
            if done.forgotten {
                self.announce_committed().await;
            } else {
                #[expect(
                    clippy::disallowed_methods,
                    reason = "letters were unlinked, but the write that forgets the conversation failed"
                )]
                self.publish_fact(CONVERSATION_KEPT_CHANGED, &done.key.resume_id)
                    .await;
            }
            self.queue_conversation_keep_for(&profile).await;
        }
        let outcome = match outcome {
            Err(Refused::Preempted) => {
                let resume_id = &done.key.resume_id;
                let retry = format!(
                    "garden reference changes are in progress; retry forgetting conversation {resume_id}"
                );
                return (None, Err(Refused::Because(retry)));
            }
            Err(Refused::Because(err)) if done.unlinking => {
                Err(Refused::Because(done.with_what_was_unlinked(&err)))
            }
            outcome => outcome,
        };
        let result = KeptConversationForgetResult {
            unlinked_crew_letters: done.unlinked,
            ..KeptConversationForgetResult::default()
        };
        (Some(result), outcome)
    }

    async fn forget_kept_copy(
        &self,
        done: &mut Forgotten,
        unlink_letters: bool,
    ) -> Result<(), Refused> {
        let _seeds_stay = self.lock_garden_roles().await;
        let maintenance = &self.repositories.maintenance;
        let background = CancelCtx::background();
        let removal = maintenance.try_automatic_removal(&background);
        let _protection = removal
            .await
            .map_err(|err| match err.ended_by(CLEANUP_PREEMPTED) {
                true => Refused::Preempted,
                false => Refused::Because(err.to_string()),
            })?;
        let ConversationKey { agent, resume_id } = done.key.clone();
        let seeds = self.conversation_seed_references().await?;
        if let Some(seeds) = seeds.get(&done.key) {
            let names = seeds.iter();
            let names = names.map(|seed| format!("{} ({})", seed.slug, seed.id));
            let mut names: Vec<String> = names.collect();
            names.sort();
            return Err(format!(
                "conversation {resume_id} is kept by open seeds: {}; harvest or wither them before forgetting",
                names.join(", ")
            )
            .into());
        }
        let mut letters = self.crew_letter_references().await?;
        if let Some(unreadable) = letters.unreadable {
            return Err(format!(
                "conversation {resume_id} may be kept by crew letters that cannot be read; restore them and retry: {unreadable}"
            )
            .into());
        }
        let mut letters = letters.referenced.remove(&done.key).unwrap_or_default();
        if !letters.is_empty() && !unlink_letters {
            let mut names = letter_names(&letters);
            names.sort();
            return Err(format!(
                "conversation {resume_id} is kept by crew letters: {}; to leave the letters and delete their transcript, rerun with --unlink-crew-letters",
                names.join(", ")
            )
            .into());
        }
        let kept = self.store.kept_conversation(&agent, &resume_id).await;
        if kept.is_none_or(|kept| kept.deleted_at.is_some()) {
            let none = format!("attn has no live copy of conversation {resume_id} to forget");
            return Err(Refused::NoCopy(none));
        }
        letters.sort_by(|a, b| (&a.member, &a.filename).cmp(&(&b.member, &b.filename)));
        done.unlinking = !letters.is_empty();
        for letter in letters {
            self.unlink_crew_letter(&letter).await?;
            done.unlinked.push(letter);
        }
        let now = self.clock.wall();
        let facts = vec![Event::new(CONVERSATION_KEPT_CHANGED, &resume_id)];
        let forgotten = self
            .store
            .forget_kept_conversation(&agent, &resume_id, now, facts);
        forgotten.await.map_err(|err| err.to_string())?;
        done.forgotten = true;
        let removed = remove_archive(path_of(&agent, &resume_id)).await;
        Ok(removed.map_err(|err| {
            format!(
                "conversation {resume_id} is forgotten; removing its archive failed (the keep job will retry): {err}"
            )
        })?)
    }

    async fn unlink_crew_letter(&self, letter: &KeptConversationCrewLetter) -> Result<(), String> {
        let member = self
            .crew_member(&letter.member)
            .await
            .map_err(|err| err.to_string())?;
        let home = member.home_dir(&self.data_root.to_string_lossy());
        let file = format!("{}.json", letter.filename);
        let path = filepath::join(&[&home, HANDOFFS_DIR_NAME, &file]);
        files::outside(move |fs| match fs.remove_file(&path) {
            Err(err) if err.kind() != ErrorKind::NotFound => {
                let err = PathError::new("remove", &path, err);
                Err(format!("removing crew letter session record {path}: {err}"))
            }
            _ => Ok(()),
        })
        .await
    }

    async fn serve_kept_conversation_list(
        self: Arc<Self>,
        from: SocketCaller,
        m: KeptConversationListMessage,
    ) -> Response {
        let include_deleted = m.include_deleted.unwrap_or_default();
        let listed = self.kept_conversation_list(include_deleted, &from.profile);
        match listed.await {
            Ok(result) => Response {
                ok: true,
                kept_conversation_list_result: Some(result),
                ..Response::default()
            },
            Err(err) => refused(err),
        }
    }

    async fn serve_kept_conversation_keep(
        self: Arc<Self>,
        _: SocketCaller,
        m: KeptConversationKeepMessage,
    ) -> Response {
        match self.keep_conversation(&m.session_id, m.keep).await {
            Ok(()) => Response {
                ok: true,
                ..Response::default()
            },
            Err(err) => refused(err),
        }
    }

    async fn serve_kept_conversation_forget(
        self: Arc<Self>,
        from: SocketCaller,
        m: KeptConversationForgetMessage,
    ) -> Response {
        let unlink_letters = m.unlink_crew_letters.unwrap_or_default();
        match self
            .forget_conversation(&m.session_id, unlink_letters, &from.profile)
            .await
        {
            (result, Ok(())) => Response {
                ok: true,
                kept_conversation_forget_result: result,
                ..Response::default()
            },
            (_, Err(err)) => refused(err),
        }
    }

    fn refuse_kept_conversation(
        &self,
        client: &Arc<WsClient>,
        event: &str,
        request_id: &Option<String>,
        refusal: &Refusal,
    ) {
        let event = WebSocketEvent {
            event: event.into(),
            request_id: request_id.clone(),
            success: Some(false),
            error: Some(refusal.reason().into()),
            ..WebSocketEvent::default()
        };
        self.send_to_client(client, &event);
    }

    async fn answer_kept_conversation_list(
        self: Arc<Self>,
        from: From<Self>,
        m: KeptConversationListMessage,
    ) {
        let include_deleted = m.include_deleted.unwrap_or_default();
        let listed = self.kept_conversation_list(include_deleted, &from.profile);
        let (result, error) = match listed.await {
            Ok(result) => (Some(result), None),
            Err(err) => (None, Some(err)),
        };
        let event = WebSocketEvent {
            event: "kept_conversation_list_result".into(),
            request_id: m.request_id,
            success: Some(error.is_none()),
            error,
            kept_conversation_list_result: result,
            ..WebSocketEvent::default()
        };
        self.send_to_client(&from.client, &event);
    }

    async fn answer_kept_conversation_keep(
        self: Arc<Self>,
        from: From<Self>,
        m: KeptConversationKeepMessage,
    ) {
        let error = self.keep_conversation(&m.session_id, m.keep).await.err();
        let event = WebSocketEvent {
            event: "kept_conversation_keep_result".into(),
            request_id: m.request_id,
            success: Some(error.is_none()),
            error,
            ..WebSocketEvent::default()
        };
        self.send_to_client(&from.client, &event);
    }

    async fn answer_kept_conversation_forget(
        self: Arc<Self>,
        from: From<Self>,
        m: KeptConversationForgetMessage,
    ) {
        let unlink_letters = m.unlink_crew_letters.unwrap_or_default();
        let (result, outcome) = self
            .forget_conversation(&m.session_id, unlink_letters, &from.profile)
            .await;
        let event = WebSocketEvent {
            event: "kept_conversation_forget_result".into(),
            request_id: m.request_id,
            success: Some(outcome.is_ok()),
            error: outcome.err(),
            kept_conversation_forget_result: result,
            ..WebSocketEvent::default()
        };
        self.send_to_client(&from.client, &event);
    }
}

fn refused(err: String) -> Response {
    Response {
        error: Some(err),
        ..Response::default()
    }
}

pub enum Refused {
    /// Something holds the worktrees, and with them what the garden points at.
    Preempted,
    /// attn has no copy of the conversation.
    NoCopy(String),
    Because(String),
}

impl Refused {
    fn text(self) -> String {
        match self {
            Refused::Preempted => CLEANUP_PREEMPTED.into(),
            Refused::NoCopy(why) | Refused::Because(why) => why,
        }
    }
}

impl std::convert::From<String> for Refused {
    fn from(err: String) -> Refused {
        Refused::Because(err)
    }
}

impl Forgotten {
    fn with_what_was_unlinked(&self, err: &str) -> String {
        let names = letter_names(&self.unlinked);
        let removed = match &names[..] {
            [] => "none".into(),
            names => names.join(", "),
        };
        let resume_id = &self.key.resume_id;
        match self.forgotten {
            true => format!("{err}; unlinked crew letters: {removed}; letters are unchanged"),
            false => format!(
                "{err}; unlinked crew letters: {removed}; letters are unchanged and attn's copy remains; fix the error and retry `attn conversation forget conversation:{resume_id} --unlink-crew-letters`"
            ),
        }
    }
}
