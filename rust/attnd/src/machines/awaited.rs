use attn_protocol::Response;
use serde::Serialize;
use std::collections::HashMap;
use std::sync::Arc;

use attn_foundation::command::{Caller, HandlerError, Refusal, Then};
use attn_links::bridge::Conn;
use attn_machine::machinevitals::{Sampler, Vitals};
use attn_network::enrollment::Status;
use attn_protocol::{MachineAgents, MachineReading};
use attn_rt::CancelCtx;
use attn_rt::golang::quote;
use attn_rt::golang::text::to_lower;
use attn_rt::receive::PartError;
use attn_rt::socket;
use attn_store::Machine as MachineRow;

use crate::daemon::websocket::WsClient;
use crate::daemon::{Daemon, Features, Step};
use crate::pausepoints::MACHINE_ANSWERED;

pub const HERE: &str = "here";
pub const REACHABLE: &str = "reachable";
pub const CONNECTING: &str = "connecting";
pub const UNREACHABLE: &str = "unreachable";

/// Why a machine that is not within reach does not answer.
pub fn unanswered_reason(reach: &str) -> Option<&'static str> {
    match reach {
        CONNECTING => Some("the bridge is connecting"),
        UNREACHABLE => Some("the bridge is down"),
        _ => None,
    }
}

/// The name that a machine's answer has among the pause points.
pub fn answered_point(kind: &str, reading: &MachineReading) -> String {
    let machine = match reading.reach == HERE {
        true => HERE,
        false => &reading.id,
    };
    format!("{MACHINE_ANSWERED}:{kind}:{machine}")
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

    /// The bridge from this outpost to its home. None is ever open yet.
    pub async fn home_conn(&self) -> Result<Conn, PartError> {
        let name = home_name(&self.enrollment_status());
        Err(self.home_unreachable(&name).into())
    }

    /// Why the home does not answer. No notice of its update arrives yet.
    pub fn home_unreachable(&self, name: &str) -> String {
        format!("{name} is unreachable; this needs it now")
    }

    /// The bridge from this home to an outpost. None is ever open yet.
    pub async fn outpost_conn(&self, host: &str) -> Result<Conn, PartError> {
        let name = self.known_outpost(host).await?.name;
        Err(format!("{name} is unreachable; this needs it now").into())
    }

    async fn known_outpost(&self, host: &str) -> Result<MachineRow, PartError> {
        let mut paired = self.store.list_outposts().await?.into_iter();
        let known = paired.find(|machine| machine.id == host);
        known.ok_or_else(|| format!("outpost {} does not exist", quote(host)).into())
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
        let status = self.enrollment_status();
        let home = match status.home_name.as_str() {
            "" => status.copied_from(),
            name => name,
        };
        Err(Refusal {
            code: "home_unreachable".into(),
            message: format!("{home} is unreachable; this needs it now"),
            fix: format!("Nothing ran. Make the same call again once {home} is reachable."),
            arguments: false,
        })
    }

    pub async fn machine_vitals(
        &self,
        ctx: &CancelCtx,
        folders: &[String],
    ) -> Result<Vitals, String> {
        let sampler = Sampler::new(self.clock.clone());
        sampler.read(ctx, folders, true).await
    }

    /// The outpost whose app the client is, empty for this machine's. No outpost relays its app here yet.
    pub fn relayed_from(&self, _: &WsClient) -> String {
        String::new()
    }

    /// Whether the session is another machine's that is out of touch now. None is copied here yet.
    pub fn away_from_home(&self, _session: &str) -> bool {
        false
    }

    /// This machine first, then the outposts by name, each with the agents on it. No bridge is ever open yet, so no
    /// outpost is within reach.
    pub async fn machine_readings(&self) -> Result<Vec<MachineReading>, PartError> {
        let own = self.store.self_machine().await?;
        let mut outposts = self.store.list_outposts().await?;
        outposts.sort_by_cached_key(|row| to_lower(&row.name));
        let mut agents: HashMap<String, MachineAgents> = HashMap::new();
        for session in self.store.sessions("").await {
            if session.state == "recoverable" {
                continue;
            }
            let host = session.host.as_deref().unwrap_or_default();
            let count = agents.entry(self.machine_for(host).id().into());
            let count = count.or_default();
            count.live += 1;
            if session.state == "working" {
                count.working += 1;
            }
        }
        let reading = |row: MachineRow, reach: &str| MachineReading {
            agents: agents.get(&row.id).cloned().unwrap_or_default(),
            clones: self.last_scan(&row.id),
            groups: row.groups,
            name: row.name,
            reach: reach.into(),
            id: row.id,
            ..MachineReading::default()
        };
        let outposts = outposts.into_iter().map(|row| reading(row, UNREACHABLE));
        Ok(std::iter::once(reading(own, HERE))
            .chain(outposts)
            .collect())
    }

    /// Reads the vitals of the machines. None answers yet, so no machine can be picked.
    pub async fn answer_vitals(
        self: &Arc<Self>,
        _: &CancelCtx,
        readings: &mut [MachineReading],
        _at_once: bool,
    ) {
        for reading in readings {
            let why = unanswered_reason(&reading.reach);
            reading.health = UNREACHABLE.into();
            reading.reason = Some(why.unwrap_or("machine_vitals is not converted").into());
        }
    }

    /// Go's machineByID, for the name of an outpost.
    pub async fn outpost_named(&self, id: &str) -> std::result::Result<String, String> {
        let known = self.known_outpost(id).await;
        known
            .map(|machine| machine.name)
            .map_err(|err| err.to_string())
    }

    /// Go's outpostName: its name, or its id when the home does not know it.
    pub async fn outpost_name(&self, host: &str) -> String {
        let named = self.outpost_named(host).await;
        named.unwrap_or_else(|_| host.into())
    }

    /// Whether the bridge to an outpost is open.
    pub async fn outpost_is_connected(&self, _host: &str) -> bool {
        false
    }

    /// A folder of an outpost, as the outpost writes it.
    pub async fn remote_folder(&self, machine: &str, _path: &str) -> Result<String, HandlerError> {
        Err(format!("the outpost {machine} cannot be reached").into())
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

/// Go's bridgeAnswered: whether an outpost was reached, and refused. No bridge is ever open yet, so none was.
pub fn bridge_answered(_: &dyn std::error::Error) -> bool {
    false
}

impl Daemon {
    /// The state of this outpost's connection to its home, the home's name, and the last error. None connects yet.
    pub fn outpost_settings(&self) -> (String, String, String) {
        let status = self.enrollment_status();
        let home = match status.is_outpost() {
            true => status.copied_from(),
            false => "",
        };
        ("off".into(), home.into(), String::new())
    }
}
