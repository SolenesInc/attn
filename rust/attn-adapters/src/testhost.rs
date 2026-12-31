//! The daemon as a test's adapter sees it: it keeps terminals and sessions in memory, and records what it was asked.
#![expect(
    unused_variables,
    clippy::unimplemented,
    reason = "test host double stubs unexercised daemon methods"
)]

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use attn_foundation::command;
use attn_foundation::machinename::Machine;
use attn_foundation::setting::Setting;
use attn_harness::Error;
use attn_harness::harness::*;
use attn_protocol::{BackgroundTask, InboxRingRecord, PeerTurn, Response, Session};
use attn_rt::golang::quote;
use attn_rt::{CancelCtx, Clock, Lifetime as Life};
use attn_transcript::sessioncost::Observation;
use futures_util::future::BoxFuture;
use parking_lot::Mutex;
use serde_json::Value;
use tokio::net::UnixListener;
use tokio::sync::Semaphore;

pub struct TestHost {
    pub life: Life,
    pub clock: Clock,
    pub said: Mutex<Vec<String>>,
    pub terminals: TestTerminals,
    pub sessions: TestSessions,
    pub records: TestRecords,
    pub profiles: Mutex<Vec<String>>,
    pub env: Mutex<Vec<String>>,
    /// The program of every harness. Empty when none is found.
    pub executable: Mutex<String>,
    pub one_shot: Mutex<Option<Arc<dyn OneShot>>>,
    pub compactions: Mutex<Vec<(SessionID, Compaction)>>,
    pub data: tempfile::TempDir,
    /// What the adapter reported, in words.
    pub told: Mutex<Vec<String>>,
    pub on_compaction: Mutex<Option<OnCompaction>>,
    pub settings: Mutex<HashMap<String, String>>,
    pub mcp_servers: Mutex<Vec<McpServer>>,
    pub server_tools: Mutex<Option<AgentTools>>,
}

pub type OnCompaction = Box<dyn Fn(&str, &Compaction) + Send + Sync>;
pub type OnStart = Box<dyn Fn(&TerminalSpec) + Send + Sync>;

impl TestHost {
    pub fn new() -> Arc<TestHost> {
        Arc::new(TestHost {
            life: Life::new(),
            clock: Clock::default(),
            said: Mutex::default(),
            terminals: TestTerminals::default(),
            sessions: TestSessions::default(),
            records: TestRecords::default(),
            profiles: Mutex::default(),
            env: Mutex::default(),
            executable: Mutex::default(),
            one_shot: Mutex::default(),
            compactions: Mutex::default(),
            data: tempfile::tempdir().unwrap(),
            told: Mutex::default(),
            on_compaction: Mutex::default(),
            settings: Mutex::default(),
            mcp_servers: Mutex::default(),
            server_tools: Mutex::default(),
        })
    }

    /// What the adapter reported since the last call.
    pub fn told(&self) -> Vec<String> {
        std::mem::take(&mut self.told.lock())
    }

    fn tell(&self, report: String) {
        self.told.lock().push(report);
    }

    pub fn log(&self) -> Vec<String> {
        self.said.lock().clone()
    }
}

/// Terminals by id, with whether each runs.
#[derive(Default)]
pub struct TestTerminals {
    pub live: Mutex<HashMap<TerminalID, TerminalInfo>>,
    /// Whether it says nothing of a terminal but that it is live.
    pub silent: bool,
    pub not_owned: Mutex<HashSet<TerminalID>>,
    pub asked: Mutex<Vec<String>>,
    pub started: Mutex<Vec<TerminalSpec>>,
    pub on_start: Mutex<Option<OnStart>>,
    /// Has a permit for each terminal that was removed.
    pub removed: Notified,
}

pub struct Notified(pub Semaphore);

impl Default for Notified {
    fn default() -> Notified {
        Notified(Semaphore::new(0))
    }
}

impl TestTerminals {
    pub fn put(&self, terminal: &str, running: bool, pid: i32) {
        let info = TerminalInfo {
            running,
            pid,
            cols: 100,
            rows: 40,
            ..TerminalInfo::default()
        };
        self.live.lock().insert(TerminalID::new(terminal), info);
    }

    pub fn drop_terminal(&self, terminal: &str) {
        self.live.lock().remove(terminal);
    }

    pub fn asked(&self) -> Vec<String> {
        self.asked.lock().clone()
    }

    fn ids(&self) -> HashSet<TerminalID> {
        self.live.lock().keys().cloned().collect()
    }
}

#[derive(Default)]
pub struct TestSessions {
    pub all: Mutex<Vec<Session>>,
    pub showing: Mutex<HashMap<TerminalID, SessionID>>,
    pub reload_fails: Mutex<Option<String>>,
    pub reloaded: Mutex<Vec<String>>,
    pub unconfirmed: Mutex<Vec<String>>,
    /// The conversations of the sessions that a caller can name.
    pub stored: Mutex<HashMap<SessionID, StoredConversation>>,
    /// The session that holds a conversation, by profile and conversation.
    pub holders: Mutex<HashMap<(String, String), SessionID>>,
    pub conversations: Mutex<HashMap<SessionID, String>>,
    pub lifetime: Mutex<Option<(ID, Kind, Lifetime)>>,
    pub remote: Mutex<HashSet<SessionID>>,
    pub unprompted: Mutex<HashSet<SessionID>>,
}

#[derive(Default)]
pub struct TestRecords {
    pub views: Mutex<Vec<TerminalView>>,
}

impl Host for TestHost {
    fn life(&self) -> &Life {
        &self.life
    }

    fn clock(&self) -> &Clock {
        &self.clock
    }

    fn logf(&self, line: &str) {
        self.tell(format!("log {line}"));
        self.said.lock().push(line.into());
    }

    fn events(&self) -> &dyn Events {
        self
    }

    fn sessions(&self) -> &dyn HostSessions {
        &self.sessions
    }

    fn terminals(&self) -> &dyn HostTerminals {
        &self.terminals
    }

    fn records(&self) -> &dyn ServerRecords {
        &self.records
    }

    fn profiles(&self) -> &dyn HostProfiles {
        self
    }

    fn files(&self) -> &dyn FileConversations {
        unimplemented!()
    }

    fn notifications(&self) -> &dyn HostNotifications {
        unimplemented!()
    }

    fn approval_rules(&self) -> &dyn HostApprovalRules {
        unimplemented!()
    }

    fn data_dir(&self) -> &str {
        self.data.path().to_str().unwrap()
    }

    fn daemon_socket(&self) -> &str {
        unimplemented!()
    }

    fn spawn_routing_env(&self) -> Vec<String> {
        unimplemented!()
    }

    fn plugin_mcp_servers(&self) -> Vec<McpServer> {
        self.mcp_servers.lock().clone()
    }

    fn setting<'a>(&'a self, setting: &'a Setting) -> BoxFuture<'a, String> {
        Box::pin(async {
            let settings = self.settings.lock();
            settings.get(&*setting.key).cloned().unwrap_or_default()
        })
    }

    fn secret<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        setting: &'a Setting,
    ) -> BoxFuture<'a, Result<String, Error>> {
        unimplemented!()
    }

    fn login_env(&self) -> BoxFuture<'_, Vec<String>> {
        Box::pin(async { self.env.lock().clone() })
    }

    fn server_tools<'a>(&'a self, subject: &'a str) -> BoxFuture<'a, Option<AgentTools>> {
        Box::pin(async move {
            let mut tools = self.server_tools.lock().clone()?;
            tools.credential += subject;
            Some(tools)
        })
    }

    fn terminal_tools<'a>(&'a self, terminal: &'a str) -> BoxFuture<'a, Option<AgentTools>> {
        unimplemented!()
    }

    fn chat_tools<'a>(&'a self, session: &'a str) -> BoxFuture<'a, Option<AgentTools>> {
        unimplemented!()
    }

    fn executable_health<'a>(
        &'a self,
        id: &'a str,
        kind: Kind,
        executable: &'a Executable,
        offered: bool,
    ) -> BoxFuture<'a, Health> {
        unimplemented!()
    }

    fn executable<'a>(
        &'a self,
        id: &'a str,
        kind: Kind,
        executable: &'a Executable,
        configured: &'a str,
    ) -> BoxFuture<'a, Result<String, Error>> {
        Box::pin(async move {
            if !configured.is_empty() {
                return Ok(configured.into());
            }
            match self.executable.lock().clone() {
                none if none.is_empty() => Err(format!("no {id} was found").into()),
                found => Ok(found),
            }
        })
    }

    fn invalidate_models<'a>(
        &'a self,
        id: &'a str,
        kind: Option<Kind>,
        profile: &'a str,
    ) -> BoxFuture<'a, ()> {
        Box::pin(async move { self.tell(format!("models {id} {profile}")) })
    }

    fn machines(&self) -> BoxFuture<'_, Result<Vec<Machine>, Error>> {
        unimplemented!()
    }

    fn call_machine<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        message: Value,
    ) -> BoxFuture<'a, Result<Response, Error>> {
        unimplemented!()
    }

    fn run_in_shell_tile<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        tile: ShellTile<'a>,
        command: &'a str,
    ) -> BoxFuture<'a, ShellRun> {
        unimplemented!()
    }

    fn listen_agent_socket<'a>(
        &'a self,
        path: &'a str,
    ) -> BoxFuture<'a, Result<UnixListener, Error>> {
        unimplemented!()
    }

    fn run_binary<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        binary: &'a str,
        args: &'a [&'a str],
        _: &'a [String],
    ) -> BoxFuture<'a, BinaryRun> {
        unimplemented!()
    }

    fn headless<'a>(
        &'a self,
        task: attn_harness::headless::Task,
        id: &'a str,
        session: &'a str,
    ) -> BoxFuture<'a, Result<Arc<dyn OneShot>, Error>> {
        Box::pin(async move {
            let one_shot = self.one_shot.lock().clone();
            one_shot.ok_or_else(|| format!("no {id} answers {task}").into())
        })
    }

    fn register_cron(
        &self,
        kind: &str,
        interval: Duration,
        run_on_start: bool,
        job: CronJob,
    ) -> EnqueueNow {
        unimplemented!()
    }

    fn register_client_command(
        &self,
        command: &str,
        blocks_during_recovery: bool,
        handler: ClientCommand,
    ) {
        unimplemented!()
    }

    fn register_socket_command(&self, command: &str, handler: SocketCommand) {
        unimplemented!()
    }

    fn register_catalog_command(&self, name: &str, handler: command::Handler) {
        unimplemented!()
    }

    fn register_profile_snapshot(&self, snapshot: ProfileSnapshot) -> SnapshotChanged {
        unimplemented!()
    }
}

fn named(from: &Reporter) -> &str {
    match from {
        Reporter::Session(id) => id.as_str(),
        Reporter::Terminal(id) => id.as_str(),
    }
}

impl Events for TestHost {
    fn turn<'a>(
        &'a self,
        from: &'a Reporter,
        at: SystemTime,
        event: TurnEvent,
    ) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            let said = match &event.said {
                Some(said) => quote(said),
                None => "nothing".into(),
            };
            self.tell(format!(
                "turn {} {} inferred={} status={} {} said {said}",
                named(from),
                event.turn as u8,
                event.inferred,
                event.status,
                quote(&event.detail),
            ));
        })
    }

    fn compacting<'a>(
        &'a self,
        from: &'a Reporter,
        active: bool,
        trigger: &'a str,
    ) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            let (from, trigger) = (named(from), quote(trigger));
            self.tell(format!("compacting {from} {active} {trigger}"));
        })
    }

    fn prompt<'a>(
        &'a self,
        from: &'a Reporter,
        at: SystemTime,
        prompt: Prompt,
    ) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            let (from, text, live) = (named(from), quote(&prompt.text), prompt.live);
            self.tell(format!("prompt {from} {text} live={live}"));
        })
    }

    fn tool<'a>(&'a self, session: &'a str, used: ToolUse) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(async move {
            self.tell(format!("edited {session} {}", used.edited_files.join(",")));
            Ok(())
        })
    }

    fn usage<'a>(
        &'a self,
        session: &'a str,
        source: &'a str,
        root: bool,
        observations: Vec<Observation>,
    ) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            for spent in observations {
                let (id, model, used) = (spent.observation_id, spent.model, spent.usage);
                self.tell(format!(
                    "usage {session} {source} root={root} {id} {model} in={} out={} read={} write={} cost={}",
                    used.input_tokens,
                    used.output_tokens,
                    used.cache_read_input_tokens,
                    used.unclassified_cache_write_tokens,
                    used.reported_cost_usd,
                ));
            }
        })
    }

    fn said<'a>(&'a self, session: &'a str, text: &'a str) -> BoxFuture<'a, ()> {
        unimplemented!()
    }

    fn replied<'a>(&'a self, session: &'a str) -> BoxFuture<'a, ()> {
        Box::pin(async move { self.tell(format!("replied {session}")) })
    }

    fn named<'a>(&'a self, session: &'a str, title: &'a str) -> BoxFuture<'a, ()> {
        Box::pin(async move { self.tell(format!("named {session} {}", quote(title))) })
    }

    fn moved<'a>(&'a self, from: &'a Reporter, to: Move) -> BoxFuture<'a, Option<Receipt>> {
        Box::pin(async move {
            self.tell(format!(
                "moved {} {} confirmed={} forked={}",
                named(from),
                to.conversation,
                to.server_confirmed,
                to.forked
            ));
            None
        })
    }

    fn started(&self, _started: StartedConversation) -> BoxFuture<'_, Option<Receipt>> {
        unimplemented!()
    }

    fn compaction<'a>(&'a self, session: &'a str, compaction: Compaction) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            self.tell(format!(
                "compaction {session} {} {} {}",
                quote(&compaction.input),
                compaction.result as u8,
                quote(&compaction.reason)
            ));
            let kept = (SessionID::new(session), compaction.clone());
            self.compactions.lock().push(kept);
            if let Some(also) = &*self.on_compaction.lock() {
                also(session, &compaction);
            }
        })
    }

    fn model_called<'a>(
        &'a self,
        session: &'a str,
        at: SystemTime,
        call: ModelCall,
    ) -> BoxFuture<'a, ()> {
        unimplemented!()
    }

    fn returned<'a>(
        &'a self,
        session: &'a str,
        id: &'a str,
        text: &'a str,
        turn: TurnUse,
    ) -> BoxFuture<'a, ()> {
        unimplemented!()
    }

    fn settled<'a>(
        &'a self,
        delivery: &'a str,
        ring: InboxRingRecord,
        placed: bool,
        taken_as: Option<PeerTurn>,
        done: Box<dyn FnOnce() + Send>,
    ) -> BoxFuture<'a, ()> {
        unimplemented!()
    }

    fn unread<'a>(
        &'a self,
        session: &'a str,
        messages: Vec<attn_protocol::ChatUnreadMessage>,
        done: Box<dyn FnOnce() + Send>,
    ) -> BoxFuture<'a, ()> {
        unimplemented!()
    }

    fn reach<'a>(&'a self, session: &'a str, reach: Reach) -> BoxFuture<'a, ()> {
        unimplemented!()
    }

    fn reloaded<'a>(&'a self, session: &'a str) -> BoxFuture<'a, ()> {
        unimplemented!()
    }

    fn pick_turn<'a>(&'a self, _: &'a str) -> BoxFuture<'a, attn_harness::harness::PickTurn> {
        unimplemented!()
    }

    fn left<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        session: &'a str,
        to: Choice,
    ) -> BoxFuture<'a, Result<(), Error>> {
        unimplemented!()
    }
}

impl HostProfiles for TestHost {
    fn list(&self) -> BoxFuture<'_, Result<Vec<String>, Error>> {
        Box::pin(async { Ok(self.profiles.lock().clone()) })
    }

    fn resolve<'a>(
        &'a self,
        caller: &'a str,
        requested: &'a attn_protocol::ProfileRef,
    ) -> BoxFuture<'a, Result<NamedProfile, Error>> {
        unimplemented!()
    }
}

impl HostSessions for TestSessions {
    fn list(&self) -> BoxFuture<'_, Vec<Session>> {
        Box::pin(async { self.all.lock().clone() })
    }

    fn reload<'a>(&'a self, id: &'a str, cols: u16, rows: u16) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(async move {
            self.reloaded.lock().push(format!("{id} {cols}x{rows}"));
            match self.reload_fails.lock().clone() {
                Some(failure) => Err(failure.into()),
                None => Ok(()),
            }
        })
    }

    fn launch_unconfirmed<'a>(&'a self, id: &'a str, reason: &'a str) -> BoxFuture<'a, ()> {
        Box::pin(async move { self.unconfirmed.lock().push(format!("{id}: {reason}")) })
    }

    fn showing(&self, terminal: &str) -> Option<SessionID> {
        self.showing.lock().get(terminal).cloned()
    }

    fn get<'a>(&'a self, id: &'a str) -> BoxFuture<'a, Option<Session>> {
        Box::pin(async move {
            self.all
                .lock()
                .iter()
                .find(|kept| kept.id.as_str() == id)
                .cloned()
        })
    }

    fn holder<'a>(&'a self, profile: &'a str, conversation: &'a str) -> BoxFuture<'a, SessionID> {
        Box::pin(async move {
            let holders = self.holders.lock();
            let holder = holders.get(&(profile.into(), conversation.into()));
            holder.cloned().unwrap_or_default()
        })
    }

    fn stored_conversation<'a>(&'a self, id: &'a str) -> BoxFuture<'a, StoredConversation> {
        Box::pin(async move { self.stored.lock().get(id).cloned().unwrap_or_default() })
    }

    fn conversation_owner<'a>(
        &'a self,
        session: &'a str,
        conversation: &'a str,
    ) -> BoxFuture<'a, SessionID> {
        unimplemented!()
    }

    fn resolve<'a>(
        &'a self,
        reference: &'a str,
        profile: &'a str,
    ) -> BoxFuture<'a, Result<SessionID, Error>> {
        Box::pin(async move {
            match self.stored.lock().contains_key(reference) {
                true => Ok(SessionID::new(reference)),
                false => Err(format!("no session {reference}").into()),
            }
        })
    }

    fn lifetime<'a>(&'a self, id: &'a str) -> BoxFuture<'a, Option<(ID, Kind, Lifetime)>> {
        Box::pin(async { self.lifetime.lock().clone() })
    }

    fn conversation<'a>(&'a self, id: &'a str) -> BoxFuture<'a, String> {
        Box::pin(async move {
            let conversations = self.conversations.lock();
            conversations.get(id).cloned().unwrap_or_default()
        })
    }

    fn hidden<'a>(&'a self, id: &'a str) -> BoxFuture<'a, bool> {
        unimplemented!()
    }

    fn mirror_label<'a>(&'a self, id: &'a str) -> BoxFuture<'a, ()> {
        unimplemented!()
    }

    fn launch_info<'a>(&'a self, id: &'a str, agent: &'a str) -> BoxFuture<'a, SessionLaunchInfo> {
        Box::pin(async move {
            SessionLaunchInfo {
                unprompted: self.unprompted.lock().contains(id),
                ..SessionLaunchInfo::default()
            }
        })
    }

    fn is_bots_own_chat<'a>(&'a self, _: &'a str) -> BoxFuture<'a, bool> {
        Box::pin(async { false })
    }

    fn instructions<'a>(
        &'a self,
        id: &'a str,
        agent_tools: bool,
        launch_map: &'a str,
    ) -> BoxFuture<'a, (String, i64)> {
        unimplemented!()
    }

    fn instructions_version<'a>(&'a self, id: &'a str) -> BoxFuture<'a, i64> {
        unimplemented!()
    }

    fn bot_notes<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        id: &'a str,
        told: BotTold,
    ) -> BoxFuture<'a, (Vec<String>, BotTold)> {
        unimplemented!()
    }

    fn refuse_start<'a>(&'a self, id: &'a str) -> BoxFuture<'a, Result<(), Error>> {
        unimplemented!()
    }

    fn ensure_transcript_watcher<'a>(&'a self, id: &'a str, path: &'a str) -> BoxFuture<'a, ()> {
        unimplemented!()
    }

    fn stop_hook_reported<'a>(
        &'a self,
        terminal: &'a str,
        transcript_path: &'a str,
        running: Vec<BackgroundTask>,
        scheduled: i64,
    ) -> BoxFuture<'a, ()> {
        unimplemented!()
    }

    fn finish_usage<'a>(&'a self, id: &'a str) -> BoxFuture<'a, ()> {
        unimplemented!()
    }

    fn remote<'a>(&'a self, id: &'a str) -> BoxFuture<'a, bool> {
        Box::pin(async move { self.remote.lock().contains(id) })
    }

    fn primary_terminal<'a>(&'a self, id: &'a str) -> BoxFuture<'a, TerminalID> {
        unimplemented!()
    }

    fn channel_up<'a>(&'a self, id: &'a str) -> BoxFuture<'a, bool> {
        unimplemented!()
    }

    fn evidence(&self, id: &str) -> Option<SessionEvidence> {
        unimplemented!()
    }

    fn trace_server_status(&self, id: &str, turn: Turn, at: SystemTime) {
        unimplemented!()
    }

    fn begin_launch<'a>(
        &'a self,
        id: &'a str,
        owner: &'a str,
        run: &'a str,
        route: &'a str,
    ) -> BoxFuture<'a, ()> {
        unimplemented!()
    }

    fn restore_run<'a>(&'a self, id: &'a str, run: &'a str) -> BoxFuture<'a, ()> {
        unimplemented!()
    }

    fn last_turn<'a>(&'a self, _: &'a str, _: &'a str) -> BoxFuture<'a, u64> {
        unimplemented!()
    }
}

impl HostTerminals for TestTerminals {
    fn live<'a>(&'a self, ctx: &'a CancelCtx) -> BoxFuture<'a, HashSet<TerminalID>> {
        Box::pin(async { self.ids() })
    }

    fn local_live<'a>(&'a self, ctx: &'a CancelCtx) -> BoxFuture<'a, HashSet<TerminalID>> {
        Box::pin(async { self.ids() })
    }

    fn owned<'a>(&'a self, terminal: &'a str) -> BoxFuture<'a, bool> {
        Box::pin(async move { !self.not_owned.lock().contains(terminal) })
    }

    fn info<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        terminal: &'a str,
    ) -> BoxFuture<'a, Result<Option<TerminalInfo>, Error>> {
        Box::pin(async move {
            if self.silent {
                return Ok(None);
            }
            match self.live.lock().get(terminal) {
                Some(info) => Ok(Some(info.clone())),
                None => Err(std::io::Error::from(std::io::ErrorKind::NotFound).into()),
            }
        })
    }

    fn kill<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        terminal: &'a str,
        signal: i32,
    ) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(async move {
            self.asked.lock().push(format!("kill {terminal} {signal}"));
            self.drop_terminal(terminal);
            Ok(())
        })
    }

    fn remove<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        terminal: &'a str,
    ) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(async move {
            self.asked.lock().push(format!("remove {terminal}"));
            self.drop_terminal(terminal);
            self.removed.0.add_permits(1);
            Ok(())
        })
    }

    fn remove_exited<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        terminal: &'a str,
        exited: Exited,
    ) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(async move {
            self.asked.lock().push(format!("remove exited {terminal}"));
            Ok(())
        })
    }

    fn start<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        spec: TerminalSpec,
    ) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(async move {
            self.put(spec.id.as_str(), true, 0);
            if let Some(also) = &*self.on_start.lock() {
                also(&spec);
            }
            self.started.lock().push(spec);
            Ok(())
        })
    }

    fn require_startable<'a>(&'a self, ctx: &'a CancelCtx) -> BoxFuture<'a, Result<(), Error>> {
        unimplemented!()
    }

    fn adopt<'a>(&'a self, ctx: &'a CancelCtx, terminal: &'a str) -> BoxFuture<'a, ()> {
        Box::pin(async {})
    }
}

impl ServerRecords for TestRecords {
    fn terminal_views<'a>(
        &'a self,
        kind: &'a str,
    ) -> BoxFuture<'a, Result<Vec<TerminalView>, Error>> {
        Box::pin(async move {
            let views = self.views.lock();
            Ok(views
                .iter()
                .filter(|view| view.kind == kind)
                .cloned()
                .collect())
        })
    }

    fn save_terminal_view(&self, view: TerminalView) -> BoxFuture<'_, Result<(), Error>> {
        Box::pin(async move {
            let mut views = self.views.lock();
            views.retain(|kept| kept.terminal != view.terminal);
            views.push(view);
            Ok(())
        })
    }

    fn delete_terminal_view<'a>(&'a self, terminal: &'a str) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(async move {
            self.views
                .lock()
                .retain(|kept| kept.terminal.as_str() != terminal);
            Ok(())
        })
    }
}
