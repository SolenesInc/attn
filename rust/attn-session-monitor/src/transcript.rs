use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime};

use attn_git::checkout::LocalPath;
use attn_harness::Error;
use attn_harness::harness::{
    ConversationRef, TranscriptWatcher as Behavior, UnjudgedReplies, WatcherLine,
};
use attn_protocol::{SessionMessageWindowStatus, SessionState};
use attn_rt::clock::Hold;
use attn_rt::golang::text::PathError;
use attn_rt::golang::{parse_rfc3339, rfc3339_nano, zero_time};
use attn_rt::{CancelCtx, files, pausepoint};
use attn_transcript::activity;
use attn_transcript::transcript::{
    self, AssistantWindow as Window, Event, EventKind, FollowBatch, Follower, Format,
};
use parking_lot::Mutex;
use tokio_util::sync::CancellationToken;

use crate::classify::StopClassification;
use crate::pausepoints;
use crate::poll::TranscriptPoll;
use crate::registry::{Monitor, Registry};
use crate::state::settled_state;
use crate::turns::stamp;
use crate::usage::{FileStamp, UsageTracker};
use attn_harness::runtime::ConversationObservation;

pub use attn_harness::harness::AssistantWindow;

pub(crate) const TRANSCRIPT_POLL_INTERVAL: Duration = Duration::from_millis(500);
pub const TRANSCRIPT_QUIET_WINDOW: Duration = Duration::from_millis(1500);
const ASSISTANT_DEDUP_WINDOW: Duration = Duration::from_secs(2);
pub const TRANSCRIPT_DISCOVERY_GRACE: Duration = Duration::from_secs(2);

pub const TRANSCRIPT_POLL: &str = "transcript-poll";

/// How much of a transcript's tail a new watcher reads back: 256 KiB, as both transcript harnesses asked.
const TRANSCRIPT_BOOTSTRAP_BYTES: u64 = 256 * 1024;

/// Reads one session's transcript as it grows, for its last messages, its usage and its stops.
pub(crate) struct TranscriptWatcher {
    monitor: Arc<Monitor>,
    agent: String,
    format: Format,
    cwd: String,
    started_at: SystemTime,
    preferred_path: String,
    bound: bool,
    catching_up: AtomicBool,
    stop: CancellationToken,
    done: CancellationToken,
    shown: Mutex<Shown>,
    usage: Mutex<Option<UsageTracker>>,
}

struct Shown {
    status: SessionMessageWindowStatus,
    detail: &'static str,
    transcript_path: String,
    window: Window,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct NoActivityTranscript;

impl fmt::Display for NoActivityTranscript {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        to.write_str("the session has no live transcript")
    }
}

impl std::error::Error for NoActivityTranscript {}

/// A transcript that is open, and its file as it was when it was last read.
struct Open {
    path: String,
    follower: Follower,
    seen: Option<FileStamp>,
}

enum Opening {
    Opened(Box<Follower>, u64),
    NoFile(PathError),
    Unreadable(transcript::Error),
}

/// What the watcher found said so far, and what it judged of it.
#[derive(Default)]
struct Said {
    last: String,
    last_at: Option<SystemTime>,
    unanswered: Option<SystemTime>,
    seq: i64,
    classified: i64,
    skip_logged: i64,
}

/// Whether the watcher goes on to its next pass.
enum Next {
    Pass,
    End,
}

/// A watcher that runs. Dropping it tells those who wait for the watcher and for the session's usage.
struct Running(Arc<TranscriptWatcher>);

impl Drop for Running {
    fn drop(&mut self) {
        self.0.done.cancel();
        let locked = self.0.monitor.lock();
        locked.usage_runs.send_modify(|runs| *runs -= 1);
    }
}

/// Keeps new watchers out until the session's usage is counted.
struct Draining<'a>(&'a Arc<Monitor>);

impl Drop for Draining<'_> {
    fn drop(&mut self) {
        self.0.lock().usage_drains -= 1;
    }
}

async fn is_file_there(path: &str) -> bool {
    let path = path.to_string();
    files::outside(move |fs| fs.metadata(path).is_ok()).await
}

fn is_duplicate(said: &Said, content: &str, now: SystemTime) -> bool {
    let recent =
        |at: SystemTime| now.duration_since(at).unwrap_or_default() <= ASSISTANT_DEDUP_WINDOW;
    content == said.last && said.last_at.is_some_and(recent)
}

fn stale_abort(
    abort_at: Option<SystemTime>,
    session_started_at: SystemTime,
) -> Option<&'static str> {
    match abort_at {
        None => Some("undated"),
        Some(at) if at < session_started_at => Some("predates session"),
        Some(_) => None,
    }
}

impl TranscriptWatcher {
    pub(crate) fn stopped(&self) -> bool {
        self.done.is_cancelled()
    }

    pub(crate) fn catching_up(&self) -> bool {
        self.catching_up.load(Ordering::SeqCst)
    }

    async fn caught_up(&self) {
        if self.catching_up.swap(false, Ordering::SeqCst) {
            self.monitor.recompute_if_pending().await;
        }
    }

    fn log(&self, line: String) {
        self.monitor.log(format!("transcript watcher: {line}"));
    }

    fn snapshot(&self) -> AssistantWindow {
        let shown = self.shown.lock();
        let (messages, report) = shown.window.snapshot();
        AssistantWindow {
            status: shown.status.clone(),
            messages,
            report,
            detail: shown.detail.into(),
        }
    }

    fn exact_path(&self) -> String {
        let shown = self.shown.lock();
        match shown.status {
            SessionMessageWindowStatus::Ready => shown.transcript_path.clone(),
            _ => String::new(),
        }
    }

    fn reset_source(
        &self,
        status: SessionMessageWindowStatus,
        path: &str,
        detail: &'static str,
        omitted: bool,
    ) {
        let mut window = Window::annotatable();
        if omitted {
            window.mark_prefix_omitted();
        }
        *self.shown.lock() = Shown {
            status,
            detail,
            transcript_path: path.into(),
            window,
        };
    }

    async fn unavailable(&self, detail: &'static str) {
        self.reset_source(SessionMessageWindowStatus::Unavailable, "", detail, false);
        self.monitor.assistant_window_changed().await;
    }

    async fn resolve_exact_path(&self) -> String {
        let monitor = &self.monitor;
        for path in [
            self.preferred_path.clone(),
            LocalPath::saved_here(
                &monitor.bound_conversation().transcript_path,
                "transcript watcher runs on the session's machine",
            )
            .into_string(),
        ] {
            if path.is_empty() {
                continue;
            }
            let (harness, lifetime) = {
                let locked = monitor.lock();
                (locked.agent.clone(), locked.lifetime)
            };
            let conversation = ConversationRef {
                harness,
                lifetime,
                path,
                ..ConversationRef::default()
            };
            let path = monitor.registry.host.locate_transcript(conversation).await;
            if is_file_there(&path).await {
                return path;
            }
        }
        String::new()
    }

    async fn discover(&self) -> String {
        let conversation = ConversationRef {
            harness: self.agent.clone(),
            id: self.monitor.bound_conversation().native_id,
            ..ConversationRef::default()
        };
        let host = &self.monitor.registry.host;
        let path = host.locate_transcript(conversation).await;
        match !path.is_empty() && is_file_there(&path).await {
            true => path,
            false => String::new(),
        }
    }

    fn expects_exact_path(&self) -> bool {
        let bound = self.monitor.bound_conversation().transcript_path.trimmed();
        !self.preferred_path.is_empty() || !bound.is_empty()
    }

    fn discovery_deadline(&self) -> SystemTime {
        let now = self.monitor.registry.host.clock().now();
        match self.expects_exact_path() {
            true => now + TRANSCRIPT_DISCOVERY_GRACE,
            false => now,
        }
    }

    fn follows(&self, agent: &str, preferred_path: &str, bound: bool) -> bool {
        self.agent == agent
            && self.preferred_path == preferred_path
            && self.bound == bound
            && !self.stopped()
    }

    async fn apply_usage_availability(&self, batch: &FollowBatch) {
        if !self.bound {
            return;
        }
        let mut events = batch.events();
        if !self.format.supports_usage()
            && events.any(|event| event.kind == EventKind::Assistant)
            && self
                .monitor
                .mark_cost_source(&self.exact_path(), false, true, None)
        {
            self.monitor.publish_cost().await;
        }
    }

    async fn reconcile_usage(&self) {
        let tracker = self.usage.lock().take();
        if let Some(tracker) = tracker {
            let tracker = tracker.reconcile().await;
            *self.usage.lock() = Some(tracker);
        }
    }

    async fn run(
        self: Arc<Self>,
        behavior: Box<dyn Behavior>,
        predecessor: Option<CancellationToken>,
        first: Hold,
    ) {
        let running = Running(self.clone());
        let host = &*self.monitor.registry.host;
        let mut poll = TranscriptPoll::start(host, first);
        self.watch(behavior, predecessor, &mut poll).await;
        let clock = host.clock();
        let counted = self.usage.lock().is_some();
        let measured_at = counted.then(|| clock.wall());
        self.reconcile_usage().await;
        drop(poll);
        self.done.cancel();
        self.hand_over_runs_at_exit(measured_at).await;
        drop(running);
    }

    async fn watch(
        self: &Arc<Self>,
        behavior: Box<dyn Behavior>,
        predecessor: Option<CancellationToken>,
        poll: &mut TranscriptPoll<'_>,
    ) {
        let monitor = &self.monitor;
        let host = &*monitor.registry.host;
        if let Some(predecessor) = predecessor {
            predecessor.cancelled().await;
        }
        if self.catching_up() {
            pausepoint::at(pausepoints::TRANSCRIPT_CATCHING_UP).await;
        }
        let mut reader = Reader {
            watcher: self,
            behavior,
            label: monitor.label(),
            open: None,
            said: Said::default(),
            deadline: self.discovery_deadline(),
            fallback_attempted: false,
            usage_state: monitor.lock().state.state.clone(),
        };
        loop {
            let next = reader.pass().await;
            self.caught_up().await;
            if matches!(next, Next::End) {
                return;
            }
            poll.finish_pass();
            tokio::select! {
                biased;
                () = self.stop.cancelled() => {
                    self.log(format!("stopped session={}", reader.label));
                    return;
                }
                () = host.life().done().cancelled() => {
                    let tracker = self.usage.lock().take();
                    monitor.lock().final_usage.extend(tracker);
                    return;
                }
                () = poll.next() => {}
            }
        }
    }

    async fn hand_over_runs_at_exit(&self, measured_from: Option<SystemTime>) {
        let monitor = &self.monitor;
        if monitor.registry.host.life().done().is_cancelled() {
            return;
        }
        let runs = {
            let mut locked = monitor.lock();
            let successor = locked.transcript_watch.as_ref();
            let unmeasured = successor.is_none_or(|successor| successor.stopped());
            locked.take_ended_runs(measured_from, unmeasured)
        };
        monitor.report_runs(runs).await;
    }
}

struct Reader<'a> {
    watcher: &'a Arc<TranscriptWatcher>,
    behavior: Box<dyn Behavior>,
    label: String,
    open: Option<Open>,
    said: Said,
    deadline: SystemTime,
    fallback_attempted: bool,
    usage_state: SessionState,
}

impl Reader<'_> {
    async fn pass(&mut self) -> Next {
        let watcher = self.watcher;
        let monitor = &watcher.monitor;
        let started = monitor.registry.host.clock().wall();
        let state = monitor.lock().state.state.clone();
        let usage_settled =
            self.usage_state == SessionState::Working && state != SessionState::Working;
        self.usage_state.clone_from(&state);
        let mut window_changed = false;
        if self.open.is_none() {
            let path = match self.find(&state).await {
                Ok(path) => path,
                Err(next) => return next,
            };
            if !self.open(path).await {
                return Next::End;
            }
            window_changed = true;
        }
        match self.read().await {
            Ok(changed) => window_changed |= changed,
            Err(next) => return next,
        }
        if window_changed {
            monitor.assistant_window_changed().await;
        }
        if usage_settled {
            watcher.reconcile_usage().await;
        }
        let counted = watcher.usage.lock().is_some();
        let measured_from = counted.then_some(started);
        monitor.hand_over_ended_runs(measured_from, !counted).await;
        self.classify_when_quiet();
        Next::Pass
    }

    async fn find(&mut self, state: &SessionState) -> Result<String, Next> {
        let watcher = self.watcher;
        let mut path = watcher.resolve_exact_path().await;
        if !path.is_empty() {
            return Ok(path);
        }
        let now = watcher.monitor.registry.host.clock().now();
        if now < self.deadline || *state == SessionState::Launching {
            return Err(Next::Pass);
        }
        if !std::mem::replace(&mut self.fallback_attempted, true) {
            path = watcher.discover().await;
        }
        if !path.is_empty() {
            return Ok(path);
        }
        if watcher.expects_exact_path() {
            return Err(Next::Pass);
        }
        let changed = {
            let mut shown = watcher.shown.lock();
            let detail = "no exact transcript is bound to this live session";
            let changed =
                shown.status != SessionMessageWindowStatus::Unavailable || shown.detail != detail;
            shown.status = SessionMessageWindowStatus::Unavailable;
            shown.detail = detail;
            changed
        };
        if changed {
            watcher.monitor.assistant_window_changed().await;
        }
        watcher.log(format!(
            "exact transcript unavailable session={} agent={} cwd={}",
            self.label, watcher.agent, watcher.cwd
        ));
        Err(Next::End)
    }

    async fn open(&mut self, path: String) -> bool {
        let watcher = self.watcher;
        let label = &self.label;
        let (named, format) = (path.clone(), watcher.format);
        let opening = files::outside(move |fs| {
            let size = match FileStamp::read(fs, &named) {
                Ok(seen) => seen.size,
                Err(err) => return Opening::NoFile(err),
            };
            let offset = size.saturating_sub(TRANSCRIPT_BOOTSTRAP_BYTES);
            match Follower::new(fs, &named, format, offset) {
                Ok(follower) => Opening::Opened(Box::new(follower), offset),
                Err(err) => Opening::Unreadable(err),
            }
        });
        let (follower, offset) = match opening.await {
            Opening::Opened(follower, offset) => (*follower, offset),
            Opening::NoFile(err) => {
                watcher.log(format!(
                    "transcript stat failed session={label} path={path} err={err}"
                ));
                watcher
                    .unavailable("the exact live transcript could not be opened")
                    .await;
                return false;
            }
            Opening::Unreadable(err) => {
                watcher.log(format!(
                    "follower init failed session={label} path={path} err={err}"
                ));
                watcher
                    .unavailable("the exact live transcript could not be read")
                    .await;
                return false;
            }
        };
        watcher.reset_source(SessionMessageWindowStatus::Ready, &path, "", offset > 0);
        self.fallback_attempted = false;
        *watcher.usage.lock() = watcher
            .bound
            .then(|| UsageTracker::new(&watcher.monitor, &watcher.agent, &path))
            .flatten();
        watcher.log(format!(
            "transcript discovered session={label} path={path} offset={offset}"
        ));
        self.open = Some(Open {
            path,
            follower,
            seen: None,
        });
        true
    }

    /// Whether the last messages changed. Err when the pass ends here.
    async fn read(&mut self) -> Result<bool, Next> {
        let watcher = self.watcher;
        let Some(mut open) = self.open.take() else {
            return Err(Next::Pass);
        };
        let path = open.path.clone();
        let mut stamp = files::glance(move |fs| FileStamp::read(fs, &path)).await;
        let mut batch = None;
        if stamp.as_ref().is_ok_and(|stamp| open.seen != Some(*stamp)) {
            (open, stamp, batch) = files::outside(move |fs| {
                let stamp = FileStamp::read(fs, &open.path);
                let batch = stamp.is_ok().then(|| open.follower.read(fs));
                (open, stamp, batch)
            })
            .await;
        }
        let (label, path) = (&self.label, &open.path);
        let stamp = match stamp {
            Ok(stamp) => stamp,
            Err(err) => {
                watcher.log(format!(
                    "transcript unavailable, rediscovering session={label} path={path} err={err}"
                ));
                watcher
                    .unavailable("the exact live transcript became unavailable")
                    .await;
                *watcher.usage.lock() = None;
                self.deadline = watcher.discovery_deadline();
                self.fallback_attempted = false;
                return Err(Next::Pass);
            }
        };
        let batch = match batch {
            None => {
                self.open = Some(open);
                return Ok(false);
            }
            Some(Ok(batch)) => batch,
            Some(Err(transcript::Error::CursorMismatch | transcript::Error::CursorPastEnd)) => {
                watcher.log(format!("transcript replaced session={label} path={path}"));
                watcher
                    .unavailable("the exact live transcript was replaced")
                    .await;
                return Err(Next::End);
            }
            Some(Err(err)) => {
                watcher.log(format!(
                    "read delta error session={label} path={path} err={err}"
                ));
                watcher
                    .unavailable("the exact live transcript could not be read")
                    .await;
                return Err(Next::End);
            }
        };
        self.open = Some(Open {
            seen: Some(stamp),
            ..open
        });
        for record in &batch.records {
            if !record.raw.is_empty() {
                let line = self.behavior.handle_line(&record.raw);
                self.take_line(line).await;
                for event in &record.events {
                    self.take_event(event);
                }
            }
        }
        let events: Vec<Event> = batch.events().cloned().collect();
        let changed = watcher.shown.lock().window.apply(&events);
        if events.iter().any(|event| event.kind.is_said()) {
            let session = watcher.monitor.lock().session.clone();
            watcher
                .monitor
                .registry
                .host
                .messages_added(session.as_str());
        }
        watcher.apply_usage_availability(&batch).await;
        watcher.reconcile_usage().await;
        Ok(changed)
    }

    async fn take_line(&mut self, line: WatcherLine) {
        let (watcher, label) = (self.watcher, &self.label);
        let monitor = &watcher.monitor;
        let now = monitor.registry.host.clock().wall();
        if !line.log.is_empty() {
            monitor.log(format!("{} session={label}", line.log));
        }
        if !line.title.is_empty() {
            monitor.report_harness_title(&line.title).await;
        }
        if !line.aborted {
            return;
        }
        if let Some(reason) = stale_abort(line.abort_at, watcher.started_at) {
            watcher.log(format!(
                "ignoring turn abort session={label} reason={reason} abort_at={}",
                stamp(line.abort_at)
            ));
            return;
        }
        monitor
            .record_turn_aborted(&line.abort_detail, line.abort_at, Some(now))
            .await;
        self.said.classified = self.said.seq;
    }

    fn take_event(&mut self, event: &Event) {
        let said = &mut self.said;
        if matches!(event.kind, EventKind::User | EventKind::Compaction) {
            said.unanswered = None;
        }
        if event.kind != EventKind::Assistant || event.text.trim().is_empty() {
            return;
        }
        said.unanswered = parse_rfc3339(&event.timestamp).filter(|at| *at != zero_time());
        let now = self.watcher.monitor.registry.host.clock().now();
        let content = &event.text;
        if self.behavior.deduplicate_assistant_events() && is_duplicate(said, content, now) {
            return;
        }
        said.seq += 1;
        said.last.clone_from(content);
        said.last_at = Some(now);
        self.watcher.log(format!(
            "assistant event session={} seq={} chars={}",
            self.label,
            said.seq,
            content.len()
        ));
    }

    fn classify_when_quiet(&mut self) {
        let (watcher, said) = (self.watcher, &mut self.said);
        let monitor = &watcher.monitor;
        let host = &monitor.registry.host;
        let Some(open) = &self.open else {
            return;
        };
        let unjudged: UnjudgedReplies = monitor.unjudged_replies();
        let owed = said
            .unanswered
            .is_some_and(|written| unjudged.include(written));
        let quiet_since = match owed {
            true => said.last_at,
            false => self.behavior.quiet_since(said.last_at),
        };
        let Some(quiet_since) = quiet_since.filter(|_| said.last_at.is_some()) else {
            return;
        };
        let quiet = host.clock().now().duration_since(quiet_since);
        if said.seq <= said.classified || quiet.unwrap_or_default() < TRANSCRIPT_QUIET_WINDOW {
            return;
        }
        let (current, last_seen) = {
            let locked = monitor.lock();
            (locked.state.state.clone(), locked.touched_at)
        };
        if owed && !settled_state(&current) {
            return;
        }
        let last_seen = last_seen.map(rfc3339_nano).unwrap_or_default();
        let now = host.clock().wall();
        let skipped = self
            .behavior
            .skip_classification(current.as_str(), &last_seen, now);
        if let Some(reason) = skipped.filter(|_| !owed) {
            if said.seq > said.skip_logged {
                said.skip_logged = said.seq;
                let reason = match reason.trim() {
                    "" => "transcript watcher: skipping classification",
                    _ => &reason,
                };
                monitor.log(format!(
                    "{reason} session={} seq={} state={current}",
                    self.label, said.seq
                ));
            }
            return;
        }
        said.classified = said.seq;
        watcher.log(format!(
            "quiet window reached session={} seq={} transcript={} quiet_since={}",
            self.label,
            said.seq,
            open.path,
            stamp(Some(quiet_since))
        ));
        let (monitor, path) = (monitor.clone(), open.path.clone());
        let (ctx, classified) = host.clock().hold_under(&CancelCtx::background());
        host.life().go("classifySessionState", async move {
            let stop = StopClassification::default();
            monitor
                .classify_transcript(&ctx, &path, stop, Some(unjudged), now)
                .await;
            drop(classified);
        });
    }
}

impl Monitor {
    pub(crate) fn unjudged_replies(self: &Arc<Self>) -> UnjudgedReplies {
        let locked = self.lock();
        UnjudgedReplies {
            after: locked.judged_through.unwrap_or_else(zero_time),
            before: locked.watched_since.unwrap_or_else(zero_time),
        }
    }

    pub fn ensure_transcript_watcher(self: &Arc<Self>, transcript_path: &str) {
        self.watch_transcript(transcript_path, false);
    }

    pub fn start_transcript_watcher(self: &Arc<Self>, transcript_path: &str) {
        self.watch_transcript(transcript_path, true);
    }

    fn watch_transcript(self: &Arc<Self>, transcript_path: &str, replace_current: bool) {
        let (agent, cwd, started_at) = {
            let locked = self.lock();
            (
                locked.agent.clone(),
                locked.directory.clone(),
                locked.started_at,
            )
        };
        let adapter = self.adapter(&agent);
        let Some(part) = adapter.transcript() else {
            return;
        };
        let Some(behavior) = part.watcher() else {
            return;
        };
        let host = &self.registry.host;
        let started_at = started_at.unwrap_or_else(|| host.clock().wall());
        let preferred_path = transcript_path.trim();
        let (previous, label) = {
            let mut locked = self.lock();
            if locked.usage_closed || locked.usage_drains > 0 {
                return;
            }
            let bound = !locked.session.is_empty();
            let current = locked.transcript_watch.as_ref();
            let follows = current.is_some_and(|watch| watch.follows(&agent, preferred_path, bound));
            if !replace_current && follows {
                return;
            }
            let watcher = Arc::new(TranscriptWatcher {
                monitor: self.clone(),
                agent: agent.clone(),
                format: part.format(),
                cwd: LocalPath::saved_here(
                    &cwd,
                    "transcript watcher runs on the session's machine",
                )
                .into_string(),
                started_at,
                preferred_path: preferred_path.into(),
                bound,
                catching_up: AtomicBool::new(self.registry.recompute_held()),
                stop: CancellationToken::new(),
                done: CancellationToken::new(),
                shown: Mutex::new(Shown {
                    status: SessionMessageWindowStatus::Discovering,
                    detail: "",
                    transcript_path: String::new(),
                    window: Window::annotatable(),
                }),
                usage: Mutex::default(),
            });
            let predecessor = locked.last_watcher_done.clone();
            let first = host.clock().hold();
            let work = watcher.clone().run(behavior, predecessor, first);
            locked.usage_runs.send_modify(|runs| *runs += 1);
            if !host.life().go("runTranscriptWatcher", work) {
                locked.usage_runs.send_modify(|runs| *runs -= 1);
                return;
            }
            locked.last_watcher_done = Some(watcher.done.clone());
            (
                locked.transcript_watch.replace(watcher),
                locked.label.clone(),
            )
        };
        if let Some(previous) = previous {
            previous.stop.cancel();
        }
        self.log(format!(
            "transcript watcher: started session={label} agent={agent} cwd={cwd}"
        ));
    }

    pub fn stop_transcript_watchers(self: &Arc<Self>) {
        let watcher = self.lock().transcript_watch.take();
        if let Some(watcher) = watcher {
            watcher.stop.cancel();
        }
    }

    async fn reconcile_deferred_usage(self: &Arc<Self>) {
        let trackers = std::mem::take(&mut self.lock().final_usage);
        for tracker in trackers {
            tracker.reconcile().await;
        }
    }

    pub async fn finish_usage(self: &Arc<Self>) {
        self.drain_usage(false).await;
    }

    pub async fn finish_and_settle_usage(self: &Arc<Self>) {
        self.drain_usage(true).await;
    }

    /// Ends the watcher, and counts the usage once more when it settles.
    async fn drain_usage(self: &Arc<Self>, settles: bool) {
        let (watcher, mut runs) = {
            let mut locked = self.lock();
            locked.usage_drains += 1;
            (
                locked.transcript_watch.take(),
                locked.usage_runs.subscribe(),
            )
        };
        let _draining = Draining(self);
        pausepoint::at(pausepoints::TRANSCRIPT_USAGE_DRAINING).await;
        if let Some(watcher) = &watcher {
            watcher.stop.cancel();
        }
        let _ = runs.wait_for(|runs| *runs == 0).await;
        self.reconcile_deferred_usage().await;
        if !settles {
            return;
        }
        let tracker = watcher.and_then(|watcher| watcher.usage.lock().take());
        let tracker = tracker.or_else(|| {
            let (agent, path) = {
                let locked = self.lock();
                if locked.session.is_empty() {
                    return None;
                }
                let observation = &locked.conversation_input.observation;
                (locked.agent.clone(), observation.transcript_path.clone())
            };
            let path =
                LocalPath::saved_here(&path, "usage tracker reconciles on the session's machine");
            match path.is_empty() {
                true => None,
                false => UsageTracker::new(self, &agent, path.as_str()),
            }
        });
        if let Some(tracker) = tracker {
            tracker.reconcile().await;
        }
    }

    pub async fn close_usage(self: &Arc<Self>) {
        self.refuse_usage();
        self.finish_and_settle_usage().await;
    }

    pub(crate) fn refuse_usage(self: &Arc<Self>) {
        self.lock().usage_closed = true;
    }

    pub fn reopen_usage(self: &Arc<Self>) {
        self.lock().usage_closed = false;
    }

    fn watcher_of(self: &Arc<Self>, agent: &str) -> Option<Arc<TranscriptWatcher>> {
        let watcher = self.lock().transcript_watch.clone();
        watcher.filter(|watcher| watcher.agent == agent)
    }

    pub fn assistant_window(self: &Arc<Self>, agent: &str) -> Option<AssistantWindow> {
        Some(self.watcher_of(agent)?.snapshot())
    }

    /// Empty while no transcript is read.
    pub fn live_transcript_path(self: &Arc<Self>, agent: &str) -> String {
        let watcher = self.watcher_of(agent);
        watcher
            .map(|watcher| watcher.exact_path())
            .unwrap_or_default()
    }

    pub(crate) async fn transcript_path_for(self: &Arc<Self>, path: &str) -> String {
        let bound = LocalPath::saved_here(
            &self.bound_conversation().transcript_path.trimmed(),
            "monitor inspects transcripts on the session's machine",
        );
        for path in [path.trim(), bound.as_str()] {
            if !path.is_empty() && is_file_there(path).await {
                return path.into();
            }
        }
        match self.live_transcript_path(&self.agent()) {
            watched if watched.is_empty() => path.trim().into(),
            watched => watched,
        }
    }

    pub async fn activity_transcript(self: &Arc<Self>) -> String {
        self.transcript_path_for("").await
    }

    pub async fn transcript_events(
        self: &Arc<Self>,
        cursor: &str,
    ) -> Result<activity::Window, Error> {
        let path = self.activity_transcript().await;
        if path.is_empty() {
            return Err(NoActivityTranscript.into());
        }
        let adapter = self.adapter(&self.agent());
        let part = adapter.transcript();
        let format = part.map(|part| part.format()).unwrap_or_default();
        let cursor = cursor.to_string();
        Ok(files::outside(move |fs| activity::read(fs, &path, format, &cursor)).await?)
    }

    pub async fn transcript_head(self: &Arc<Self>) -> Result<String, Error> {
        let path = self.activity_transcript().await;
        if path.is_empty() {
            return Err(NoActivityTranscript.into());
        }
        Ok(files::outside(move |fs| activity::seed_cursor(fs, &path)).await?)
    }

    fn bound_conversation(self: &Arc<Self>) -> ConversationObservation {
        self.lock().conversation_input.observation.clone()
    }

    async fn assistant_window_changed(self: &Arc<Self>) {
        let view = {
            let mut locked = self.lock();
            locked.window_revision += 1;
            locked.view()
        };
        self.publish(view).await;
    }
}

impl Registry {
    pub async fn stop_transcript_watchers(&self) {
        let monitors = self.each();
        for monitor in &monitors {
            monitor.stop_transcript_watchers();
        }
        for monitor in &monitors {
            monitor.reconcile_deferred_usage().await;
        }
    }
}
