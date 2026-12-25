use std::io::ErrorKind;
use std::sync::Arc;
use std::time::SystemTime;

use attn_documents::fsdoc::{Store, Written};
use attn_foundation::command::HandlerError;
use attn_garden::crew::{CHARTER_FILE_NAME, MAX_HANDOFF_FILE_BYTES, Member};
use attn_protocol::{
    CrewCharterDocument, CrewCharterGetMessage, CrewCharterGetResult, CrewCharterGetResultMessage,
    CrewCharterSetMessage, CrewCharterSetResult, CrewCharterSetResultMessage, CrewHandoffDocument,
    CrewHandoffGetMessage, CrewHandoffGetResult, CrewHandoffGetResultMessage, CrewHandoffSummary,
    CrewHandoffsGetMessage, CrewHandoffsGetResult, CrewHandoffsGetResultMessage,
};
use attn_rt::files::{self, Fs};
use attn_rt::golang::text::PathError;
use attn_rt::golang::{self, filepath, quote, timeparse};
use attn_rt::receive::{
    Beside, From, Recovery, Refusal, Reply, Rules, SocketCaller, within_profile,
};
use serde::Serialize;

use super::crew_paths::{
    require_crew_files, validate_crew_handoffs_dir, validate_crew_letter_path,
};
use super::members::CrewAsker;
use crate::daemon::websocket::WsClient;
use crate::daemon::{Daemon, Features};

const HANDOFF_STAMP_LAYOUT: &str = "2006-01-02T15-04Z";
const RFC3339_LAYOUT: &str = "2006-01-02T15:04:05Z07:00";

macro_rules! serve_document {
    ($f:ident, $message:ident, $answer:ident, $app:expr, $socket:expr) => {
        $f.commands.app(
            $app,
            Beside,
            within_profile(|d: &Daemon, profile, m: &$message| {
                Box::pin(d.require_crew_request(
                    profile,
                    m.profile_id.as_deref(),
                    m.source_session_id.as_deref(),
                    &m.member,
                ))
            }),
            Recovery::Served,
            Rules {
                refuses: Some(
                    |d: &Daemon, client: &Arc<WsClient>, m: &$message, refusal: &Refusal| {
                        let refused = $answer {
                            request_id: m.request_id.clone().unwrap_or_default(),
                            error: Some(refusal.reason().into()),
                            ..$answer::new()
                        };
                        d.send_to_client(client, &refused);
                    },
                ),
                ..Rules::default()
            },
        );
        $f.commands.socket(
            $socket,
            within_profile(|d: &Daemon, profile, m: &$message| {
                Box::pin(d.require_crew_request(
                    profile,
                    m.profile_id.as_deref(),
                    m.source_session_id.as_deref(),
                    &m.member,
                ))
            })
            .caller_in(|m| m.source_session_id.as_deref()),
            Recovery::Served,
        );
    };
}

pub fn register(f: &mut Features) {
    serve_document!(
        f,
        CrewCharterGetMessage,
        CrewCharterGetResultMessage,
        Daemon::crew_charter_get_app,
        Daemon::crew_charter_get_socket
    );
    serve_document!(
        f,
        CrewCharterSetMessage,
        CrewCharterSetResultMessage,
        Daemon::crew_charter_set_app,
        Daemon::crew_charter_set_socket
    );
    serve_document!(
        f,
        CrewHandoffsGetMessage,
        CrewHandoffsGetResultMessage,
        Daemon::crew_handoffs_get_app,
        Daemon::crew_handoffs_get_socket
    );
    serve_document!(
        f,
        CrewHandoffGetMessage,
        CrewHandoffGetResultMessage,
        Daemon::crew_handoff_get_app,
        Daemon::crew_handoff_get_socket
    );
}

#[derive(Serialize)]
pub struct Failed {
    error: String,
}

type Answer<T> = Reply<T, Failed>;

fn answer<T>(verb: &str, result: Result<T, HandlerError>) -> Answer<T> {
    Reply(result.map_err(|err| Failed {
        error: format!("crew {verb}: {err}"),
    }))
}

fn app_asker(from: &From<Daemon>, session: Option<String>) -> CrewAsker {
    CrewAsker {
        session: session.unwrap_or_default(),
        profile: from.profile.clone(),
    }
}

fn socket_asker(
    caller: SocketCaller,
    session: Option<String>,
    profile: Option<String>,
) -> CrewAsker {
    let named = profile.unwrap_or_default().trim().to_string();
    CrewAsker {
        session: session.unwrap_or_default(),
        profile: Some(named)
            .filter(|named| !named.is_empty())
            .unwrap_or(caller.profile),
    }
}

/// The id that the answer carries, or why the request gets none.
fn asked_request(id: Option<String>) -> (String, Result<(), HandlerError>) {
    let id = id.unwrap_or_default().trim().to_string();
    let asked = match id.is_empty() {
        true => Err("missing request id".into()),
        false => Ok(()),
    };
    (id, asked)
}

fn read_charter(fs: &Fs, data_root: &str, member: &Member) -> Result<CrewCharterDocument, String> {
    let (content, token) = Store::new(&member.home_dir(data_root))
        .read(fs, CHARTER_FILE_NAME)
        .map_err(|err| format!("reading {}'s charter: {err}", member.name))?;
    Ok(CrewCharterDocument {
        content: golang::tolerant_text(&content).into_owned(),
        token,
    })
}

fn save_charter(
    fs: &Fs,
    data_root: &str,
    member: Member,
    content: String,
    expected: &str,
) -> Result<CrewCharterSetResult, String> {
    let store = Store::new(&member.home_dir(data_root));
    let written = store.write(fs, CHARTER_FILE_NAME, content.as_bytes(), expected);
    let written = written.map_err(|err| format!("saving {}'s charter: {err}", member.name))?;
    let (conflict, charter) = match written {
        Written::Hash(token) => (false, CrewCharterDocument { content, token }),
        Written::Conflict { .. } => (true, read_charter(fs, data_root, &member)?),
    };
    Ok(CrewCharterSetResult {
        member: member.id,
        conflict,
        charter,
    })
}

pub fn crew_handoff_time(filename: &str) -> Result<SystemTime, String> {
    let length = HANDOFF_STAMP_LAYOUT.len();
    let named = filename
        .strip_suffix(".md")
        .filter(|_| filename.len() > length);
    let stamp = named.and_then(|_| filename.get(..length));
    let stamp = stamp.filter(|_| filename.as_bytes()[length] == b'-');
    let Some(stamp) = stamp else {
        return Err(format!(
            "handoff filename {} does not carry a {HANDOFF_STAMP_LAYOUT} UTC date",
            quote(filename)
        ));
    };
    let clock = stamp.strip_suffix('Z');
    let parsed = match clock.and_then(|clock| clock.rsplit_once('-')) {
        Some((hour, minute)) => {
            let seconds = format!(":{minute}:00Z");
            timeparse::rfc3339(format!("{hour}{seconds}").as_bytes()).map_err(|err| {
                err.replace(&seconds, &format!("-{minute}Z"))
                    .replace(RFC3339_LAYOUT, HANDOFF_STAMP_LAYOUT)
            })
        }
        None => Err(format!(
            "parsing time {} as {}",
            quote(stamp),
            quote(HANDOFF_STAMP_LAYOUT)
        )),
    };
    parsed.map_err(|err| {
        format!(
            "handoff filename {} has an invalid date: {err}",
            quote(filename)
        )
    })
}

/// The member's letters, newest first, and what the log says of the files that are none.
fn list_handoffs(
    fs: &Fs,
    data_root: &str,
    member: &Member,
) -> Result<(Vec<CrewHandoffSummary>, Vec<String>), String> {
    let name = &member.name;
    let dir = validate_crew_handoffs_dir(fs, data_root, member)?;
    let entries = match fs.read_dir(&dir) {
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(Default::default()),
        read => read.map_err(|err| {
            let err = PathError::new("open", &dir, err);
            format!("reading {name}'s handoff history: {err}")
        })?,
    };
    let (mut handoffs, mut skipped) = (Vec::new(), Vec::new());
    for entry in entries {
        let filename = entry.file_name().to_string_lossy().into_owned();
        let is_dir = entry.file_type().is_ok_and(|kind| kind.is_dir());
        if is_dir || filename.ends_with(".md.json") || filename.ends_with(".pending") {
            continue;
        }
        let quoted = quote(&filename);
        let Ok(occurred_at) = crew_handoff_time(&filename) else {
            skipped.push(format!(
                "crew: {name}'s handoffs dir holds {quoted}, which is not a filed letter; skipping it"
            ));
            continue;
        };
        let letter = filepath::join(&[&dir, &filename]);
        if let Err(err) = validate_crew_letter_path(fs, data_root, member, &letter) {
            skipped.push(format!("crew: skipping {name}'s handoff {quoted}: {err}"));
            continue;
        }
        handoffs.push(CrewHandoffSummary {
            filename,
            occurred_at: golang::rfc3339_nano(occurred_at),
        });
    }
    handoffs.sort_by(|a, b| b.filename.cmp(&a.filename));
    Ok((handoffs, skipped))
}

fn read_handoff(
    fs: &Fs,
    data_root: &str,
    member: &Member,
    filename: &str,
) -> Result<CrewHandoffDocument, String> {
    let name = &member.name;
    let dir = validate_crew_handoffs_dir(fs, data_root, member)?;
    let filename = filename.trim();
    if filename.is_empty() || filename != filepath::base(filename) {
        return Err(format!(
            "handoff {} is not a filename in {name}'s handoff history",
            quote(filename)
        ));
    }
    let reading = |err| format!("reading {name}'s handoff {filename}: {err}");
    let occurred_at = crew_handoff_time(filename).map_err(reading)?;
    let letter = filepath::join(&[&dir, filename]);
    validate_crew_letter_path(fs, data_root, member, &letter)?;
    let (content, token) = Store::new(&dir)
        .read_with_limit(fs, filename, MAX_HANDOFF_FILE_BYTES as u64)
        .map_err(reading)?;
    Ok(CrewHandoffDocument {
        filename: filename.into(),
        occurred_at: golang::rfc3339_nano(occurred_at),
        content: golang::tolerant_text(&content).into_owned(),
        token,
    })
}

impl Daemon {
    async fn crew_charter_get(
        &self,
        asker: CrewAsker,
        named: &str,
    ) -> Result<CrewCharterGetResult, HandlerError> {
        let member = self.crew_asked_member(&asker, named).await?;
        let data_root = self.data_root_text();
        let read = files::outside(move |fs| {
            require_crew_files(fs, &data_root, &member)?;
            let charter = read_charter(fs, &data_root, &member)?;
            Ok::<_, String>(CrewCharterGetResult {
                member: member.id,
                charter,
            })
        });
        Ok(read.await?)
    }

    /// The write takes the lock along, so that a caller who leaves does not let the next save run beside it.
    async fn crew_charter_set(
        &self,
        asker: CrewAsker,
        named: &str,
        content: String,
        expected: &str,
    ) -> Result<CrewCharterSetResult, HandlerError> {
        let saving = self.crew.charters.clone().lock_owned().await;
        let member = self.crew_asked_member(&asker, named).await?;
        let (data_root, expected) = (self.data_root_text(), expected.trim().to_string());
        let saved = files::outside(move |fs| {
            let _saving = saving;
            require_crew_files(fs, &data_root, &member)?;
            if expected.is_empty() {
                return Err(format!(
                    "saving {}'s charter requires the content token that was read",
                    member.name
                ));
            }
            save_charter(fs, &data_root, member, content, &expected)
        });
        Ok(saved.await?)
    }

    async fn crew_handoffs_get(
        &self,
        asker: CrewAsker,
        named: &str,
    ) -> Result<CrewHandoffsGetResult, HandlerError> {
        let member = self.crew_asked_member(&asker, named).await?;
        let (data_root, id) = (self.data_root_text(), member.id.clone());
        let listed = files::outside(move |fs| list_handoffs(fs, &data_root, &member));
        let (handoffs, skipped) = listed.await?;
        for line in skipped {
            self.logf(&line);
        }
        Ok(CrewHandoffsGetResult {
            member: id,
            handoffs,
        })
    }

    async fn crew_handoff_get(
        &self,
        asker: CrewAsker,
        named: &str,
        filename: String,
    ) -> Result<CrewHandoffGetResult, HandlerError> {
        let member = self.crew_asked_member(&asker, named).await?;
        let (data_root, id) = (self.data_root_text(), member.id.clone());
        let read = files::outside(move |fs| read_handoff(fs, &data_root, &member, &filename));
        Ok(CrewHandoffGetResult {
            member: id,
            handoff: read.await?,
        })
    }

    async fn crew_charter_get_socket(
        self: Arc<Self>,
        caller: SocketCaller,
        m: CrewCharterGetMessage,
    ) -> Answer<CrewCharterGetResult> {
        let asker = socket_asker(caller, m.source_session_id, m.profile_id);
        answer(
            "read charter",
            self.crew_charter_get(asker, &m.member).await,
        )
    }

    async fn crew_charter_set_socket(
        self: Arc<Self>,
        caller: SocketCaller,
        m: CrewCharterSetMessage,
    ) -> Answer<CrewCharterSetResult> {
        let asker = socket_asker(caller, m.source_session_id, m.profile_id);
        let saved = self.crew_charter_set(asker, &m.member, m.content, &m.expected_token);
        answer("save charter", saved.await)
    }

    async fn crew_handoffs_get_socket(
        self: Arc<Self>,
        caller: SocketCaller,
        m: CrewHandoffsGetMessage,
    ) -> Answer<CrewHandoffsGetResult> {
        let asker = socket_asker(caller, m.source_session_id, m.profile_id);
        answer(
            "read handoffs",
            self.crew_handoffs_get(asker, &m.member).await,
        )
    }

    async fn crew_handoff_get_socket(
        self: Arc<Self>,
        caller: SocketCaller,
        m: CrewHandoffGetMessage,
    ) -> Answer<CrewHandoffGetResult> {
        let asker = socket_asker(caller, m.source_session_id, m.profile_id);
        let read = self.crew_handoff_get(asker, &m.member, m.filename);
        answer("read handoff", read.await)
    }

    async fn crew_charter_get_app(self: Arc<Self>, from: From<Self>, m: CrewCharterGetMessage) {
        let (request_id, asked) = asked_request(m.request_id);
        let asker = app_asker(&from, m.source_session_id);
        let read = async {
            asked?;
            self.crew_charter_get(asker, &m.member).await
        };
        let mut answer = CrewCharterGetResultMessage {
            request_id,
            ..CrewCharterGetResultMessage::new()
        };
        match read.await {
            Ok(read) => {
                answer.success = true;
                (answer.member, answer.charter) = (Some(read.member), Some(read.charter));
            }
            Err(err) => answer.error = Some(err.to_string()),
        }
        self.send_to_client(&from.client, &answer);
    }

    async fn crew_charter_set_app(self: Arc<Self>, from: From<Self>, m: CrewCharterSetMessage) {
        let (request_id, asked) = asked_request(m.request_id);
        let asker = app_asker(&from, m.source_session_id);
        let save = async {
            asked?;
            self.crew_charter_set(asker, &m.member, m.content, &m.expected_token)
                .await
        };
        let mut answer = CrewCharterSetResultMessage {
            request_id,
            ..CrewCharterSetResultMessage::new()
        };
        match save.await {
            Ok(saved) => {
                (answer.success, answer.conflict) = (true, saved.conflict);
                (answer.member, answer.charter) = (Some(saved.member), Some(saved.charter));
            }
            Err(err) => answer.error = Some(err.to_string()),
        }
        self.send_to_client(&from.client, &answer);
    }

    async fn crew_handoffs_get_app(self: Arc<Self>, from: From<Self>, m: CrewHandoffsGetMessage) {
        let (request_id, asked) = asked_request(m.request_id);
        let asker = app_asker(&from, m.source_session_id);
        let read = async {
            asked?;
            self.crew_handoffs_get(asker, &m.member).await
        };
        let mut answer = CrewHandoffsGetResultMessage {
            request_id,
            ..CrewHandoffsGetResultMessage::new()
        };
        match read.await {
            Ok(read) => {
                answer.success = true;
                (answer.member, answer.handoffs) = (Some(read.member), read.handoffs);
            }
            Err(err) => answer.error = Some(err.to_string()),
        }
        self.send_to_client(&from.client, &answer);
    }

    async fn crew_handoff_get_app(self: Arc<Self>, from: From<Self>, m: CrewHandoffGetMessage) {
        let (request_id, asked) = asked_request(m.request_id);
        let asker = app_asker(&from, m.source_session_id);
        let read = async {
            asked?;
            self.crew_handoff_get(asker, &m.member, m.filename).await
        };
        let mut answer = CrewHandoffGetResultMessage {
            request_id,
            ..CrewHandoffGetResultMessage::new()
        };
        match read.await {
            Ok(read) => {
                answer.success = true;
                (answer.member, answer.handoff) = (Some(read.member), Some(read.handoff));
            }
            Err(err) => answer.error = Some(err.to_string()),
        }
        self.send_to_client(&from.client, &answer);
    }
}
