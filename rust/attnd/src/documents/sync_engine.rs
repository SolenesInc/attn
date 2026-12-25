//! Today's Go sync engine, in a program of its own that ends when the daemon does. Nothing else in the daemon knows that it is
//! a program, so another engine can take its place here.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::{Error, IoSlice};
use std::os::fd::{AsRawFd, BorrowedFd, OwnedFd};
use std::process::{ExitStatus, Stdio};
use std::sync::Arc;
use std::time::Duration;

use attn_rt::golang::text::os_error;
use attn_rt::{CancelCtx, CancelGuard, Lifetime, process};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader, Interest};
use tokio::net::UnixStream;
use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};
use tokio::process::Child;
use tokio::sync::{Notify, mpsc, oneshot};
use tokio_util::sync::CancellationToken;

use super::sync_program;

const PROTOCOL: u32 = 1;
const GONE: &str = "the Notebook sync program is gone";

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct FolderSpec {
    pub id: String,
    pub root: String,
    /// Named to the engine without being read or written, so that it keeps no index of what it does not sync.
    pub paused: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Shared {
    pub peers: Vec<String>,
    pub folders: Vec<FolderSpec>,
}

#[derive(Serialize)]
pub struct EngineConfig {
    pub index: String,
    pub device: String,
    pub trash: String,
    pub trash_days: u32,
    pub report_every_ms: u64,
    /// How long a folder rests before the engine looks at a change in it. 0 for the engine's own.
    pub watch_delay_s: f64,
    #[serde(flatten)]
    pub shared: Shared,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct FolderStatus {
    pub scan_complete: bool,
    pub local_sequence: i64,
    pub peer_sequence: i64,
    pub need_items: i64,
    pub need_deletes: i64,
    pub need_bytes: i64,
    pub error: String,
}

/// How each folder and peer stand.
pub type Statuses = HashMap<(String, String), FolderStatus>;

/// What changed since the news were last taken.
#[derive(Default)]
pub struct News {
    /// Holds only once the conflicts beside it are counted.
    pub status: Option<Statuses>,
    /// The conflict copies that came or went, for each folder.
    pub conflicts: BTreeMap<String, BTreeSet<String>>,
    /// The engine reported more than it could keep, so any conflict copy may have come or gone.
    pub missed: bool,
}

#[derive(Serialize)]
struct Open<'a> {
    protocol: u32,
    #[serde(flatten)]
    config: &'a EngineConfig,
}

#[derive(Serialize)]
struct SetFolders {
    request: u64,
    #[serde(flatten)]
    shared: Shared,
}

#[derive(Serialize)]
struct Serve {
    stream: u64,
    peer: String,
}

#[derive(Serialize)]
struct Nothing {}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
enum Request<'a> {
    Open(Open<'a>),
    SetFolders(SetFolders),
    Serve(Serve),
    Stop(Nothing),
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Answer {
    Opened {},
    Failed { error: String },
    Done { request: u64, error: String },
    Ended { stream: u64, error: String },
    Report(Report),
}

#[derive(Deserialize)]
#[serde(default)]
#[derive(Default)]
struct Report {
    status: Option<Vec<Reported>>,
    conflicts: BTreeMap<String, Vec<String>>,
    missed: bool,
}

#[derive(Deserialize)]
struct Reported {
    folder: String,
    peer: String,
    #[serde(flatten)]
    status: FolderStatus,
}

struct Outgoing {
    line: Vec<u8>,
    hands_over: Option<Arc<OwnedFd>>,
}

fn encoded(request: &Request) -> Vec<u8> {
    let mut line = serde_json::to_vec(request).expect("a request is plain data");
    line.push(b'\n');
    line
}

/// Writes the line, and gives the program a copy of the descriptor with its first bytes. The caller keeps its own open until
/// the program has it: macOS ends a socket on its way that nobody else holds (1000 of 1000 on macOS 26.5, 2026-12-26).
async fn write_line(
    to: &OwnedWriteHalf,
    line: &[u8],
    fd: Option<BorrowedFd<'_>>,
) -> Result<(), Error> {
    let mut fd = fd;
    let mut rest = line;
    while !rest.is_empty() {
        let stream: &UnixStream = to.as_ref();
        let sent = stream.async_io(Interest::WRITABLE, || send(stream, rest, fd));
        rest = &rest[sent.await?..];
        fd = None;
    }
    Ok(())
}

fn send(to: &UnixStream, data: &[u8], fd: Option<BorrowedFd<'_>>) -> Result<usize, Error> {
    const SPACE: usize = unsafe { libc::CMSG_SPACE(size_of::<libc::c_int>() as u32) } as usize;
    #[repr(align(8))]
    struct Rights([u8; SPACE]);
    let mut rights = Rights([0; SPACE]);
    let data = [IoSlice::new(data)];
    let mut message: libc::msghdr = unsafe { std::mem::zeroed() };
    message.msg_iov = data.as_ptr().cast_mut().cast();
    message.msg_iovlen = 1;
    if let Some(fd) = fd {
        message.msg_control = rights.0.as_mut_ptr().cast();
        message.msg_controllen = SPACE as _;
        unsafe {
            let header = libc::CMSG_FIRSTHDR(&message);
            (*header).cmsg_level = libc::SOL_SOCKET;
            (*header).cmsg_type = libc::SCM_RIGHTS;
            (*header).cmsg_len = libc::CMSG_LEN(size_of::<libc::c_int>() as u32) as _;
            libc::CMSG_DATA(header)
                .cast::<libc::c_int>()
                .write_unaligned(fd.as_raw_fd());
        }
    }
    let sent = unsafe { libc::sendmsg(to.as_raw_fd(), &message, 0) };
    usize::try_from(sent).map_err(|_| Error::last_os_error())
}

#[derive(Default)]
struct Waiting {
    last: u64,
    /// Whoever waits for the answer to a request or for the end of a stream.
    answers: HashMap<u64, oneshot::Sender<String>>,
    ended: Option<String>,
    is_stopped: bool,
}

#[derive(Default)]
struct Known {
    waiting: Mutex<Waiting>,
    news: Mutex<News>,
    has_news: Notify,
}

impl Known {
    /// A number for something new, and where its answer comes. None once the engine has ended.
    fn expect(&self) -> Option<(u64, oneshot::Receiver<String>)> {
        let mut waiting = self.waiting.lock();
        if waiting.ended.is_some() {
            return None;
        }
        waiting.last += 1;
        let (tell, answer) = oneshot::channel();
        let number = waiting.last;
        waiting.answers.insert(number, tell);
        Some((number, answer))
    }

    fn settle(&self, number: u64, error: String) {
        let waiting = self.waiting.lock().answers.remove(&number);
        if let Some(waiting) = waiting {
            let _ = waiting.send(error);
        }
    }

    fn take_in(&self, answer: Answer) {
        match answer {
            Answer::Opened {} | Answer::Failed { .. } => {}
            Answer::Done { request, error } => self.settle(request, error),
            Answer::Ended { stream, error } => self.settle(stream, error),
            Answer::Report(report) => {
                {
                    let mut news = self.news.lock();
                    if let Some(reported) = report.status {
                        let status = reported.into_iter();
                        let status = status.map(|one| ((one.folder, one.peer), one.status));
                        news.status = Some(status.collect());
                    }
                    for (folder, paths) in report.conflicts {
                        news.conflicts.entry(folder).or_default().extend(paths);
                    }
                    news.missed |= report.missed;
                }
                self.has_news.notify_one();
            }
        }
    }

    fn end(&self, reason: String) {
        let answers = {
            let mut waiting = self.waiting.lock();
            waiting.ended = Some(reason.clone());
            std::mem::take(&mut waiting.answers)
        };
        for waiting in answers.into_values() {
            let _ = waiting.send(reason.clone());
        }
    }
}

/// The engine, for as long as its program runs.
pub struct SyncEngine {
    known: Arc<Known>,
    requests: mpsc::UnboundedSender<Outgoing>,
    /// Ends when the engine is told to stop, or ends by itself.
    ctx: CancelCtx,
    /// Ends once the program is gone.
    gone: CancellationToken,
}

type Answers = tokio::io::Lines<BufReader<OwnedReadHalf>>;

impl SyncEngine {
    /// Starts the program and waits until it has opened its index. The program keeps `lock` open until it has ended, so
    /// that no other daemon takes the lock before that. None when `parent` or the daemon ends first, and then the program is
    /// gone too.
    pub async fn open(
        life: &Lifetime,
        parent: &CancelCtx,
        logf: impl Fn(&str) + Send + Sync + 'static,
        data_root: &str,
        lock: BorrowedFd<'_>,
        config: &EngineConfig,
    ) -> Result<Option<Arc<SyncEngine>>, String> {
        let program = sync_program::installed(data_root).await?;
        let (ours, theirs) = UnixStream::pair().map_err(|err| failed(&err))?;
        let theirs = theirs.into_std().map_err(|err| failed(&err))?;
        let mut command = process::command(&program);
        command.env_clear().current_dir("/").kill_on_drop(true);
        let zone_of_conflict_names = std::env::var_os("TZ");
        command.envs(zone_of_conflict_names.map(|zone| ("TZ", zone)));
        command.stdin(Stdio::from(OwnedFd::from(theirs)));
        command.stdout(Stdio::null()).stderr(Stdio::piped());
        let mut child = process::spawn(START_TRIPWIRE, command)
            .await
            .map_err(|err| failed(&err))?;
        let logf = Arc::new(logf);
        if let Some(said) = child.stderr.take() {
            let logf = logf.clone();
            life.go("notebookSyncLog", async move {
                let mut lines = BufReader::new(said).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    logf(&format!("Notebook sync: {}", line.trim()));
                }
            });
        }
        let (reads, writes) = ours.into_split();
        let open = Request::Open(Open {
            protocol: PROTOCOL,
            config,
        });
        let mut answers = BufReader::new(reads).lines();
        let opening = async {
            let sent = write_line(&writes, &encoded(&open), Some(lock)).await;
            sent.ok()?;
            next(&mut answers).await
        };
        let Ok(opened) = parent.wait(opening).await else {
            let _ = child.start_kill();
            let _ = child.wait().await;
            return Ok(None);
        };
        match opened {
            Some(Answer::Opened {}) => {}
            Some(Answer::Failed { error }) => {
                let _ = child.wait().await;
                return Err(error);
            }
            _ => return Err(ended_with(child.wait().await)),
        }
        let (ctx, ends) = life.ctx().without_cancel().with_cancel();
        let (requests, asked) = mpsc::unbounded_channel();
        let known = Arc::new(Known::default());
        let gone = CancellationToken::new();
        let engine = Arc::new(SyncEngine {
            known: known.clone(),
            requests,
            ctx,
            gone: gone.clone(),
        });
        let runs = run(known, child, answers, writes, asked, Ends { ends, gone });
        if let Err(runs) = life.go_or_hand_back("notebookSyncProgram", runs) {
            engine.ask(&Request::Stop(Nothing {}), None);
            runs.await;
            return Ok(None);
        }
        Ok(Some(engine))
    }

    fn ask(&self, request: &Request, hands_over: Option<Arc<OwnedFd>>) {
        let line = encoded(request);
        let _ = self.requests.send(Outgoing { line, hands_over });
    }

    /// Returns once the engine works with these peers and folders, and no others.
    pub async fn set_folders(&self, shared: Shared) -> Result<(), String> {
        let (request, done) = self.known.expect().ok_or_else(|| self.why_ended())?;
        self.ask(&Request::SetFolders(SetFolders { request, shared }), None);
        match done.await {
            Ok(error) if error.is_empty() => Ok(()),
            Ok(error) => Err(error),
            Err(_) => Err(GONE.into()),
        }
    }

    /// Syncs with a peer over the stream until one of them ends.
    pub async fn serve(
        &self,
        ctx: &CancelCtx,
        peer: &str,
        mut stream: impl AsyncRead + AsyncWrite + Unpin,
    ) -> Result<(), String> {
        let (number, ended) = self.known.expect().ok_or_else(|| self.why_ended())?;
        let (mut ours, theirs) =
            match UnixStream::pair().and_then(|(ours, theirs)| Ok((ours, theirs.into_std()?))) {
                Ok(pair) => pair,
                Err(err) => {
                    self.known.settle(number, String::new());
                    return Err(failed(&err));
                }
            };
        let kept_until_the_stream_ends = Arc::new(OwnedFd::from(theirs));
        self.ask(
            &Request::Serve(Serve {
                stream: number,
                peer: peer.into(),
            }),
            Some(kept_until_the_stream_ends.clone()),
        );
        let copies = async {
            let _ = tokio::io::copy_bidirectional(&mut stream, &mut ours).await;
            let _ = ours.shutdown().await;
            std::future::pending::<()>().await
        };
        let ends = async {
            tokio::select! {
                () = copies => String::new(),
                why = ended => why.unwrap_or_else(|_| GONE.into()),
            }
        };
        let why = ctx.wait(ends).await;
        drop(kept_until_the_stream_ends);
        let why = why.map_err(|err| err.to_string())?;
        match why.is_empty() {
            true => Ok(()),
            false => Err(why),
        }
    }

    /// Waits for news. None once the engine has ended.
    pub async fn news(&self) -> Option<News> {
        self.ctx.wait(self.known.has_news.notified()).await.ok()?;
        Some(std::mem::take(&mut self.known.news.lock()))
    }

    pub fn ctx(&self) -> &CancelCtx {
        &self.ctx
    }

    /// Returns once the program has ended.
    pub async fn gone(&self) {
        self.gone.cancelled().await;
    }

    /// Why the engine ended by itself. None while it runs, and once it was told to stop.
    pub fn failure(&self) -> Option<String> {
        let waiting = self.known.waiting.lock();
        waiting.ended.clone().filter(|_| !waiting.is_stopped)
    }

    fn why_ended(&self) -> String {
        let ended = self.known.waiting.lock().ended.clone();
        ended.unwrap_or_else(|| GONE.into())
    }

    /// Lets the engine close its index, and returns once the program is gone.
    pub async fn stop(&self) {
        let is_first = {
            let mut waiting = self.known.waiting.lock();
            waiting.ended.is_none() && !std::mem::replace(&mut waiting.is_stopped, true)
        };
        if is_first {
            self.ctx.cancel();
            self.ask(&Request::Stop(Nothing {}), None);
        }
        self.gone().await;
    }
}

// A start takes under 0.1 s; the tripwire is for a data folder whose disk does not answer.
const START_TRIPWIRE: Duration = Duration::from_secs(60);

fn failed(err: &Error) -> String {
    format!("start the Notebook sync program: {}", os_error(err))
}

fn ended_with(status: Result<ExitStatus, Error>) -> String {
    match status {
        Ok(status) => format!("the Notebook sync program ended: {status}"),
        Err(err) => format!("the Notebook sync program ended: {err}"),
    }
}

async fn next(answers: &mut Answers) -> Option<Answer> {
    let line = answers.next_line().await.ok()??;
    serde_json::from_str(&line).ok()
}

struct Ends {
    ends: CancelGuard,
    gone: CancellationToken,
}

async fn run(
    known: Arc<Known>,
    mut child: Child,
    mut answers: Answers,
    writes: OwnedWriteHalf,
    mut asked: mpsc::UnboundedReceiver<Outgoing>,
    end: Ends,
) {
    let mut why = None;
    let writing = async {
        while let Some(Outgoing { line, hands_over }) = asked.recv().await {
            let fd = hands_over.as_deref().map(std::os::fd::AsFd::as_fd);
            if write_line(&writes, &line, fd).await.is_err() {
                break;
            }
        }
        std::future::pending::<()>().await
    };
    let reading = async {
        while let Some(answer) = next(&mut answers).await {
            match answer {
                Answer::Failed { error } => why = Some(error),
                answer => known.take_in(answer),
            }
        }
    };
    tokio::select! {
        () = writing => {}
        () = reading => {}
    }
    let _ = child.start_kill();
    let status = child.wait().await;
    end.ends.cancel();
    known.end(why.unwrap_or_else(|| ended_with(status)));
    end.gone.cancel();
}
