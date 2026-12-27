//! The home's end of the channel on which an outpost runs a module's program. The home handles the program's lines as those
//! of a program that it runs itself.

use std::collections::BTreeMap;
use std::sync::Arc;

use attn_documents::notebook::hash;
use attn_links::bridge::State;
use attn_machine::supervise::Exit;
use attn_modules::modules::{Program, Source};
use attn_rt::{files, golang};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use parking_lot::Mutex;
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;

use crate::module_commands::CALL_PROGRAM_STOPPED;
use crate::prelude::*;
use crate::program_channel::{
    FromHome, Hears, PROGRAM_CHANNEL, ProgramFile, ProgramStart, Tells, ToHome, ends_of,
};
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::modules::module_programs::{
    OutpostProcess, ProgramKey, ProgramProcess, ToOutpost,
};

/// A program that runs on an outpost, before the home reads its lines.
pub struct Started {
    pid: i32,
    hears: Hears<ToHome>,
    tells: Tells,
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

#[methods]
impl OutpostProcess {
    fn write(&self, line: &[u8]) -> Result<(), String> {
        let gone = "write |1: file already closed";
        if self.ends.is_cancelled() {
            return Err(gone.into());
        }
        let line = golang::tolerant_text(line).trim_end().to_owned();
        let sent = self.to.send(ToOutpost::In(line));
        sent.map_err(|_| gone.into())
    }

    /// Has the outpost end the process, which closes its stdin and kills it after a grace, as the home does.
    fn end(&self) {
        self.ends.cancel();
        let _ = self.to.send(ToOutpost::Stop);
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
    ) -> Result<Started, String> {
        let of = source.clone();
        let (files, contents) = files::run(move |_| named_files(&of)).await;
        let start = ProgramStart {
            profile: key.profile.clone(),
            module: key.module.clone(),
            program: key.program.clone(),
            run: program.run.clone(),
            files,
        };
        let name = self.outpost_name(&key.machine).await;
        let not_connected = || format!("{name} is not connected. Connect it and try again.");
        let conn = self.outpost_conn(&key.machine).await;
        let conn = conn.map_err(|_| not_connected())?;
        if stopped.is_cancelled() {
            return Err(CALL_PROGRAM_STOPPED.into());
        }
        let ctx = conn.ctx().clone();
        let opened = conn.open(&ctx, PROGRAM_CHANNEL, b"").await;
        let (channel, requests) = opened.map_err(|_| not_connected())?;
        let (mut hears, tells) = ends_of::<ToHome>(conn.bulk(&ctx, channel, requests));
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
            self.transports.go("programGivenUp", async move {
                tells.tell(FromHome::Stop).await;
                while hears.next().await.is_some() {}
            });
            return Err(CALL_PROGRAM_STOPPED.into());
        };
        Ok(Started {
            pid: started?,
            hears,
            tells,
        })
    }

    /// The process as the home holds it, what the home hears of it, and where its end is told.
    pub(super) fn hold_outpost_process(
        &self,
        started: Started,
    ) -> (OutpostProcess, Hears<ToHome>, oneshot::Sender<Exit>) {
        let Started { pid, hears, tells } = started;
        let (to, mut told) = mpsc::unbounded_channel();
        self.transports.go("programOnOutpost", async move {
            let mut n = 0;
            while let Some(next) = told.recv().await {
                let is_last = matches!(next, ToOutpost::Stop);
                let message = match next {
                    ToOutpost::In(line) => {
                        n += 1;
                        FromHome::In { n, line }
                    }
                    ToOutpost::HasErrors(err) => FromHome::Got { err },
                    ToOutpost::Stop => FromHome::Stop,
                };
                if !tells.tell(message).await || is_last {
                    return;
                }
            }
        });
        let (tell_end, ended) = oneshot::channel();
        let process = OutpostProcess {
            pid,
            to,
            ends: CancellationToken::new(),
            ended: Mutex::new(Some(ended)),
        };
        (process, hears, tell_end)
    }

    /// Handles what the program writes until it has ended on the outpost. A link that closes ends it at the home too, and so
    /// does a silent one once the program was stopped.
    pub(super) async fn read_outpost_program(
        self: &Arc<Self>,
        p: &Arc<ProgramProcess>,
        process: &OutpostProcess,
        mut hears: Hears<ToHome>,
    ) -> Exit {
        loop {
            let heard = tokio::select! {
                biased;
                heard = hears.next() => heard,
                () = self.stopped_behind_silence(&p.key.machine, process) => None,
            };
            match heard {
                Some(ToHome::Out { line, .. }) => self.program_said(p, &line).await,
                Some(ToHome::Err { to, text, .. }) => {
                    p.write_log(text).await;
                    let _ = process.to.send(ToOutpost::HasErrors(to));
                }
                Some(ToHome::Ended { exit, .. }) => return exit.into(),
                Some(_) => {}
                None => {
                    let name = self.outpost_name(&p.key.machine).await;
                    return Exit {
                        error: format!("lost connection to {name}"),
                        ..Exit::default()
                    };
                }
            }
        }
    }

    /// Returns once the process was stopped and its outpost does not answer.
    async fn stopped_behind_silence(&self, machine: &str, process: &OutpostProcess) {
        process.ends.cancelled().await;
        let outposts = &self.machines.outposts;
        let mut changes = outposts.changes();
        loop {
            let dial = outposts.dial(machine).map(|dial| dial.view());
            if dial.is_none_or(|dial| dial.state != State::Connected) {
                return;
            }
            if changes.changed().await.is_err() {
                return;
            }
        }
    }
}
