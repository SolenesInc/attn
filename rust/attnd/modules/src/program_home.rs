//! The home's end of the channel on which an outpost runs a module's program. The home handles the program's lines as those
//! of a program that it runs itself.

use std::collections::BTreeMap;
use std::sync::Arc;

use attn_documents::notebook::hash;
use attn_machine::supervise::Exit;
use attn_modules::modules::{Program, Source};
use attn_protocol::OutpostState;
use attn_rt::{files, golang};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use parking_lot::Mutex;
use tokio::sync::{oneshot, watch};
use tokio_util::sync::CancellationToken;

use crate::module_commands::CALL_PROGRAM_STOPPED;
use crate::prelude::*;
use crate::program_channel::{
    FromHome, Hears, PROGRAM_CHANNEL, ProgramFile, ProgramStart, Tells, ToHome, ends_of,
};
use attnd_base::machines::outposts::reach;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::modules::module_programs::{
    OutpostProcess, OutpostProcessNow, ProgramKey, ProgramProcess,
};

/// The home's end of an open channel of a program that runs on an outpost.
pub struct Line {
    hears: Hears<ToHome>,
    tells: Tells,
}

/// What a home finds of a process whose channel closed, once the link is back.
pub enum Found {
    Held(Line),
    /// The outpost no longer has it, or the home no longer wants it.
    Lost,
}

/// The files of a version as a start names them, and the content of each by its hash.
fn named_files(source: &Source) -> (Vec<ProgramFile>, BTreeMap<String, String>) {
    let mut contents = BTreeMap::new();
    let named = source.files.iter().map(|(path, content)| {
        let hash = hash(content);
        contents.insert(hash.clone(), path.clone());
        let mode = match source.executables.contains(path) {
            true => 0o755,
            false => 0o644,
        };
        ProgramFile {
            path: path.clone(),
            hash,
            mode,
        }
    });
    (named.collect(), contents)
}

pub(super) fn not_connected(name: &str) -> String {
    format!("{name} is not connected. Connect it and try again.")
}

#[methods]
impl OutpostProcess {
    fn write(&self, line: &[u8]) -> Result<(), String> {
        if self.ends.is_cancelled() {
            return Err("write |1: file already closed".into());
        }
        let line = golang::tolerant_text(line);
        self.now.send_modify(|now| now.lines.keep(line.trim_end()));
        Ok(())
    }

    /// Has the outpost end the process, which closes its stdin and kills it after a grace, as the home does.
    fn end(&self) {
        self.ends.cancel();
    }

    fn is_away(&self) -> bool {
        self.now.borrow().is_away
    }

    async fn until(&self, is_so: impl FnMut(&OutpostProcessNow) -> bool) {
        let _ = self.now.subscribe().wait_for(is_so).await;
    }

    /// Tells the outpost what the home wrote after its last line there, what the home has of the program's output, and the
    /// stop. Returns once the channel has closed.
    async fn tell_all(&self, tells: &Tells) {
        let mut news = self.now.subscribe();
        let (mut heard, mut errors, mut sent) = {
            let now = news.borrow();
            (now.heard, now.errors, now.lines.taken)
        };
        let mut is_stop_told = false;
        loop {
            let next = {
                let now = news.borrow_and_update();
                if now.heard > heard || now.errors > errors {
                    (heard, errors) = (now.heard, now.errors);
                    let (n, err) = (heard, errors);
                    Some(FromHome::Got { n, err })
                } else if let Some((n, line)) = now.lines.after(sent) {
                    sent = n;
                    let line = line.to_string();
                    Some(FromHome::In { n, line })
                } else if self.ends.is_cancelled() && !is_stop_told {
                    is_stop_told = true;
                    Some(FromHome::stop())
                } else {
                    None
                }
            };
            if let Some(next) = next {
                if !tells.tell(next).await {
                    return;
                }
                continue;
            }
            tokio::select! {
                _ = news.changed() => {}
                () = self.ends.cancelled(), if !is_stop_told => {}
            }
        }
    }

    /// Waits until the home has handled what the process wrote. Called once.
    async fn wait(&self) -> Exit {
        let ended = self.ended.lock().take();
        let ended = ended.expect("a program is waited for once");
        ended.await.unwrap_or_default()
    }
}

#[methods]
impl Daemon {
    /// Has an outpost start the program from the files of this version, and sends the ones that it lacks. When the program
    /// is stopped first, the outpost hears that and nobody waits for it. An error is the whole reason that a person reads.
    pub(super) async fn start_on_outpost(
        self: &Arc<Self>,
        key: &ProgramKey,
        source: &Arc<Source>,
        program: &Program,
        stopped: &CancellationToken,
    ) -> Result<(OutpostProcess, Line, oneshot::Sender<Exit>), String> {
        let of = source.clone();
        let (files, contents) = files::run(move |_| named_files(&of)).await;
        let token = uuid::Uuid::new_v4().to_string();
        let start = ProgramStart {
            token: token.clone(),
            profile: key.profile.clone(),
            module: key.module.clone(),
            program: key.program.clone(),
            run: program.run.clone(),
            files,
        };
        let name = self.outpost_name(&key.machine).await;
        let not_connected = || not_connected(&name);
        let conn = self.outpost_conn(&key.machine).await;
        let conn = conn.map_err(|_| not_connected())?;
        if stopped.is_cancelled() {
            return Err(CALL_PROGRAM_STOPPED.into());
        }
        let ctx = conn.ctx().clone();
        let opened = conn.open(&ctx, PROGRAM_CHANNEL, b"").await;
        let (channel, requests) = opened.map_err(|_| not_connected())?;
        let (mut hears, tells) = ends_of::<ToHome>(conn.bulk(&ctx, channel, requests));
        self.want_token(&token);
        let starts = async {
            tells.tell(FromHome::Start(start)).await;
            loop {
                match hears.next().await {
                    Some(ToHome::Need { hashes }) => {
                        for hash in hashes {
                            let path = contents.get(&hash);
                            let Some(content) = path.and_then(|path| source.files.get(path)) else {
                                continue;
                            };
                            let content = BASE64.encode(content);
                            tells.tell(FromHome::File { hash, content }).await;
                        }
                    }
                    Some(ToHome::Started { pid }) => return Ok(pid),
                    Some(ToHome::Refused { reason, lacks }) if lacks.is_empty() => {
                        return Err(format!("Could not start the program on {name}: {reason}"));
                    }
                    Some(ToHome::Refused { lacks, .. }) => {
                        return Err(format!(
                            "{name} has no {lacks}, which this module needs. Install it there and try again."
                        ));
                    }
                    Some(_) => {}
                    None => return Err(not_connected()),
                }
            }
        };
        let started = tokio::select! {
            biased;
            () = stopped.cancelled() => None,
            started = starts => Some(started),
        };
        let Some(started) = started else {
            self.forget_token(&token);
            self.transports.go("programGivenUp", async move {
                tells.tell(FromHome::stop()).await;
                while hears.next().await.is_some() {}
            });
            return Err(CALL_PROGRAM_STOPPED.into());
        };
        let pid = started.inspect_err(|_| self.give_up_token(&key.machine, &token))?;
        let (tell_end, ended) = oneshot::channel();
        let process = OutpostProcess {
            token,
            pid,
            now: watch::Sender::default(),
            ends: CancellationToken::new(),
            ended: Mutex::new(Some(ended)),
        };
        Ok((process, Line { hears, tells }, tell_end))
    }

    fn want_token(&self, token: &str) {
        let mut state = self.modules.programs.state.lock();
        state.tokens.insert(token.to_owned());
    }

    fn forget_token(&self, token: &str) {
        self.modules.programs.state.lock().tokens.remove(token);
    }

    /// Has the outpost end what it holds under a token that the home no longer wants. When the link is away, the outpost
    /// names the token once it is back, and the home stops it then.
    fn give_up_token(self: &Arc<Self>, machine: &str, token: &str) {
        self.forget_token(token);
        self.stop_held_program(machine, token);
    }

    fn stop_held_program(self: &Arc<Self>, machine: &str, token: &str) {
        let (d, machine, token) = (self.clone(), machine.to_owned(), token.to_owned());
        self.transports.go("stopHeldProgram", async move {
            let Ok(conn) = d.outpost_conn(&machine).await else {
                return;
            };
            let ctx = conn.ctx().clone();
            let Ok((channel, requests)) = conn.open(&ctx, PROGRAM_CHANNEL, b"").await else {
                return;
            };
            let (mut hears, tells) = ends_of::<ToHome>(conn.bulk(&ctx, channel, requests));
            tells.tell(FromHome::Stop { token }).await;
            while hears.next().await.is_some() {}
        });
    }

    /// Stops each program that an outpost holds and this home does not want.
    pub fn stop_unwanted_programs(self: &Arc<Self>, machine: &str, held: &[String]) {
        let unwanted: Vec<&String> = {
            let state = self.modules.programs.state.lock();
            let held = held.iter();
            held.filter(|token| !state.tokens.contains(*token))
                .collect()
        };
        for token in unwanted {
            self.stop_held_program(machine, token);
        }
    }

    /// Ends each program that this home runs on the outpost, and returns once their runs have ended.
    pub async fn end_programs_on_outpost(&self, machine: &str) {
        let processes: Vec<Arc<ProgramProcess>> = {
            let mut state = self.modules.programs.state.lock();
            for (_, o) in state.on_call.extract_if(|key, _| key.machine == machine) {
                o.lock().stopped.cancel();
            }
            let processes = state.processes.values();
            let there = processes.filter(|p| p.key.machine == machine);
            there.cloned().collect()
        };
        for p in &processes {
            self.end_program(p);
        }
        for p in processes {
            p.exited.cancelled().await;
        }
    }

    /// Whether the home can reach the outpost now. A silent link counts, because it can come back as it is.
    pub(super) fn has_link_to(&self, machine: &str) -> bool {
        let dial = self.machines.outposts.dial(machine).map(|dial| dial.view());
        reach(true, dial.as_ref()).1 == attn_protocol::OutpostReach::Reachable
    }

    /// Handles what the program writes until it has ended on the outpost, over each link that comes. While the link is away
    /// the process stays as it is. Once it was stopped, a link that is silent or away ends it at the home.
    pub(super) async fn read_outpost_program(
        self: &Arc<Self>,
        p: &Arc<ProgramProcess>,
        process: &OutpostProcess,
        mut line: Line,
    ) -> Exit {
        let (machine, token) = (&p.key.machine, &process.token);
        loop {
            if let Some(exit) = self.read_while_linked(p, process, line).await {
                self.forget_token(token);
                return exit;
            }
            process.now.send_modify(|now| now.is_away = true);
            let found = tokio::select! {
                biased;
                () = process.ends.cancelled() => Found::Lost,
                found = self.find_again(machine, process) => found,
            };
            line = match found {
                Found::Held(line) => line,
                Found::Lost => {
                    self.give_up_token(machine, token);
                    return self.lost(machine).await;
                }
            };
        }
    }

    async fn lost(&self, machine: &str) -> Exit {
        let name = self.outpost_name(machine).await;
        Exit {
            error: format!("lost connection to {name}"),
            ..Exit::default()
        }
    }

    /// Handles what comes over one channel. None once that has closed, or is silent after a stop.
    async fn read_while_linked(
        self: &Arc<Self>,
        p: &Arc<ProgramProcess>,
        process: &OutpostProcess,
        line: Line,
    ) -> Option<Exit> {
        let Line { mut hears, tells } = line;
        let reads = async {
            loop {
                let heard = tokio::select! {
                    biased;
                    heard = hears.next() => heard,
                    () = self.stopped_behind_silence(&p.key.machine, process) => None,
                };
                match heard? {
                    ToHome::Out { n, line } => {
                        self.program_said(p, &line).await;
                        process.now.send_modify(|now| now.heard = n);
                    }
                    ToHome::Err { to, text, .. } => {
                        p.write_log(text).await;
                        process.now.send_modify(|now| now.errors = to);
                    }
                    ToHome::Got { n } => process.now.send_modify(|now| now.lines.take(n)),
                    ToHome::Ended { n, exit } => return Some((n, exit)),
                    _ => {}
                }
            }
        };
        let tells_all = async {
            process.tell_all(&tells).await;
            std::future::pending::<()>().await;
        };
        let (n, exit) = tokio::select! {
            biased;
            ended = reads => ended?,
            () = tells_all => return None,
        };
        let err = process.now.borrow().errors;
        self.transports.go("programEndTaken", async move {
            tells.tell(FromHome::Got { n, err }).await;
        });
        Some(exit.into())
    }

    /// Attaches to the process again as soon as a link to its outpost is there.
    async fn find_again(&self, machine: &str, process: &OutpostProcess) -> Found {
        let outposts = &self.machines.outposts;
        let mut changes = outposts.changes();
        loop {
            if outposts.dial(machine).is_none() {
                return Found::Lost;
            }
            if let Some(found) = self.attach_to_held(machine, process).await {
                return found;
            }
            if changes.changed().await.is_err() {
                return Found::Lost;
            }
        }
    }

    /// None when there is no link, or when it closes before the outpost has answered.
    async fn attach_to_held(&self, machine: &str, process: &OutpostProcess) -> Option<Found> {
        let conn = self.outpost_conn(machine).await.ok()?;
        let ctx = conn.ctx().clone();
        let opened = conn.open(&ctx, PROGRAM_CHANNEL, b"").await;
        let (channel, requests) = opened.ok()?;
        let (mut hears, tells) = ends_of::<ToHome>(conn.bulk(&ctx, channel, requests));
        let attach = {
            let now = process.now.borrow();
            FromHome::Attach {
                token: process.token.clone(),
                got: now.heard,
                err: now.errors,
            }
        };
        tells.tell(attach).await;
        match hears.next().await? {
            ToHome::Attached { got, ended } => {
                process.now.send_modify(|now| {
                    now.lines.take(got);
                    now.is_away = ended;
                });
                Some(Found::Held(Line { hears, tells }))
            }
            _ => Some(Found::Lost),
        }
    }

    /// Returns once the process was stopped and its outpost does not answer.
    async fn stopped_behind_silence(&self, machine: &str, process: &OutpostProcess) {
        process.ends.cancelled().await;
        let outposts = &self.machines.outposts;
        let mut changes = outposts.changes();
        loop {
            let dial = outposts.dial(machine).map(|dial| dial.view());
            if dial.is_none_or(|dial| dial.state != OutpostState::Connected) {
                return;
            }
            if changes.changed().await.is_err() {
                return;
            }
        }
    }
}
