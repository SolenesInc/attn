//! What the two ends of a program's channel say to each other: the home, and the outpost that runs a module's program for it.

use std::collections::BTreeSet;
use std::marker::PhantomData;
use std::sync::Arc;

use attn_links::bridge::BulkStream;
use attn_machine::supervise::Exit;
use attn_rt::{gojson, golang};
use attnd_macros::methods;
use attnd_state::modules::module_programs::Kept;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, ReadHalf, WriteHalf};
use tokio::sync::Mutex;

use crate::module_programs::NoStart;

/// Carries one JSON object on each line, in both directions.
pub(super) const PROGRAM_CHANNEL: &str = "module-program";

/// A channel begins with a start, an attach, or a stop that names a token. After a start the home sends the files that this
/// machine needs, and until it hears of the process it may only stop.
#[derive(Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(super) enum FromHome {
    Start(ProgramStart),
    /// Goes on with a process whose channel closed, after the last line and the place in its stderr that the home has.
    Attach {
        token: String,
        got: u64,
        err: u64,
    },
    File {
        hash: String,
        content: String,
    },
    In {
        n: u64,
        line: String,
    },
    Got {
        /// The program's last line that the home has handled.
        #[serde(default)]
        n: u64,
        /// The place in the program's stderr up to which the home has it.
        #[serde(default)]
        err: u64,
    },
    Stop {
        /// Names the program when the channel has none of its own.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        token: String,
    },
}

impl FromHome {
    pub(super) fn stop() -> FromHome {
        FromHome::Stop {
            token: String::new(),
        }
    }
}

#[derive(Serialize, Deserialize)]
pub(super) struct ProgramStart {
    pub(super) token: String,
    pub(super) profile: String,
    pub(super) module: String,
    pub(super) program: String,
    pub(super) run: Vec<String>,
    pub(super) files: Vec<ProgramFile>,
}

#[derive(Serialize, Deserialize)]
pub(super) struct ProgramFile {
    pub(super) path: String,
    pub(super) hash: String,
    pub(super) mode: u32,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(super) enum ToHome {
    Need {
        hashes: BTreeSet<String>,
    },
    Started {
        pid: i32,
    },
    /// Names the last line of the home that this machine has, and says whether the process has ended.
    Attached {
        got: u64,
        ended: bool,
    },
    Refused {
        reason: String,
        /// The program's command, when this machine has none of that name.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        lacks: String,
    },
    Out {
        n: u64,
        line: String,
    },
    /// The program's stderr between two places in its file. The text can be longer or shorter than that, because it
    /// replaces what is no UTF-8.
    Err {
        from: u64,
        to: u64,
        text: String,
    },
    Got {
        n: u64,
    },
    /// Takes the number after the last line's.
    Ended {
        n: u64,
        exit: Ending,
    },
}

impl From<NoStart> for ToHome {
    fn from(why: NoStart) -> ToHome {
        let reason = why.to_string();
        let lacks = match why {
            NoStart::Lacks { command, .. } => command,
            NoStart::Failed(_) => String::new(),
        };
        ToHome::Refused { reason, lacks }
    }
}

#[derive(Serialize, Deserialize)]
pub(super) struct Ending {
    #[serde(skip_serializing_if = "Option::is_none")]
    code: Option<i32>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    signal: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    error: String,
}

impl From<Exit> for Ending {
    fn from(exit: Exit) -> Ending {
        Ending {
            code: exit.exit_code,
            signal: exit.signal,
            error: exit.error,
        }
    }
}

impl From<Ending> for Exit {
    fn from(ending: Ending) -> Exit {
        Exit {
            at: None,
            exit_code: ending.code,
            signal: ending.signal,
            error: ending.error,
        }
    }
}

#[methods]
impl Kept {
    /// The number of the last line, taken or not.
    pub fn last(&self) -> u64 {
        self.taken + self.lines.len() as u64
    }

    pub fn keep(&mut self, line: &str) {
        self.lines.push_back(line.into());
    }

    /// Lets go of each line up to there, because the other end has them.
    pub fn take(&mut self, n: u64) {
        let let_go = n.saturating_sub(self.taken).min(self.lines.len() as u64);
        self.lines.drain(..let_go as usize);
        self.taken = self.taken.max(n);
    }

    /// The line after that number.
    pub fn after(&self, n: u64) -> Option<(u64, Arc<str>)> {
        let at = usize::try_from(n.checked_sub(self.taken)?).ok()?;
        Some((n + 1, self.lines.get(at)?.clone()))
    }
}

/// The two halves of one end of the channel. The channel closes once both are dropped.
pub(super) fn ends_of<T>(stream: BulkStream) -> (Hears<T>, Tells) {
    let (from, to) = tokio::io::split(stream);
    let hears = Hears {
        from: BufReader::new(from),
        line: Vec::new(),
        of: PhantomData,
    };
    (hears, Tells(Mutex::new(to)))
}

pub(super) struct Hears<T> {
    from: BufReader<ReadHalf<BulkStream>>,
    line: Vec<u8>,
    of: PhantomData<fn() -> T>,
}

impl<T: DeserializeOwned> Hears<T> {
    /// None once the channel has closed, and for what this build cannot read. Dropped while it waits, it loses nothing.
    pub(super) async fn next(&mut self) -> Option<T> {
        self.from.read_until(b'\n', &mut self.line).await.ok()?;
        let line = std::mem::take(&mut self.line);
        gojson::parse(&line).ok()
    }
}

impl Hears<FromHome> {
    /// Returns once the home wants no process any more.
    pub(super) async fn gives_up(&mut self) {
        while !matches!(self.next().await, None | Some(FromHome::Stop { .. })) {}
    }
}

pub(super) struct Tells(Mutex<WriteHalf<BulkStream>>);

impl Tells {
    /// False once the channel has closed. Await it to its end: dropped midway, it leaves a part of a line.
    pub(super) async fn tell(&self, message: impl Serialize) -> bool {
        let Ok(mut line) = golang::json(&message) else {
            return false;
        };
        line.push('\n');
        self.0.lock().await.write_all(line.as_bytes()).await.is_ok()
    }
}
