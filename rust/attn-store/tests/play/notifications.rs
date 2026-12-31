use std::time::SystemTime;

use attn_rt::golang;
use attn_store::{NotificationRecord, Result, Store, normalize_notification_severity};
use serde_json::{Value, json};

use super::{Given, told};

pub async fn answer(store: &Store, op: &str, given: &mut Given<'_>) -> Option<Result<Value>> {
    Some(match op {
        "AddNotification" => {
            let (rec, now, fact) = (record(given), at(given), first_fact(given));
            let added = store.add_notification(rec, now, &fact).await;
            added.map(|rec| shape(&rec))
        }
        "EnsureNotification" => {
            let (rec, now, fact) = (record(given), at(given), first_fact(given));
            let ensured = store.ensure_notification(rec, now, &fact).await;
            ensured.map(|(rec, added)| json!([shape(&rec), added]))
        }
        "RaiseNotification" => {
            let (rec, now, fact) = (record(given), at(given), first_fact(given));
            let raised = store.raise_notification(rec, now, &fact).await;
            raised.map(|(rec, added)| json!([shape(&rec), added]))
        }
        "ListNotifications" => {
            let listed = store
                .across_profiles("play")
                .notifications(&given.text())
                .await;
            listed.map(|listed| listed.iter().map(shape).collect())
        }
        "UnreadNotificationCount" => store
            .across_profiles("play")
            .unread_notification_count(&given.text())
            .await
            .and_then(told),
        "UnreadCriticalNotifications" => store
            .across_profiles("play")
            .unread_critical_notifications(&given.text())
            .await
            .and_then(told),
        "ResolveNotification" => {
            let (id, now, fact) = (given.text(), at(given), first_fact(given));
            let resolved = store.resolve_notification(&id, now, &fact).await;
            resolved.and_then(told)
        }
        "GetNotification" => {
            let found = store.notification(&given.text()).await;
            found.map(|found| found.as_ref().map_or(Value::Null, shape))
        }
        "MarkNotificationRead" => {
            let (profile, id) = (given.text(), given.text());
            let (now, fact) = (at(given), first_fact(given));
            let marked = store
                .across_profiles("play")
                .mark_notification_read(&profile, &id, now, &fact);
            marked.await.and_then(told)
        }
        "MarkAllNotificationsRead" => {
            let (profile, now, fact) = (given.text(), at(given), first_fact(given));
            let marked = store
                .across_profiles("play")
                .mark_all_notifications_read(&profile, now, &fact);
            marked.await.and_then(told)
        }
        _ => return None,
    })
}

pub(super) fn at(given: &mut Given<'_>) -> SystemTime {
    given.time().unwrap_or_else(golang::zero_time)
}

/// Go's firstNonEmpty of the facts that end a call.
pub(super) fn first_fact(given: &mut Given<'_>) -> String {
    let facts: Vec<&str> = given.0.by_ref().filter_map(Value::as_str).collect();
    let first = facts.into_iter().find(|fact| !fact.is_empty());
    first.unwrap_or_default().to_string()
}

fn record(given: &mut Given<'_>) -> NotificationRecord {
    let r: Value = given.take();
    let text = |name: &str| r[name].as_str().unwrap_or_default().to_string();
    NotificationRecord {
        id: text("ID"),
        kind: text("Kind"),
        severity: normalize_notification_severity(&text("Severity")),
        title: text("Title"),
        body: text("Body"),
        detail: text("Detail"),
        trigger: text("Trigger"),
        impact: text("Impact"),
        cause: text("Cause"),
        diagnostic: text("Diagnostic"),
        actions: serde_json::from_value(r["Actions"].clone()).expect("actions"),
        source_kind: text("SourceKind"),
        source_id: text("SourceID"),
        profile_id: text("ProfileID"),
        ..NotificationRecord::default()
    }
}

pub(super) fn shape(rec: &NotificationRecord) -> Value {
    let time = |at: SystemTime| match at == golang::zero_time() {
        true => Value::Null,
        false => golang::sortable(at).into(),
    };
    json!({
        "id": rec.id, "kind": rec.kind, "severity": rec.severity.as_str(), "title": rec.title,
        "body": rec.body, "detail": rec.detail, "trigger": rec.trigger, "impact": rec.impact,
        "cause": rec.cause, "diagnostic": rec.diagnostic,
        "actions": rec.actions.clone().unwrap_or_default(), "source_kind": rec.source_kind,
        "source_id": rec.source_id, "profile_id": rec.profile_id,
        "created_at": time(rec.created_at), "read_at": time(rec.read_at),
    })
}
