//! Marks, keeps and cuts the sessions of the agents that speak ACP. No agent of the chat runs while a session is cut.

use std::io;
use std::path::Path;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use attn_adapters::chatdef::GoesBack;
use attn_foundation::launchenv::{self, Agent};
use attn_harness::Error;
use attn_harness::chatlog::SessionRef;
use attn_machine::supervise::START_DEADLINE;
use attn_network::acp::{
    ContentChunk, CursorUpdate, InitializeResult, LoadSessionParams, METHOD_INITIALIZE,
    METHOD_SESSION_LOAD, METHOD_SESSION_RESUME, METHOD_SESSION_REWIND, NoResult, RewindParams,
};
use attn_rt::golang::filepath;
use attn_rt::{CancelCtx, files, gojson, golang, process};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use super::compaction::{client_capabilities, initialize};
use super::handler::{Fx, Handler, INVALID_PARAMS};
use super::model::Asking;
use crate::chat::{NotSupported, Uncut, doing};

/// Ends a cut whose agent never answers. Receipt (2026-12-27): codex-acp 2.17.0 opened a session of 26,000 tokens in 1.7 s
/// and cut it at once, and OpenCode 2.4.5 copied one of 23,000 in 1.4 s.
const CUT_TRIPWIRE: Duration = Duration::from_secs(120);
const CUT_TIMER: &str = "acp-cut";

/// The most messages that OpenCode 2.4.5 gives at once.
const OPEN_CODE_PAGE: &str = "limit=200";

/// Keeps out the notice that OpenCode 2.4.5 puts into a copy, which says that the original conversation goes on.
const OPEN_CODE_SAYS_NO_FORK: &str = r#"{"plugins":["-opencode.fork-notice"]}"#;

/// Where pi-acp 0.0.36 names the file of each session, in the home folder.
const PI_SESSIONS: &str = ".pi/pi-acp/session-map.json";
/// Ends the wait for a map that stays unreadable. pi-acp empties the map and then fills it. Receipt (2026-12-28): on a machine
/// with a load of 45, maps of 14 KB to 2.4 MB rewritten as pi-acp does were unreadable for at most 0.2 s.
const PI_REWRITE_TRIPWIRE: Duration = Duration::from_secs(2);
const PI_REREAD: Duration = Duration::from_millis(10);
/// Follows the name of a session's file in that of its copy. Pi lists only the files that end in .jsonl.
const PI_KEPT: &str = ".attn-kept-";
const PI_CUTTING: &str = ".attn-cut-";

#[derive(Default, Deserialize)]
#[serde(default)]
struct Page {
    data: Vec<Message>,
    cursor: Cursor,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Message {
    id: String,
    #[serde(rename = "type")]
    kind: String,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Cursor {
    next: String,
}

#[derive(Serialize)]
struct Fork {
    #[serde(skip_serializing_if = "Option::is_none")]
    before: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Forked {
    data: Message,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Refused {
    message: String,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct PiSessions {
    sessions: std::collections::BTreeMap<String, PiSession>,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct PiSession {
    session_file: String,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct PiEntry {
    id: String,
}

fn whole(session: &str) -> SessionRef {
    SessionRef {
        session: session.into(),
        ..SessionRef::default()
    }
}

impl Fx<'_> {
    /// Notes the message that the run has now. A part of one is named after it, as `msg_1:reasoning:0`.
    pub(super) fn said_in(&mut self, session: &str, chunk: &ContentChunk) {
        let message = chunk.message_id.split(':').next().unwrap_or_default();
        if session == self.session && self.h.turn.open && !message.is_empty() {
            self.h.run_message = message.into();
        }
    }

    /// Marks the end of the run before this one. The agent gives the cursor once it has the prompt that follows it. Those it
    /// gives again as it loads a session name earlier places.
    pub(super) async fn mark_cursor(&mut self, cursor: CursorUpdate) -> Result<(), Error> {
        let capabilities = cursor.capabilities.unwrap_or_default();
        if capabilities.rewind.is_none() || !self.h.turn.open {
            return Ok(());
        }
        let mut before = self.ended.clone();
        if before.is_empty() {
            let log = self.h.chat.log();
            let ended = log.ends(log.last_end().await? - 1).await?.entries;
            before = ended
                .into_iter()
                .next()
                .map(|end| end.id)
                .unwrap_or_default();
        }
        if !before.is_empty() {
            self.st.mark_entry(before, cursor.cursor_id);
        }
        Ok(())
    }

    /// Marks the end of the run that ended in this step, for an agent that gives no cursors.
    pub(super) async fn mark_end(&mut self) {
        if self.ended.is_empty() || self.session.is_empty() || self.h.turn.open {
            return;
        }
        let said_last = std::mem::take(&mut self.h.run_message);
        let at = match self.h.chat.harness().def().goes_back {
            Some(GoesBack::InServerCopy) => said_last,
            Some(GoesBack::InFile) => match self.h.last_in_file(&self.session).await {
                Ok(last) => last,
                Err(err) => return self.h.chat.logf(&format!("mark the end of a run: {err}")),
            },
            _ => return,
        };
        if !at.is_empty() {
            self.st.mark_entry(self.ended.clone(), at);
        }
    }
}

impl Handler {
    pub(super) async fn keep_turns(&self, session: &str) -> Result<Option<SessionRef>, Error> {
        match self.way_back()? {
            GoesBack::AtCursor => Ok(None),
            GoesBack::InCopy | GoesBack::InServerCopy => Ok(Some(whole(session))),
            GoesBack::InFile => {
                let file = self.pi_file(session).await?;
                let copied = files::run(move |fs| copy_beside(fs, &file, PI_KEPT)).await;
                let at = copied.map_err(|err| doing("keep Pi's session file", err))?;
                Ok(Some(SessionRef {
                    at,
                    ..whole(session)
                }))
            }
        }
    }

    pub(super) async fn cut_turns(
        &self,
        ctx: &CancelCtx,
        session: &str,
        at: &str,
        again: bool,
    ) -> Result<SessionRef, Error> {
        match self.way_back()? {
            GoesBack::InCopy => Err(NotSupported.into()),
            GoesBack::InServerCopy => self.copy_on_server(ctx, session, at).await,
            GoesBack::AtCursor => {
                self.rewind(ctx, session, at, again).await?;
                Ok(whole(session))
            }
            GoesBack::InFile => {
                let (file, at) = (self.pi_file(session).await?, at.to_string());
                let cut = files::run(move |fs| cut_file(fs, &file, &at)).await;
                cut.map_err(|err| doing("cut Pi's session file", err))?;
                Ok(whole(session))
            }
        }
    }

    pub(super) async fn restore_turns(
        &self,
        kept: SessionRef,
        again: bool,
    ) -> Result<SessionRef, Error> {
        if kept.at.is_empty() {
            return Ok(kept);
        }
        let (copy, file) = (kept.at, self.pi_file(&kept.session).await?);
        let moved = files::run(move |fs| fs.rename(&copy, &file)).await;
        match moved {
            Err(err) if !(again && err.kind() == io::ErrorKind::NotFound) => {
                Err(doing("bring Pi's session file back", err))
            }
            _ => Ok(whole(&kept.session)),
        }
    }

    fn way_back(&self) -> Result<GoesBack, Error> {
        let def = self.chat.harness().def();
        def.way_back().ok_or_else(|| NotSupported.into())
    }

    async fn rewind(
        &self,
        ctx: &CancelCtx,
        session: &str,
        cursor: &str,
        again: bool,
    ) -> Result<(), Error> {
        let agents = self.agents();
        let has_asked = AtomicBool::new(false);
        let uncut = |err: Error| match again || has_asked.load(Ordering::Relaxed) {
            true => err,
            false => Uncut(err).into(),
        };
        let executable = agents.executable().await.map_err(uncut)?;
        let cwd = self.cwd().await;
        let rewind = |agent| rewind_session(agent, session, &cwd, cursor, &has_asked);
        let answer = agents.run_for(ctx, &executable, &cwd, CUT_TRIPWIRE, rewind);
        match answer.await.map_err(uncut)? {
            Err(NoResult::Refused(refused)) if again && refused.code == INVALID_PARAMS => Ok(()),
            Err(refused) if again => Err(refused.into()),
            Err(refused) => Err(Uncut(refused.into()).into()),
            Ok(()) => Ok(()),
        }
    }

    /// Opens a copy of the session that ends before the user's message that follows the mark.
    async fn copy_on_server(
        &self,
        ctx: &CancelCtx,
        session: &str,
        at: &str,
    ) -> Result<SessionRef, Error> {
        let fork = Fork {
            before: self.message_after(ctx, session, at).await?,
        };
        let (path, body) = (format!("/api/session/{session}/fork"), golang::json(&fork)?);
        let forked: Forked = self
            .ask_server(ctx, &["post", &path, "--data", &body])
            .await?;
        match forked.data.id.is_empty() {
            true => Err("OpenCode named no copy of the session".into()),
            false => Ok(whole(&forked.data.id)),
        }
    }

    async fn message_after(
        &self,
        ctx: &CancelCtx,
        session: &str,
        at: &str,
    ) -> Result<Option<String>, Error> {
        let mut after = None;
        let mut which = "order=desc".to_string();
        loop {
            let path = format!("/api/session/{session}/message?{OPEN_CODE_PAGE}&{which}");
            let page: Page = self.ask_server(ctx, &["get", &path]).await?;
            for message in page.data {
                if message.id == at {
                    return Ok(after);
                }
                if ["user", "compaction"].contains(&message.kind.as_str()) {
                    after = Some(message.id);
                }
            }
            if page.cursor.next.is_empty() {
                return Err("OpenCode's session has no such message any more".into());
            }
            which = format!("cursor={}", page.cursor.next);
        }
    }

    /// Asks a server that OpenCode starts for this request alone, so that none is left running.
    async fn ask_server<T: DeserializeOwned>(
        &self,
        ctx: &CancelCtx,
        request: &[&str],
    ) -> Result<T, Error> {
        let agents = self.agents();
        let executable = agents.executable().await?;
        let env = agents.env(&executable, Agent::default(), None).await;
        let mut command = process::command(&executable);
        command
            .args(["api", "--standalone"])
            .args(request)
            .current_dir(self.cwd().await)
            .env_clear()
            .envs(env.iter().filter_map(|entry| entry.split_once('=')))
            .env("OPENCODE_CONFIG_CONTENT", OPEN_CODE_SAYS_NO_FORK)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        let child = process::spawn(START_DEADLINE, command).await;
        let child = child.map_err(|err| doing(format!("start {executable}"), err))?;
        let clock = self.chat.host().clock();
        let mut tripwire = clock.new_timer(CUT_TIMER, CUT_TRIPWIRE);
        let answer = tokio::select! {
            biased;
            ended = ctx.done() => Err(ended.into()),
            answer = child.wait_with_output() => answer.map_err(Error::from),
            _ = tripwire.fired() => Err("OpenCode did not answer".into()),
        };
        tripwire.stop();
        let answer = answer?;
        if !answer.status.success() {
            let refused: Refused = gojson::read(&answer.stdout).unwrap_or_default();
            let said = String::from_utf8_lossy(&answer.stderr);
            let why = match refused.message.is_empty() {
                true => said.trim(),
                false => &refused.message,
            };
            return Err(format!("OpenCode refused: {why}").into());
        }
        Ok(gojson::parse(&answer.stdout)?)
    }

    async fn pi_file(&self, session: &str) -> Result<String, Error> {
        let mut known = self.pi_sessions().await?;
        let named = known.sessions.remove(session).unwrap_or_default();
        match named.session_file.is_empty() {
            true => Err("Pi does not know the session any more".into()),
            false => Ok(named.session_file),
        }
    }

    #[expect(
        clippy::disallowed_methods,
        reason = "it waits for another program to write a file"
    )]
    async fn pi_sessions(&self) -> Result<PiSessions, Error> {
        let login = self.chat.host().login_env().await;
        let map = filepath::join(&[launchenv::lookup(&login, "HOME"), PI_SESSIONS]);
        let reading = format!("read Pi's sessions in {map}");
        let started = Instant::now();
        loop {
            let at = map.clone();
            let written = files::run(move |fs| fs.read(&at)).await;
            let written = written.map_err(|err| doing(&reading, err))?;
            match gojson::parse(&written) {
                Ok(known) => return Ok(known),
                Err(err) if started.elapsed() > PI_REWRITE_TRIPWIRE => {
                    return Err(doing(&reading, err));
                }
                Err(_) => tokio::time::sleep(PI_REREAD).await,
            }
        }
    }

    async fn last_in_file(&self, session: &str) -> Result<String, Error> {
        let file = self.pi_file(session).await?;
        let written = files::run(move |fs| fs.read(&file)).await?;
        let mut lines = written.split(|byte| *byte == b'\n');
        let last = lines.rfind(|line| !line.is_empty()).unwrap_or_default();
        Ok(entry_id(last))
    }
}

async fn rewind_session(
    mut agent: Asking,
    session: &str,
    cwd: &str,
    cursor: &str,
    has_asked: &AtomicBool,
) -> Result<Result<(), NoResult>, Error> {
    let hello = initialize(client_capabilities());
    let said = agent.call(METHOD_INITIALIZE, &hello).await?;
    let said: InitializeResult = said.decode_result()?;
    let open = match said.agent_capabilities.session_capabilities.resume {
        Some(_) => METHOD_SESSION_RESUME,
        None => METHOD_SESSION_LOAD,
    };
    let params = LoadSessionParams {
        session_id: session.into(),
        cwd: cwd.into(),
        ..LoadSessionParams::default()
    };
    if let Some(refused) = agent.call(open, &params).await?.error {
        return Err(refused.to_string().into());
    }
    let params = RewindParams {
        session_id: session.into(),
        cursor_id: cursor.into(),
    };
    has_asked.store(true, Ordering::Relaxed);
    let answer = agent.call(METHOD_SESSION_REWIND, &params).await?;
    Ok(answer
        .error
        .map_or(Ok(()), |refused| Err(NoResult::Refused(refused))))
}

fn entry_id(line: &[u8]) -> String {
    let entry: PiEntry = gojson::read(line).unwrap_or_default();
    entry.id
}

fn copy_beside(fs: &files::Fs, file: &str, named: &str) -> io::Result<String> {
    write_beside(fs, file, named, &fs.read(file)?)
}

/// Writes a new file in the folder of another, named after it.
fn write_beside(fs: &files::Fs, file: &str, named: &str, content: &[u8]) -> io::Result<String> {
    use std::io::Write;
    let at = Path::new(file);
    let (dir, name) = (at.parent(), at.file_name().unwrap_or_default());
    let prefix = [&name.to_string_lossy(), named].concat();
    let (mut made, path) = fs.create_temp(dir.unwrap_or(at), &prefix)?;
    made.write_all(content)?;
    made.sync_all()?;
    Ok(path.to_string_lossy().into_owned())
}

/// Leaves the file with nothing after the entry.
fn cut_file(fs: &files::Fs, file: &str, last: &str) -> io::Result<()> {
    let written = fs.read(file)?;
    let mut end = 0;
    for line in written.split_inclusive(|byte| *byte == b'\n') {
        end += line.len();
        if entry_id(line) == last {
            let cut = write_beside(fs, file, PI_CUTTING, &written[..end])?;
            return fs.rename(cut, file);
        }
    }
    let gone = "the session has no such message any more";
    Err(io::Error::new(io::ErrorKind::NotFound, gone))
}
