//! The work that keeps a bridge to each outpost of this home.

use std::sync::Arc;
use std::time::Duration;

use attn_foundation::config;
use attn_links::bridge;
use attn_links::bridge::{
    Conn, DialConfig, Error, Pin, RECONNECT_INTERVAL, REFUSED_RETRY_INTERVAL, RETRY_TIMER, Raw,
    Refusal, Route, State,
};
use attn_links::outpostssh::{Client, control_path};
use attn_protocol::TerminalThemeMessage;
use attn_rt::bus::Event;
use attn_rt::{CancelCtx, CtxError, golang, pausepoint};
use attn_store::{Machine, OutpostRekey};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use crate::outpost_update::own_build;
use crate::outposts::{Failed, RetryDelay, conflict, of_ssh, still_starting};
use crate::prelude::*;
use crate::reverse_bridge::joining_peer;
use attnd_base::asks::projections::ASKS_UPDATED;
use attnd_base::daemon::facts::{OUTPOST_CHANGED, PROFILE_ARRANGEMENT_CHANGED};
use attnd_base::pausepoints::OUTPOST_BRIDGE_DIALED;
use attnd_base::sessions::projections::SESSIONS_UPDATED;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::End;
use attnd_state::machines::bridge_session::BridgeSession;
use attnd_state::machines::outposts::{Arrival, Dial, Push};

const BRIDGE_CALL: &str = "call";

/// How one try to reach an outpost ended.
pub enum Tried {
    /// The dial itself has ended.
    Stopped,
    /// The next try waits for this long, or longer.
    Failed(Duration),
    /// The machine answered that its daemon still starts. A first pairing goes on.
    Starting(Option<Arc<Push>>),
    /// There was a bridge, and it has ended.
    Bridged,
    /// The outpost has the id of its own machine now, so its ssh connection has to be made anew. A first pairing goes on.
    Rekeyed(Option<Arc<Push>>),
}

fn outpost_changed(id: &str) -> Event {
    Event::new(OUTPOST_CHANGED, id)
}

fn outpost_ssh(id: &str, destination: &str) -> Client {
    let instance = config::instance_label();
    Client::new(destination, &control_path(&instance, id), &instance)
}

#[methods]
impl Daemon {
    fn wall_stamp(&self) -> String {
        golang::rfc3339_nano(self.clock.wall())
    }

    pub fn outpost_ssh(&self, row: &Machine) -> Client {
        outpost_ssh(&row.id, &row.destination)
    }

    /// Dials every outpost when this machine is a home, and none when it is not.
    pub async fn configure_outposts(self: &Arc<Self>) {
        let outposts = &self.machines.outposts;
        let _action = outposts.actions.lock().await;
        for push in outposts.cancel_pushes() {
            push.ended().await;
        }
        let before = outposts.dials();
        before.iter().for_each(|(_, dial)| dial.cancel());
        for (_, dial) in &before {
            dial.ended().await;
        }
        let rows = match self.store.list_outposts().await {
            Ok(rows) => rows,
            Err(err) => return self.logf(&format!("list outposts: {err}")),
        };
        self.configure_notebook_sync().await;
        let home = self.enrollment_status().is_home();
        if !home {
            for row in &rows {
                self.close_outpost_command(&row.id).await;
            }
        }
        for row in &rows {
            if home {
                self.start_outpost_dial(row).await;
            } else if row.reverse() {
                self.forget_reverse_arrivals(&row.id).await;
            } else if let Err(err) = self.outpost_ssh(row).exit_master(self.life.ctx()).await {
                self.logf(&format!("stop outpost master {}: {err}", row.name));
            }
        }
        let facts = rows.iter().map(|row| outpost_changed(&row.id));
        #[expect(
            clippy::disallowed_methods,
            reason = "it tells of dials that started, not of a store write"
        )]
        self.publish_facts(facts.collect()).await;
    }

    pub async fn start_outpost_dial(self: &Arc<Self>, row: &Machine) -> Arc<Dial> {
        let outposts = &self.machines.outposts;
        let (dial, exits, unread) = {
            let _commands = outposts.commands.lock().await;
            let (commands, unread) = match self.store.unfinished_outpost_terminals(&row.id).await {
                Ok(commands) => (commands, None),
                Err(err) => (Vec::new(), Some(err)),
            };
            let parent = self.life.ctx();
            let (dial, exits) = outposts.begin(parent, row, &commands, self.wall_stamp());
            (dial, exits, unread)
        };
        let running = dial.running();
        if let Some(err) = unread {
            let err = Error::new(format!("read connection terminals: {err}"));
            self.update_outpost(&row.id, &dial, State::Refused, "", Some(&err))
                .await;
            return dial;
        }
        let (d, row, run) = (self.clone(), row.clone(), dial.clone());
        self.life
            .go(&format!("outpostDial:{}", row.id), async move {
                let _running = running;
                match row.reverse() {
                    true => d.await_reverse_outpost(row, &run).await,
                    false => d.dial_outpost(row, &run, exits).await,
                }
            });
        dial
    }

    pub async fn stop_outpost_dial(&self, id: &str) {
        if let Some(dial) = self.machines.outposts.dial(id) {
            dial.cancel();
            dial.ended().await;
        }
    }

    pub async fn note_outpost_platform(&self, id: &str, platform: &str) {
        if platform.is_empty() || !self.machines.outposts.set_platform(id, platform) {
            return;
        }
        if let Err(err) = self.store.set_outpost_platform(id, platform).await {
            self.logf(&format!("outpost {id} platform: {err}"));
        }
    }

    async fn update_outpost(
        self: &Arc<Self>,
        id: &str,
        dial: &Arc<Dial>,
        state: State,
        build: &str,
        err: Option<&Error>,
    ) {
        let outposts = &self.machines.outposts;
        let Some(now) = outposts.update(id, dial, state, build, err, || self.wall_stamp()) else {
            return;
        };
        if now.connected {
            let (d, id) = (self.clone(), id.to_string());
            self.life.go("homeReturned", async move {
                d.home_returned(&id).await;
                d.settle_machines_left_behind().await;
            });
        }
        if now.changed {
            #[expect(
                clippy::disallowed_methods,
                reason = "the state of a dial is kept in memory"
            )]
            self.publish_fact(OUTPOST_CHANGED, id).await;
        }
        if now.connected {
            self.kick_outpost_inboxes(id).await;
        }
        self.follow_rolled_back_move(id, err).await;
    }

    /// False when another dial has taken the place of this one.
    async fn set_outpost_session(
        &self,
        id: &str,
        dial: &Arc<Dial>,
        session: Option<Arc<BridgeSession>>,
    ) -> bool {
        let outposts = &self.machines.outposts;
        let _no_view_is_applied = self.monitors.index.outpost_apply.write().await;
        outposts.set_session(id, dial, session)
    }

    async fn wait_outpost_retry(&self, ctx: &CancelCtx, delay: Duration) -> bool {
        let mut timer = self.clock.new_timer(RETRY_TIMER, delay);
        ctx.wait(timer.fired()).await.is_ok()
    }

    async fn dial_outpost(
        self: &Arc<Self>,
        mut row: Machine,
        dial: &Arc<Dial>,
        exits: Option<mpsc::Receiver<i32>>,
    ) {
        let ctx = &dial.ctx;
        if let Some(mut exits) = exits {
            let Ok(Some(code)) = ctx.wait(exits.recv()).await else {
                return;
            };
            if code == 0 {
                self.update_outpost(&row.id, dial, State::Connecting, "", None)
                    .await;
            } else if !self.wait_outpost_retry(ctx, REFUSED_RETRY_INTERVAL).await {
                return;
            }
        }
        let mut carried: Option<Arc<Push>> = None;
        let mut rekeyed = false;
        let mut retry = RetryDelay::default();
        while ctx.err().is_none() {
            let push = carried.take().or_else(|| {
                let first = row.host_key.is_empty();
                first.then(|| self.machines.outposts.begin_add(dial, &row.id))?
            });
            let pipe = match std::mem::take(&mut rekeyed) {
                true => self.open_rekeyed_pipe(ctx, &row).await,
                false => self.open_outpost_pipe(ctx, &row, push.as_ref()).await,
            };
            let pin = (!row.host_key.is_empty()).then(|| Pin {
                host_key: row.host_key.clone(),
                daemon_id: row.daemon_id.clone(),
            });
            let arrival = self.speak_to_outpost(ctx, &row, pipe, pin.clone()).await;
            match self
                .outpost_dialed(&mut row, dial, push, pin.as_ref(), arrival)
                .await
            {
                Tried::Stopped => return,
                Tried::Bridged => retry = RetryDelay::default(),
                Tried::Rekeyed(push) => {
                    (carried, rekeyed, retry) = (push, true, RetryDelay::default());
                }
                Tried::Starting(push) => {
                    (carried, retry) = (push, RetryDelay::default());
                    if !self.wait_outpost_retry(ctx, RECONNECT_INTERVAL).await {
                        break;
                    }
                }
                Tried::Failed(floor) => {
                    let delay = retry.next(floor);
                    let shown = golang::duration_string(delay);
                    self.logf(&format!("outpost {} retrying in {shown}", row.id));
                    if !self.wait_outpost_retry(ctx, delay).await {
                        return;
                    }
                }
            }
        }
        if let Some(push) = carried {
            self.finish_outpost_push(&push, Some(&CtxError::Canceled.into()))
                .await;
        }
    }

    async fn open_rekeyed_pipe(&self, ctx: &CancelCtx, row: &Machine) -> Result<Raw, Error> {
        let remote = self.outpost_ssh(row);
        remote.ensure_master(ctx).await.map_err(of_ssh)?;
        remote.bridge(ctx, &self.life).await.map_err(of_ssh)
    }

    async fn open_outpost_pipe(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        row: &Machine,
        push: Option<&Arc<Push>>,
    ) -> Result<Raw, Error> {
        let remote = self.prepare_outpost(ctx, row, push, false).await?;
        remote.bridge(ctx, &self.life).await.map_err(of_ssh)
    }

    async fn speak_to_outpost(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        row: &Machine,
        pipe: Result<Raw, Error>,
        pin: Option<Pin>,
    ) -> Arrival {
        let recorded = CancellationToken::new();
        let conn = match pipe {
            Ok(pipe) => pipe,
            Err(err) => {
                return Arrival {
                    dialed: Err(err),
                    seen: None,
                    recorded,
                };
            }
        };
        let mut own = self.bridge_identity();
        own.moving = self.bridge_move_state().await;
        let (d, id) = (self.clone(), row.id.clone());
        let config = DialConfig {
            life: self.life.clone(),
            clock: self.clock.clone(),
            conn,
            pin,
            own,
            check_host_key: Some(Box::new(move |key| {
                Box::pin(async move { d.outpost_conflict(&id, &key, "", "").await })
            })),
            handlers: self.bridge_handlers(End::Home),
            handlers_after: Some(recorded.clone()),
            recognize: None,
            claimed: String::new(),
        };
        Arrival::of(bridge::dial(ctx, config).await, recorded)
    }

    /// Takes in one try to reach an outpost, and stays until the bridge that came of it has ended.
    pub(in crate::machines) async fn arrived_outpost(
        self: &Arc<Self>,
        row: &mut Machine,
        dial: &Arc<Dial>,
        arrival: Arrival,
    ) -> bool {
        let pin = Pin {
            host_key: row.host_key.clone(),
            daemon_id: row.daemon_id.clone(),
        };
        let tried = self.outpost_dialed(row, dial, None, Some(&pin), arrival);
        !matches!(tried.await, Tried::Stopped)
    }

    async fn outpost_dialed(
        self: &Arc<Self>,
        row: &mut Machine,
        dial: &Arc<Dial>,
        push: Option<Arc<Push>>,
        pin: Option<&Pin>,
        arrival: Arrival,
    ) -> Tried {
        let ctx = &dial.ctx;
        let Arrival {
            mut dialed,
            seen,
            recorded,
        } = arrival;
        if let Some(ended) = ctx.err() {
            if let Some(push) = &push {
                self.finish_outpost_push(push, Some(&ended.into())).await;
            }
            if let Ok(conn) = dialed {
                conn.close().await;
            }
            return Tried::Stopped;
        }
        let refused_build = |err: &Error| err.refusal().is_some_and(|why| why.reason == "build");
        let pins = dialed.as_ref().map_or_else(refused_build, |_| true);
        let news = seen.filter(|seen| {
            let named = !seen.host_key.is_empty() && !seen.daemon_id.is_empty();
            pins && named && pin.is_none_or(|pin| pin.host_key != seen.host_key)
        });
        let mut rekeyed_from = None;
        if let Some(seen) = news {
            let peer = joining_peer(dialed.as_ref().map(Conn::peer));
            let machine = peer.map(|peer| peer.machine_id).unwrap_or_default();
            let old = row.id.clone();
            let target = match pin.is_none() && !machine.is_empty() {
                true => machine,
                false => old.clone(),
            };
            match self.pin_outpost(row, &target, &seen).await {
                Err(err) => {
                    if let Ok(conn) = std::mem::replace(&mut dialed, Err(err)) {
                        conn.close().await;
                    }
                }
                Ok(rekey) => {
                    (row.host_key, row.daemon_id) = (seen.host_key, seen.daemon_id);
                    if target != old {
                        self.rekey_outpost_runtime(&old, &target, dial).await;
                        row.id = target;
                    }
                    self.configure_notebook_sync().await;
                    self.announce_committed().await;
                    if row.id != old {
                        self.announce_outpost_rekey(rekey).await;
                        rekeyed_from = Some(old);
                    }
                }
            }
        }
        if let Some(from) = rekeyed_from.filter(|_| !row.reverse()) {
            if let Ok(conn) = &dialed {
                conn.close().await;
            }
            let _ = outpost_ssh(&from, &row.destination).exit_master(ctx).await;
            if dialed.is_ok() {
                return Tried::Rekeyed(push);
            }
        }
        let conn = match dialed {
            Ok(conn) => conn,
            Err(err) if still_starting(&err) => {
                self.logf(&format!("outpost {} is still starting: {err}", row.id));
                self.machines.outposts.note_still_starting(&row.id, dial);
                self.update_outpost(&row.id, dial, State::Connecting, "", None)
                    .await;
                return Tried::Starting(push);
            }
            Err(err) => {
                let failed = Failed::of(&err);
                let tells = async {
                    if let Some(push) = &push {
                        self.finish_outpost_push(push, Some(&err)).await;
                    }
                    self.update_outpost(&row.id, dial, failed.state, &failed.build, Some(&err))
                        .await;
                };
                self.snapshots.coalesce(tells).await;
                let runs = match failed.build.is_empty() {
                    true => String::new(),
                    false => format!(
                        " (it runs {}; this home runs {})",
                        failed.build,
                        own_build()
                    ),
                };
                self.logf(&format!(
                    "outpost {} {}: {err}{runs}",
                    row.id,
                    failed.state.as_str()
                ));
                return Tried::Failed(failed.floor);
            }
        };
        self.learn_outpost_identity(row, &conn).await;
        self.bridge_outpost(&row.id, dial, conn, push, recorded)
            .await;
        Tried::Bridged
    }

    /// Saves the key that the outpost has proved, under the id of its own machine.
    async fn pin_outpost(
        &self,
        row: &Machine,
        target: &str,
        seen: &Pin,
    ) -> Result<OutpostRekey, Error> {
        if target == self.store.machine_id() {
            let detail = format!(
                "{} is this machine's own daemon; add an outpost on another machine",
                row.destination
            );
            return Err(Refusal::new("self", detail).into());
        }
        let (key, daemon) = (&seen.host_key, &seen.daemon_id);
        if let Some(taken) = self.outpost_conflict(&row.id, key, daemon, target).await {
            return Err(taken.into());
        }
        let mut facts = vec![outpost_changed(target)];
        if target != row.id {
            facts.push(outpost_changed(&row.id));
        }
        let pinned = self.store.pin_outpost(&row.id, target, key, daemon, facts);
        let err = match pinned.await {
            Ok(rekey) => return Ok(rekey),
            Err(err) => err,
        };
        match self.outpost_conflict(&row.id, key, daemon, target).await {
            Some(taken) => Err(taken.into()),
            None => Err(Error::new(format!(
                "pin outpost {} ({}): {err}",
                row.name, row.destination
            ))),
        }
    }

    async fn learn_outpost_identity(&self, row: &mut Machine, conn: &Conn) {
        let peer = conn.peer();
        let facts = vec![outpost_changed(&row.id)];
        let (home, projects) = (&peer.home, &peer.projects_directory);
        let learned = self
            .store
            .set_outpost_identity(&row.id, home, projects, facts);
        let changed = match learned.await {
            Ok(changed) => changed,
            Err(err) => return self.logf(&format!("outpost {} identity: {err}", row.id)),
        };
        if !home.is_empty() {
            row.home = home.clone();
        }
        row.projects_directory = projects.clone();
        if changed {
            self.announce_committed().await;
        }
    }

    async fn rekey_outpost_runtime(self: &Arc<Self>, old: &str, new: &str, dial: &Arc<Dial>) {
        self.machines.outposts.rekey(old, new, dial);
        self.rekey_live_docs_host(old, new).await;
        self.rekey_module_data_host(old, new).await;
        self.open_documents.blocks.rekey_host(old, new);
    }

    async fn announce_outpost_rekey(self: &Arc<Self>, rekey: OutpostRekey) {
        if rekey.sessions {
            self.project_snapshot(SESSIONS_UPDATED).await;
        }
        if rekey.asks {
            self.project_snapshot(ASKS_UPDATED).await;
        }
        if rekey.settings {
            self.project_settings_updated("").await;
        }
        if rekey.garden_beds {
            self.project_garden_beds().await;
        }
        if rekey.garden_dispatches {
            self.project_garden_seeds().await;
        }
        let arranged = rekey.desktop_profiles.iter();
        let arranged = arranged.map(|profile| Event::new(PROFILE_ARRANGEMENT_CHANGED, profile));
        #[expect(
            clippy::disallowed_methods,
            reason = "the app is told once the garden shows the new outpost id"
        )]
        self.publish_facts(arranged.collect()).await;
    }

    async fn bridge_outpost(
        self: &Arc<Self>,
        id: &str,
        dial: &Arc<Dial>,
        conn: Conn,
        mut push: Option<Arc<Push>>,
        recorded: CancellationToken,
    ) {
        let session = BridgeSession::new(&self.life, &dial.ctx, conn.clone(), id);
        pausepoint::at(OUTPOST_BRIDGE_DIALED).await;
        let used = self
            .set_outpost_session(id, dial, Some(session.clone()))
            .await;
        if used {
            recorded.cancel();
            if self.start_outpost_work(id, dial, &session) {
                self.follow_outpost_bridge(id, dial, &conn, &mut push).await;
            }
            self.set_outpost_session(id, dial, None).await;
        }
        session.close().await;
        let gap = golang::duration_string(conn.max_heartbeat_gap());
        self.logf(&format!(
            "outpost {id} bridge closed: largest heartbeat gap {gap}"
        ));
        if let Some(push) = push {
            let err = conn.err().await;
            self.finish_outpost_push(&push, Some(&err)).await;
        }
    }

    /// Follows how the bridge goes until it is lost. A first pairing is done once the outpost is connected.
    async fn follow_outpost_bridge(
        self: &Arc<Self>,
        id: &str,
        dial: &Arc<Dial>,
        conn: &Conn,
        push: &mut Option<Arc<Push>>,
    ) {
        let Some(mut states) = conn.states() else {
            return;
        };
        let build = conn.peer().build.to_string();
        while let Some(state) = states.next().await {
            if dial.ctx.err().is_some() {
                return;
            }
            let err = match state {
                State::Lost => Some(conn.err().await),
                _ => None,
            };
            self.update_outpost(id, dial, state, &build, err.as_ref())
                .await;
            if state == State::Connected
                && let Some(push) = push.take()
            {
                self.finish_outpost_push(&push, None).await;
            }
        }
    }

    /// Starts what runs for as long as the bridge is there. False when the bridge has ended.
    fn start_outpost_work(
        self: &Arc<Self>,
        id: &str,
        dial: &Arc<Dial>,
        session: &Arc<BridgeSession>,
    ) -> bool {
        let (d, host) = (self.clone(), id.to_string());
        let conn = session.conn().clone();
        session.start(&format!("tileDocuments:{id}"), |ctx| async move {
            d.keep_tile_documents_watched(&ctx, &host, Some(conn)).await
        });
        let (d, streams, name) = (
            self.clone(),
            session.clone(),
            format!("notebookStream:{id}"),
        );
        session.start(&format!("notebookFolders:{id}"), |ctx| async move {
            let stream = || {
                let (d, conn) = (d.clone(), streams.conn().clone());
                streams.start(&name, |ctx| async move {
                    d.keep_notebook_stream(&ctx, &conn).await
                });
            };
            d.push_notebook_folders(&ctx, streams.conn(), stream).await;
        });
        let (d, dial, conn) = (self.clone(), dial.clone(), session.conn().clone());
        session.start(&format!("notebookVerdicts:{id}"), |ctx| async move {
            d.push_notebook_verdicts(&ctx, &dial, &conn).await
        });
        self.start_forgetting_files_on(id, session);
        let (d, host) = (self.clone(), id.to_string());
        session.start(&format!("keepMissingAskFiles:{id}"), |ctx| async move {
            d.keep_missing_ask_files(&ctx, &host).await
        });
        let (d, host, copies) = (self.clone(), id.to_string(), session.clone());
        session.start(&format!("outpostCopy:{id}"), |ctx| async move {
            d.sync_outpost(&ctx, &host, &copies).await;
            copies.cancel();
            copies.conn().close().await;
        })
    }

    /// Brings the outpost's copy up to date, takes in what runs there, and then sends each change.
    async fn sync_outpost(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        id: &str,
        session: &Arc<BridgeSession>,
    ) {
        let conn = session.conn();
        if !self.role.wait_active(ctx).await {
            return;
        }
        if let Err(err) = self.store.home().requeue_outpost_copy(id).await {
            return self.logf(&format!("outpost {id} requeue copy: {err}"));
        }
        loop {
            if !self.role.wait_active(ctx).await {
                return;
            }
            match self.send_outpost_copy_batch(ctx, None, id, conn).await {
                Ok(true) => {}
                Ok(false) => break,
                Err(err) => return self.logf(&format!("outpost {id} initial copy: {err}")),
            }
        }
        if !self.role.wait_active(ctx).await {
            return;
        }
        if let Err(err) = self.recover_outpost(ctx, id, conn).await {
            return self.logf(&format!("outpost {id} recovery: {err}"));
        }
        session.mark_recovered();
        self.kick_ask_terminal_settling();
        self.kick_move_check_terminal_settling();
        self.kick_outpost_inboxes(id).await;
        let (d, host) = (self.clone(), id.to_string());
        self.spawn_at_home(&format!("reviveOutpostAgents:{id}"), |home| async move {
            d.revive_recoverable_agents(&home, &host).await
        });
        let (d, host, ready) = (self.clone(), id.to_string(), session.clone());
        let hold = self.clock.hold();
        self.spawn_at_home(&format!("attentionOutpostReady:{id}"), |home| async move {
            let _hold = hold;
            d.check_outpost_attention(&home, &host, &ready).await
        });
        if let Err(err) = self.send_outpost_theme(ctx, id, conn).await {
            self.logf(&format!("outpost {id} theme: {err}"));
        }
        self.send_outpost_copy(ctx, id, conn).await;
    }

    async fn send_outpost_theme(
        &self,
        ctx: &CancelCtx,
        id: &str,
        conn: &Conn,
    ) -> Result<(), Error> {
        let theme = self.terminals.theme();
        let message = TerminalThemeMessage {
            host: id.into(),
            foreground: theme.foreground,
            background: theme.background,
            cursor: theme.cursor,
            ansi_palette: theme.ansi_palette.to_vec(),
            ..TerminalThemeMessage::new()
        };
        let route = Route::new();
        conn.call(ctx, BRIDGE_CALL, &message, &route)
            .await
            .map(drop)
    }

    /// Why the outpost cannot have this identity. An outpost list that cannot be read refuses every one.
    pub async fn outpost_conflict(
        &self,
        id: &str,
        host_key: &str,
        daemon_id: &str,
        machine_id: &str,
    ) -> Option<Refusal> {
        match self.store.list_outposts().await {
            Ok(rows) => conflict(&rows, id, host_key, daemon_id, machine_id),
            Err(err) => Some(Refusal::new(
                "identity",
                format!("cannot check outpost identity against saved pins: {err}"),
            )),
        }
    }
}
