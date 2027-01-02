//! The processes of a machine, under what they run for.

use std::collections::HashMap;
use std::sync::Arc;

use attn_foundation::command::{Caller, HandlerError, MachinePsArgs, Then, refuse};
use attn_foundation::sessionref;
use attn_machine::machine_processes::{Owner, arrange, attn_owner, filter_of, redact};
use attn_machine::machinevitals::signal;
use attn_protocol::go_values::REFUSAL_INVALID_INPUT;
use attn_protocol::{
    MachineProcessOwner, MachineProcessOwnerKind, MachineProcessSort, MachineProcesses,
    MachineProcessesMessage, MachineProcessesResultMessage, MachineSignal, MachineSignalMessage,
    MachineSignalResultMessage, Session,
};
use attn_rt::golang::quote;
use attn_rt::receive::{Beside, From, PartError, Recovery, Rules, everyone};
use attn_rt::{CancelCtx, golang};
use serde::{Deserialize, Serialize};

use crate::prelude::*;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;
use attnd_state::machines::agent_limits::Limited;

pub const DEFAULT_LIMIT: i64 = 20;

/// The answer of a part that has nothing to say.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Nothing {}

pub fn register(f: &mut Features) {
    f.commands.app(
        Daemon::machine_processes,
        Beside,
        everyone("the handler hides what belongs to other profiles"),
        Recovery::Served,
        Rules {
            unlogged: true,
            ..Rules::default()
        },
    );
    f.commands.app(
        Daemon::machine_signal,
        Beside,
        everyone("OS process signal is machine-wide"),
        Recovery::Served,
        Rules::default(),
    );
    f.commands.machine(true, Daemon::processes_here);
    f.commands.machine(false, Daemon::signal_here);
    f.catalog_legacy("machine ps", Daemon::run_machine_ps);
}

#[methods]
impl Daemon {
    async fn processes_here(
        self: Arc<Self>,
        ctx: CancelCtx,
        m: MachineProcessesMessage,
    ) -> Result<MachineProcesses, PartError> {
        self.processes_here_for_profile(&ctx, &m, "").await
    }

    async fn processes_here_for_profile(
        &self,
        ctx: &CancelCtx,
        m: &MachineProcessesMessage,
        profile: &str,
    ) -> Result<MachineProcesses, PartError> {
        let table = self.machines.processes.read(ctx).await?;
        let arranged = arrange(&table, &self.process_roots(ctx, profile).await, m);
        Ok(MachineProcesses {
            memory_limits: self.limits_that_hold().await.ok().flatten(),
            ..arranged
        })
    }

    async fn signal_here(
        self: Arc<Self>,
        _: CancelCtx,
        m: MachineSignalMessage,
    ) -> Result<Nothing, PartError> {
        let (pid, at) = (m.pid, &m.started_at);
        let Some(started) = golang::parse_rfc3339(at) else {
            let message = format!("started_at {} is not an RFC3339 time", quote(at));
            return Err(refuse(REFUSAL_INVALID_INPUT, message).into());
        };
        let number = match m.signal {
            MachineSignal::Kill => libc::SIGKILL,
            _ => libc::SIGTERM,
        };
        self.logf(&format!(
            "machine_signal: {} to pid {pid} started at {at}",
            m.signal
        ));
        let pid = i32::try_from(pid).map_err(|_| format!("no process {pid}"))?;
        signal(pid, started, number).await?;
        Ok(Nothing {})
    }

    pub async fn process_roots(&self, ctx: &CancelCtx, profile: &str) -> HashMap<i32, Owner> {
        let attn = attn_owner();
        let mut roots = HashMap::from([(std::process::id() as i32, attn.clone())]);
        for (key, pid) in self.module_program_processes() {
            let owner = match profile.is_empty() || key.profile == profile {
                true => Arc::new(MachineProcessOwner {
                    kind: MachineProcessOwnerKind::Program,
                    id: Some(format!("{}/{}", key.module, key.program)),
                    name: format!("{} of {}", key.program, key.module),
                    ..MachineProcessOwner::default()
                }),
                false => attn.clone(),
            };
            roots.insert(pid, owner);
        }
        let hosts = self.backend.worker_pids().into_values();
        roots.extend(hosts.map(|pid| (pid, attn.clone())));
        let chat_hosts = self.chat_host_pids().into_iter();
        roots.extend(chat_hosts.map(|pid| (pid, attn.clone())));
        let mut sessions = HashMap::new();
        let limited = self.machines.agent_limits.limited.lock().clone();
        for (terminal, pid) in self.backend.shell_pids() {
            let limited = limited.get(&pid);
            let owner = self.terminal_owner(ctx, &terminal, limited, &mut sessions, profile, &attn);
            roots.insert(pid, owner.await);
        }
        for (session, pid) in self.chat_agent_pids() {
            let limited = limited.get(&pid);
            let owner = self.session_owner(&session, limited, &mut sessions, profile, &attn);
            roots.insert(pid, owner.await);
        }
        roots
    }

    /// With a profile, what belongs to another one shows as attn's.
    async fn terminal_owner(
        &self,
        ctx: &CancelCtx,
        terminal: &str,
        limited: Option<&Limited>,
        sessions: &mut HashMap<String, Owner>,
        profile: &str,
        attn: &Owner,
    ) -> Owner {
        let Some(id) = self.terminals.owner(terminal) else {
            if !profile.is_empty() {
                return attn.clone();
            }
            let info = self.backend.session_info(ctx, terminal).await;
            let title = info.map(|info| info.title).unwrap_or_default();
            return Arc::new(MachineProcessOwner {
                kind: MachineProcessOwnerKind::Terminal,
                id: Some(terminal.into()),
                name: match title.is_empty() {
                    true => terminal.into(),
                    false => title,
                },
                memory_limit: limited.map(|limited| limited.limit as i64),
                memory_limit_own: limited.map(|limited| limited.is_own).filter(|own| *own),
            });
        };
        self.session_owner(&id, limited, sessions, profile, attn)
            .await
    }

    async fn session_owner(
        &self,
        id: &str,
        limited: Option<&Limited>,
        sessions: &mut HashMap<String, Owner>,
        profile: &str,
        attn: &Owner,
    ) -> Owner {
        if let Some(owner) = sessions.get(id) {
            return owner.clone();
        }
        let session = match profile {
            "" => {
                self.store
                    .across_profiles(
                        "unscoped machine process list resolves session owners across profiles",
                    )
                    .session(id)
                    .await
            }
            profile => self.store.for_profile(profile).session(id).await,
        };
        let owner = match session {
            None if !profile.is_empty() => attn.clone(),
            session => Arc::new(MachineProcessOwner {
                kind: MachineProcessOwnerKind::Session,
                name: session.map_or_else(
                    || sessionref::short(id).into(),
                    |found| display_name(&found),
                ),
                id: Some(id.into()),
                memory_limit: limited.map(|limited| limited.limit as i64),
                memory_limit_own: limited.map(|limited| limited.is_own).filter(|own| *own),
            }),
        };
        sessions.insert(id.into(), owner.clone());
        owner
    }

    async fn machine_processes(self: Arc<Self>, from: From<Self>, m: MachineProcessesMessage) {
        let mut answer = MachineProcessesResultMessage {
            request_id: m.request_id.clone().unwrap_or_default(),
            ..MachineProcessesResultMessage::new()
        };
        let profile = from.client.selected_profile();
        match self.read_processes(self.life.ctx(), m, &profile).await {
            Ok(processes) => (answer.success, answer.processes) = (true, Some(processes)),
            Err(err) => answer.error = Some(err.to_string()),
        }
        self.send_to_client(&from.client, &answer);
    }

    async fn machine_signal(self: Arc<Self>, from: From<Self>, m: MachineSignalMessage) {
        let mut answer = MachineSignalResultMessage {
            request_id: m.request_id.clone().unwrap_or_default(),
            ..MachineSignalResultMessage::new()
        };
        match self.call_machine::<_, Nothing>(self.life.ctx(), m).await {
            Ok(_) => answer.success = true,
            Err(err) => answer.error = Some(err.to_string()),
        }
        self.send_to_client(&from.client, &answer);
    }

    async fn read_processes(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        m: MachineProcessesMessage,
        profile: &str,
    ) -> Result<MachineProcesses, PartError> {
        if m.limit < 1 {
            let message = format!("limit is {}; list at least 1 process", m.limit);
            return Err(refuse(REFUSAL_INVALID_INPUT, message).into());
        }
        if let Some(each) = m.each.filter(|each| *each < 1) {
            let message = format!("each is {each}; list at least 1 process of each group");
            return Err(refuse(REFUSAL_INVALID_INPUT, message).into());
        }
        if self.machine_for(&m.host).is_here() {
            return self.processes_here_for_profile(ctx, &m, profile).await;
        }
        let mut asked = m.clone();
        if !profile.is_empty() && !filter_of(&m).is_empty() {
            asked = MachineProcessesMessage {
                filter: None,
                limit: i32::MAX.into(),
                each: None,
                expand: None,
                ..asked
            };
        }
        let processes: MachineProcesses = self.call_machine(ctx, asked).await?;
        if profile.is_empty() {
            return Ok(processes);
        }
        let mut foreign = Vec::with_capacity(processes.groups.len());
        for group in &processes.groups {
            foreign.push(self.is_foreign(group.owner.as_ref(), profile).await);
        }
        Ok(redact(processes, &foreign, &m))
    }

    pub async fn is_foreign(&self, owner: Option<&MachineProcessOwner>, profile: &str) -> bool {
        let Some(owner) = owner else { return false };
        let id = owner.id.as_deref().unwrap_or_default();
        let session = match owner.kind {
            MachineProcessOwnerKind::Attn => return false,
            MachineProcessOwnerKind::Session => id.to_string(),
            MachineProcessOwnerKind::Terminal => self.terminals.owner(id).unwrap_or_default(),
            _ => return true,
        };
        session.is_empty() || self.session_profile_owner(&session).await != profile
    }

    async fn run_machine_ps(
        self: Arc<Self>,
        ctx: CancelCtx,
        caller: Caller,
        args: MachinePsArgs,
    ) -> Result<Then, HandlerError> {
        let asked = MachineProcessesMessage {
            host: self.read_machine(&args.machine).await?.id().into(),
            sort: match args.sort.is_empty() {
                true => MachineProcessSort::Cpu,
                false => MachineProcessSort::from_wire(&args.sort),
            },
            limit: args.limit.unwrap_or(DEFAULT_LIMIT),
            filter: Some(args.filter).filter(|filter| !filter.is_empty()),
            ..MachineProcessesMessage::new()
        };
        let processes = self.read_processes(&ctx, asked, &caller.profile).await?;
        Then::answer(&processes)
    }
}

fn display_name(session: &Session) -> String {
    let title = session.title.as_deref().unwrap_or_default();
    match (session.label.trim(), title) {
        ("", "") => sessionref::short(session.id.as_str()).into(),
        ("", title) => title.into(),
        (label, _) => label.into(),
    }
}
