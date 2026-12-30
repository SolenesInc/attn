//! A chat of the chat log, and how it becomes a session.

use std::collections::{BTreeMap, HashMap};
use std::fmt;

use attn_rt::golang::{quote, tolerant_text};
use attnx_kernel::{ROOT_CONVERSATION, Session, SessionError};
use rusqlite::{OptionalExtension, Row as SqlRow, Transaction};

use super::super::{
    Author, BackgroundTask, Data, Head, Input, InputState, Kind, Mark as JournalMark, Result, Wait,
    from_text, turn_use,
};
use super::{
    HeadDoc, Held, HoldsDoc, InputDoc, InputRow, Mark, MarkDoc, OutboxDoc, Parked, ParkedDoc, Row,
    RowDoc, SessionRef, Small, StateDoc, WaitsDoc,
};

/// The entry that showed where a chat had gone back. No release could go back in the chat log, so what one kept of it, which
/// is this entry, the rows that it set aside and an input that still waited to go back, does not go to the session.
const WENT_BACK_ENTRY: &str = "back/";

pub(in super::super) struct Old {
    small: Small,
    rows: Vec<Row>,
    marks: BTreeMap<String, Mark>,
    inputs: Vec<InputRow>,
    left_out: usize,
}

impl fmt::Display for Old {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (rows, inputs) = (self.rows.len(), self.inputs.len());
        write!(to, "{rows} rows, {inputs} inputs")?;
        match self.left_out {
            0 => Ok(()),
            left_out => write!(to, "; {left_out} rows of a go-back left out"),
        }
    }
}

/// Go kept a text as the bytes it had, which need not be UTF-8.
fn text(row: &SqlRow, column: &str) -> rusqlite::Result<String> {
    let bytes = row.get_ref(column)?.as_bytes()?;
    Ok(tolerant_text(bytes).into_owned())
}

fn all<T>(
    tx: &Transaction,
    of: &str,
    chat: &str,
    mut read: impl FnMut(&SqlRow) -> Result<T>,
) -> Result<Vec<T>> {
    let mut query = tx.prepare(&format!("SELECT * FROM {of}"))?;
    let mut rows = query.query([chat])?;
    let mut all = Vec::new();
    while let Some(row) = rows.next()? {
        all.push(read(row)?);
    }
    Ok(all)
}

fn head(row: &SqlRow) -> Result<Head> {
    let background: Option<Vec<BackgroundTask>> =
        from_text(&text(row, "background")?, "a chat's background tasks")?;
    Ok(Head {
        position: row.get("position")?,
        agent_session: text(row, "agent_session")?,
        agent_config: text(row, "agent_config")?,
        journal: JournalMark {
            host: text(row, "journal_host")?,
            offset: row.get("journal_offset")?,
        },
        journal_ended: text(row, "journal_ended")?,
        out_seq: row.get("out_seq")?,
        harness: text(row, "harness")?,
        leaving_for: from_text(&text(row, "leaving_for")?, "the pick a chat leaves for")?,
        owed: row.get("owed")?,
        desired: from_text(&text(row, "desired")?, "a chat's desired config")?.unwrap_or_default(),
        desired_gen: row.get("desired_gen")?,
        applied: from_text(&text(row, "applied")?, "a chat's applied config")?.unwrap_or_default(),
        stopped_at: row.get("stopped_at")?,
        background: background.unwrap_or_default(),
        open_from: from_text(&text(row, "open_from")?, "where a chat opens its session")?,
        turned_at: row.get("turned_at")?,
        ..Head::default()
    })
}

fn input(row: &SqlRow) -> Result<InputRow> {
    Ok(InputRow {
        seq: row.get("seq")?,
        prompt: text(row, "prompt")?,
        ring_settled: row.get("ring_settled")?,
        owes_words: false,
        compact_open: false,
        bot_routines: row.get("bot_routines_entry")?,
        bot_skills: None,
        bot_memory: None,
        input: Input {
            id: text(row, "id")?,
            author: Author {
                id: text(row, "author_id")?,
                name: text(row, "author_name")?,
            },
            text: text(row, "text")?,
            pictures: from_text(&text(row, "pictures")?, "an input's pictures")?
                .unwrap_or_default(),
            turn: turn_use(&text(row, "turn")?)?,
            state: text(row, "state")?.into(),
            ring: from_text(&text(row, "ring")?, "an input's ring")?,
            compact: text(row, "compact")?.into(),
            from: from_text(&text(row, "origin")?, "where an input came from")?,
            bot_instructions: row.get("bot_instructions_version")?,
            ask: text(row, "ask")?,
            shown: text(row, "shown")?,
            go_back: from_text(&text(row, "go_back")?, "where an input goes back to")?,
            branch: None,
            comes_back: false,
        },
    })
}

impl Old {
    pub fn read(tx: &Transaction, chat: &str) -> Result<Old> {
        let mut read = tx.prepare("SELECT * FROM chat WHERE id = ?")?;
        let head = read.query_row([chat], |row| Ok((head(row), text(row, "journal_state")?)));
        let (head, state) = head.optional()?.ok_or("the chat log has no such chat")?;
        let mut small = Small {
            head: head?,
            state: Some(state),
            ..Small::default()
        };
        let outbox = all(tx, "outbox WHERE chat = ?", chat, |row| {
            Ok((row.get("seq")?, text(row, "line")?))
        })?;
        small.outbox = outbox.into_iter().collect();
        let waits = all(tx, "waiting WHERE chat = ?", chat, |row| {
            Ok(Wait {
                rpc: row.get("rpc_id")?,
                method: text(row, "method")?,
                input: text(row, "input")?,
            })
        })?;
        small.waits = waits.into_iter().map(|wait| (wait.rpc, wait)).collect();
        small.holds = all(tx, "held WHERE chat = ? ORDER BY rowid", chat, |row| {
            Ok(Held {
                call: text(row, "call")?,
                request: text(row, "request")?,
                choice: text(row, "choice")?.into(),
                words: text(row, "words")?,
                rule: text(row, "rule")?,
            })
        })?;
        let parked = all(tx, "harness_session WHERE chat = ?", chat, |row| {
            let applied = from_text(&text(row, "applied")?, "a session's applied config")?;
            let parked = Parked {
                session: text(row, "session")?,
                config: text(row, "config")?,
                seen: row.get("seen")?,
                applied: applied.unwrap_or_default(),
            };
            Ok((text(row, "harness")?, parked))
        })?;
        small.parked = parked.into_iter().collect();

        let mut left_out = 0;
        let entries = all(tx, "entry WHERE chat = ? ORDER BY seq", chat, |row| {
            let id = text(row, "id")?;
            if row.get::<_, i64>("aside")? != 0 || id.starts_with(WENT_BACK_ENTRY) {
                left_out += 1;
                return Ok(None);
            }
            let data = Data::decode(&text(row, "kind")?, row.get_ref("data")?.as_bytes()?);
            let data = data.map_err(|err| format!("entry {}: {err}", quote(&id)))?;
            let mut kept = Row {
                seq: row.get("seq")?,
                id,
                changed: row.get("changed")?,
                ..Row::default()
            };
            kept.holds(data)?;
            Ok(Some(kept))
        })?;
        let rows: Vec<Row> = entries.into_iter().flatten().collect();
        let mut inputs = all(tx, "input WHERE chat = ? ORDER BY seq", chat, input)?;
        let of_chat = inputs.len();
        inputs.retain(|row| row.input.go_back.is_none() || row.input.state != InputState::STORED);
        left_out += of_chat - inputs.len();

        let ids: HashMap<i64, &String> = rows.iter().map(|row| (row.seq, &row.id)).collect();
        let marks = all(tx, "session_mark WHERE chat = ?", chat, |row| {
            let applied = from_text(&text(row, "applied")?, "a mark's applied config")?;
            let mark = Mark {
                harness: text(row, "harness")?,
                place: SessionRef {
                    session: text(row, "session")?,
                    at: text(row, "at")?,
                },
                applied: applied.unwrap_or_default(),
            };
            let of = ids.get(&row.get("entry")?);
            Ok(of.map(|id| (id.to_string(), mark)))
        })?;
        Ok(Old {
            small,
            marks: marks.into_iter().flatten().collect(),
            rows,
            inputs,
            left_out,
        })
    }

    /// Stores the chat in one commit of a session that is empty.
    pub async fn store(self, session: &Session) -> Result<()> {
        let end = Kind::End.to_string();
        let ended = self.rows.iter().rev().find(|row| row.kind == end);
        let ended = ended.map_or(0, |row| row.seq);
        let commit = async |tx: &mut attnx_kernel::Tx<'_>| {
            let small = self.small;
            tx.doc::<HeadDoc>((), HeadDoc::default).await?.kept = small.head;
            tx.doc::<StateDoc>((), StateDoc::default).await?.kept = small.state.unwrap_or_default();
            tx.doc::<OutboxDoc>((), OutboxDoc::default).await?.kept = small.outbox;
            tx.doc::<WaitsDoc>((), WaitsDoc::default).await?.kept = small.waits;
            tx.doc::<HoldsDoc>((), HoldsDoc::default).await?.kept = small.holds;
            tx.doc::<ParkedDoc>((), ParkedDoc::default).await?.kept = small.parked;
            for (id, mark) in self.marks {
                tx.doc::<MarkDoc>(id, MarkDoc::default).await?.kept = mark;
            }
            for row in self.inputs {
                let id = row.input.id.clone();
                tx.doc::<InputDoc>(id, InputDoc::default).await?.kept = row;
            }
            for row in self.rows {
                if row.seq > ended {
                    let id = row.id.clone();
                    tx.doc::<RowDoc>(id, RowDoc::default).await?.kept = row;
                    continue;
                }
                tx.append_entry(ROOT_CONVERSATION, row.entry()?).await?;
            }
            Ok::<_, SessionError>(())
        };
        Ok(session.commit(commit).await?)
    }
}
