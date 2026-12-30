use std::sync::Arc;
use std::time::SystemTime;

use attn_rt::golang;
use attn_store::{
    Client, HeldPhonePush, PhonePairing, PhonePushBell, PhonePushKey, Result, Secrets, Store,
    UpdateRequest, UpdateRun, UpdateRunOutpost,
};
use parking_lot::Mutex;
use serde_json::{Value, json};

use super::{Given, time, told};

fn text(given: &Value, name: &str) -> String {
    given[name].as_str().unwrap_or_default().to_string()
}

fn number(given: &Value, name: &str) -> i64 {
    given[name].as_i64().unwrap_or_default()
}

fn bytes(given: &Value, name: &str) -> Vec<u8> {
    text(given, name).into_bytes()
}

fn at(given: &Value, name: &str) -> Option<SystemTime> {
    let text = text(given, name);
    (!text.is_empty()).then(|| golang::parse_rfc3339(&text).expect("a time"))
}

pub(super) fn moment(given: &mut Given) -> SystemTime {
    given.time().unwrap_or_else(golang::zero_time)
}

fn run(run: UpdateRun) -> Value {
    json!({
        "id": run.id, "target_build": run.target_build, "install_kind": run.install_kind, "phase": run.phase,
        "outcome": run.outcome, "log_path": run.log_path, "created_at": time(run.created_at),
        "finished_at": time(run.finished_at), "requesters": run.requesters, "outposts": run.outposts,
    })
}

fn pairing(p: PhonePairing) -> Value {
    let text = |bytes: Vec<u8>| String::from_utf8_lossy(&bytes).into_owned();
    json!({
        "phone_id": p.phone_id, "profile_id": p.profile_id, "phone_sign_pub": text(p.phone_sign_pub),
        "phone_noise_pub": text(p.phone_noise_pub), "name": p.name, "created_at": time(p.created_at),
        "last_seen_at": time(p.last_seen_at),
        "push_key": p.push_key.map(|key| json!({"id": text(key.id), "key": text(key.key)})),
        "push_default": p.push_default, "push_paused": p.push_paused,
        "push_paused_until": time(p.push_paused_until), "api": p.api,
    })
}

pub(super) fn client(value: Value) -> Client {
    Client {
        id: text(&value, "ID"),
        profile_id: text(&value, "ProfileID"),
        name: text(&value, "Name"),
        kind: text(&value, "Kind"),
        created_at: text(&value, "CreatedAt"),
        ..Client::default()
    }
}

pub(super) fn set_bell(value: Value) -> PhonePushBell {
    PhonePushBell {
        profile_id: text(&value, "ProfileID"),
        device_id: text(&value, "DeviceID"),
        session_id: text(&value, "SessionID"),
        level: text(&value, "Level"),
        until: at(&value, "Until"),
    }
}

pub(super) fn pairings(listed: Vec<PhonePairing>) -> Value {
    listed.into_iter().map(pairing).collect()
}

fn bell(bell: PhonePushBell) -> Value {
    json!({
        "profile_id": bell.profile_id, "device_id": bell.device_id, "session_id": bell.session_id,
        "level": bell.level, "until": time(bell.until),
    })
}

pub(super) fn bells(listed: Vec<PhonePushBell>) -> Value {
    listed.into_iter().map(bell).collect()
}

fn held(h: HeldPhonePush) -> Value {
    json!({
        "fact": h.fact, "subject": h.subject, "kind": h.kind, "episode": h.episode,
        "turn_opened_at": time(h.turn_opened_at), "state_since": time(h.state_since),
    })
}

fn secrets(store: &Store) -> Secrets {
    Secrets::new(store.clone(), "")
}

pub async fn answer(
    store: &Store,
    heard: &Arc<Mutex<Vec<Value>>>,
    op: &str,
    given: &mut Given<'_>,
) -> Option<Result<Value>> {
    Some(match op {
        "WireHost" => told(store.wire_host(&given.text())),
        "StoredHost" => told(store.stored_host(given.take::<Option<String>>().as_deref())),
        "SelfMachine" => store.self_machine().await.and_then(told),
        "ListOutposts" => store.list_outposts().await.and_then(told),
        "AddOutpost" => {
            let (name, destination) = (given.text(), given.text());
            let hooks = given.0.by_ref().count();
            let heard = heard.clone();
            let facts = move |id: &str| {
                let hear = |_| {
                    heard.lock().push(Value::from(id));
                    attn_rt::bus::Event::default()
                };
                (0..hooks).map(hear).collect()
            };
            let added = store.add_outpost(&name, &destination, facts).await;
            added.and_then(told)
        }
        "AddReverseMachine" => {
            let (id, name) = (given.text(), given.text());
            let (host_key, daemon_id) = (given.text(), given.text());
            let added = store
                .add_reverse_machine(&id, &name, &host_key, &daemon_id, given.facts())
                .await;
            added.and_then(told)
        }
        "SetMachineGroups" => {
            let (id, groups) = (given.text(), given.take());
            let set = store
                .set_machine_groups(&id, groups, given.facts(), Default::default())
                .await;
            set.and_then(told)
        }
        "PinOutpost" => {
            let (id, machine_id) = (given.text(), given.text());
            let (host_key, daemon_id) = (given.text(), given.text());
            let pinned = store
                .pin_outpost(&id, &machine_id, &host_key, &daemon_id, given.facts())
                .await;
            pinned.and_then(told)
        }
        "SetOutpostIdentity" => {
            let (id, home, projects) = (given.text(), given.text(), given.text());
            let set = store
                .set_outpost_identity(&id, &home, &projects, given.facts())
                .await;
            set.and_then(told)
        }
        "SetOutpostProjectsDirectory" => {
            let (id, folder) = (given.text(), given.text());
            let set = store
                .set_outpost_projects_directory(&id, &folder, given.facts())
                .await;
            set.and_then(told)
        }
        "SetOutpostPlatform" => store
            .set_outpost_platform(&given.text(), &given.text())
            .await
            .and_then(told),
        "ClearOutpostPins" => {
            let id = given.text();
            let cleared = store.clear_outpost_pins(&id, given.facts()).await;
            cleared.and_then(told)
        }
        "DeleteOutpost" => {
            let id = given.text();
            let deleted = store
                .delete_outpost(&id, given.facts(), Default::default())
                .await;
            deleted.and_then(told)
        }

        "Clients" => {
            let listed = store
                .across_profiles("play")
                .clients(&given.text(), &given.text())
                .await;
            listed.and_then(told)
        }
        "AddClient" => {
            let client = client(given.take());
            let token = given.text();
            let added = store
                .across_profiles("play")
                .add_client(client, &token, given.facts())
                .await;
            added.and_then(told)
        }
        "ClientNameTaken" => store
            .across_profiles("play")
            .client_name_taken(&given.text(), &given.text())
            .await
            .and_then(told),
        "UsePairedSender" => {
            let (token, used) = (given.text(), moment(given));
            store.use_paired_sender(&token, used).await.and_then(told)
        }
        "UseClient" => {
            let (token, kind, used) = (given.text(), given.text(), moment(given));
            store.use_client(&token, &kind, used).await.and_then(told)
        }
        "RevokeClient" => {
            let (profile, client, kind) = (given.text(), given.text(), given.text());
            let revoked = store
                .across_profiles("play")
                .revoke_client(&profile, &client, &kind, given.facts())
                .await;
            revoked.and_then(told)
        }
        "RevokeAllClients" => {
            let (profile, kind) = (given.text(), given.text());
            let revoked = store
                .across_profiles("play")
                .revoke_all_clients(&profile, &kind, given.facts())
                .await;
            revoked.and_then(told)
        }
        "DeleteClient" => {
            let (profile, client) = (given.text(), given.text());
            let deleted = store
                .across_profiles("play")
                .delete_client(&profile, &client, given.facts())
                .await;
            deleted.and_then(told)
        }
        "ClientName" => store
            .client_name(&given.text())
            .await
            .and_then(|name| told((name.clone().unwrap_or_default(), name.is_some()))),
        "ClientTokenLive" => store
            .client_token_live(&given.text(), &given.text())
            .await
            .and_then(told),
        "HasPairedSenders" => store.has_paired_senders().await.and_then(told),

        "PhonePairings" => store
            .across_profiles("play")
            .phone_pairings()
            .await
            .map(pairings),
        "ActivePhonePairings" => {
            let now = moment(given);
            store
                .across_profiles("play")
                .active_phone_pairings(now)
                .await
                .map(pairings)
        }
        "PhonePairingsForProfile" => store
            .across_profiles("play")
            .phone_pairings_for_profile(&given.text())
            .await
            .map(pairings),
        "ActivePhonePairingsForProfile" => {
            let (profile, now) = (given.text(), moment(given));
            let listed = store
                .across_profiles("play")
                .active_phone_pairings_for_profile(&profile, now)
                .await;
            listed.map(pairings)
        }
        "SetPhonePairingPushPrefs" => {
            let (phone, profile, level) = (given.text(), given.text(), given.text());
            let (paused, until) = (given.take(), given.time());
            let set = store
                .across_profiles("play")
                .set_phone_pairing_push_prefs(
                    &phone,
                    &profile,
                    &level,
                    paused,
                    until,
                    given.facts(),
                )
                .await;
            set.and_then(told)
        }
        "AddPhonePairing" => {
            let value: Value = given.take();
            let added = PhonePairing {
                phone_id: text(&value, "PhoneID"),
                profile_id: text(&value, "ProfileID"),
                phone_sign_pub: bytes(&value, "PhoneSignPub"),
                phone_noise_pub: bytes(&value, "PhoneNoisePub"),
                name: text(&value, "Name"),
                created_at: at(&value, "CreatedAt"),
                ..PhonePairing::default()
            };
            store.add_phone_pairing(added).await.and_then(told)
        }
        "SetPhonePairingAPI" => {
            let (phone, profile) = (given.text(), given.text());
            let set = store.set_phone_pairing_api(&phone, &profile, given.take());
            set.await.and_then(told)
        }
        "PhonePushKey" => {
            let (phone, profile) = (given.text(), given.text());
            let value: Value = given.take();
            let fresh = PhonePushKey {
                id: bytes(&value, "ID"),
                key: bytes(&value, "Key"),
            };
            let kept = store.phone_push_key(&phone, &profile, fresh).await;
            let text = |bytes: Vec<u8>| String::from_utf8_lossy(&bytes).into_owned();
            kept.map(|kept| json!({"id": text(kept.id), "key": text(kept.key)}))
        }
        "TouchPhonePairing" => {
            let (phone, profile, seen) = (given.text(), given.text(), moment(given));
            let touched = store
                .touch_phone_pairing(&phone, &profile, seen, given.facts())
                .await;
            touched.and_then(told)
        }
        "RemovePhonePairing" => {
            let (phone, profile) = (given.text(), given.text());
            let removed = store
                .across_profiles("play")
                .remove_phone_pairing(&phone, &profile, given.facts())
                .await;
            removed.and_then(told)
        }

        "SetPhonePushBell" => store
            .across_profiles("play")
            .set_phone_push_bell(set_bell(given.take()), Vec::new())
            .await
            .and_then(told),
        "ClearPhonePushBell" => store
            .across_profiles("play")
            .clear_phone_push_bell(&given.text(), &given.text(), &given.text(), Vec::new())
            .await
            .and_then(told),
        "LivePhonePushBells" => {
            let (profile, now) = (given.text(), moment(given));
            store
                .across_profiles("play")
                .live_phone_push_bells(&profile, now)
                .await
                .map(bells)
        }
        "LiveSessionPhonePushBells" => {
            let (profile, session, now) = (given.text(), given.text(), moment(given));
            let live = store
                .across_profiles("play")
                .live_session_phone_push_bells(&profile, &session, now);
            live.await.map(bells)
        }
        "LiveAllPhonesSessionBells" => {
            let now = moment(given);
            let live = store.live_all_phones_session_bells(now).await;
            live.map(|live| {
                let live = live.into_iter();
                live.map(|(session, found)| (session.to_string(), bell(found)))
                    .collect()
            })
        }

        "RecordSentPhonePush" => {
            let value: Value = given.take();
            let sent = attn_store::SentPhonePush {
                id: text(&value, "ID"),
                profile_id: text(&value, "ProfileID"),
                session_id: text(&value, "SessionID"),
                phone_id: text(&value, "PhoneID"),
                sent_at_ms: number(&value, "SentAtMs"),
                inline_reply: value["InlineReply"].as_bool().unwrap_or_default(),
            };
            store.record_sent_phone_push(sent).await.and_then(told)
        }
        "SentPhonePushesForID" => store
            .sent_phone_pushes_for_id(&given.text())
            .await
            .and_then(told),
        "SentSessionPhonePushes" => store.sent_session_phone_pushes().await.and_then(told),
        "DeleteSentPhonePush" => store
            .delete_sent_phone_push(&given.text(), &given.text(), &given.text())
            .await
            .and_then(told),
        "PruneSentPhonePushesBefore" => store
            .prune_sent_phone_pushes_before(given.take())
            .await
            .and_then(told),

        "HeldPhonePushes" => store
            .held_phone_pushes()
            .await
            .map(|listed| listed.into_iter().map(held).collect()),
        "HoldPhonePush" => {
            let value: Value = given.take();
            let waits = HeldPhonePush {
                fact: text(&value, "Fact"),
                subject: text(&value, "Subject"),
                kind: text(&value, "Kind"),
                episode: text(&value, "Episode"),
                turn_opened_at: at(&value, "TurnOpenedAt"),
                state_since: at(&value, "StateSince"),
            };
            store.hold_phone_push(waits).await.and_then(told)
        }
        "ForgetHeldPhonePush" => store
            .forget_held_phone_push(&given.text(), &given.text())
            .await
            .and_then(told),
        "ForgetHeldPhonePushes" => store.forget_held_phone_pushes().await.and_then(told),

        "Secret" => secrets(store).secret(&given.text()).await.and_then(told),
        "SetSecret" => secrets(store)
            .set_secret(&given.text(), &given.text())
            .await
            .and_then(told),
        "KeychainDaemonID" => told(secrets(store).keychain_daemon_id()),

        "CreateUpdateRun" => {
            let (id, kind, phase, log) = (given.text(), given.text(), given.text(), given.text());
            let now = moment(given);
            let created = store.create_update_run(&id, &kind, &phase, &log, now).await;
            created.map(run)
        }
        "SetUpdateRunPhase" => store
            .set_update_run_phase(&given.text(), &given.text(), Vec::new())
            .await
            .and_then(told),
        "SetUpdateRunTarget" => store
            .set_update_run_target(&given.text(), &given.text())
            .await
            .and_then(told),
        "FinishUpdateRun" => {
            let (id, phase, outcome) = (given.text(), given.text(), given.text());
            let now = moment(given);
            let finished = store
                .finish_update_run(&id, &phase, &outcome, now, Vec::new())
                .await;
            finished.and_then(told)
        }
        "LatestUpdateRun" => store
            .latest_update_run()
            .await
            .map(|latest| latest.map_or(Value::Null, run)),
        "SetUpdateRunOutpost" => {
            let id = given.text();
            let value: Value = given.take();
            let outpost = UpdateRunOutpost {
                id: text(&value, "ID"),
                name: text(&value, "Name"),
                role: text(&value, "Role"),
                state: text(&value, "State"),
                detail: text(&value, "Detail"),
                build: text(&value, "Build"),
                reason: text(&value, "Reason"),
                action: text(&value, "Action"),
            };
            let set = store.set_update_run_outpost(&id, outpost, Vec::new());
            set.await.and_then(told)
        }
        "AddUpdateRequest" => {
            let value: Value = given.take();
            let request = UpdateRequest {
                id: text(&value, "ID"),
                profile_id: text(&value, "ProfileID"),
                requester: text(&value, "Requester"),
                reason: text(&value, "Reason"),
                notification_id: text(&value, "NotificationID"),
            };
            let (state, run_id) = (given.text(), given.text());
            let now = moment(given);
            let added = store.add_update_request(request, &state, &run_id, now, Vec::new());
            added.await.and_then(told)
        }
        "PendingUpdateRequests" => store.pending_update_requests().await.and_then(told),
        "AttachPendingUpdateRequests" => store
            .attach_pending_update_requests(&given.text(), Vec::new())
            .await
            .and_then(told),
        "DeclinePendingUpdateRequests" => store
            .across_profiles("play")
            .decline_pending_update_requests(&given.text())
            .await
            .and_then(told),
        _ => return None,
    })
}
