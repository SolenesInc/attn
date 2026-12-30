//! A session as the rows that the chat log has for the chat, for what compares the two stores.

use std::collections::BTreeMap;

use serde_json::{Map, Value, json};

use super::super::{Result, optional_text, text_or_empty, turn_name};
use super::{InputDoc, Kept, each};

/// A row of a table, by the names of its columns.
pub type Row = Map<String, Value>;

/// The rows of a chat, by the table that has them in the chat log.
pub type Rows = BTreeMap<String, Vec<Row>>;

impl Kept {
    pub(in super::super) async fn rows(&self) -> Result<Rows> {
        let chat = &self.chat;
        let small = &self.small;
        let mut all = BTreeMap::<&str, Vec<Value>>::new();
        let head = &small.head;
        if head.position > 0 {
            let journal_state = self.read_state().await?;
            let background = Some(&head.background).filter(|tasks| !tasks.is_empty());
            all.entry("chat").or_default().push(json!({
                "id": chat,
                "position": head.position,
                "agent_session": head.agent_session,
                "agent_config": head.agent_config,
                "journal_host": head.journal.host,
                "journal_offset": head.journal.offset,
                "journal_ended": head.journal_ended,
                "journal_state": journal_state,
                "out_seq": head.out_seq,
                "harness": head.harness,
                "leaving_for": optional_text(head.leaving_for.as_ref())?,
                "owed": head.owed,
                "desired": text_or_empty(&head.desired)?,
                "desired_gen": head.desired_gen,
                "applied": text_or_empty(&head.applied)?,
                "stopped_at": head.stopped_at,
                "background": optional_text(background)?,
                "open_from": optional_text(head.open_from.as_ref())?,
                "turned_at": head.turned_at,
            }));
        }
        let branches = &small.tree.branches;
        let number = |branch| branches.keys().position(|id| *id == branch);
        for (seq, placed) in &self.timeline.rows {
            let data = self.data_of(placed).await?;
            all.entry("entry").or_default().push(json!({
                "chat": chat,
                "seq": seq,
                "id": &*placed.id,
                "kind": placed.kind.to_string(),
                "data": data.text()?,
                "changed": placed.changed,
                "aside": number(placed.conversation),
            }));
        }
        let mut inputs = Vec::new();
        each::<InputDoc>(&self.session, |_, InputDoc { kept: row }| {
            inputs.push(row);
            Ok(())
        })
        .await?;
        for row in inputs {
            let input = row.input;
            let pictures = Some(&input.pictures).filter(|pictures| !pictures.is_empty());
            all.entry("input").or_default().push(json!({
                "chat": chat,
                "id": input.id,
                "seq": row.seq,
                "author_id": input.author.id,
                "author_name": input.author.name,
                "text": input.text,
                "pictures": optional_text(pictures)?,
                "turn": turn_name(input.turn),
                "state": input.state,
                "prompt": row.prompt,
                "ring": optional_text(input.ring.as_ref())?,
                "ring_settled": i64::from(row.ring_settled),
                "compact": input.compact,
                "origin": optional_text(input.from.as_ref())?,
                "ask": input.ask,
                "shown": input.shown,
                "bot_instructions_version": input.bot_instructions,
                "bot_routines_entry": row.bot_routines,
                "go_back": optional_text(input.go_back.as_ref())?,
            }));
        }
        for (seq, line) in &small.outbox {
            let row = json!({"chat": chat, "seq": seq, "line": line});
            all.entry("outbox").or_default().push(row);
        }
        for wait in small.waits.values() {
            all.entry("waiting").or_default().push(json!({
                "chat": chat,
                "rpc_id": wait.rpc,
                "method": wait.method,
                "input": wait.input,
            }));
        }
        for held in &small.holds {
            all.entry("held").or_default().push(json!({
                "chat": chat,
                "call": held.call,
                "request": held.request,
                "choice": held.choice,
                "words": held.words,
                "rule": held.rule,
            }));
        }
        for (harness, parked) in &small.parked {
            all.entry("harness_session").or_default().push(json!({
                "chat": chat,
                "harness": harness,
                "session": parked.session,
                "config": parked.config,
                "seen": parked.seen,
                "applied": text_or_empty(&parked.applied)?,
            }));
        }
        for (id, mark) in &self.marks.now {
            let Some((seq, _)) = self.timeline.at(id) else {
                continue;
            };
            all.entry("session_mark").or_default().push(json!({
                "chat": chat,
                "entry": seq,
                "harness": mark.harness,
                "session": mark.place.session,
                "at": mark.place.at,
                "applied": text_or_empty(&mark.applied)?,
            }));
        }
        for (id, branch) in branches.iter().filter(|_| branches.len() > 1) {
            let left = branch.left.clone().unwrap_or_default();
            all.entry("branch").or_default().push(json!({
                "chat": chat,
                "id": number(*id),
                "live": i64::from(*id == small.tree.live),
                "from": branch.fork.and_then(|fork| fork.from).and_then(number),
                "place": branch.fork.map(|fork| fork.place),
                "row": branch.fork.map(|fork| fork.row),
                "harness": left.harness,
                "session": left.session,
                "open_from": optional_text(left.open_from.as_ref())?,
                "copy": optional_text(left.copy.as_ref())?,
                "is_gone": i64::from(left.is_gone),
            }));
        }
        let row = |row| match row {
            Value::Object(row) => row,
            _ => Row::new(),
        };
        let table = |(name, rows): (&str, Vec<Value>)| {
            (name.to_string(), rows.into_iter().map(row).collect())
        };
        Ok(all.into_iter().map(table).collect())
    }
}
