use std::time::SystemTime;

use attn_foundation::who::{Actor, Address};
use attn_garden::inbox::{Item, Message, PeerRecord};
use attn_protocol::{AskReference, MarkdownAnnotation};
use attn_rt::docstore::{Change, Write, Written};
use attn_rt::golang;
use attn_store::{
    Ask, AskAmendment, AskCommandRun, InboxAttempt, InboxDelivery, InboxItem, NoteBeside, Result,
    Store, StoreError,
};
use serde_json::{Value, json};

use super::{Given, time, told};

fn text(given: &Value, name: &str) -> String {
    given[name].as_str().unwrap_or_default().to_string()
}

fn moment(text: &str) -> Option<SystemTime> {
    (!text.is_empty()).then(|| golang::parse_rfc3339(text).expect("a time"))
}

/// A moment that Go's method takes, where an empty text is its zero time.
pub(super) fn at(given: &mut Given<'_>) -> SystemTime {
    given.time().unwrap_or_else(golang::zero_time)
}

fn address(text: &str) -> Address {
    Address::parse(text).unwrap_or_else(|err| panic!("{err}"))
}

fn addresses(given: &mut Given<'_>) -> Vec<Address> {
    let texts: Option<Vec<String>> = given.take();
    texts.iter().flatten().map(|text| address(text)).collect()
}

/// The rest of a call, which Go takes as variadic.
fn every_address(given: &mut Given<'_>) -> Vec<Address> {
    let rest = given.0.by_ref();
    rest.map(|text| address(text.as_str().unwrap_or_default()))
        .collect()
}

fn strings(given: &mut Given<'_>) -> Vec<String> {
    given.take::<Option<Vec<String>>>().unwrap_or_default()
}

fn references(given: &Value) -> Vec<AskReference> {
    let references: Option<Vec<AskReference>> = serde_json::from_value(given.clone()).unwrap();
    references.unwrap_or_default()
}

fn ask(given: Value) -> Ask {
    let part = |name| text(&given, name);
    Ask {
        id: part("ID"),
        session_id: attn_protocol::SessionID::new(part("SessionID")),
        to: address(&part("To")),
        subject: part("Subject"),
        markdown: part("Markdown"),
        base_dir: part("BaseDir"),
        host: part("Host"),
        cwd: part("Cwd").into(),
        created_at: part("CreatedAt"),
        re: serde_json::from_value(given["Re"].clone()).unwrap(),
        amendments: Vec::new(),
        references: references(&given["References"]),
        reply: None,
        bot: String::new(),
        passed_at: String::new(),
    }
}

pub(super) fn amendment(given: Value) -> AskAmendment {
    AskAmendment {
        markdown: text(&given, "Markdown"),
        amended_at: moment(&text(&given, "AmendedAt")).expect("a time"),
        references: references(&given["References"]),
    }
}

pub(super) fn item(given: &Value) -> Option<Item> {
    let part = |name| text(given, name);
    (!given.is_null()).then(|| Item {
        id: part("ID"),
        to: address(&part("To")),
        kind: part("Kind"),
        text: part("Text"),
        hint: part("Hint"),
        source: part("Source"),
        key: part("Key"),
        notice: serde_json::from_value(given["Notice"].clone()).unwrap(),
    })
}

fn some_item(given: &mut Given<'_>) -> Item {
    item(&given.take()).expect("an item")
}

fn message(given: Value) -> Message {
    let part = |name| text(&given, name);
    let sender = part("Sender");
    Message {
        id: part("ID"),
        sender: (!sender.is_empty()).then(|| Actor::parse(&sender).unwrap()),
        body: part("Body"),
        created_at: part("CreatedAt"),
        turn: attn_protocol::PeerTurn::from_wire(part("Turn")),
        as_user: given["AsUser"].as_bool().unwrap_or_default(),
    }
}

fn command_run(given: Value) -> AskCommandRun {
    let part = |name| text(&given, name);
    let number = |name: &str| given[name].as_i64();
    AskCommandRun {
        ask_id: part("AskID"),
        command: number("Command").unwrap_or_default(),
        run: number("Run").unwrap_or_default(),
        session_id: attn_protocol::SessionID::new(part("SessionID")),
        host: part("Host"),
        state: attn_protocol::AskCommandRunState::from_wire(part("State")),
        exit_code: number("ExitCode"),
        duration_ms: number("DurationMs"),
        why: part("Why"),
        started_at: moment(&part("StartedAt")),
    }
}

pub(super) fn note(given: &mut Given<'_>) -> NoteBeside {
    let write: Value = given.take();
    given.event();
    let events = given.events();
    let change = match write["delete"].as_bool() {
        Some(true) => Change::Delete,
        _ => Change::Put(text(&write, "body")),
    };
    NoteBeside {
        note: Write {
            namespace: text(&write["schema"], "namespace"),
            collection: text(&write["schema"], "collection"),
            id: text(&write, "id"),
            change,
            expected: write["expected"].as_i64(),
        },
        events,
        now: at(given),
    }
}

pub(super) fn written((written, seqs): (Written, Vec<i64>)) -> Value {
    let written = json!({"rev": written.rev, "seq": written.seq, "changed": written.changed});
    json!([written, seqs])
}

pub(super) fn told_ask(ask: Ask) -> Value {
    let amendment = |a: AskAmendment| {
        json!({
            "markdown": a.markdown, "amended_at": time(Some(a.amended_at)),
            "references": a.references,
        })
    };
    let amendments: Vec<Value> = ask.amendments.into_iter().map(amendment).collect();
    json!({
        "id": ask.id, "session_id": ask.session_id, "to": ask.to.to_string(), "subject": ask.subject,
        "markdown": ask.markdown, "base_dir": ask.base_dir, "host": ask.host, "cwd": ask.cwd,
        "created_at": ask.created_at, "re": ask.re, "amendments": amendments,
        "references": ask.references, "reply": ask.reply,
    })
}

pub(super) fn told_asks(asks: Vec<Ask>) -> Value {
    asks.into_iter().map(told_ask).collect()
}

fn told_run(run: AskCommandRun) -> Value {
    json!({
        "ask_id": run.ask_id, "command": run.command, "run": run.run, "session_id": run.session_id,
        "host": run.host, "state": run.state, "exit_code": run.exit_code,
        "duration_ms": run.duration_ms, "why": run.why, "started_at": time(run.started_at),
    })
}

fn told_item(found: InboxItem) -> Value {
    json!({
        "id": found.item.id, "to": found.item.to.to_string(), "kind": found.item.kind,
        "text": found.item.text, "hint": found.item.hint, "source": found.item.source,
        "key": found.item.key, "notice": found.item.notice, "attempts": found.attempts,
        "attempted_at": found.attempted_at, "notified_at": found.notified_at,
        "read_at": found.read_at, "read_by": found.read_by, "created_at": found.created_at,
        "bell_name": found.bell_name, "after_seq": found.after_seq,
    })
}

/// Go's zero item, which it answers with where there is none.
fn no_item() -> Value {
    json!({
        "id": "", "to": null, "kind": "", "text": "", "hint": "", "source": "", "key": "",
        "notice": null, "attempts": 0, "attempted_at": "", "notified_at": "", "read_at": "",
        "read_by": "", "created_at": "", "bell_name": "", "after_seq": 0,
    })
}

fn told_message(message: Message) -> Value {
    json!({
        "id": message.id, "sender": message.sender.map(|sender| sender.to_string()),
        "body": message.body, "created_at": message.created_at, "turn": message.turn,
        "as_user": message.as_user,
    })
}

fn told_deliveries(deliveries: Vec<InboxDelivery>) -> Value {
    let delivery =
        |d: InboxDelivery| json!({"item": told_item(d.item), "peer": d.peer.map(told_message)});
    deliveries.into_iter().map(delivery).collect()
}

fn told_attempt(attempt: InboxAttempt) -> Value {
    json!({
        "live": attempt.live, "typed": attempt.typed, "unread": attempt.unread,
        "last": time(attempt.last),
    })
}

fn told_record(record: PeerRecord) -> Value {
    json!({
        "to": record.to.to_string(), "message": told_message(record.message),
        "read_by": record.read_by, "notified_at": record.notified_at, "read_at": record.read_at,
        "delivered_as": record.delivered_as, "turn_lapse": record.turn_lapse, "held": record.held,
    })
}

fn texts(addresses: Vec<Address>) -> Value {
    addresses.iter().map(ToString::to_string).collect()
}

pub async fn answer(store: &Store, op: &str, given: &mut Given<'_>) -> Option<Result<Value>> {
    if let Some(answer) = asks(store, op, given).await {
        return Some(answer);
    }
    if let Some(answer) = inbox(store, op, given).await {
        return Some(answer);
    }
    if let Some(answer) = peer_messages(store, op, given).await {
        return Some(answer);
    }
    drafts(store, op, given).await
}

async fn asks(store: &Store, op: &str, given: &mut Given<'_>) -> Option<Result<Value>> {
    Some(match op {
        "AddAsk" => {
            let (asked, due) = (ask(given.take()), given.time());
            store
                .add_ask(asked, due, given.facts())
                .await
                .and_then(told)
        }
        "Asks" => store.asks().await.map(told_asks),
        "HasAsks" => store.has_asks().await.and_then(told),
        "HasAsksTo" => store
            .has_asks_to(&address(&given.text()))
            .await
            .and_then(told),
        "AsksTo" => store.asks_to(&address(&given.text())).await.map(told_asks),
        "OpenAsks" => store.open_asks().await.map(told_asks),
        "OpenAsksTo" => store
            .open_asks_to(&address(&given.text()))
            .await
            .map(told_asks),
        "HasOpenAskFrom" => store
            .has_open_ask_from(&attn_protocol::SessionID::new(given.text()))
            .await
            .map(|open| json!(open)),
        "OpenAsksFrom" => store
            .across_profiles("play")
            .open_asks_from(&attn_protocol::SessionID::new(given.text()))
            .await
            .map(told_asks),
        "AmendAsk" => {
            let (id, amended) = (given.text(), amendment(given.take()));
            store
                .across_profiles("play")
                .amend_ask(&id, amended, given.facts())
                .await
                .and_then(told)
        }
        "GetOpenAsk" => store
            .across_profiles("play")
            .get_open_ask(&given.text())
            .await
            .map(told_ask),
        "GetAsk" => store
            .across_profiles("play")
            .get_ask(&given.text())
            .await
            .map(told_ask),
        "CloseAsk" => {
            let id = given.text();
            store
                .across_profiles("play")
                .close_ask(&id, given.facts())
                .await
                .and_then(told)
        }
        "ReplyToAsk" => {
            let (profile, id, reply) = (given.text(), given.text(), given.take());
            let answer = item(&given.take());
            let when = at(given);
            let replied = store
                .across_profiles("play")
                .reply_to_ask(&profile, &id, reply, answer, when, given.facts())
                .await;
            replied.and_then(told)
        }
        "ReplyToAskWithNote" => {
            let (profile, id, reply) = (given.text(), given.text(), given.take());
            let answer = item(&given.take());
            let beside = note(given);
            let extra = given.facts();
            let replied = store
                .across_profiles("play")
                .reply_to_ask_with_note(&profile, &id, reply, answer, beside, extra)
                .await;
            replied.map(written)
        }
        "AsksWithDefaultDue" => {
            let now = at(given);
            store.asks_with_default_due(now).await.map(told_asks)
        }
        "FireAskDefault" => {
            let (id, notice) = (given.text(), some_item(given));
            let now = at(given);
            store
                .fire_ask_default(&id, notice, now)
                .await
                .and_then(told)
        }
        "ForgetRepliesBefore" => {
            let cutoff = at(given);
            let forgotten = store.forget_replies_before(cutoff, &given.text()).await;
            forgotten.and_then(told)
        }
        "CloseAsks" => {
            let ids = strings(given);
            store.close_asks(ids, &given.text()).await.and_then(told)
        }
        "StartAskCommandRun" => {
            let run = command_run(given.take());
            store.start_ask_command_run(run).await.map(told_run)
        }
        "EndAskCommandRun" => {
            let (run, notice) = (command_run(given.take()), item(&given.take()));
            let when = at(given);
            let ended = store
                .end_ask_command_run(run, notice, when, given.facts())
                .await;
            ended.and_then(told)
        }
        "EndRunningAskCommandRuns" => {
            let before = at(given);
            let ended = store
                .end_running_ask_command_runs(before, &given.text())
                .await;
            ended.and_then(told)
        }
        "AskCommandRuns" => {
            let runs = store.ask_command_runs(&given.text()).await;
            runs.map(|runs| runs.into_iter().map(told_run).collect())
        }
        _ => return None,
    })
}

async fn inbox(store: &Store, op: &str, given: &mut Given<'_>) -> Option<Result<Value>> {
    Some(match op {
        "InboxItem" => {
            let found = store.inbox_item(&given.text()).await;
            found.map(|found| {
                let known = found.is_some();
                json!([found.map_or_else(no_item, told_item), known])
            })
        }
        "UnreadInboxDeliveries" => {
            let unread = store.unread_inbox_deliveries(every_address(given)).await;
            unread.map(told_deliveries)
        }
        "ReadInbox" => {
            let (to, read_by, limit) = (
                addresses(given),
                attn_protocol::SessionID::new(given.text()),
                given.take(),
            );
            let when = at(given);
            let batch = store.read_inbox(to, &read_by, limit, when).await;
            batch.map(|batch| {
                json!({
                    "deliveries": told_deliveries(batch.deliveries),
                    "read": told_deliveries(batch.read), "remaining": batch.remaining,
                })
            })
        }
        "ReadGardenSeedInboxItems" => {
            let (to, read_by, seed) = (
                address(&given.text()),
                attn_protocol::SessionID::new(given.text()),
                given.text(),
            );
            let when = at(given);
            let read = store
                .read_garden_seed_inbox_items(&to, &read_by, &seed, when)
                .await;
            read.and_then(told)
        }
        "PutInbox" => {
            let new = some_item(given);
            let when = at(given);
            store.put_inbox(new, when).await.and_then(told)
        }
        "PutNewInbox" => {
            let new = some_item(given);
            let when = at(given);
            store.put_new_inbox(new, when).await.and_then(told)
        }
        "PutInboxWithNote" => {
            let new = some_item(given);
            let beside = note(given);
            let put = store.put_inbox_with_note(new, beside).await;
            put.map(written)
        }
        "WithdrawInbox" => {
            let (to, kind, key) = (address(&given.text()), given.text(), given.text());
            store.withdraw_inbox(&to, &kind, &key).await.and_then(told)
        }
        "InboxAttempt" => {
            let attempt = store.inbox_attempt(&address(&given.text())).await;
            attempt.map(told_attempt)
        }
        "SessionInbox" => {
            let (session, to) = (
                attn_protocol::SessionID::new(given.text()),
                addresses(given),
            );
            store.session_inbox(&session, to).await.map(told_attempt)
        }
        "EndInboxWake" => {
            let to = address(&given.text());
            store.end_inbox_wake(&to).await.and_then(told)
        }
        "StampInboxWake" => {
            let (to, session) = (
                address(&given.text()),
                attn_protocol::SessionID::new(given.text()),
            );
            let when = at(given);
            store
                .stamp_inbox_wake(&to, &session, when)
                .await
                .and_then(told)
        }
        "ForgetDoorbell" => store
            .forget_doorbell(&attn_protocol::SessionID::new(given.text()))
            .await
            .and_then(told),
        "PendingDoorbellInput" => store
            .pending_doorbell_input(&attn_protocol::SessionID::new(given.text()))
            .await
            .and_then(told),
        "SavePendingDoorbellInput" => {
            let (session, raw) = (attn_protocol::SessionID::new(given.text()), given.text());
            let saved = store.save_pending_doorbell_input(&session, &raw).await;
            saved.and_then(told)
        }
        "ClearPendingDoorbellInput" => {
            let cleared = store
                .clear_pending_doorbell_input(&attn_protocol::SessionID::new(given.text()))
                .await;
            cleared.and_then(told)
        }
        "RingSession" => {
            let (session, to) = (
                attn_protocol::SessionID::new(given.text()),
                addresses(given),
            );
            let opened = given.text();
            let opened = (!opened.is_empty()).then(|| address(&opened));
            let (typed, held, notified) = (strings(given), given.take(), given.take());
            let when = at(given);
            let rung = store
                .ring_session(&session, to, opened, typed, held, notified, when, |_| {
                    Vec::new()
                })
                .await;
            rung.and_then(told)
        }
        "ReturnInboxRing" => {
            let (session, to, typed) = (
                attn_protocol::SessionID::new(given.text()),
                addresses(given),
                strings(given),
            );
            let (notified, stamp) = (given.take(), given.text());
            let returned = store
                .return_inbox_ring(&session, to, typed, notified, &stamp, Vec::new())
                .await;
            returned.and_then(told)
        }
        "UnreadInboxAddresses" => store.unread_inbox_addresses().await.map(texts),
        "PendingSeedInboxAddresses" => store.pending_seed_inbox_addresses().await.map(texts),
        "ReadInboxItem" => {
            let (id, read_by, to) = (given.text(), given.text(), addresses(given));
            let when = at(given);
            let read = store
                .read_inbox_item(&id, &read_by, to, when, |_| Vec::new())
                .await;
            read.map(|(found, now)| json!([told_item(found), now]))
        }
        _ => return None,
    })
}

async fn peer_messages(store: &Store, op: &str, given: &mut Given<'_>) -> Option<Result<Value>> {
    Some(match op {
        "PeerMessageRecord" => store
            .peer_message_record(&given.text())
            .await
            .map(told_record),
        "ReadPeerMessage" => {
            let (id, read_by, to) = (
                given.text(),
                attn_protocol::SessionID::new(given.text()),
                addresses(given),
            );
            let when = at(given);
            let read = store.read_peer_message(&id, &read_by, to, when).await;
            read.map(|(record, now)| json!([told_record(record), now]))
        }
        "PeerMessageGuardCounts" => {
            let sender = Actor::parse(&given.text()).unwrap();
            let (to, body) = (address(&given.text()), given.text());
            let dedupe = at(given);
            let rate = at(given);
            let counts = store
                .peer_message_guard_counts(&sender, &to, &body, dedupe, rate)
                .await;
            counts.map(|counts| {
                json!({
                    "duplicate_from_sender": counts.duplicate_from_sender,
                    "from_sender_in_window": counts.from_sender_in_window,
                    "unread_for_recipient": counts.unread_for_recipient,
                })
            })
        }
        "PutPeerMessage" => {
            let (new, to) = (message(given.take()), address(&given.text()));
            store.put_peer_message(new, &to).await.and_then(told)
        }
        "DropPeerTurn" => {
            let items = strings(given);
            store
                .drop_peer_turn(items, &given.text())
                .await
                .and_then(told)
        }
        "DeliverPeerAs" => {
            let items = strings(given);
            store
                .deliver_peer_as(items, &attn_protocol::PeerTurn::from_wire(given.text()))
                .await
                .and_then(told)
        }
        "PlaceHeldRing" => {
            let (to, items, stamp) = (addresses(given), strings(given), given.text());
            let taken_as: Option<String> = given.take();
            let taken_as = taken_as.map(attn_protocol::PeerTurn::from_wire);
            let placed = store.place_held_ring(to, items, &stamp, taken_as).await;
            placed.and_then(told)
        }
        _ => return None,
    })
}

async fn drafts(store: &Store, op: &str, given: &mut Given<'_>) -> Option<Result<Value>> {
    Some(match op {
        "ForProfile.Drafts" => store.drafts(&given.text()).await.and_then(told),
        "ForProfile.Draft" => {
            let (profile, owner) = (given.text(), given.take());
            store.draft(&profile, owner).await.and_then(told)
        }
        "ForProfile.SaveDraft" => {
            let (profile, draft) = (given.text(), given.take());
            let when = at(given);
            let saved = store.save_draft(&profile, draft, when).await;
            saved
                .map(|()| Value::Null)
                .map_err(|err| StoreError::new(err.to_string()))
        }
        "GetMarkdownAnnotationDraft" => {
            let (host, path) = host_path(given.take());
            let draft = store.get_markdown_annotation_draft(&host, &path).await;
            draft.map(|draft| {
                json!({
                    "host": draft.host, "path": draft.path, "annotations": draft.annotations,
                    "generation": draft.generation, "updated_at": draft.updated_at,
                })
            })
        }
        "ChangeMarkdownAnnotations" => {
            let (host, path) = host_path(given.take());
            let (upserts, removed) = (marks(given), strings(given));
            let now = at(given);
            let changed = store
                .change_markdown_annotations(&host, &path, upserts, removed, now)
                .await;
            changed.and_then(told)
        }
        "SpendMarkdownAnnotations" => {
            let (host, path) = host_path(given.take());
            let sent = marks(given);
            let now = at(given);
            let spent = store
                .spend_markdown_annotations(&host, &path, sent, now)
                .await;
            spent.and_then(told)
        }
        "AnswerMarkdownQuestion" => {
            let (host, path) = host_path(given.take());
            let (id, answer) = (given.text(), given.text());
            let now = at(given);
            let answered = store
                .answer_markdown_question(&host, &path, &id, &answer, now)
                .await;
            answered.and_then(told)
        }
        _ => return None,
    })
}

fn host_path(given: Value) -> (String, String) {
    (text(&given, "Host"), text(&given, "Path"))
}

fn marks(given: &mut Given<'_>) -> Vec<MarkdownAnnotation> {
    given
        .take::<Option<Vec<MarkdownAnnotation>>>()
        .unwrap_or_default()
}
