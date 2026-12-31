use std::io;
use std::sync::Arc;

use attn_harness::Error;
use attn_harness::chatlog::Applied;
use attn_ptyhost::harnesshost::{self, Host, Hosts, Watch, journal_path, read_exit};
use attn_rt::{CancelCtx, files};
use futures_util::future::BoxFuture;

use super::conn::Spawning;
use super::connections::Connections;
use super::harness::Opening;
use super::journal::{JournalEvent, JournalLine, exited_at, has_ended, read_journal};
use super::{Chat, doing, exists, remove_folder};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StopKind {
    /// Gracefully stops a running agent, using the harness's close policy.
    Stop,
    /// Stops an agent and discards its local resources.
    Discard,
    /// Removes leftover local artifacts of an already-ended journal without contacting a host.
    Cleanup,
}

pub struct Started {
    pub agent: Arc<dyn LiveAgent>,
    pub out: Vec<String>,
    pub state: Option<Vec<u8>>,
    pub applied: Option<Applied>,
    pub lost_session: String,
}

/// Whether a line reached the agent, or the agent can no longer be told.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Written {
    Sent,
    Closed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TransportEvent {
    Marker,
    Passed { seq: i64 },
    FromAgent { text: Vec<u8>, unterminated: bool },
    Exited { code: i64, stderr: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TransportLine {
    pub at: i64,
    pub event: TransportEvent,
    pub end: i64,
}

impl TransportLine {
    /// The end of an agent whose host is gone, which wrote none.
    pub(super) fn host_gone(offset: i64, stderr: String) -> TransportLine {
        TransportLine {
            at: 0,
            event: TransportEvent::Exited { code: 0, stderr },
            end: offset,
        }
    }
}

/// What a transport has after an offset.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TransportRead {
    Lines {
        lines: Vec<TransportLine>,
        ack_seq: Option<u64>,
    },
    Exited,
    NoJournal(String),
}

pub trait LiveWatch: Send + Sync {
    /// Returns once new output or state arrived after the last wake. For one waiter.
    fn woken(&self) -> BoxFuture<'_, ()>;

    /// Returns once the watch connection is gone and nothing will wake it again.
    fn lost(&self) -> BoxFuture<'_, ()>;
}

pub trait LiveAgent: Send + Sync {
    fn id(&self) -> &str;

    fn credentials(&self) -> Option<u64>;

    /// The opaque mark recorded in the chat log's journal field.
    fn journal(&self) -> String;

    fn exists<'a>(&'a self) -> BoxFuture<'a, Result<bool, Error>>;

    fn has_ended<'a>(&'a self) -> BoxFuture<'a, Result<bool, Error>>;

    /// Watches the agent for output, or returns `Ok(None)` when its host is gone.
    fn watch<'a>(
        &'a self,
        ctx: &'a CancelCtx,
    ) -> BoxFuture<'a, Result<Option<Box<dyn LiveWatch>>, Error>>;

    fn read<'a>(&'a self, offset: i64, most: usize) -> BoxFuture<'a, Result<TransportRead, Error>>;

    /// Acknowledges frames up to `seq` after the chat log has durably committed them.
    fn ack(&self, seq: u64);

    fn write<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        seq: i64,
        line: &'a str,
    ) -> BoxFuture<'a, Result<Written, Error>>;

    /// Flushes output the agent wrote before the call and gives the offset the log must reach.
    fn flush_output<'a>(&'a self, ctx: &'a CancelCtx) -> BoxFuture<'a, Result<Option<i64>, Error>>;

    /// Any final stderr the transport recorded for an agent whose watch was lost.
    fn exit_stderr(&self) -> BoxFuture<'_, String> {
        Box::pin(std::future::ready(String::new()))
    }

    fn cleanup<'a>(&'a self) -> BoxFuture<'a, Result<(), Error>>;

    fn pids<'a>(&'a self) -> BoxFuture<'a, Option<(i32, i32)>>;
}

pub trait AgentTransport: Send + Sync {
    fn start<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        chat: &'a Arc<Chat>,
        spawning: Spawning,
    ) -> BoxFuture<'a, Result<Started, Error>>;

    fn open<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        chat: &'a Arc<Chat>,
        journal: &'a str,
    ) -> BoxFuture<'a, Result<Option<Arc<dyn LiveAgent>>, Error>>;

    fn stop<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        chat: &'a Arc<Chat>,
        journal: &'a str,
        how: StopKind,
    ) -> BoxFuture<'a, Result<(), Error>>;

    /// Ensures the agent named by `journal` can no longer act on unread words before those words
    /// return to the user. A second call for the same journal is harmless; an error means the
    /// words must not go back yet.
    fn fence<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        chat: &'a Arc<Chat>,
        journal: &'a str,
    ) -> BoxFuture<'a, Result<(), Error>>;

    fn agent_id<'a>(&self, journal: &'a str) -> &'a str {
        journal_of(journal).map_or("", |(_, agent)| agent)
    }
}

/// The host and the agent whose journal goes by that name.
pub fn journal_of(mark: &str) -> Option<(&str, &str)> {
    let (incarnation, agent) = mark.split_once('/')?;
    (!incarnation.is_empty() && !agent.is_empty()).then_some((incarnation, agent))
}

/// Returns once the agent has ended.
pub(super) async fn wait_ended(agent: &dyn LiveAgent, ctx: &CancelCtx) -> Result<(), Error> {
    let mut watch = agent.watch(ctx).await?;
    while let Some(watching) = watch {
        if agent.has_ended().await? {
            break;
        }
        tokio::select! {
            err = ctx.done() => return Err(err.into()),
            () = watching.woken() => watch = Some(watching),
            () = watching.lost() => {
                drop(watching);
                watch = agent.watch(ctx).await?;
            }
        }
    }
    Ok(())
}

/// Runs chat agents through the local harness host and its per-agent journal files.
pub struct HarnessHostTransport {
    hosts: Opening<Hosts>,
}

impl HarnessHostTransport {
    pub fn new(hosts: Opening<Hosts>) -> HarnessHostTransport {
        HarnessHostTransport { hosts }
    }
}

impl AgentTransport for HarnessHostTransport {
    fn start<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        chat: &'a Arc<Chat>,
        spawning: Spawning,
    ) -> BoxFuture<'a, Result<Started, Error>> {
        Box::pin(async move {
            let hosts = (self.hosts)().await?;
            let id = spawning.agent.clone();
            let credentials = chat.harness().connections().map(Connections::credentials);
            let spawn = chat.mapper().spawn(ctx, spawning).await?;
            let program = spawn.argv.first().cloned().unwrap_or_default();
            let started = harnesshost::Agent {
                id: id.clone(),
                argv: spawn.argv,
                env: spawn.env,
                cwd: spawn.dir,
            };
            let (host, pid) = hosts
                .start(ctx, &started)
                .await
                .map_err(|err| doing(format!("start {program}"), err))?;
            let agent = Arc::new(HarnessHostAgent {
                credentials,
                host,
                id,
                pid,
            });
            Ok(Started {
                agent,
                out: spawn.out,
                state: spawn.state,
                applied: spawn.applied,
                lost_session: spawn.lost_session,
            })
        })
    }

    fn open<'a>(
        &'a self,
        _ctx: &'a CancelCtx,
        _chat: &'a Arc<Chat>,
        journal: &'a str,
    ) -> BoxFuture<'a, Result<Option<Arc<dyn LiveAgent>>, Error>> {
        Box::pin(async move {
            let Some((incarnation, id)) = journal_of(journal) else {
                return Ok(None);
            };
            let hosts = (self.hosts)().await?;
            let host = hosts.find(incarnation).await?;
            Ok(Some(
                Arc::new(HarnessHostAgent::on(host, id)) as Arc<dyn LiveAgent>
            ))
        })
    }

    fn stop<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        chat: &'a Arc<Chat>,
        journal: &'a str,
        how: StopKind,
    ) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(async move {
            let Some((incarnation, id)) = journal_of(journal) else {
                return Ok(());
            };
            match how {
                StopKind::Stop => {
                    let hosts = (self.hosts)().await?;
                    let host = hosts.find(incarnation).await?;
                    let ended = match chat.harness().def().close {
                        Some(how) => host.finish(ctx, id, how).await,
                        None => host.stop(ctx, id).await,
                    };
                    match ended {
                        Err(err) if cannot_be_told(&err) => Ok(()),
                        ended => Ok(ended?),
                    }
                }
                StopKind::Discard => {
                    let Ok(hosts) = (self.hosts)().await else {
                        return Ok(());
                    };
                    let Ok(host) = hosts.find(incarnation).await else {
                        return Ok(());
                    };
                    let dir = host.agent_dir(id);
                    if exists(&dir).await.is_ok_and(|there| !there) {
                        return Ok(());
                    }
                    let life = chat.host().life();
                    match host.discard(ctx, id).await {
                        Err(err) if err.is_agent_stopping() => {
                            let left = HarnessHostAgent::on(host, id);
                            let ctx = life.ctx().clone();
                            life.go("chatLeft", async move {
                                if wait_ended(&left, &ctx).await.is_ok() {
                                    let _ = left.cleanup().await;
                                }
                            });
                            Ok(())
                        }
                        Err(harnesshost::Error::Gone) => remove_folder(&dir).await,
                        Err(err) if err.is_agent_not_found() => remove_folder(&dir).await,
                        answer => Ok(answer?),
                    }
                }
                StopKind::Cleanup => {
                    let Ok(hosts) = (self.hosts)().await else {
                        return Ok(());
                    };
                    if let Ok(host) = hosts.find(incarnation).await {
                        let _ = remove_folder(&host.agent_dir(id)).await;
                    }
                    Ok(())
                }
            }
        })
    }

    fn fence<'a>(
        &'a self,
        _ctx: &'a CancelCtx,
        _chat: &'a Arc<Chat>,
        _journal: &'a str,
    ) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(std::future::ready(Ok(())))
    }
}

struct HarnessHostWatch(Watch);

impl LiveWatch for HarnessHostWatch {
    fn woken(&self) -> BoxFuture<'_, ()> {
        Box::pin(self.0.woken())
    }

    fn lost(&self) -> BoxFuture<'_, ()> {
        Box::pin(self.0.lost())
    }
}

struct HarnessHostAgent {
    credentials: Option<u64>,
    host: Arc<Host>,
    id: String,
    pid: i32,
}

impl HarnessHostAgent {
    fn on(host: Arc<Host>, id: &str) -> HarnessHostAgent {
        HarnessHostAgent {
            credentials: None,
            host,
            id: id.into(),
            pid: 0,
        }
    }

    fn dir(&self) -> String {
        self.host.agent_dir(&self.id)
    }

    async fn read_pid(&self) -> i32 {
        if self.pid > 0 {
            return self.pid;
        }
        let journal = journal_path(&self.dir());
        let Ok(Some(lines)) = files::run(move |fs| read_journal(fs, &journal, 0, 1)).await else {
            return 0;
        };
        match lines.first() {
            Some(JournalLine {
                event: JournalEvent::Started { pid },
                ..
            }) => i32::try_from(*pid).unwrap_or_default(),
            _ => 0,
        }
    }
}

impl LiveAgent for HarnessHostAgent {
    fn id(&self) -> &str {
        &self.id
    }

    fn credentials(&self) -> Option<u64> {
        self.credentials
    }

    fn journal(&self) -> String {
        [self.host.incarnation(), &self.id].join("/")
    }

    fn exists<'a>(&'a self) -> BoxFuture<'a, Result<bool, Error>> {
        let dir = self.dir();
        Box::pin(async move { Ok(exists(&dir).await?) })
    }

    fn has_ended<'a>(&'a self) -> BoxFuture<'a, Result<bool, Error>> {
        let journal = journal_path(&self.dir());
        Box::pin(async move { Ok(files::run(move |fs| has_ended(fs, &journal)).await?) })
    }

    fn watch<'a>(
        &'a self,
        ctx: &'a CancelCtx,
    ) -> BoxFuture<'a, Result<Option<Box<dyn LiveWatch>>, Error>> {
        Box::pin(async move {
            match self.host.watch(ctx, &self.id).await {
                Ok(watch) => Ok(Some(Box::new(HarnessHostWatch(watch)) as Box<dyn LiveWatch>)),
                Err(harnesshost::Error::Gone) => Ok(None),
                Err(err) => Err(err.into()),
            }
        })
    }

    fn read<'a>(&'a self, offset: i64, most: usize) -> BoxFuture<'a, Result<TransportRead, Error>> {
        let dir = self.dir();
        let journal = journal_path(&dir);
        Box::pin(async move {
            files::run(move |fs| {
                Ok(match read_journal(fs, &journal, offset, most)? {
                    None => TransportRead::NoJournal(format!(
                        "open {journal}: no such file or directory"
                    )),
                    Some(lines)
                        if lines.is_empty() && offset > 0 && exited_at(fs, &journal, offset) =>
                    {
                        TransportRead::Exited
                    }
                    Some(lines) => {
                        let lines = lines
                            .into_iter()
                            .map(|line| transport_line(fs, &dir, line))
                            .collect();
                        TransportRead::Lines {
                            lines,
                            ack_seq: None,
                        }
                    }
                })
            })
            .await
        })
    }

    fn ack(&self, _seq: u64) {}

    fn write<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        seq: i64,
        line: &'a str,
    ) -> BoxFuture<'a, Result<Written, Error>> {
        Box::pin(async move {
            match self.host.write(ctx, &self.id, seq, line).await {
                Ok(_) => Ok(Written::Sent),
                Err(err) if cannot_be_told(&err) => Ok(Written::Closed),
                Err(err) => Err(err.into()),
            }
        })
    }

    fn flush_output<'a>(&'a self, ctx: &'a CancelCtx) -> BoxFuture<'a, Result<Option<i64>, Error>> {
        Box::pin(async move {
            self.host.read_output(ctx, &self.id).await?;
            let path = journal_path(&self.dir());
            match files::run(move |fs| fs.metadata(&path)).await {
                Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
                journal => Ok(Some(journal?.len() as i64)),
            }
        })
    }

    fn exit_stderr(&self) -> BoxFuture<'_, String> {
        let dir = self.dir();
        Box::pin(async move {
            files::run(move |fs| read_exit(fs, &dir))
                .await
                .map(|exit| exit.stderr)
                .unwrap_or_default()
        })
    }

    fn cleanup<'a>(&'a self) -> BoxFuture<'a, Result<(), Error>> {
        let dir = self.dir();
        Box::pin(async move { remove_folder(&dir).await })
    }

    fn pids<'a>(&'a self) -> BoxFuture<'a, Option<(i32, i32)>> {
        Box::pin(async move {
            let pid = self.read_pid().await;
            (pid > 0).then_some((pid, self.host.pid()))
        })
    }
}

fn transport_line(
    fs: &attn_rt::files::Fs,
    dir: &str,
    JournalLine { at, event, end }: JournalLine,
) -> TransportLine {
    let event = match event {
        JournalEvent::Started { .. } => TransportEvent::Marker,
        JournalEvent::ToAgent { seq, .. } => TransportEvent::Passed { seq },
        JournalEvent::FromAgent { text, unterminated } => {
            TransportEvent::FromAgent { text, unterminated }
        }
        JournalEvent::Exited { code } => {
            let stderr = read_exit(fs, dir)
                .map(|exit| exit.stderr)
                .unwrap_or_default();
            TransportEvent::Exited { code, stderr }
        }
    };
    TransportLine { at, event, end }
}

/// Whether the agent has ended, is ending, or went with its host.
fn cannot_be_told(err: &harnesshost::Error) -> bool {
    *err == harnesshost::Error::Gone || err.is_agent_not_found() || err.is_agent_stopping()
}
