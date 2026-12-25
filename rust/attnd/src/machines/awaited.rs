use std::collections::BTreeSet;
use std::sync::Arc;

use attn_foundation::command::{HandlerError, Refusal};
use attn_git::Cause;
use attn_harness::Error;
use attn_links::bridge::{self, Build, Conn};
use attn_machine::machinevitals::Vitals;
use attn_machine::{GO_ARCH, GO_OS};
use attn_network::enrollment::{Home, Status};
use attn_rt::CancelCtx;
use attn_rt::golang::quote;
use attn_rt::receive::{PartError, SocketCaller};
use attn_store::Machine;
use futures_util::future::join_all;

pub use super::outposts::{REACHABLE, UNREACHABLE};
pub use super::{HERE, answered_point, unanswered_reason};

use super::bridge_session::BridgeSession;
use super::outpost_update::held_binaries;
use super::outposts;
use crate::daemon::Daemon;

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

#[derive(Debug)]
struct OutpostUnreachable(String);

impl std::fmt::Display for OutpostUnreachable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for OutpostUnreachable {}

/// The error of an outpost that cannot be reached, which its caller may wait out.
pub fn outpost_lost(why: String) -> PartError {
    Box::new(OutpostUnreachable(why))
}

/// What names a machine that this home does not have.
fn unknown_outpost(id: &str) -> PartError {
    format!("outpost {} does not exist", quote(id)).into()
}

pub fn home_name(status: &Status) -> String {
    match status.home_name.as_str() {
        "" => status.copied_from().into(),
        name => name.into(),
    }
}

impl Daemon {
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
        Err(self.unreachable_home().into())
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

    /// The name of the outpost that sent a socket command through its bridge.
    pub fn asking_outpost(&self, from: &SocketCaller) -> Option<String> {
        Some(self.origin_of(&from.ctx)?.name.clone())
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

    pub async fn outpost_session_for(&self, host: &str) -> Result<Arc<BridgeSession>, PartError> {
        let row = self.known_machine(host).await?;
        let home = self.enrollment_status().is_home();
        let dial = self.machines.outposts.dial(&row.id).map(|dial| dial.view());
        match outposts::reach(home, dial.as_ref()) {
            (Some(session), outposts::REACHABLE) => Ok(session),
            _ => Err(outpost_lost(format!(
                "{} is unreachable; this needs it now",
                row.name
            ))),
        }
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

    /// The state of this outpost's connection to its home, the home's name, and the last error.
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

impl Daemon {
    pub fn outpost_unreachable(&self, err: &Error) -> bool {
        err.is::<OutpostUnreachable>()
    }

    pub fn bridge_answered(&self, err: &Error) -> bool {
        err.downcast_ref().is_some_and(refused_by_machine)
    }

    /// Refuses when the machine that runs the session is not connected.
    pub async fn require_session_host(&self, id: &str) -> Result<(), Error> {
        match &*self.session_host(id).await {
            "" => Ok(()),
            host => self.outpost_conn(host).await.map(drop),
        }
    }
}
