//! Go's internal/store/migration_1798072600544583_drafts_hold_ask_answers_and_annotations.go.

use attn_rt::golang::tolerant_text;
use rusqlite::{Connection, params};

use crate::documents_late::read_collection;
use crate::error::{Context, Result};
use crate::go_json_late::{self as go_json, Value};
use crate::scan::{self, Text};

pub(super) fn apply(tx: &Connection) -> Result<()> {
    let answers = ask_drafts(tx).context(|| "read the drafts of asks".to_string())?;
    let annotations =
        annotation_drafts(tx).context(|| "read the drafts of annotations".to_string())?;
    for draft in answers.into_iter().chain(annotations) {
        draft
            .keep(tx)
            .context(|| format!("keep the {} draft of {}", draft.kind, draft.id))?;
    }
    for statement in [
        r#"DROP TRIGGER ask_drafts_die_with_their_ask"#,
        r#"DROP TABLE ask_drafts"#,
        r#"DROP TABLE session_annotation_drafts"#,
        r#"DROP TRIGGER chat_drafts_die_with_their_chat"#,
        r#"CREATE TRIGGER drafts_die_with_their_session AFTER DELETE ON sessions
BEGIN
  DELETE FROM drafts WHERE kind IN ('chat', 'annotations') AND id = OLD.id;
END"#,
        r#"CREATE TRIGGER ask_drafts_end_with_the_answer AFTER UPDATE OF answered_at ON asks WHEN NEW.answered_at != ''
BEGIN
  DELETE FROM drafts WHERE kind = 'ask' AND id = NEW.id;
END"#,
        r#"CREATE TRIGGER ask_drafts_die_with_their_ask AFTER DELETE ON asks
BEGIN
  DELETE FROM drafts WHERE kind = 'ask' AND id = OLD.id;
END"#,
    ] {
        tx.execute_batch(statement)?;
    }
    Ok(())
}

struct Draft {
    kind: &'static str,
    id: Text,
    profile_id: Text,
    updated_at: Text,
    generation: i64,
    content: Vec<u8>,
}

impl Draft {
    fn keep(&self, tx: &Connection) -> Result<()> {
        if self.profile_id.is_empty() {
            crate::log(format_args!(
                "[store] the {} draft of {} belongs to no profile, so it is left behind",
                self.kind, self.id
            ));
            return Ok(());
        }
        let mut owner = String::from(r#"{"id":"#);
        go_json::write_string(&mut owner, &tolerant_text(&self.id.0), true);
        owner.push_str(&format!(r#","kind":"{}"}}"#, self.kind));
        let mut content = format!(r#"{{"{}":"#, self.kind).into_bytes();
        content.extend_from_slice(&self.content);
        let rest = format!(r#","generation":{},"owner":{owner}}}"#, self.generation);
        content.extend_from_slice(rest.as_bytes());
        tx.execute(
            r#"INSERT INTO drafts (profile_id, kind, id, generation, content, updated_at) VALUES (?, ?, ?, ?, ?, ?)"#,
            params![
                self.profile_id,
                self.kind,
                self.id,
                self.generation,
                Text(content),
                self.updated_at
            ],
        )?;
        Ok(())
    }
}

fn ask_drafts(tx: &Connection) -> Result<Vec<Draft>> {
    let mut seed_profile = String::from(r#"''"#);
    if let Some(seeds) = read_collection(tx, "core/garden", "seeds")? {
        seed_profile = [
            r#"(SELECT json_extract(body, '$.profile_id') FROM "#,
            &seeds,
            r#" WHERE id = substr(a.address, 6))"#,
        ]
        .concat();
    }
    let drafts = scan::all_rows(
        tx,
        &[r#"SELECT d.ask_id, d.generation, d.draft, d.updated_at, COALESCE(CASE
			WHEN a.address LIKE 'seed:%' THEN "#, &seed_profile, r#"
			WHEN a.address LIKE 'member:%' THEN (SELECT profile_id FROM crew_members WHERE member_key = substr(a.address, 8))
			ELSE (SELECT profile_id FROM sessions WHERE id = a.session_id)
		END, '')
		FROM ask_drafts d JOIN asks a ON a.id = d.ask_id WHERE a.answered_at = ''"#].concat(),
        [],
        |row| {
            let id = scan::text(row, 0)?;
            let generation = scan::int(row, 1)?;
            let written = scan::text(row, 2)?;
            let updated_at = scan::text(row, 3)?;
            let profile_id = scan::text(row, 4)?;
            Ok(match answer_of(&written.0) {
                Ok(content) => Some(Draft {
                    kind: "ask",
                    id,
                    profile_id,
                    updated_at,
                    generation,
                    content,
                }),
                Err(err) => {
                    crate::log(format_args!("[store] the draft of ask {id} does not read, so it is left behind: {err}"
                    ));
                    None
                }
            })
        },
    )?;
    Ok(drafts.into_iter().flatten().collect())
}

fn answer_of(written: &[u8]) -> std::result::Result<Vec<u8>, String> {
    let json = go_json::unmarshal(written)?;
    let root = json.root();
    match json.value(root) {
        Value::Null => return Ok(b"null".to_vec()),
        Value::Object(_) => {}
        _ => {
            let go_type = "map[string]jsontext.Value";
            return Err(go_json::type_error(json.kind(root), "", &[], go_type));
        }
    }
    let mut answer = vec![b'{'];
    let members = json.entries(root).into_iter();
    for (name, member) in members.filter(|(name, _)| *name != "generation") {
        if answer.len() > 1 {
            answer.push(b',');
        }
        let mut quoted = String::new();
        go_json::write_string(&mut quoted, name, true);
        answer.extend_from_slice(quoted.as_bytes());
        answer.push(b':');
        json.write_raw(member, &mut answer);
    }
    answer.push(b'}');
    Ok(answer)
}

fn annotation_drafts(tx: &Connection) -> Result<Vec<Draft>> {
    let drafts = scan::all_rows(
        tx,
        r#"SELECT d.session_id, max(d.generation, d.tombstone_generation), d.annotations_json, d.note, d.updated_at, s.profile_id
		FROM session_annotation_drafts d JOIN sessions s ON s.id = d.session_id
		WHERE d.annotations_json != '[]' OR d.note != ''"#,
        [],
        |row| {
            let id = scan::text(row, 0)?;
            let generation = scan::int(row, 1)?;
            let marks = scan::text(row, 2)?;
            let note = scan::text(row, 3)?;
            let updated_at = scan::text(row, 4)?;
            let profile_id = scan::text(row, 5)?;
            let Ok(read) = go_json::unmarshal(&marks.0) else {
                crate::log(format_args!(
                    "[store] the annotations of session {id} do not read, so they are left behind"
                ));
                return Ok(None);
            };
            let mut content = br#"{"marks":"#.to_vec();
            read.write_raw(read.root(), &mut content);
            if !note.is_empty() {
                let mut quoted = String::from(r#","note":"#);
                go_json::write_string(&mut quoted, &tolerant_text(&note.0), true);
                content.extend_from_slice(quoted.as_bytes());
            }
            content.push(b'}');
            Ok(Some(Draft {
                kind: "annotations",
                id,
                profile_id,
                updated_at,
                generation,
                content,
            }))
        },
    )?;
    Ok(drafts.into_iter().flatten().collect())
}
