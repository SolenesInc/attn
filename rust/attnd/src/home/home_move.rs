//! The home moves to another machine. At every step exactly one of the two may take itself for the home, and a cut between
//! two steps leaves both able to start: the record of the move in each data folder says where the next start goes on.

mod archive;
mod checks;
mod start;
mod target;

pub use start::settle_home_move_at_start;

use std::path::Path;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use attn_asks::homemove::{self, Record, Side, Step};
use attn_foundation::protocol::RefusedError;
use attn_foundation::{config, crashpoint, setting};
use attn_harness::chatlog;
use attn_links::bridge::{self, Conn, MoveState, NewChannel, Route, public_host_key};
use attn_network::enrollment::{self, ROLE_HOME, ROLE_OUTPOST};
use attn_protocol::go_values::{REFUSAL_INVALID_INPUT, REFUSAL_WRONG_STATE};
use attn_protocol::{
    HomeMove, HomeMoveAgent, HomeMoveMessage, HomeMoveProgress, HomeMoveProgressMessage,
    HomeMoveResultMessage, HomeMoveRollbackMessage, HomeMoveStatusMessage, Response,
};
use attn_rt::receive::{Beside, From, Recovery, Rules, SocketCaller, everyone};
use attn_rt::{CancelCtx, files, gojson, golang, pausepoint, random, socket};
use attn_schema::mirror_db;
use attn_store::{MovedHome, TRANSPORT_REVERSE, build_moved_outpost};
use parking_lot::Mutex;
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;
use tokio_util::sync::CancellationToken;

use self::archive::MovedDatabases;
use self::checks::{Plan, SSH};
use super::home_move_unit::is_there;
use super::home_move_wrap_up::{MoveEnding, waits_for_letter_of, wire_agents};
use crate::daemon::websocket::WsClient;
use crate::daemon::{Daemon, End, Features, Step as DaemonStep};
use crate::machines::bridge_session;
use crate::pausepoints;

const CHECK_CHANNEL: &str = "home-move-check";
const STAGE_CHANNEL: &str = "home-move-stage";
const COMMIT_CHANNEL: &str = "home-move-commit";
const ABORT_CHANNEL: &str = "home-move-abort";

const STEP_CHECKED: &str = "checked";
const STEP_CHECKING: &str = "checking";
const STEP_REFUSED: &str = "refused";
const STEP_CANCELLED: &str = "cancelled";
const NO_MOVE: &str = "none";

const IN_PROGRESS: &str = "a home move or rollback is already in progress";
const TARGET_BUSY: &str =
    "this machine is already staging, committing or aborting a home move; retry once it finishes";

/// The app shows the copy at least once a second. Four messages a second are a few hundred bytes beside a copy of
/// megabytes a second.
const PROGRESS_EVERY: Duration = Duration::from_millis(250);

/// What the daemon keeps of a move of its home.
#[derive(Default)]
pub struct HomeMoves {
    running: Mutex<Running>,
    /// Held while this machine stages, commits or forgets a home that moves to it. Nobody waits for it.
    target: tokio::sync::Mutex<()>,
}

#[derive(Default)]
struct Running {
    in_flight: bool,
    checking: Option<HomeMove>,
    run: Option<Arc<Run>>,
    /// Stops the wait for the home's agents, while there is one.
    wrap_up: Option<CancellationToken>,
}

struct Run {
    id: String,
    ended: CancellationToken,
    outcome: OnceLock<Result<HomeMove, String>>,
}

/// What a command of the move answers, and whether the daemon exits once the caller has it.
pub struct Answer {
    pub home_move: HomeMove,
    pub exits: bool,
}

pub type Answered = Result<Answer, String>;

fn named(agents: Vec<HomeMoveAgent>) -> Option<Vec<HomeMoveAgent>> {
    Some(agents).filter(|agents| !agents.is_empty())
}

type Report = Arc<dyn Fn(HomeMoveProgress) + Send + Sync>;

gojson::from_json! {
    #[derive(serde::Serialize)]
    struct Stage {
        record: Record,
        home: MovedHome,
    }

    #[derive(serde::Serialize)]
    struct Staged {
        #[serde(skip_serializing_if = "String::is_empty")]
        error: String,
    }

    #[derive(serde::Serialize)]
    struct MoveRequest {
        id: String,
    }
}
gojson::to_json!(Stage, Staged, MoveRequest);

pub fn register(f: &mut Features) {
    let everywhere = "home move is machine/home-wide";
    let status = "home move status is machine/home-wide";
    let rollback = "home move rollback is machine/home-wide";
    let served = Recovery::Served;
    f.commands
        .socket_conn(Daemon::home_move_socket, everyone(everywhere), served);
    f.commands
        .socket_conn(Daemon::home_move_status_socket, everyone(status), served);
    f.commands.socket_conn(
        Daemon::home_move_rollback_socket,
        everyone(rollback),
        served,
    );
    f.commands.app(
        Daemon::home_move_app,
        Beside,
        everyone(everywhere),
        served,
        Rules::default(),
    );
    f.commands.app(
        Daemon::home_move_status_app,
        Beside,
        everyone(status),
        served,
        Rules {
            unlogged: true,
            ..Rules::default()
        },
    );
    f.commands.app(
        Daemon::home_move_rollback_app,
        Beside,
        everyone(rollback),
        served,
        Rules::default(),
    );
    f.bridge_channel(End::Outpost, CHECK_CHANNEL, Daemon::serve_home_move_check);
    f.bridge_channel(End::Outpost, STAGE_CHANNEL, Daemon::serve_home_move_stage);
    f.bridge_channel(End::Outpost, COMMIT_CHANNEL, Daemon::serve_home_move_commit);
    f.bridge_channel(End::Outpost, ABORT_CHANNEL, Daemon::serve_home_move_abort);
    f.step(DaemonStep::ResumeHomeMove, |d, _| async move {
        d.resume_home_move_at_start().await;
        Ok(())
    });
    f.step(DaemonStep::SettleEndedMove, |d, _| async move {
        d.settle_ended_move().await;
        Ok(())
    });
}

pub fn exit_for_move() {
    unsafe { libc::kill(libc::getpid(), libc::SIGTERM) };
}

fn wrong_state(why: impl Into<String>) -> String {
    RefusedError::new(REFUSAL_WRONG_STATE, why).to_string()
}

fn stays(home_move: HomeMove) -> Answered {
    Ok(Answer {
        home_move,
        exits: false,
    })
}

pub(super) fn move_info(record: &Record) -> HomeMove {
    let side = match &record.side {
        Side::From => "from",
        Side::To => "to",
        Side::Other(side) => side,
    };
    let waits =
        record.side == Side::From && record.step == Step::RolledBack && !record.target_returned;
    HomeMove {
        id: Some(record.id.clone()),
        side: Some(side.into()),
        step: record.step.to_string(),
        from: Some(record.from.name.clone()),
        to: Some(record.to.name.clone()),
        paths: record.paths.clone(),
        error: Some(record.error.clone()).filter(|error| !error.is_empty()),
        waits_for_target: waits.then_some(true),
        ..HomeMove::default()
    }
}

fn home_move_response(moved: Result<HomeMove, String>) -> Response {
    match moved {
        Ok(home_move) => Response {
            ok: true,
            home_move: Some(home_move),
            ..Response::default()
        },
        Err(error) => Response {
            error: Some(error),
            ..Response::default()
        },
    }
}

/// What an app hears of a command of the move.
pub fn home_move_result(
    request_id: String,
    moved: Result<HomeMove, String>,
) -> HomeMoveResultMessage {
    let (home_move, error) = match moved {
        Ok(home_move) => (Some(home_move), None),
        Err(error) => (None, Some(error)),
    };
    HomeMoveResultMessage {
        request_id,
        success: error.is_none(),
        home_move,
        error,
        ..HomeMoveResultMessage::new()
    }
}

impl HomeMoves {
    /// Whether the home waits for its agents to close before it moves.
    pub(super) fn wraps_up(&self) -> bool {
        self.running.lock().wrap_up.is_some()
    }

    pub(super) fn begin_wrap_up(&self) -> CancellationToken {
        let cancel = CancellationToken::new();
        self.running.lock().wrap_up = Some(cancel.clone());
        cancel
    }

    fn end_wrap_up(&self) {
        self.running.lock().wrap_up = None;
    }

    pub(super) fn show_wrap_up(&self, id: &str, agents: Vec<HomeMoveAgent>) {
        let mut running = self.running.lock();
        if let Some(checking) = &mut running.checking
            && checking.id.as_deref() == Some(id)
        {
            checking.step = super::home_move_wrap_up::STEP_WRAPPING_UP.into();
            checking.agents = Some(agents);
        }
    }

    fn take(&self) -> Result<(), String> {
        let mut running = self.running.lock();
        if running.in_flight {
            return Err(wrong_state(IN_PROGRESS));
        }
        running.in_flight = true;
        Ok(())
    }

    fn begin_run(&self, checking: HomeMove) {
        let run = Run {
            id: checking.id.clone().unwrap_or_default(),
            ended: CancellationToken::new(),
            outcome: OnceLock::new(),
        };
        let mut running = self.running.lock();
        running.run = Some(Arc::new(run));
        running.checking = Some(checking);
    }

    /// Lets the next command in, unless this one ends the daemon: a move that started then could take the home back from the
    /// machine that has just become it.
    fn end(&self, answered: &Answered) {
        let run = {
            let mut running = self.running.lock();
            running.in_flight = answered.as_ref().is_ok_and(|answer| answer.exits);
            let of_run = running.checking.take().is_some();
            running.run.clone().filter(|_| of_run)
        };
        let Some(run) = run else {
            return;
        };
        let outcome = answered.as_ref().map(|answer| {
            let mut home_move = answer.home_move.clone();
            home_move.id.get_or_insert_with(|| run.id.clone());
            home_move
        });
        let _ = run.outcome.set(outcome.map_err(Clone::clone));
        run.ended.cancel();
    }
}

impl Run {
    async fn outcome(&self) -> Result<HomeMove, String> {
        self.ended.cancelled().await;
        let outcome = self.outcome.get().cloned();
        outcome.expect("an ended run has its outcome")
    }
}

/// Tells the caller which step the move is in, and the log how long each took.
pub(super) struct Steps {
    d: Arc<Daemon>,
    id: String,
    report: Report,
    now: Option<StepNow>,
}

struct StepNow {
    name: &'static str,
    since: Instant,
    sent: i64,
    wire: usize,
    told: Option<Instant>,
}

impl Steps {
    #[expect(
        clippy::disallowed_methods,
        reason = "it times a copy over the network, to show its progress"
    )]
    pub(super) fn begin(&mut self, name: &'static str) {
        self.end();
        self.now = Some(StepNow {
            name,
            since: Instant::now(),
            sent: 0,
            wire: 0,
            told: None,
        });
        self.report(HomeMoveProgress::default());
    }

    fn report(&self, progress: HomeMoveProgress) {
        let step = self.now.as_ref().map(|now| now.name.to_string());
        (self.report)(HomeMoveProgress {
            id: self.id.clone(),
            step: step.unwrap_or_default(),
            ..progress
        });
    }

    pub(super) fn wait(&self, agents: Vec<HomeMoveAgent>) {
        self.report(HomeMoveProgress {
            waiting: named(agents),
            ..HomeMoveProgress::default()
        });
    }

    fn copied(&mut self, count: usize, total: i64) {
        let Some(now) = &mut self.now else {
            return;
        };
        now.sent += count as i64;
        if now.told.is_none_or(|told| told.elapsed() >= PROGRESS_EVERY) {
            self.tell(total);
        }
    }

    fn wired(&mut self, count: usize) {
        if let Some(now) = &mut self.now {
            now.wire += count;
        }
    }

    #[expect(
        clippy::disallowed_methods,
        reason = "it times a copy over the network, to show its progress"
    )]
    fn tell(&mut self, total: i64) {
        let Some(now) = &mut self.now else {
            return;
        };
        now.told = Some(Instant::now());
        let bytes = Some(now.sent);
        self.report(HomeMoveProgress {
            bytes,
            total: Some(total),
            ..HomeMoveProgress::default()
        });
    }

    fn end(&mut self) {
        let Some(now) = self.now.take() else {
            return;
        };
        let took = now.since.elapsed();
        let shown = golang::duration_string(golang::round(took, Duration::from_millis(1)));
        let (id, name, sent) = (&self.id, now.name, now.sent);
        let line = match sent > 0 {
            true => format!(
                "home move {id}: {name} took {shown} for {sent} bytes, {} over the wire ({:.1} MB/s)",
                now.wire,
                sent as f64 / 1e6 / took.as_secs_f64()
            ),
            false => format!("home move {id}: {name} took {shown}"),
        };
        self.d.logf(&line);
    }
}

impl Daemon {
    fn root(&self) -> String {
        self.data_root.to_string_lossy().into_owned()
    }

    /// The move that this machine began last.
    pub(super) async fn latest_home_move(&self) -> Result<Option<Record>, String> {
        let root = self.root();
        files::run(move |fs| homemove::latest(fs, &root)).await
    }

    pub(super) async fn write_home_move(&self, record: &Record) -> Result<(), String> {
        let (root, record) = (self.root(), record.clone());
        files::run(move |fs| homemove::write(fs, &root, &record)).await
    }

    pub(super) async fn forget_home_move(&self, id: &str) -> Result<(), String> {
        let (root, id) = (self.root(), id.to_string());
        files::run(move |fs| homemove::abort(fs, &root, &id)).await
    }

    /// How far a move of this home is, for the machine that it dials.
    pub async fn bridge_move_state(&self) -> Option<MoveState> {
        let record = self.latest_home_move().await.ok().flatten()?;
        let tells =
            record.side == Side::From && matches!(record.step, Step::Committing | Step::RolledBack);
        tells.then(|| MoveState {
            step: record.step.to_string(),
            id: record.id,
        })
    }

    async fn home_move_socket(
        self: Arc<Self>,
        caller: SocketCaller,
        m: HomeMoveMessage,
        mut conn: socket::Conn,
    ) {
        let (tell, mut told) = mpsc::unbounded_channel();
        let report: Report = Arc::new(move |progress| {
            let _ = tell.send(progress);
        });
        let moves = self.home_move_command(&caller.ctx, &m, report);
        let shows = async {
            while let Some(progress) = told.recv().await {
                let waiting = progress.waiting.as_deref().unwrap_or_default();
                let waits = waits_for_letter_of(waiting, &caller.session);
                let shown = Response {
                    ok: true,
                    home_move_progress: Some(progress),
                    ..Response::default()
                };
                let _ = conn.send(&shown).await;
                if waits {
                    let status = self.home_move_status().await;
                    let _ = conn.send(&home_move_response(status)).await;
                    return None;
                }
            }
            Some(conn)
        };
        let (moved, conn) = tokio::join!(moves, shows);
        let exits = moved.as_ref().is_ok_and(|answer| answer.exits);
        if let Some(mut conn) = conn {
            let moved = moved.map(|answer| answer.home_move);
            let _ = conn.send(&home_move_response(moved)).await;
        }
        if exits {
            exit_for_move();
        }
    }

    async fn home_move_status_socket(
        self: Arc<Self>,
        _: SocketCaller,
        _: HomeMoveStatusMessage,
        mut conn: socket::Conn,
    ) {
        let status = self.home_move_status().await;
        let _ = conn.send(&home_move_response(status)).await;
    }

    async fn home_move_rollback_socket(
        self: Arc<Self>,
        _: SocketCaller,
        _: HomeMoveRollbackMessage,
        mut conn: socket::Conn,
    ) {
        let moved = self.roll_back_home_move(self.life.ctx()).await;
        let exits = moved.as_ref().is_ok_and(|answer| answer.exits);
        let moved = moved.map(|answer| answer.home_move);
        let _ = conn.send(&home_move_response(moved)).await;
        drop(conn);
        if exits {
            exit_for_move();
        }
    }

    async fn home_move_app(self: Arc<Self>, from: From<Self>, m: HomeMoveMessage) {
        let request_id = m.request_id.clone().unwrap_or_default();
        let (d, client, request) = (self.clone(), from.client.clone(), request_id.clone());
        let report: Report = Arc::new(move |progress: HomeMoveProgress| {
            let message = HomeMoveProgressMessage {
                request_id: request.clone(),
                id: progress.id,
                step: progress.step,
                bytes: progress.bytes,
                total: progress.total,
                waiting: progress.waiting,
                ..HomeMoveProgressMessage::new()
            };
            d.send_to_client(&client, &message);
        });
        let moved = self.home_move_command(self.life.ctx(), &m, report).await;
        self.answer_home_move(&from.client, request_id, moved).await;
    }

    async fn home_move_status_app(self: Arc<Self>, from: From<Self>, m: HomeMoveStatusMessage) {
        let status = match m.wait.unwrap_or_default() {
            true => self.home_move_status_once_ended().await,
            false => self.home_move_status().await,
        };
        let status = status.and_then(stays);
        let request_id = m.request_id.unwrap_or_default();
        self.answer_home_move(&from.client, request_id, status)
            .await;
    }

    async fn home_move_rollback_app(self: Arc<Self>, from: From<Self>, m: HomeMoveRollbackMessage) {
        let moved = self.roll_back_home_move(self.life.ctx()).await;
        let request_id = m.request_id.unwrap_or_default();
        self.answer_home_move(&from.client, request_id, moved).await;
    }

    async fn answer_home_move(&self, client: &Arc<WsClient>, request_id: String, moved: Answered) {
        let exits = moved.as_ref().is_ok_and(|answer| answer.exits);
        let moved = moved.map(|answer| answer.home_move);
        self.send_to_client(client, &home_move_result(request_id, moved));
        if exits {
            client.close_send_channel_with_status(CloseCode::Normal, "");
            client.written.cancelled().await;
            exit_for_move();
        }
    }

    async fn home_move_status_once_ended(&self) -> Result<HomeMove, String> {
        let run = self.home.moves.running.lock().run.clone();
        let Some(run) = run else {
            return self.home_move_status().await;
        };
        let outcome = self.life.ctx().wait(run.outcome()).await;
        outcome.map_err(|err| err.to_string())?
    }

    pub async fn home_move_status(&self) -> Result<HomeMove, String> {
        let record = self.latest_home_move().await?;
        let checking = self.home.moves.running.lock().checking.clone();
        let recorded = record.as_ref().map(|record| record.id.as_str());
        if let Some(checking) = checking
            && recorded.is_none_or(|id| checking.id.as_deref() != Some(id))
        {
            return Ok(checking);
        }
        Ok(record.as_ref().map_or_else(
            || HomeMove {
                step: NO_MOVE.into(),
                ..HomeMove::default()
            },
            move_info,
        ))
    }

    /// Runs to its end, whatever becomes of the caller.
    pub async fn home_move_command(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        m: &HomeMoveMessage,
        report: Report,
    ) -> Answered {
        let status = self.enrollment_status();
        if !status.is_home() {
            return Err(wrong_state(format!(
                "this machine is an outpost of home {}; run {{attn home move}} on the machine that is the home",
                status.home_id
            )));
        }
        if let Some(why) = self.role.yielded() {
            return Err(wrong_state(why));
        }
        if m.check.unwrap_or_default() {
            return self.home_move(ctx, m, None, report).await;
        }
        self.home.moves.take()?;
        let id = format!("m-{}", random::hex(6));
        let moved = self.home_move(ctx, m, Some(id), report).await;
        self.home.moves.end(&moved);
        moved
    }

    /// Without an id for a move, only checks whether there could be one.
    async fn home_move(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        m: &HomeMoveMessage,
        id: Option<String>,
        report: Report,
    ) -> Answered {
        let place = self.read_machine(&m.machine).await;
        let place = place.map_err(|err| err.to_string())?;
        if place.is_here() {
            let why = format!(
                "{} names this machine, which is already the home; name an outpost",
                m.machine
            );
            return Err(RefusedError::new(REFUSAL_INVALID_INPUT, why).to_string());
        }
        let target = self.known_machine(place.id()).await;
        let target = target.map_err(|err| err.to_string())?;
        let latest = self.latest_home_move().await?;
        if let Some(record) = latest.filter(|record| record.side == Side::From) {
            let (move_id, to) = (&record.id, &record.to.name);
            match record.step {
                Step::Committing if record.to.id != target.id => {
                    return Err(wrong_state(format!(
                        "move {move_id} to {to} is committing; run {{attn home move {to}}} to finish it, or {{attn home rollback}}"
                    )));
                }
                Step::Committing if id.is_none() => return stays(move_info(&record)),
                Step::Committing => return self.finish_home_move_commit(ctx, record).await,
                Step::Committed | Step::RollingBack => {
                    let step = &record.step;
                    return Err(wrong_state(format!(
                        "move {move_id} to {to} is {step}, and this machine restarts for it; retry once it has"
                    )));
                }
                _ => {}
            }
        }
        let own_name = self.bridge_identity().name;
        if let Some(id) = &id {
            self.home.moves.begin_run(HomeMove {
                id: Some(id.clone()),
                side: Some("from".into()),
                step: STEP_CHECKING.into(),
                from: Some(own_name.clone()),
                to: Some(target.name.clone()),
                ..HomeMove::default()
            });
        }
        let paths = self.read_home_bound_paths(ctx).await;
        let paths = paths.map_err(|err| err.to_string())?;
        if id.is_some() {
            pausepoint::at(pausepoints::HOME_MOVE_CHECKING).await;
        }
        let via = m.via.as_deref().unwrap_or_default().trim();
        let plan = self.check_home_move(ctx, target, via, &paths).await;
        let refused = plan.checks.iter().any(|check| !check.ok);
        if !refused && id.is_some() {
            self.end_move_check_terminals(&plan.target.name).await;
        } else if plan.target_checked {
            self.settle_move_check_terminals(&plan.target.id, &plan.checks)
                .await;
        }
        let info = HomeMove {
            step: if refused { STEP_REFUSED } else { STEP_CHECKED }.into(),
            from: Some(own_name),
            to: Some(plan.target.name.clone()),
            checks: plan.checks.clone(),
            paths: plan.paths.clone(),
            agents: named(wire_agents(&self.home_agents().await)),
            sleeps: plan.sleeps.then_some(true),
            ..HomeMove::default()
        };
        match (id, plan.conn.clone()) {
            (Some(id), Some(checked)) if !refused => {
                self.run_home_move(ctx, id, plan, checked, info, report)
                    .await
            }
            _ => stays(info),
        }
    }

    async fn run_home_move(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        id: String,
        plan: Plan,
        checked: Conn,
        mut info: HomeMove,
        report: Report,
    ) -> Answered {
        let mut steps = Steps {
            d: self.clone(),
            id: id.clone(),
            report,
            now: None,
        };
        let (wrapped, wrapped_up) = self.wrap_up_for_move(&id, &mut steps).await;
        info.id = Some(id.clone());
        info.agents = named(wrapped.agents);
        let ending = MoveEnding {
            id: id.clone(),
            from: self.bridge_identity().name,
            to: plan.target.name.clone(),
            moved: false,
            stopped: wrapped.stopped,
            closed_chiefs: wrapped.closed_chiefs,
        };
        let conn = match wrapped_up {
            false => Err((STEP_CANCELLED.to_string(), None)),
            true => {
                let conn = self.same_target(&plan, &checked).await;
                conn.map_err(|err| (Step::Aborted.to_string(), Some(err)))
            }
        };
        let conn = match conn {
            Ok(conn) => conn,
            Err((step, error)) => {
                steps.end();
                self.home.moves.end_wrap_up();
                self.settle_move_agents(&ending).await;
                let why = error.as_deref().unwrap_or("<nil>");
                self.logf(&format!(
                    "home move {id}: {step} while it wrapped up the home's agents: {why}"
                ));
                info.step = step;
                info.error = error;
                return stays(info);
            }
        };
        steps.begin("fence");
        let held = self.hold_home(&id).await;
        self.home.moves.end_wrap_up();
        let (mut steps, staged) = match held {
            Ok(()) => self.stage_on_target(ctx, plan, &conn, &ending, steps).await,
            Err(err) => (steps, Err(err)),
        };
        let record = match staged {
            Ok(record) => record,
            Err(err) => {
                steps.end();
                self.abandon_home_move(ctx, &conn, &ending).await;
                self.logf(&format!("home move {id}: aborted: {err}"));
                info.step = Step::Aborted.to_string();
                info.error = Some(err);
                return stays(info);
            }
        };
        self.logf(&format!(
            "home move {id}: staged on {}; committing",
            record.to.name
        ));
        steps.begin("commit");
        let answered = self.commit_home_move(ctx, &conn, record).await;
        steps.end();
        answered
    }

    /// The bridge to the target now, when the daemon at its end is the one that was checked.
    async fn same_target(&self, plan: &Plan, checked: &Conn) -> Result<Conn, String> {
        let conn = self.outpost_conn(&plan.target.id).await;
        let conn = conn.map_err(|err| err.to_string())?;
        if conn.peer().daemon_id != checked.peer().daemon_id {
            return Err(format!(
                "{} restarted while the move wrapped up the home's agents; check the move again",
                plan.target.name
            ));
        }
        Ok(conn)
    }

    /// Before anything can have committed: both machines forget the move, and this one goes on as the home.
    async fn abandon_home_move(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        conn: &Conn,
        ending: &MoveEnding,
    ) {
        let id = &ending.id;
        let request = MoveRequest { id: id.clone() };
        let asked = ctx.without_cancel();
        let _ = conn
            .call(&asked, ABORT_CHANNEL, &request, &Route::default())
            .await;
        if let Err(err) = self.forget_home_move(id).await {
            self.logf(&format!("home move {id}: forget the staged move: {err}"));
        }
        self.end_home_hold().await;
        self.settle_move_agents(ending).await;
    }

    async fn end_home_hold(self: &Arc<Self>) {
        if let Err(err) = self.resume_home().await {
            self.logf(&format!("home: {err}"));
        }
    }

    /// Copies the home that is held to the target, and writes down that the target may commit from now on.
    async fn stage_on_target(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        plan: Plan,
        conn: &Conn,
        ending: &MoveEnding,
        mut steps: Steps,
    ) -> (Steps, Result<Record, String>) {
        let copied = self.copy_of_the_home(ctx, plan, conn, ending).await;
        let (mut record, stage, databases) = match copied {
            Ok(copied) => copied,
            Err(err) => return (steps, Err(err)),
        };
        steps.begin("copy");
        let snapshot = databases.home.clone();
        let (steps, sent) = self
            .send_home_move_stage(ctx, conn, stage, databases, steps)
            .await;
        let staged = async {
            sent.map_err(|err| format!("stage the move on {}: {err}", record.to.name))?;
            let _ = files::run(move |fs| fs.remove_file(snapshot)).await;
            crashpoint::at("home-move-staged").await;
            record.step = Step::Committing;
            self.write_home_move(&record).await?;
            Ok(record)
        };
        (steps, staged.await)
    }

    async fn copy_of_the_home(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        plan: Plan,
        conn: &Conn,
        ending: &MoveEnding,
    ) -> Result<(Record, Stage, MovedDatabases), String> {
        let (root, id) = (self.root(), ending.id.clone());
        let (home_id, own) = (self.enrollment_status().home_id, self.bridge_identity());
        let peer = conn.peer();
        let from = homemove::Machine {
            id: self.store.machine_id().into(),
            name: own.name.clone(),
            daemon_id: self.daemon_instance_id.clone(),
        };
        let to = homemove::Machine {
            id: plan.target.id.clone(),
            name: plan.target.name.clone(),
            daemon_id: peer.daemon_id.clone(),
        };
        let reverse = plan.transport == TRANSPORT_REVERSE;
        let of_both = Record {
            id: id.clone(),
            home_id: home_id.clone(),
            from: from.clone(),
            to: to.clone(),
            step: Step::Staged,
            roots: homemove::MOVING_ROOTS.map(String::from).to_vec(),
            stopped_runs: ending.stopped.clone(),
            closed_chiefs: ending.closed_chiefs.clone(),
            ..Record::default()
        };
        let mut record = Record {
            side: Side::From,
            enrollment: enrollment::Record {
                role: ROLE_OUTPOST.into(),
                home_id: home_id.clone(),
                home_name: peer.name.clone(),
                home_daemon_id: peer.daemon_id.clone(),
                machine_id: from.id.clone(),
                home_machine_id: to.id.clone(),
                dial: if reverse {
                    plan.dial.clone()
                } else {
                    String::new()
                },
                ..enrollment::Record::default()
            },
            ..of_both.clone()
        };
        self.write_home_move(&record).await?;
        crashpoint::at("home-move-fenced").await;
        let snapshot = homemove::snapshot(&root, &id);
        let copied = self.secrets.snapshot(Path::new(&snapshot)).await;
        copied.map_err(|err| format!("snapshot the home's database: {err}"))?;
        let chat_log = self.snapshot_chat_log(homemove::chat_log_snapshot(&root, &id));
        let chat_log = chat_log
            .await
            .map_err(|err| format!("snapshot the home's chat log: {err}"))?;
        let (at, roots) = (root.clone(), record.roots.clone());
        let files = files::outside(move |fs| archive::list_moving_files(fs, &at, &roots)).await?;
        let disabled_plugins = self.store.setting(&setting::DISABLED_PLUGINS.key);
        let mirror = homemove::staged_mirror(&root, &id);
        let (snapshot_at, mirror) = (Path::new(&snapshot), Path::new(&mirror));
        let built = build_moved_outpost(ctx, snapshot_at, mirror, &home_id, &from.id, |fs, at| {
            mirror_db::open(fs, at).map_err(|err| err.to_string())
        });
        built
            .await
            .map_err(|err| format!("build this machine's mirror database as an outpost: {err}"))?;
        let host_key = public_host_key(&self.data_root.join("bridge_host_key")).await?;
        let remaps = plan.remaps.iter().map(|remap| homemove::Remap {
            from: remap.from.clone(),
            to: remap.to.clone(),
        });
        record.notebook = remaps.collect();
        record.paths.clone_from(&plan.paths);
        let stage = Stage {
            record: Record {
                side: Side::To,
                files,
                disabled_plugins,
                notebook: record.notebook.clone(),
                paths: plan.paths,
                enrollment: enrollment::Record {
                    role: ROLE_HOME.into(),
                    home_id,
                    home_daemon_id: peer.daemon_id.clone(),
                    machine_id: to.id.clone(),
                    ..enrollment::Record::default()
                },
                ..of_both
            },
            home: MovedHome {
                home: from.id,
                target: to.id,
                home_transport: plan.transport.into(),
                home_dial: if plan.transport == SSH {
                    plan.dial
                } else {
                    String::new()
                },
                home_host_key: host_key,
                home_daemon_id: from.daemon_id,
                remaps: plan.remaps,
                target_stream: String::new(),
                home_dir: own.home,
            },
        };
        let databases = MovedDatabases {
            home: snapshot,
            chat_log,
        };
        Ok((record, stage, databases))
    }

    /// Copies the log of the chats, when there is one, and gives the path of the copy.
    pub async fn snapshot_chat_log(&self, to: String) -> Result<Option<String>, String> {
        if let Some(log) = self.chat_log() {
            let copied = log.backup_to(&to).await;
            return copied.map(|()| Some(to)).map_err(|err| err.to_string());
        }
        let live = Path::new(&config::db_path()).with_file_name(chatlog::FILE_NAME);
        let live = live.to_string_lossy().into_owned();
        files::run(move |fs| {
            if !is_there(fs, &live) {
                return Ok(None);
            }
            let copied = chatlog::snapshot(fs, &live, &to);
            copied.map(|()| Some(to)).map_err(|err| err.to_string())
        })
        .await
    }

    async fn commit_home_move(&self, ctx: &CancelCtx, conn: &Conn, record: Record) -> Answered {
        crashpoint::at("home-move-committing").await;
        let request = MoveRequest {
            id: record.id.clone(),
        };
        let route = Route::default();
        let asked = conn.call(ctx, COMMIT_CHANNEL, &request, &route);
        if let Err(err) = asked.await {
            let to = &record.to.name;
            return stays(HomeMove {
                error: Some(format!(
                    "{to} did not confirm the commit: {err}; run attn home move {to} again to finish, or attn home rollback"
                )),
                ..move_info(&record)
            });
        }
        self.finish_own_commit(record).await
    }

    /// The target is the home from now on, so this machine starts again as its outpost.
    async fn finish_own_commit(&self, mut record: Record) -> Answered {
        crashpoint::at("home-move-target-confirmed").await;
        record.step = Step::Committed;
        self.write_home_move(&record).await?;
        self.logf(&format!(
            "home move {}: committed; restarting as an outpost of {}",
            record.id, record.to.name
        ));
        Ok(Answer {
            home_move: move_info(&record),
            exits: true,
        })
    }

    async fn finish_home_move_commit(&self, ctx: &CancelCtx, record: Record) -> Answered {
        if let Ok(conn) = self.outpost_conn(&record.to.id).await {
            return self.commit_home_move(ctx, &conn, record).await;
        }
        if self.target_holds_moved_home(&record) {
            return self.finish_own_commit(record).await;
        }
        let to = &record.to.name;
        stays(HomeMove {
            error: Some(format!(
                "{to} is unreachable, so this home cannot tell whether it committed; run attn home move {to} again once it is reachable, or attn home rollback"
            )),
            ..move_info(&record)
        })
    }

    /// Whether the target refused the last dial because it is the home since this move.
    fn target_holds_moved_home(&self, record: &Record) -> bool {
        let dial = self.machines.outposts.dial(&record.to.id);
        let last_error = dial.and_then(|dial| dial.view().last_error);
        let refusal = last_error.as_ref().and_then(bridge::Error::refusal);
        refusal.is_some_and(|refusal| {
            refusal.reason == target::MOVED && refusal.detail.contains(&record.id)
        })
    }

    pub async fn roll_back_home_move(self: &Arc<Self>, ctx: &CancelCtx) -> Answered {
        let run = {
            let running = self.home.moves.running.lock();
            let wrapping = running.in_flight.then_some(running.wrap_up.as_ref());
            wrapping
                .flatten()
                .zip(running.run.clone())
                .map(|(cancel, run)| {
                    cancel.cancel();
                    run
                })
        };
        if let Some(run) = run {
            return run.outcome().await.and_then(stays);
        }
        self.home.moves.take()?;
        let rolled_back = self.roll_back(ctx).await;
        self.home.moves.end(&rolled_back);
        rolled_back
    }

    async fn roll_back(self: &Arc<Self>, ctx: &CancelCtx) -> Answered {
        let Some(mut record) = self.latest_home_move().await? else {
            return Err(wrong_state("this machine has no move to roll back"));
        };
        let (id, from, to) = (&record.id, &record.from.name, &record.to.name);
        if record.side == Side::To && record.step != Step::Staged {
            return Err(wrong_state(format!(
                "this machine took the home from {from} in move {id} and runs it; to give the home back, run {{attn home move {from}}} here"
            )));
        }
        match record.step {
            Step::Staged => {
                self.abort_staged_home(id).await?;
                record.step = Step::Aborted;
            }
            Step::Committing => {
                let conn = self.outpost_conn(&record.to.id).await;
                let conn = conn.map_err(|err| {
                    format!(
                        "{to} is unreachable, so this home cannot tell whether it committed: {err}"
                    )
                })?;
                let request = MoveRequest { id: id.clone() };
                let route = Route::default();
                let asked = conn.call(ctx, ABORT_CHANNEL, &request, &route);
                asked.await.map_err(|err| {
                    wrong_state(format!(
                        "{to} did not abort its side: {err}; run {{attn home move {to}}} to finish the move"
                    ))
                })?;
                self.forget_home_move(id).await?;
                self.end_home_hold().await;
                self.settle_move_agents(&MoveEnding::of(&record, false))
                    .await;
                record.step = Step::Aborted;
            }
            Step::RolledBack if record.side == Side::From && !record.target_returned => {
                record.target_returned = true;
                self.write_home_move(&record).await?;
                self.logf(&format!(
                    "home move {}: running the home again without word from {}",
                    record.id, record.to.name
                ));
                self.end_home_hold().await;
                self.settle_ended_move().await;
            }
            Step::Done => {
                return Err(wrong_state(format!(
                    "move {id} is done: {to} runs the home and this machine has bridged to it; to bring the home back, run {{attn home move {from}}} on {to}"
                )));
            }
            Step::Committed | Step::Applied => {
                record.step = Step::RollingBack;
                self.write_home_move(&record).await?;
                self.logf(&format!(
                    "home move {}: rolling back; restarting",
                    record.id
                ));
                return Ok(Answer {
                    home_move: move_info(&record),
                    exits: true,
                });
            }
            _ => {}
        }
        stays(move_info(&record))
    }

    /// Serves a channel of the home on this outpost.
    pub fn serve_home_channel<F: Future<Output = ()> + Send + 'static>(
        &self,
        name: &str,
        conn: &Conn,
        incoming: NewChannel,
        answer: impl FnOnce(CancelCtx, NewChannel) -> F + Send + 'static,
    ) {
        match self.machines.outpost.session(&self.life, conn) {
            Some(session) => session.serve(name, incoming, answer),
            None => bridge_session::reject(incoming, self.life.ended()),
        }
    }
}
