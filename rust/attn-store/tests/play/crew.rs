use std::sync::Arc;
use std::time::SystemTime;

use attn_documents::bot::{Bot, Maker, Version};
use attn_foundation::who::MemberKey;
use attn_protocol::Session;
use attn_rt::docstore::{self, Change, Write, Written};
use attn_rt::golang::{self};
use attn_store::{
    AddVentError, Artifact, ArtifactOwner, ArtifactPublish, BotChange, BotSaved, CrewHomeMove,
    CrewIdentity, CrewRetireFacts, Result, StartedConversation, Store, StoreError,
    StoredAttachment, Vent,
};
use parking_lot::Mutex;
use serde_json::{Value, json};

use super::activity::reread;
use super::{Given, time, told};

fn failed(err: impl std::fmt::Display) -> StoreError {
    StoreError::new(err.to_string())
}

fn text(given: &Value, name: &str) -> String {
    given[name].as_str().unwrap_or_default().to_string()
}

fn number(given: &Value, name: &str) -> i64 {
    given[name].as_i64().unwrap_or_default()
}

fn moment(given: &Value, name: &str) -> Option<SystemTime> {
    golang::parse_rfc3339(&text(given, name))
}

pub(super) fn new_member(member: Value) -> CrewIdentity {
    CrewIdentity {
        key: text(&member, "Key"),
        profile_id: text(&member, "ProfileID"),
        name: text(&member, "Name"),
        ..CrewIdentity::default()
    }
}

pub(super) fn bot_change(asked: Value) -> BotChange {
    let part = |name: &str| asked[name].as_str().map(str::to_string);
    BotChange {
        name: part("Name"),
        description: part("Description"),
        instructions: part("Instructions"),
        by: Maker::read(&text(&asked, "By")),
    }
}

pub(super) fn saved_bot(saved: BotSaved) -> Value {
    json!({
        "bot": bot(saved.bot), "written": saved.written,
        "versions": saved.versions.into_iter().map(version).collect::<Vec<_>>(),
    })
}

pub(super) fn given_attachment(asked: Value) -> StoredAttachment {
    StoredAttachment {
        profile_id: text(&asked, "ProfileID"),
        owner: serde_json::from_value(asked["Owner"].clone()).unwrap(),
        attachment: serde_json::from_value(asked["Attachment"].clone()).unwrap(),
        state: text(&asked, "State"),
    }
}

pub(super) fn vent(vent: Vent) -> Value {
    json!({
        "id": vent.id, "profile_id": vent.profile_id, "session_id": vent.session_id,
        "kind": vent.kind, "turn": vent.turn, "text": vent.text, "context": vent.context,
        "created_at": time(vent.created_at), "withdrawn_at": time(vent.withdrawn_at),
        "dismissed_at": time(vent.dismissed_at), "planted_seed_id": vent.planted_seed_id,
        "queued": vent.queued, "sent_at": time(vent.sent_at),
    })
}

pub(super) fn vents(vents: Vec<Vent>) -> Value {
    vents.into_iter().map(vent).collect()
}

fn given_vent(given: &mut Given<'_>) -> Vent {
    let given: Value = given.take();
    Vent {
        id: text(&given, "ID"),
        profile_id: text(&given, "ProfileID"),
        session_id: attn_protocol::SessionID::new(text(&given, "SessionID")),
        kind: attn_protocol::VentKind::from_wire(text(&given, "Kind")),
        turn: text(&given, "Turn"),
        text: text(&given, "Text"),
        context: serde_json::from_value(given["Context"].clone()).unwrap_or_default(),
        created_at: moment(&given, "CreatedAt"),
        ..Vent::default()
    }
}

fn identity(member: CrewIdentity) -> Value {
    json!({
        "key": member.key, "profile_id": member.profile_id, "name": member.name,
        "retired": member.retired, "chief": member.chief,
    })
}

pub(super) fn bot(bot: Bot) -> Value {
    json!({
        "id": bot.id, "profile_id": bot.profile_id, "name": bot.name,
        "description": bot.description, "description_version": bot.description_version,
        "instructions": bot.instructions, "instructions_version": bot.instructions_version,
        "folder": bot.folder, "session_id": bot.session_id,
        "last_line": bot.last_line,
    })
}

pub(super) fn bots(bots: Vec<Bot>) -> Value {
    bots.into_iter().map(bot).collect()
}

pub(super) fn version(version: Version) -> Value {
    json!({
        "what": version.what, "version": version.version, "title": version.title,
        "text": version.text, "restored_from": version.restored_from, "saved_at": version.saved_at,
        "made_by": version.made_by.map_or("", Maker::as_str),
    })
}

pub(super) fn artifact(artifact: Artifact) -> Value {
    let versions: Vec<Value> = artifact
        .versions
        .into_iter()
        .map(|version| {
            json!({
                "version": version.version, "sha256": version.sha256, "bytes": version.bytes,
                "states": version.states, "width": version.width,
                "published_by": version.published_by,
                "published_at": time(Some(version.published_at)),
            })
        })
        .collect();
    json!({
        "id": artifact.id, "profile_id": artifact.profile_id,
        "owner": {"seed_id": artifact.owner.seed_id, "session_id": artifact.owner.session_id},
        "name": artifact.name, "created_at": time(Some(artifact.created_at)),
        "withdrawn_at": time(artifact.withdrawn_at), "versions": versions,
    })
}

pub(super) fn owner(given: &Value) -> ArtifactOwner {
    ArtifactOwner {
        seed_id: text(given, "SeedID"),
        session_id: text(given, "SessionID"),
    }
}

fn publishing(given: &mut Given<'_>) -> ArtifactPublish {
    let given: Value = given.take();
    ArtifactPublish {
        new_id: text(&given, "NewID"),
        profile_id: text(&given, "ProfileID"),
        owner: owner(&given["Owner"]),
        name: text(&given, "Name"),
        sha256: text(&given, "SHA256"),
        bytes: number(&given, "Bytes"),
        states: serde_json::from_value(given["States"].clone()).unwrap(),
        width: number(&given, "Width"),
        by: text(&given, "By"),
        at: moment(&given, "At").expect("a time"),
    }
}

pub(super) fn stored(stored: StoredAttachment) -> Value {
    json!({
        "profile_id": stored.profile_id, "owner": stored.owner,
        "attachment": stored.attachment, "state": stored.state,
    })
}

pub(super) fn all_stored(attachments: Vec<StoredAttachment>) -> Value {
    attachments.into_iter().map(stored).collect()
}

fn written(written: Vec<Written>) -> Value {
    written
        .into_iter()
        .map(|w| json!({"rev": w.rev, "seq": w.seq, "changed": w.changed}))
        .collect()
}

fn home_move(given: &mut Given<'_>) -> CrewHomeMove {
    let given: Value = given.take();
    let commits = given["documents"].as_array().cloned().unwrap_or_default();
    let documents = commits
        .iter()
        .map(|commit| {
            let write = &commit["write"];
            Write {
                namespace: text(&write["schema"], "namespace"),
                collection: text(&write["schema"], "collection"),
                id: text(write, "id"),
                change: match write["delete"].as_bool() {
                    Some(true) => Change::Delete,
                    _ => Change::Put(text(write, "body")),
                },
                expected: write["expected"].as_i64(),
            }
        })
        .collect();
    CrewHomeMove {
        documents,
        from: text(&given, "from"),
        to: text(&given, "to"),
    }
}

fn documented<T>(done: docstore::Result<T>) -> Result<T> {
    done.map_err(failed)
}

pub async fn answer(
    store: &Store,
    heard: &Arc<Mutex<Vec<Value>>>,
    op: &str,
    given: &mut Given<'_>,
) -> Option<Result<Value>> {
    if let Some(answer) = vent_answer(store, op, given).await {
        return Some(answer);
    }
    if let Some(answer) = member_answer(store, op, given).await {
        return Some(answer);
    }
    if let Some(answer) = bot_answer(store, op, given).await {
        return Some(answer);
    }
    if let Some(answer) = artifact_answer(store, heard, op, given).await {
        return Some(answer);
    }
    attachment_answer(store, op, given).await
}

async fn vent_answer(store: &Store, op: &str, given: &mut Given<'_>) -> Option<Result<Value>> {
    Some(match op {
        "AddVent" => {
            let added = store.add_vent(given_vent(given), given.facts()).await;
            match added {
                Ok(()) => Ok(Value::Null),
                Err(AddVentError::Store(err)) => Err(err),
                Err(taken) => Err(failed(taken)),
            }
        }
        "WithdrawVent" => {
            let (session, id) = (attn_protocol::SessionID::new(given.text()), given.text());
            let at = given.time().expect("a time");
            let withdrawn = store.withdraw_vent(&session, &id, at, given.facts()).await;
            withdrawn.and_then(told)
        }
        "SetVentDismissed" => {
            let (id, dismissed) = (given.text(), given.take());
            let at = given.time().expect("a time");
            let set =
                store
                    .across_profiles("play")
                    .set_vent_dismissed(&id, dismissed, at, given.facts());
            set.await.and_then(told)
        }
        "SetVentKind" => {
            let (id, kind) = (given.text(), given.text());
            let set = store
                .across_profiles("play")
                .set_vent_kind(&id, &kind, given.facts())
                .await;
            set.and_then(told)
        }
        "SetVentPlanted" => {
            let (id, seed) = (given.text(), given.text());
            let set = store
                .across_profiles("play")
                .set_vent_planted(&id, &seed, given.facts())
                .await;
            set.and_then(told)
        }
        "ClearVentPlanted" => {
            let (id, seed) = (given.text(), given.text());
            let cleared = store
                .across_profiles("play")
                .clear_vent_planted(&id, &seed, given.facts())
                .await;
            cleared.and_then(told)
        }
        "Vent" => store
            .across_profiles("play")
            .vent(&given.text())
            .await
            .map(vent),
        "Vents" => store.vents(&given.text()).await.map(vents),
        "PruneVents" => {
            let before = given.time().expect("a time");
            let fact = first_name(given);
            store.prune_vents(before, &fact).await.map(vents)
        }
        "DeleteDismissedVents" => {
            let profile = given.text();
            let fact = first_name(given);
            let deleted = store
                .across_profiles("play")
                .delete_dismissed_vents(&profile, &fact)
                .await;
            deleted.map(vents)
        }
        "QueueVentRecord" => {
            let id = given.text();
            let record = reread(&given.take::<Value>());
            let queued = store.queue_vent_record(&id, record, given.take(), given.facts());
            queued.await.and_then(told)
        }
        "UnqueueVentRecord" => {
            let id = given.text();
            let unqueued = store.unqueue_vent_record(&id, given.facts()).await;
            unqueued.and_then(told)
        }
        _ => return None,
    })
}

pub(super) fn first_name(given: &mut Given<'_>) -> String {
    let names: Vec<String> = given
        .0
        .by_ref()
        .map(|name| name.as_str().unwrap().into())
        .collect();
    names
        .into_iter()
        .find(|name| !name.is_empty())
        .unwrap_or_default()
}

async fn member_answer(store: &Store, op: &str, given: &mut Given<'_>) -> Option<Result<Value>> {
    Some(match op {
        "CrewIdentities" => store.crew_identities().await.map(|members| {
            members
                .into_iter()
                .map(|(key, member)| (key, identity(member)))
                .collect()
        }),
        "CrewProfile" => store.crew_profile(&given.text()).await.and_then(told),
        "EnsureCrewMember" => {
            let (key, profile) = (given.text(), given.text());
            let ensured = store.ensure_crew_member(&key, &profile).await;
            ensured.map(identity)
        }
        "CreateCrewMember" => {
            let member = new_member(given.take());
            let created = store.across_profiles("play").create_crew_member(
                member,
                Vec::new(),
                SystemTime::UNIX_EPOCH,
                Vec::new(),
            );
            created.await.and_then(told)
        }
        "ProfileChiefMembers" => store.profile_chief_members().await.and_then(told),
        "CreateChiefMember" => {
            let (profile, key) = (given.text(), given.text());
            let created = store.create_chief_member(&profile, &key).await;
            created.and_then(told)
        }
        "StartChiefOnOwnDesktop" => {
            let key = given.text();
            let started = store.start_chief_on_own_desktop(&key).await;
            started.and_then(told)
        }
        "RetireCrewMember" => {
            let key = MemberKey::parse(&given.text()).expect("a member key");
            let at = given.time().expect("a time");
            let facts = given.0.by_ref().next().map(|facts| CrewRetireFacts {
                updated: text(facts, "Updated"),
                ask_closed: text(facts, "AskClosed"),
            });
            let retired = store.retire_crew_member(&key, at, facts, None).await;
            retired.map(|retired| {
                json!({
                    "already_retired": retired.already_retired,
                    "removed_watches": retired.removed_watches,
                    "closed_asks": retired.closed_asks,
                })
            })
        }
        "RestoreCrewMember" => {
            let key = given.text();
            let restored = store.restore_crew_member(&key, given.facts());
            restored.await.and_then(told)
        }
        "RenameCrewMember" => {
            let (key, name) = (given.text(), given.text());
            let renamed = store.rename_crew_member(&key, &name, given.facts());
            renamed.await.and_then(told)
        }
        "HomeSessionsInDirectory" => store
            .home_sessions_in_directory(&given.text())
            .await
            .and_then(told),
        "MoveCrewHome" => {
            let home = home_move(given);
            let now = given.time().expect("a time");
            let moved = store.move_crew_home(home, now, given.facts());
            documented(moved.await).map(written)
        }
        "RenameCrewMemberMovingHome" => {
            let (key, name) = (given.text(), given.text());
            let home = home_move(given);
            let now = given.time().expect("a time");
            let renamed =
                store.rename_crew_member_moving_home(&key, &name, home, now, given.facts());
            documented(renamed.await).map(|(previous, done)| json!([previous, written(done)]))
        }
        "MemberLatestSession" => store
            .member_latest_session(&given.text())
            .await
            .and_then(told),
        "RecordMemberSession" => {
            let (key, session) = (given.text(), attn_protocol::SessionID::new(given.text()));
            let recorded = store.record_member_session(&key, &session);
            recorded.await.and_then(told)
        }
        "SessionMemberKey" => store
            .session_member_key(&attn_protocol::SessionID::new(given.text()))
            .await
            .and_then(told),
        "CommitAdoption" => {
            let asked: Value = given.take();
            let started = StartedConversation {
                id: attn_protocol::SessionID::new(text(&asked, "ID")),
                parent: attn_protocol::SessionID::new(text(&asked, "Parent")),
                conversation: text(&asked, "Conversation"),
                harness_title: text(&asked, "HarnessTitle"),
                reopen: asked["Reopen"].as_bool().unwrap_or_default(),
                can_reopen: None,
            };
            let outcome = store.commit_started_conversation(started).await;
            outcome.map(|outcome| {
                json!({
                    "session": outcome.session, "created": outcome.created,
                    "reopened": outcome.reopened,
                })
            })
        }
        "RecordAdoptedTitle" => {
            let (id, title) = (attn_protocol::SessionID::new(given.text()), given.text());
            store.record_started_title(&id, &title).await.and_then(told)
        }
        _ => return None,
    })
}

async fn bot_answer(store: &Store, op: &str, given: &mut Given<'_>) -> Option<Result<Value>> {
    Some(match op {
        "Bots" => store
            .across_profiles("play")
            .bots(&given.text())
            .await
            .map(bots),
        "AllBots" => store.all_bots().await.map(bots),
        "BotOfSession" => {
            let found = store
                .bot_of_session(&attn_protocol::SessionID::new(given.text()))
                .await;
            found.map(|found| {
                let known = found.is_some();
                json!([bot(found.unwrap_or_default()), known])
            })
        }
        "AddBotChat" => {
            let session: Session = given.take();
            let asked: Value = given.take();
            let added = Bot {
                id: text(&asked, "ID"),
                profile_id: text(&asked, "ProfileID"),
                name: text(&asked, "Name"),
                folder: text(&asked, "Folder"),
                ..Bot::default()
            };
            let id = session.id.clone();
            let chat = store.add_bot_chat(&id, added, session, given.facts()).await;
            chat.map(|_| Value::Null)
        }
        "SetBot" => {
            let id = given.text();
            let change = bot_change(given.take());
            store
                .across_profiles("play")
                .set_bot(&id, change, given.facts())
                .await
                .map(saved_bot)
        }
        "SetBotLastLine" => {
            let (session, line) = (attn_protocol::SessionID::new(given.text()), given.text());
            let set = store.set_bot_row(&session, &line, "", 0, given.facts());
            set.await.and_then(told)
        }
        "BotVersions" => store
            .across_profiles("play")
            .bot_versions(&given.text())
            .await
            .map(|versions| versions.into_iter().map(version).collect()),
        "RevertBot" => {
            let (id, what, only) = (given.text(), given.text(), given.take());
            let by = Maker::read(&given.text());
            let reverted = store
                .across_profiles("play")
                .revert_bot(&id, &what, only, by, given.facts())
                .await;
            reverted.map(|(reverted, saved)| json!([bot(reverted), version(saved)]))
        }
        _ => return None,
    })
}

async fn artifact_answer(
    store: &Store,
    heard: &Arc<Mutex<Vec<Value>>>,
    op: &str,
    given: &mut Given<'_>,
) -> Option<Result<Value>> {
    Some(match op {
        "Artifact" => store
            .across_profiles("play")
            .artifact(&given.text())
            .await
            .map(artifact),
        "LiveArtifact" => {
            let profile = given.text();
            let owner = owner(&given.take());
            let name = given.text();
            let found = store
                .across_profiles("play")
                .live_artifact(&profile, &owner, &name)
                .await;
            found.map(artifact)
        }
        "LiveArtifacts" => {
            let found = store
                .across_profiles("play")
                .live_artifacts(&given.text())
                .await;
            found.map(|found| found.into_iter().map(artifact).collect())
        }
        "PublishArtifact" => {
            let publishing = publishing(given);
            given.hook();
            let fact = given.event();
            let heard = heard.clone();
            let keep = move |id: &str| {
                heard.lock().push(json!(id));
                Ok(())
            };
            let published = store.publish_artifact(publishing, keep, move |_| fact);
            published
                .await
                .map(|(published, unchanged)| json!([artifact(published), unchanged]))
        }
        "WithdrawArtifact" => {
            let id = given.text();
            let at = given.time().expect("a time");
            let fact = given.event();
            let withdrawn = store.withdraw_artifact(&id, at, move |_| fact).await;
            withdrawn.map(artifact)
        }
        _ => return None,
    })
}

async fn attachment_answer(
    store: &Store,
    op: &str,
    given: &mut Given<'_>,
) -> Option<Result<Value>> {
    Some(match op {
        "Attachment" => {
            let found = store
                .across_profiles("play")
                .attachment(&given.text())
                .await;
            found.map(|found| found.map_or(Value::Null, stored))
        }
        "SaveAttachment" => store
            .across_profiles("play")
            .save_attachment(given_attachment(given.take()))
            .await
            .and_then(told),
        "AttachmentsIn" => {
            let states: Vec<String> = given
                .0
                .by_ref()
                .map(|s| s.as_str().unwrap().into())
                .collect();
            let states: Vec<&str> = states.iter().map(String::as_str).collect();
            store.attachments_in(&states).await.map(all_stored)
        }
        "DiscardedAttachmentsOf" => {
            let kind = given.text();
            let owners: Option<Vec<String>> = given.take();
            let owners = owners.unwrap_or_default();
            let found = store.discarded_attachments_of(&kind, &owners).await;
            found.map(all_stored)
        }
        "AttachmentsOwnedBy" => {
            let (profile, owner) = (given.text(), given.take());
            let found = store
                .across_profiles("play")
                .attachments_owned_by(&profile, &owner)
                .await;
            found.map(all_stored)
        }
        "GiveAttachment" => {
            let (id, owner) = (given.text(), given.take());
            store
                .across_profiles("play")
                .give_attachment(&id, &owner)
                .await
                .and_then(told)
        }
        "ForgetAttachment" => store.forget_attachment(&given.text()).await.and_then(told),
        "OwnedAttachments" => {
            let (profile, owner) = (given.text(), given.take());
            let found = store.owned_attachments(&profile, &owner).await;
            found.and_then(told)
        }
        _ => return None,
    })
}
