use std::sync::Once;
use std::time::Duration;

use attn_rt::{CancelCtx, Lifetime};
use parking_lot::Mutex;
use tokio::sync::{oneshot, watch};

use super::driver::{Entry, Launching, launch, startup_beginning};
use super::spawn_task;
use super::{Prompt, Query};
use crate::claudesdk::clean;
use crate::claudesdk::*;

/// The query of a startup() process, given its prompt once.
pub struct Warm {
    q: Query,
    sent: Once,
}

impl Warm {
    pub(super) fn new(q: Query) -> Warm {
        Warm {
            q,
            sent: Once::new(),
        }
    }

    pub fn query(&self, p: Prompt) -> Query {
        self.sent.call_once(|| self.q.send(p));
        self.q.clone()
    }

    pub async fn close(&self) {
        self.q.close().await;
    }
}

impl Query {
    /// Waits for the initialize answer of a startup() or prewarm() process; on an error the process is closed or
    /// already gone, as startup() leaves it.
    pub(super) async fn await_initialize(
        &self,
        answer: oneshot::Receiver<Resolve>,
    ) -> Result<(), Error> {
        let error = match answer.await {
            Ok(resolve) => match resolve.result {
                Ok(_) => return Ok(()),
                Err(error) => error,
            },
            Err(_) => Error::Closed,
        };
        if !error.unanswered() {
            self.close().await;
            return Err(error);
        }
        self.inner.done.done().await;
        Err(self.err().unwrap_or(error))
    }
}

#[derive(Default)]
pub struct PrewarmParams {
    pub options: Options,
    pub initialize_timeout: Option<Duration>,
    pub host_env: Option<Vec<String>>,
    pub spawn: Option<SpawnClaudeCodeProcess>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum SpareError {
    Claimed,
    Gone,
    Refused(Error),
}

impl std::fmt::Display for SpareError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SpareError::Claimed => {
                f.write_str("claudesdk: SpareProcess.claim() can only be called once")
            }
            SpareError::Gone => f.write_str("claudesdk: the spare was closed or has exited"),
            SpareError::Refused(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for SpareError {}

/// Closes the query when the future that was starting it is dropped, which Go's caller cannot do.
pub(super) struct CloseOnDrop(pub(super) Option<Query>);

impl CloseOnDrop {
    pub(super) fn disarm(mut self) {
        self.0 = None;
    }
}

impl Drop for CloseOnDrop {
    fn drop(&mut self) {
        if let Some(q) = self.0.take() {
            q.begin_close();
        }
    }
}

#[derive(Default)]
struct Binding {
    taken: bool,
    closed: bool,
}

type Settled = Option<Result<Claimed, Error>>;

/// The SDK's SpareProcess: a CLI that started and answered initialize before the session it serves is known. claim
/// binds it once; close discards it.
pub struct Spare {
    q: Query,
    claimed: watch::Receiver<Settled>,
    exited: CancelCtx,
    binding: Mutex<Binding>,
}

/// Starts a spare as the SDK's prewarm() does and returns once the CLI answered initialize, or once a CLI that did not
/// has exited, which Go does not wait for. Cancelling ctx aborts it, before or after its claim.
pub async fn prewarm(life: &Lifetime, ctx: &CancelCtx, p: PrewarmParams) -> Result<Spare, Error> {
    let (initialized, initialize_answer) = oneshot::channel();
    let (claimed, claim_answer) = oneshot::channel::<Resolve>();
    let launching = Launching {
        options: p.options,
        host_env: p.host_env,
        spawn: p.spawn,
        beginning: startup_beginning(p.initialize_timeout),
        entry: Entry::Prewarm,
        waits: vec![(INITIALIZE_REF, initialized), (CLAIMED_REF, claimed)],
        prompt: None,
    };
    let q = launch(life, ctx, launching).await?;
    let abandoned = CloseOnDrop(Some(q.clone()));
    if let Err(error) = q.await_initialize(initialize_answer).await {
        q.inner.gone.done().await;
        return Err(error);
    }
    abandoned.disarm();
    let (settle, settled) = watch::channel(None);
    let exited = CancelCtx::background();
    let (gone, ended) = (q.inner.gone.clone(), exited.clone());
    spawn_task(life, "claude sdk spare", async move {
        let result = match claim_answer.await {
            Ok(resolve) => resolve.result.and_then(|value| {
                parse(value.as_ref().map_or("", |v| v.get()))
                    .map_err(|e| Error::Other(e.to_string()))
            }),
            Err(_) => Err(Error::Closed),
        };
        settle.send_replace(Some(result));
        gone.done().await;
        ended.cancel();
    });
    Ok(Spare {
        q,
        claimed: settled,
        exited,
        binding: Mutex::default(),
    })
}

impl Spare {
    /// Binds the spare to a session and sends its prompt, as SpareProcess.claim() does: it returns the Query at once,
    /// and claimed says whether the CLI took the claim. It fails, sending nothing, on a second call, after close or the
    /// CLI's exit, and on settings that govern hooks, which leave the spare parked.
    pub fn claim(&self, p: Prompt, mut options: ClaimOptions) -> Result<Query, SpareError> {
        let mut binding = self.binding.lock();
        if binding.taken {
            return Err(SpareError::Claimed);
        }
        if binding.closed || self.q.inner.gone.err().is_some() {
            return Err(SpareError::Gone);
        }
        check_claim(&options).map_err(SpareError::Refused)?;
        options.cwd = absolute(&options.cwd).map_err(SpareError::Refused)?;
        binding.taken = true;
        let claim = Event::Claim(Box::new(Claim {
            at: self.q.now(),
            options,
        }));
        self.q.send_after(Some(claim), p);
        Ok(self.q.clone())
    }

    /// Waits until the CLI answered the claim and the settings sent with it, as SpareProcess.claimed settles: an
    /// Error::Claim says why it rejected, or the query's own error or Error::Closed that the query ended with the
    /// claim under way.
    pub fn claimed(&self) -> impl Future<Output = Result<Claimed, Error>> + use<> {
        let mut claimed = self.claimed.clone();
        async move {
            match claimed.wait_for(Option::is_some).await {
                Ok(settled) => settled.clone().unwrap_or(Err(Error::Closed)),
                Err(_) => Err(Error::Closed),
            }
        }
    }

    /// Ready once the CLI exited, claimed or not, and its parking folder is gone.
    pub fn exited(&self) -> impl Future<Output = ()> + use<> {
        let exited = self.exited.clone();
        async move {
            exited.done().await;
        }
    }

    /// Discards the spare before a claim, rejecting claimed with spare_closed; after one it closes the Query.
    pub async fn close(&self) {
        self.binding.lock().closed = true;
        self.q.close().await;
    }
}

fn absolute(path: &str) -> Result<String, Error> {
    if path.starts_with('/') {
        return Ok(path.to_string());
    }
    let cwd = std::env::current_dir().map_err(|e| Error::Other(e.to_string()))?;
    let cwd = cwd.to_string_lossy();
    Ok(clean(&if path.is_empty() {
        cwd.into_owned()
    } else {
        format!("{cwd}/{path}")
    }))
}
