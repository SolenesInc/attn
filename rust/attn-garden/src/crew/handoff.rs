use std::io::ErrorKind;
use std::time::SystemTime;

use attn_protocol::SessionID;
use attn_rt::files::{self, Fs};
use attn_rt::gojson::{self, from_json, to_json};
use attn_rt::golang::text::PathError;
use attn_rt::golang::{self, filepath};

use super::HANDOFFS_DIR_NAME;

pub const MAX_HANDOFF_BYTES: usize = 64000;

/// A letter is written with a line feed at its end.
pub const MAX_HANDOFF_FILE_BYTES: usize = MAX_HANDOFF_BYTES + 1;

from_json! {
    #[derive(serde::Serialize)]
    struct LetterSession {
        session_id: SessionID,
    }
}
to_json!(LetterSession);

/// The session that filed a letter, or empty for a letter that names none.
pub fn handoff_session(fs: &Fs, path: &str) -> Result<SessionID, String> {
    let beside = format!("{path}.json");
    let body = match fs.read(&beside) {
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(SessionID::default()),
        read => read.map_err(|err| PathError::new("open", &beside, err).to_string())?,
    };
    let record: LetterSession =
        gojson::parse(&body).map_err(|err| format!("reading letter session at {beside}: {err}"))?;
    Ok(record.session_id)
}

/// The start of a letter's name: the minute it was filed, who filed it and the second to the nanosecond, so that the
/// names sort by time.
fn stamp(at: SystemTime, member: &str) -> String {
    let civil = golang::civil_utc(at);
    let since = at.duration_since(SystemTime::UNIX_EPOCH);
    let nanos = since.map_or(0, |since| since.subsec_nanos());
    format!(
        "{:04}-{:02}-{:02}T{:02}-{:02}Z-{member}_{:02}.{nanos:09}-",
        civil.year, civil.month, civil.day, civil.hour, civil.minute, civil.second
    )
}

/// Files a letter under a name of its own and returns its path. Nobody sees the letter before it is whole.
pub fn file_handoff(
    fs: &Fs,
    home_dir: &str,
    member: &str,
    note: &str,
    at: SystemTime,
    session_id: &str,
) -> Result<String, String> {
    validate_handoff_note(note)?;
    let dir = filepath::join(&[home_dir, HANDOFFS_DIR_NAME]);
    filepath::mkdir_all(fs, &dir, 0o755)
        .map_err(|err| format!("making the handoffs directory at {dir}: {err}"))?;
    let prefix = format!(".{}", stamp(at, member));
    let (file, pending) = fs.create_temp(&dir, &prefix).map_err(|err| {
        let pattern = filepath::join(&[&dir, &format!("{prefix}*")]);
        let err = PathError::new("open", &pattern, err);
        format!("filing letter in {dir}: {err}")
    })?;
    let pending = pending.to_string_lossy().into_owned();
    let name = filepath::base(&pending).trim_start_matches('.');
    let path = filepath::join(&[&dir, &format!("{name}.md")]);
    let mut text = note.to_string();
    if !text.ends_with('\n') {
        text.push('\n');
    }
    let filed = match files::write_and_close(file, text.as_bytes()) {
        Ok(()) => publish(fs, &pending, &path, session_id),
        Err((call, err)) => {
            let doing = if call == "close" {
                "closing"
            } else {
                "writing"
            };
            let err = PathError::new(call, &pending, err);
            Err(format!("{doing} letter at {path}: {err}"))
        }
    };
    if filed.is_err() {
        let _ = fs.remove_file(&pending);
    }
    filed.map(|()| path)
}

fn publish(fs: &Fs, pending: &str, path: &str, session_id: &str) -> Result<(), String> {
    let beside = format!("{path}.json");
    if !session_id.is_empty() {
        let record = golang::json(&LetterSession {
            session_id: attn_protocol::SessionID::new(session_id),
        });
        let record = record.map_err(|err| err.to_string())? + "\n";
        fs.write(&beside, record, 0o600).map_err(|err| {
            let err = PathError::new("open", &beside, err);
            format!("recording letter session at {path}: {err}")
        })?;
    }
    fs.rename(pending, path).map_err(|err| {
        if !session_id.is_empty() {
            let _ = fs.remove_file(&beside);
        }
        let moved = format!("rename {pending} {path}: {}", golang::text::os_error(&err));
        format!("filing letter at {path}: {moved}")
    })
}

pub fn validate_handoff_note(note: &str) -> Result<(), String> {
    if note.trim().is_empty() {
        return Err(
            "a handoff is the letter you write to your successor; there is nothing to file".into(),
        );
    }
    if note.len() > MAX_HANDOFF_BYTES {
        return Err(format!(
            "this letter is {} bytes and one letter's limit is {MAX_HANDOFF_BYTES} — the longest letter ever filed is 6,601, so this is something other than a letter",
            note.len()
        ));
    }
    Ok(())
}
