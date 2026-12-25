use std::collections::BTreeSet;
use std::sync::Arc;

use attn_foundation::command::{Caller, HandlerError, Refusal, Then};
use attn_foundation::config;
use attn_git::Cause;
use attn_harness::Error;
use attn_links::bridge::{self, Build, Conn};
use attn_links::outpostssh::{Client, control_path};
use attn_machine::machinevitals::Vitals;
use attn_machine::{GO_ARCH, GO_OS};
use attn_network::enrollment::{Home, Status};
use attn_protocol::Response;
use attn_rt::golang::quote;
use attn_rt::receive::{PartError, SocketCaller};
use attn_rt::{CancelCtx, socket};
use attn_store::Machine;
use futures_util::future::join_all;
use serde::Serialize;

pub use super::outposts::{REACHABLE, UNREACHABLE};
pub use super::{HERE, answered_point, unanswered_reason};

use super::bridge_session::BridgeSession;
use super::outpost_update::held_binaries;
use super::outposts;
use crate::daemon::websocket::WsClient;
use crate::daemon::{Daemon, Features, Step};

/// What a machine that was reached refused with, once it is an error of git.
const ANSWERED: Cause = Cause::Named("answered by the other machine");

/// Go's bridgeAnswered: whether the machine at the other end was reached, and refused.
fn refused_by_machine(err: &bridge::Error) -> bool {
    err.call_rejected().is_some_and(|said| !said.transient())
}

pub fn bridge_answered(err: &attn_git::Error) -> bool {
    *err.cause() == ANSWERED
}

/// The error of a bridge as one of git, which keeps whether the machine answered.
pub fn git_error_of(err: &bridge::Error) -> attn_git::Error {
    match refused_by_machine(err) {
        true => attn_git::Error::caused(err.to_string(), ANSWERED),
        false => attn_git::Error::new(err.to_string()),
    }
}

/// What names a machine that this home does not have.
fn unknown_outpost(id: &str) -> PartError {
    format!("outpost {} does not exist", quote(id)).into()
}

pub fn register(f: &mut Features) {
    f.step(Step::DropStaleCopy, |d, _| async move {
        d.drop_stale_copy().await
    });
}

pub fn home_name(status: &Status) -> String {
    match status.home_name.as_str() {
        "" => status.copied_from().into(),
        name => name.into(),
    }
}

impl Daemon {
    /// Starts what depends on whether this machine is the home. No copy of another home is dropped yet.
    async fn drop_stale_copy(self: &Arc<Self>) -> Result<(), String> {
        self.forget_shared_build_of_former_home().await;
        self.apply_enrollment(&[Step::ConfigureOutposts]).await
    }

    /// The outpost that a session runs on. None when it runs here.
    pub async fn outpost_of_session(&self, session: &str) -> Option<String> {
        let machine = self.session_machine(session).await?;
        (machine != self.store.machine_id()).then_some(machine)
    }

    /// The outpost that a session runs on, when it cannot be reached.
    pub async fn unreachable_session_host(&self, session: &str) -> Option<String> {
        let host = self.outpost_of_session(session).await?;
        self.outpost_conn(&host).await.is_err().then_some(host)
    }

    /// Who this home is to an outpost.
    pub fn enrollment_home(&self) -> Home {
        let own = self.bridge_identity();
        Home {
            id: own.home_id,
            daemon_id: own.daemon_id,
            name: own.name,
            machine_id: String::new(),
        }
    }

    pub async fn known_machine(&self, id: &str) -> Result<Machine, PartError> {
        let row = self.machine_by_id(id).await?;
        row.ok_or_else(|| unknown_outpost(id))
    }

    pub async fn machine_vitals(
        &self,
        ctx: &CancelCtx,
        folders: &[String],
    ) -> Result<Vitals, String> {
        self.machines.vitals.read(ctx, folders, true).await
    }

    /// The bridge from this outpost to its home.
    pub async fn home_conn(&self) -> Result<Conn, PartError> {
        if let Some(session) = self.machines.outpost.home() {
            return Ok(session.conn().clone());
        }
        Err(self.home_unreachable().into())
    }

    /// Why the home does not answer.
    pub fn home_unreachable(&self) -> Refusal {
        let name = home_name(&self.enrollment_status());
        Refusal {
            code: "home_unreachable".into(),
            message: match self.home_update_notice_text(&name) {
                Some(notice) => format!("{notice}; this call did not run"),
                None => format!("{name} is unreachable; this needs it now"),
            },
            fix: format!("Nothing ran. Make the same call again once {name} is reachable."),
            arguments: false,
        }
    }

    /// The open bridge to the home.
    pub fn home_bridge(&self) -> Option<Conn> {
        let session = self.machines.outpost.home()?;
        Some(session.conn().clone())
    }

    pub fn dials_home(&self) -> bool {
        let status = self.enrollment_status();
        status.is_outpost() && !status.dial.is_empty()
    }

    /// Dials the home at once instead of after the wait.
    pub fn redial_home(&self) {
        if let Some(dial) = self.machines.outpost.dial() {
            dial.kick();
        }
    }

    pub fn home_ssh(&self, destination: &str) -> Client {
        let instance = config::instance_label();
        let control = control_path(&instance, &self.daemon_instance_id);
        Client {
            home: true,
            ..Client::new(destination, &control, &instance)
        }
    }

    /// The outpost that sent a socket command through its bridge. No outpost forwards one here yet.
    pub fn asking_outpost(&self, _: &SocketCaller) -> Option<String> {
        None
    }

    /// What this home and the outposts that it dials run on, this machine's own first.
    pub async fn fleet_platforms(&self) -> Vec<String> {
        let machines = self.store.list_outposts().await.unwrap_or_default();
        let dialed = machines.iter().filter(|machine| !machine.reverse());
        let platforms: BTreeSet<String> = dialed
            .map(|machine| self.machines.outposts.platform(machine))
            .filter(|platform| !platform.is_empty())
            .collect();
        let own = format!("{GO_OS}/{GO_ARCH}");
        std::iter::once(own).chain(platforms).collect()
    }

    /// The platforms of the outposts that this home has no programs of the build for.
    pub async fn missing_outpost_platforms(
        &self,
        ctx: &CancelCtx,
        build: &Build,
        without: &[String],
        app_machine: &str,
    ) -> Vec<String> {
        if !self.enrollment_status().is_home() {
            return Vec::new();
        }
        let machines = self.store.list_outposts().await.unwrap_or_default();
        let wanted = machines.iter().filter(|machine| {
            machine.id != app_machine
                && !without.contains(&machine.id)
                && !without.contains(&machine.name)
                && !machine.host_key.is_empty()
                && !machine.reverse()
        });
        let platforms = join_all(wanted.map(|machine| async move {
            let known = self.machines.outposts.platform(machine);
            if !known.is_empty() {
                return known;
            }
            let work = format!("probeOutpostPlatform:{}", machine.id);
            let probed = self.life.run(&work, self.probe_platform(ctx, machine));
            probed.await.unwrap_or_default()
        }));
        let platforms: BTreeSet<String> = platforms.await.into_iter().collect();
        let mut missing = Vec::new();
        for platform in platforms {
            if !platform.is_empty() && held_binaries(build, &platform).await.is_none() {
                missing.push(platform);
            }
        }
        missing
    }

    async fn probe_platform(&self, ctx: &CancelCtx, machine: &Machine) -> String {
        let remote = self.outpost_ssh(machine);
        if remote.ensure_master(ctx).await.is_err() {
            return String::new();
        }
        let platform = match remote.probe(ctx).await {
            Ok(probe) => probe.platform,
            Err(_) => return String::new(),
        };
        self.note_outpost_platform(&machine.id, &platform).await;
        platform
    }

    /// The bridge from this home to an outpost.
    pub async fn outpost_conn(&self, host: &str) -> Result<Conn, PartError> {
        Ok(self.outpost_session_for(host).await?.conn().clone())
    }

    /// The id of the machine that asked for a part over its bridge, or "" for this one. None is ever open yet.
    pub fn origin_host(&self, _: &CancelCtx) -> String {
        String::new()
    }

    /// Has the home answer a socket command that belongs there.
    pub async fn forward(&self, _: &str, _: &[u8], _: &mut socket::Conn) -> Result<(), PartError> {
        self.home_conn().await.map(|_| ())
    }

    /// Go's forwardCommand: has the home run a command of the catalog.
    pub async fn forward_command(
        &self,
        _ctx: &CancelCtx,
        _caller: &Caller,
        _name: &str,
        _args: &str,
    ) -> Result<Then, Refusal> {
        Err(self.home_unreachable())
    }

    /// The outpost whose app the client is, empty for this machine's. No outpost relays its app here yet.
    pub fn relayed_from(&self, _: &WsClient) -> String {
        String::new()
    }

    /// Whether a session is on an outpost, for the choice of how a message is served. No session of an outpost is known here
    /// yet.
    pub fn known_on_outpost(&self, _session: &str) -> bool {
        false
    }

    /// Whether the session is another machine's that is out of touch now. None is copied here yet.
    pub fn away_from_home(&self, _session: &str) -> bool {
        false
    }

    /// The name of an outpost of this home.
    pub async fn outpost_named(&self, id: &str) -> Result<String, String> {
        let known = self.known_machine(id).await;
        known.map(|row| row.name).map_err(|err| err.to_string())
    }

    /// The name of an outpost, or its id when this home does not have it.
    pub async fn outpost_name(&self, host: &str) -> String {
        let named = self.outpost_named(host).await;
        named.unwrap_or_else(|_| host.into())
    }

    /// Whether the bridge to an outpost is open.
    pub async fn outpost_is_connected(&self, host: &str) -> bool {
        self.outpost_conn(host).await.is_ok()
    }

    /// A folder of an outpost, as the outpost writes it.
    pub async fn remote_folder(
        self: &Arc<Self>,
        machine: &str,
        path: &str,
    ) -> Result<String, HandlerError> {
        let host = self.machine_id_of(machine);
        let ctx = CancelCtx::background();
        let seen = self.inspect_remote_checkout(&ctx, &host, path).await?;
        Ok(seen.cwd)
    }

    /// Has the home answer a socket command that belongs there, and gives its last answer.
    pub async fn ask_home<M: Serialize + Sync>(
        &self,
        _ctx: &CancelCtx,
        _caller: &str,
        _message: &M,
    ) -> Result<Response, PartError> {
        self.home_conn().await?;
        Err("the home did not answer".into())
    }
}

/// An outpost that no bridge reaches now.
#[derive(Debug)]
pub struct OutpostUnreachable(String);

impl std::fmt::Display for OutpostUnreachable {
    fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(to, "{} is unreachable; this needs it now", self.0)
    }
}

impl std::error::Error for OutpostUnreachable {}

/// Which machine a call came from.
pub struct Origin {
    pub host: String,
    pub name: String,
}

/// What other machines run and answer.
impl Daemon {
    /// The machine whose call this context is of, or None for a call of this daemon's own.
    pub fn calling_machine(&self, _: &CancelCtx) -> Option<Origin> {
        None
    }

    pub async fn session_unreachable(&self, session: &str) -> bool {
        self.unreachable_session_host(session).await.is_some()
    }

    pub async fn outpost_session_for(&self, host: &str) -> Result<Arc<BridgeSession>, PartError> {
        let row = self.known_machine(host).await?;
        let home = self.enrollment_status().is_home();
        let dial = self.machines.outposts.dial(&row.id).map(|dial| dial.view());
        match outposts::reach(home, dial.as_ref()) {
            (Some(session), outposts::REACHABLE) => Ok(session),
            _ => Err(OutpostUnreachable(row.name).into()),
        }
    }

    pub fn outpost_unreachable(&self, err: &Error) -> bool {
        err.is::<OutpostUnreachable>()
    }

    /// Whether the machine at the other end was reached, and refused.
    pub fn bridge_answered(&self, err: &Error) -> bool {
        err.downcast_ref().is_some_and(refused_by_machine)
    }

    pub async fn copied_session(&self, session: &str) -> bool {
        let host = self.store.session_host(session).await;
        host.is_some_and(|(_, copied)| copied)
            || !self
                .store
                .session_runtime_records(session)
                .await
                .home_id
                .is_empty()
    }
}

impl Daemon {
    /// The machine that asked over a bridge. None for a call from this machine, as every call is until a bridge opens.
    pub fn origin_of(&self, _: &CancelCtx) -> Option<Origin> {
        None
    }

    /// The terminals of the session that run on its machine, or may run there, without those just removed.
    pub async fn running_session_terminals(
        self: &Arc<Self>,
        session: &str,
        removed: &[String],
    ) -> Vec<String> {
        let live = self.local_live_terminals();
        let mut running = self.terminals.of(session);
        running.retain(|terminal| live.contains(terminal) && !removed.contains(terminal));
        running
    }
}

impl Daemon {
    /// Refuses when the machine that runs the session is not connected.
    pub async fn require_session_host(&self, id: &str) -> Result<(), Error> {
        match &*self.session_host(id).await {
            "" => Ok(()),
            host => self.outpost_conn(host).await.map(drop),
        }
    }
}

impl Daemon {
    /// The state of this outpost's connection to its home, the home's name, and the last error. None connects yet.
    pub fn outpost_settings(&self) -> (String, String, String) {
        let status = self.enrollment_status();
        let home = match status.is_outpost() {
            true => status.copied_from(),
            false => "",
        };
        let shown = self.machines.outpost.shown();
        (shown.state, home.into(), shown.last_error)
    }
}
