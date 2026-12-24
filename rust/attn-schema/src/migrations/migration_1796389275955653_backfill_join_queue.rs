//! Go's internal/store/migration_1796389275955653_backfill_join_queue.go.

use std::collections::BTreeMap;

use attn_rt::golang;
use rusqlite::{Connection, params};

use crate::error::{Error, Result};
use crate::go_json_late::{self as go_json, Parser};
use crate::scan::{self, Text};

pub(super) fn apply(tx: &Connection) -> Result<()> {
    let rows = scan::rows_before_an_error(
        tx,
        r#"SELECT id, spec_json FROM automation_definitions
		WHERE COALESCE(json_extract(spec_json, '$.member'), '') = '' AND json_type(spec_json, '$.join_queue') IS NULL"#,
        |row| Ok((scan::int(row, 0)?, scan::text(row, 1)?)),
    )?;
    let specs: BTreeMap<i64, Text> = rows.into_iter().collect();
    for (id, spec) in specs {
        let joined = joining_queue_after_name(&spec.0)
            .map_err(|err| Error::new(format!("automation definition {id}: {err}")))?;
        tx.execute(
            r#"UPDATE automation_definitions SET spec_json = ? WHERE id = ?"#,
            params![Text(joined), id],
        )?;
    }
    Ok(())
}

fn joining_queue_after_name(spec: &[u8]) -> std::result::Result<Vec<u8>, String> {
    let mut stream = Parser::new(spec, 0);
    stream.in_streamed_object = true;
    stream.skip_space();
    if stream.peek() != Some(b'{') {
        return Err(format!("spec_json is not an object: {}", quoted(spec)));
    }
    stream.at += 1;
    let mut out = vec![b'{'];
    let mut add = |key: &str, value: &[u8]| {
        if out.len() > 1 {
            out.push(b',');
        }
        let mut quoted = String::new();
        go_json::write_string(&mut quoted, key, true);
        out.extend_from_slice(quoted.as_bytes());
        out.push(b':');
        out.extend_from_slice(value);
    };
    let (mut members, mut joined) = (0, false);
    while let Some(key) = next_key(&mut stream, members > 0)? {
        add(&key, member_value(&mut stream, spec)?);
        members += 1;
        if key == "name" {
            add("join_queue", b"true");
            joined = true;
        }
    }
    if !joined {
        add("join_queue", b"true");
    }
    out.push(b'}');
    Ok(out)
}

fn next_key(
    stream: &mut Parser<'_>,
    after_member: bool,
) -> std::result::Result<Option<String>, String> {
    const ENDED: &str = "unexpected end of JSON input";
    stream.skip_space();
    let before = stream.at;
    let delimiter = stream.peek().filter(|b| matches!(b, b':' | b','));
    if delimiter.is_some() {
        stream.at += 1;
        stream.skip_space();
    }
    let next = stream.peek();
    let closes = matches!(next, Some(b'}' | b']'));
    let needed = (after_member && !closes).then_some(b',');
    if (next.is_some() || delimiter.is_some()) && needed != delimiter {
        stream.at = before;
        let place = match needed {
            Some(_) => "after object key:value pair",
            None => "looking for beginning of value",
        };
        return Err(stream.unexpected(place).words(ENDED));
    }
    let not_a_name = "object member name must be a string";
    let read = match next {
        None => return Err(ENDED.into()),
        Some(b'}' | b']') => return Ok(None),
        Some(b'"') => {
            return stream
                .string()
                .map(Some)
                .map_err(|e| e.words("unexpected EOF"));
        }
        Some(b'{' | b'[') => return Err(not_a_name.into()),
        Some(b'n') => stream.literal("null", go_json::Value::Null),
        Some(b't') => stream.literal("true", go_json::Value::Null),
        Some(b'f') => stream.literal("false", go_json::Value::Null),
        Some(b'-' | b'0'..=b'9') => stream.number(),
        Some(_) => {
            return Err(stream
                .unexpected("looking for beginning of value")
                .words(ENDED));
        }
    };
    match read {
        Ok(_) => Err(not_a_name.into()),
        Err(refused) => Err(refused.words("unexpected EOF")),
    }
}

fn member_value<'a>(
    stream: &mut Parser<'_>,
    spec: &'a [u8],
) -> std::result::Result<&'a [u8], String> {
    stream.skip_space();
    if stream.peek() == Some(b':') {
        stream.at += 1;
    } else if stream.peek().is_some() {
        return Err(stream
            .unexpected("after object key")
            .words("unexpected EOF"));
    }
    stream.skip_space();
    let start = stream.at;
    let read = stream.value();
    read.map_err(|refused| refused.words("unexpected EOF"))?;
    Ok(&spec[start..stream.at])
}

fn quoted(text: &[u8]) -> String {
    let mut out = String::from('"');
    for chunk in text.utf8_chunks() {
        let quoted = golang::quote(chunk.valid());
        out.push_str(&quoted[1..quoted.len() - 1]);
        for byte in chunk.invalid() {
            out.push_str(&format!("\\x{byte:02x}"));
        }
    }
    out.push('"');
    out
}
