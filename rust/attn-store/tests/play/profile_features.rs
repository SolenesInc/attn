use attn_foundation::who::Party;
use attn_store::{ProfileStore, Result, Store};
use serde_json::{Value, json};

use super::activity::{self, address};
use super::automations::{self, changed_fact, definition, listed, one};
use super::crew::{self, first_name, saved_bot, vent};
use super::{Given, asks, delegations, machines, notifications, told};

pub async fn answer(store: &Store, op: &str, given: &mut Given<'_>) -> Option<Result<Value>> {
    let op = op.strip_prefix("ForProfile.")?;
    let of = store.for_profile(&given.text());
    Some(match op {
        "GetAsk" => of.get_ask(&given.text()).await.map(asks::told_ask),
        "GetOpenAsk" => of.get_open_ask(&given.text()).await.map(asks::told_ask),
        "OpenAsksFrom" => of.open_asks_from(&given.text()).await.map(asks::told_asks),
        "ReplyToAsk" => {
            let (id, reply) = (given.text(), given.take());
            let answer = asks::item(&given.take());
            let when = asks::at(given);
            let replied = of.reply_to_ask(&id, reply, answer, when, given.facts());
            replied.await.and_then(told)
        }
        "ReplyToAskWithNote" => {
            let (id, reply) = (given.text(), given.take());
            let answer = asks::item(&given.take());
            let beside = asks::note(given);
            let extra = given.facts();
            let replied = of.reply_to_ask_with_note(&id, reply, answer, beside, extra);
            replied.await.map(asks::written)
        }
        "CloseAsk" => {
            let id = given.text();
            of.close_ask(&id, given.facts()).await.and_then(told)
        }
        "AmendAsk" => {
            let (id, amended) = (given.text(), asks::amendment(given.take()));
            of.amend_ask(&id, amended, given.facts())
                .await
                .and_then(told)
        }
        "OpenWaitsTendedBy" => {
            let tender = Party::parse(&given.text()).expect("a party");
            of.open_waits_tended_by(&tender).await.and_then(told)
        }
        op => return of_automations(&of, op, given).await,
    })
}

async fn of_automations(
    of: &ProfileStore,
    op: &str,
    given: &mut Given<'_>,
) -> Option<Result<Value>> {
    Some(match op {
        "ListAutomationDefinitions" => listed(of.automation_definitions().await, definition),
        "GetAutomationDefinition" => one(of.automation_definition(given.take()).await, definition),
        "GetAutomationDefinitionIncludingDeleted" => one(
            of.automation_definition_including_deleted(given.take())
                .await,
            definition,
        ),
        "UpsertAutomationDefinitionWithLaunch" => {
            let (id, name, spec) = (given.take(), given.text(), given.text());
            let now = automations::at(given);
            let (launch, restore): (Option<Value>, bool) = (given.take(), given.take());
            let launch = launch.map(automations::launch_setting);
            let fact = changed_fact(given);
            let written = of.upsert_automation_definition_with_launch(
                id, &name, &spec, now, launch, restore, "", &fact,
            );
            written.await.map(definition)
        }
        "SetAutomationEnabled" => {
            let (id, enabled, now) = (given.take(), given.take(), automations::at(given));
            let set = of.set_automation_enabled(id, enabled, now, given.facts());
            set.await
                .map(|(found, changed)| json!([found.map(definition), changed]))
        }
        "ListAutomationRunsWithOccurrenceKeys" => {
            let (id, limit) = (given.take(), given.take());
            let found = of.automation_runs_with_occurrence_keys(id, limit).await;
            listed(found, automations::with_key)
        }
        "GetAutomationRun" => one(of.automation_run(&given.text()).await, automations::run),
        "GetAutomationProvenanceRecord" => one(
            of.automation_provenance_record(&given.text()).await,
            automations::record,
        ),
        "GetAutomationGuardCheck" => one(
            of.automation_guard_check(given.take()).await,
            automations::guard_check,
        ),
        "GetAutomationScheduleCursor" => {
            let cursor = of.automation_schedule_cursor(given.take()).await;
            cursor.map(|at| json!([automations::maybe(at), at.is_some()]))
        }
        op => return of_records(of, op, given).await,
    })
}

async fn of_records(of: &ProfileStore, op: &str, given: &mut Given<'_>) -> Option<Result<Value>> {
    Some(match op {
        "CreateCrewMember" => {
            let created = of.create_crew_member(crew::new_member(given.take()));
            created.await.and_then(told)
        }
        "RecordCommandUsage" => of.record_command_usage(&given.text()).await.and_then(told),
        "GetCommandUsage" => of.command_usage().await.map(activity::command_usage),
        "ModelCalls" => {
            let filter = activity::model_filter(given.take());
            of.model_calls(filter).await.and_then(told)
        }
        "TaskCosts" => of.task_costs(machines::moment(given)).await.and_then(told),
        "NoticeRunCost" => of
            .notice_run_cost(machines::moment(given))
            .await
            .and_then(told),
        "AnalyticsRecords" => {
            let (stream, before, limit) = (given.text(), given.take(), given.take());
            let page = of.analytics_records(&stream, before, limit).await;
            page.map(|page| json!({"rows": activity::rows(page.rows), "waiting": page.waiting}))
        }
        "DeclinePendingUpdateRequests" => of.decline_pending_update_requests().await.and_then(told),
        "ModuleCommandRun" => {
            let found = of.module_command_run(&given.text()).await;
            found.map(|found| {
                let known = found.is_some();
                json!([activity::module_command_run(found), known])
            })
        }
        op => return of_devices(of, op, given).await,
    })
}

async fn of_devices(of: &ProfileStore, op: &str, given: &mut Given<'_>) -> Option<Result<Value>> {
    Some(match op {
        "PhonePairings" => of.phone_pairings().await.map(machines::pairings),
        "ActivePhonePairings" => of
            .active_phone_pairings(machines::moment(given))
            .await
            .map(machines::pairings),
        "SetPhonePairingPushPrefs" => {
            let (phone, level) = (given.text(), given.text());
            let (paused, until) = (given.take(), given.time());
            let facts = given.facts();
            let set = of.set_phone_pairing_push_prefs(&phone, &level, paused, until, facts);
            set.await.and_then(told)
        }
        "RemovePhonePairing" => {
            let phone = given.text();
            let removed = of.remove_phone_pairing(&phone, given.facts());
            removed.await.and_then(told)
        }
        "SetPhonePushBell" => of
            .set_phone_push_bell(machines::set_bell(given.take()), Vec::new())
            .await
            .and_then(told),
        "ClearPhonePushBell" => of
            .clear_phone_push_bell(&given.text(), &given.text(), Vec::new())
            .await
            .and_then(told),
        "LivePhonePushBells" => of
            .live_phone_push_bells(machines::moment(given))
            .await
            .map(machines::bells),
        "LiveSessionPhonePushBells" => {
            let (session, now) = (given.text(), machines::moment(given));
            let live = of.live_session_phone_push_bells(&session, now);
            live.await.map(machines::bells)
        }
        "Clients" => of.clients(&given.text()).await.and_then(told),
        "AddClient" => {
            let client = machines::client(given.take());
            let token = given.text();
            let added = of.add_client(client, &token, given.facts());
            added.await.and_then(told)
        }
        "ClientNameTaken" => of.client_name_taken(&given.text()).await.and_then(told),
        "RevokeClient" => {
            let (client, kind) = (given.text(), given.text());
            let revoked = of.revoke_client(&client, &kind, given.facts());
            revoked.await.and_then(told)
        }
        "RevokeAllClients" => {
            let kind = given.text();
            let revoked = of.revoke_all_clients(&kind, given.facts());
            revoked.await.and_then(told)
        }
        "DeleteClient" => {
            let client = given.text();
            let deleted = of.delete_client(&client, given.facts());
            deleted.await.and_then(told)
        }
        op => return of_bots_and_notices(of, op, given).await,
    })
}

async fn of_bots_and_notices(
    of: &ProfileStore,
    op: &str,
    given: &mut Given<'_>,
) -> Option<Result<Value>> {
    Some(match op {
        "Bots" => of.bots().await.map(crew::bots),
        "SetBot" => {
            let id = given.text();
            let change = crew::bot_change(given.take());
            of.set_bot(&id, change, given.facts()).await.map(saved_bot)
        }
        "RevertBot" => {
            let (id, what, only) = (given.text(), given.text(), given.take());
            let by = attn_documents::bot::Maker::read(&given.text());
            let reverted = of.revert_bot(&id, &what, only, by, given.facts()).await;
            reverted.map(|(reverted, saved)| json!([crew::bot(reverted), crew::version(saved)]))
        }
        "BotVersions" => of
            .bot_versions(&given.text())
            .await
            .map(|versions| versions.into_iter().map(crew::version).collect()),
        "ListNotifications" => {
            let listed = of.notifications().await;
            listed.map(|listed| listed.iter().map(notifications::shape).collect())
        }
        "UnreadNotificationCount" => of.unread_notification_count().await.and_then(told),
        "UnreadCriticalNotifications" => of.unread_critical_notifications().await.and_then(told),
        "MarkNotificationRead" => {
            let id = given.text();
            let (now, fact) = (notifications::at(given), notifications::first_fact(given));
            of.mark_notification_read(&id, now, &fact)
                .await
                .and_then(told)
        }
        "MarkAllNotificationsRead" => {
            let (now, fact) = (notifications::at(given), notifications::first_fact(given));
            of.mark_all_notifications_read(now, &fact)
                .await
                .and_then(told)
        }
        "ApprovalRules" => of.approval_rules().await.and_then(told),
        "RevokeApprovalRule" => of.revoke_approval_rule(&given.text()).await.and_then(told),
        op => return of_things(of, op, given).await,
    })
}

async fn of_things(of: &ProfileStore, op: &str, given: &mut Given<'_>) -> Option<Result<Value>> {
    Some(match op {
        "Vent" => of.vent(&given.text()).await.map(vent),
        "DeleteDismissedVents" => {
            let fact = first_name(given);
            of.delete_dismissed_vents(&fact).await.map(crew::vents)
        }
        "SetVentDismissed" => {
            let (id, dismissed) = (given.text(), given.take());
            let at = given.time().expect("a time");
            let set = of.set_vent_dismissed(&id, dismissed, at, given.facts());
            set.await.and_then(told)
        }
        "SetVentKind" => {
            let (id, kind) = (given.text(), given.text());
            let set = of.set_vent_kind(&id, &kind, given.facts()).await;
            set.and_then(told)
        }
        "SetVentPlanted" => {
            let (id, seed) = (given.text(), given.text());
            let set = of.set_vent_planted(&id, &seed, given.facts()).await;
            set.and_then(told)
        }
        "ClearVentPlanted" => {
            let (id, seed) = (given.text(), given.text());
            let cleared = of.clear_vent_planted(&id, &seed, given.facts()).await;
            cleared.and_then(told)
        }
        "QuickCaptureReplay" => of.quick_capture_replay(given.take()).await.and_then(told),
        "SaveQuickCapture" => {
            let msg = given.take();
            let to = address(given);
            let saved = of.save_quick_capture(msg, to, asks::at(given));
            saved.await.and_then(told)
        }
        "QuickCapture" => of.quick_capture(&given.text()).await.and_then(told),
        "QuickCaptures" => {
            let (limit, cursor) = (given.take(), given.text());
            of.quick_captures(limit, &cursor).await.and_then(told)
        }
        "Attachment" => {
            let found = of.attachment(&given.text()).await;
            found.map(|found| found.map_or(Value::Null, crew::stored))
        }
        "SaveAttachment" => of
            .save_attachment(crew::given_attachment(given.take()))
            .await
            .and_then(told),
        "GiveAttachment" => {
            let (id, owner) = (given.text(), given.take());
            of.give_attachment(&id, &owner).await.and_then(told)
        }
        "AttachmentsOwnedBy" => {
            let owner = given.take();
            of.attachments_owned_by(&owner).await.map(crew::all_stored)
        }
        "Artifact" => of.artifact(&given.text()).await.map(crew::artifact),
        "LiveArtifact" => {
            let owner = crew::owner(&given.take());
            let name = given.text();
            of.live_artifact(&owner, &name).await.map(crew::artifact)
        }
        "LiveArtifacts" => {
            let found = of.live_artifacts().await;
            found.map(|found| found.into_iter().map(crew::artifact).collect())
        }
        "DelegationOperation" => {
            let found = of.delegation_operation(&given.text()).await;
            one(found, delegations::operation)
        }
        "SetDelegationSessionRouting" => {
            let (id, session, routing) = (given.text(), given.text(), given.text());
            let set = of.set_delegation_session_routing(&id, &session, &routing);
            set.await.and_then(told)
        }
        _ => return None,
    })
}
