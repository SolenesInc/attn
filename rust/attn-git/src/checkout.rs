//! Go's internal/daemon/internal/checkout: whether a session can start in a folder.

use std::sync::Arc;

use attn_protocol::{CheckoutInspectMessage, CheckoutInspection};
use attn_rt::golang::quote;
use attn_rt::{BoxFuture, CancelCtx, files};

use crate::Result;
use crate::disk;
use crate::error::Error;

#[derive(Debug, Clone)]
enum State {
    /// None when nothing was inspected.
    Failed(Option<Error>),
    Missing,
    NotDirectory,
    Present,
}

/// Its default is a folder that nobody inspected.
#[derive(Debug, Clone)]
pub struct Verdict {
    state: State,
    inspection: CheckoutInspection,
}

impl Default for Verdict {
    fn default() -> Verdict {
        Verdict {
            state: State::Failed(None),
            inspection: CheckoutInspection::default(),
        }
    }
}

/// What the machine of a folder answered about it, or why it gave no answer.
pub type Inspected = Result<CheckoutInspection>;

impl Verdict {
    pub fn decide(inspected: Inspected) -> Verdict {
        match inspected {
            Err(err) => Verdict {
                state: State::Failed(Some(err)),
                ..Verdict::default()
            },
            Ok(inspection) => Verdict {
                state: match (inspection.exists, inspection.is_directory) {
                    (false, _) => State::Missing,
                    (true, false) => State::NotDirectory,
                    (true, true) => State::Present,
                },
                inspection,
            },
        }
    }

    /// Looks on this machine.
    pub async fn local(path: &str) -> Verdict {
        let mut inspection = CheckoutInspection {
            cwd: path.into(),
            ..CheckoutInspection::default()
        };
        let looked = path.to_string();
        let state = match files::outside(move |fs| disk::stat(fs, &looked)).await {
            Err(err) if err.not_found() => State::Missing,
            Err(err) => State::Failed(Some(err)),
            Ok(info) => {
                (inspection.exists, inspection.is_directory) = (true, info.is_dir());
                if info.is_dir() {
                    State::Present
                } else {
                    State::NotDirectory
                }
            }
        };
        Verdict { state, inspection }
    }

    pub fn present(&self) -> bool {
        matches!(self.state, State::Present)
    }

    pub fn missing(&self) -> bool {
        matches!(self.state, State::Missing)
    }

    pub fn error(&self) -> Option<&Error> {
        match &self.state {
            State::Failed(err) => err.as_ref(),
            _ => None,
        }
    }

    pub fn inspection(&self) -> &CheckoutInspection {
        &self.inspection
    }

    pub fn require(self) -> Result<CheckoutInspection> {
        let cwd = &self.inspection.cwd;
        Err(match self.state {
            State::Present => return Ok(self.inspection),
            State::Missing => Error::new(format!("delegation directory {cwd} does not exist")),
            State::NotDirectory => {
                Error::new(format!("delegation directory is not a directory: {cwd}"))
            }
            State::Failed(None) => Error::new("delegation directory was not inspected"),
            State::Failed(Some(err)) => err.within("delegation directory"),
        })
    }
}

#[derive(Debug, Clone, Default)]
pub struct Target {
    pub machine: String,
    pub cwd: String,
    pub refs: Vec<String>,
    pub worktree_branch: Option<String>,
    pub worktree_path: Option<String>,
    pub directories: Vec<String>,
}

impl Target {
    fn message(self) -> CheckoutInspectMessage {
        let named = |items: Vec<String>| Some(items).filter(|items| !items.is_empty());
        CheckoutInspectMessage {
            host: self.machine,
            cwd: self.cwd,
            refs: named(self.refs),
            worktree_branch: self.worktree_branch,
            worktree_path: self.worktree_path,
            directories: named(self.directories),
            ..CheckoutInspectMessage::new()
        }
    }
}

/// Asks the machine of the message.
pub type Inspector =
    Arc<dyn Fn(CancelCtx, CheckoutInspectMessage) -> BoxFuture<Inspected> + Send + Sync>;

#[derive(Clone)]
pub struct Resolver {
    inspect: Inspector,
    present: Inspector,
}

/// A folder that one start on one machine may use.
#[derive(Debug, Clone)]
pub struct Admission {
    subject: String,
    machine: String,
    inspection: CheckoutInspection,
}

impl Resolver {
    /// The second only says whether the folder is there.
    pub fn new(inspect: Inspector, present: Inspector) -> Resolver {
        Resolver { inspect, present }
    }

    pub async fn inspect(&self, ctx: &CancelCtx, target: Target) -> Verdict {
        Verdict::decide((self.inspect)(ctx.clone(), target.message()).await)
    }

    pub async fn admit(&self, ctx: &CancelCtx, subject: &str, target: Target) -> Result<Admission> {
        named(subject)?;
        let machine = target.machine.clone();
        let verdict = self.inspect(ctx, target).await;
        Admission::of(subject, &machine, verdict)
    }

    pub async fn admit_present(
        &self,
        ctx: &CancelCtx,
        subject: &str,
        machine: &str,
        cwd: &str,
    ) -> Result<Admission> {
        named(subject)?;
        let target = Target {
            machine: machine.into(),
            cwd: cwd.into(),
            ..Target::default()
        };
        let verdict = Verdict::decide((self.present)(ctx.clone(), target.message()).await);
        Admission::of(subject, machine, verdict)
    }
}

fn named(subject: &str) -> Result<()> {
    if subject.is_empty() {
        return Err(Error::new("admit a directory for no start"));
    }
    Ok(())
}

impl Admission {
    fn of(subject: &str, machine: &str, verdict: Verdict) -> Result<Admission> {
        Ok(Admission {
            subject: subject.into(),
            machine: machine.into(),
            inspection: verdict.require()?,
        })
    }

    /// Admits a folder that an earlier start recorded, without looking.
    pub fn recorded(subject: &str, machine: &str, directory: &str) -> Result<Admission> {
        named(subject)?;
        let inspection = CheckoutInspection {
            cwd: directory.into(),
            ..CheckoutInspection::default()
        };
        let state = State::Present;
        Admission::of(subject, machine, Verdict { state, inspection })
    }

    pub fn directory(&self, subject: &str, machine: &str) -> Result<&str> {
        let directory = &self.inspection.cwd;
        if self.subject != subject {
            return Err(Error::new(format!(
                "directory {directory} was admitted to start {}, not {subject}",
                self.subject
            )));
        }
        if self.machine != machine {
            return Err(Error::new(format!(
                "directory {directory} was admitted on machine {}, not {}",
                quote(&self.machine),
                quote(machine)
            )));
        }
        Ok(directory)
    }

    pub fn inspection(&self) -> &CheckoutInspection {
        &self.inspection
    }
}

/// A folder that a start may use now. Only with_ready and Ready::chat make one.
#[derive(Debug)]
pub struct Ready {
    directory: String,
}

impl Ready {
    /// The folder of a chat, which nobody looks at.
    pub fn chat(cwd: &str) -> Ready {
        Ready {
            directory: cwd.into(),
        }
    }

    pub fn path(&self) -> &str {
        &self.directory
    }
}

/// Looks at the folder and starts in it at once.
pub async fn with_ready<T, E, F>(
    cwd: &str,
    start: impl FnOnce(Ready) -> F,
) -> std::result::Result<T, E>
where
    E: From<Error>,
    F: Future<Output = std::result::Result<T, E>>,
{
    let cwd = cwd.trim().to_string();
    if cwd.is_empty() {
        return Err(Error::new("launch names no directory to start in").into());
    }
    let looked = cwd.clone();
    let refused = match files::outside(move |fs| disk::stat(fs, &looked)).await {
        Ok(info) if info.is_dir() => return start(Ready { directory: cwd }).await,
        Ok(_) => Error::new(format!("launch directory is not a directory: {cwd}")),
        Err(err) if err.not_found() => Error::new(format!(
            "launch directory {cwd} is unavailable; the worktree sweep may have removed it before launch"
        )),
        Err(err) => err.within(&format!("launch directory {cwd}")),
    };
    Err(refused.into())
}
