//! What goes between the home and an outpost while they sync: the engines' own stream, how the outpost's folders stand, and
//! what the home makes of both.

use std::sync::Arc;

use attn_links::bridge::{
    Conn, Error, Kind, NewChannel, RECONNECT_INTERVAL, REFUSED_RETRY_INTERVAL, RejectReason, Route,
};
use attn_protocol::{NotebookSyncReportMessage, NotebookSyncVerdictMessage, OutpostNotebook};
use attn_rt::receive::PartError;
use attn_rt::{CancelCtx, gojson, golang, pausepoint};

use crate::notebook_sync::uses_attnsync;
use crate::prelude::*;
use attnd_base::daemon::route::{BRIDGE_CALL, Nothing};
use attnd_base::documents::notebook_sync::folder_list::{tells_the_same, wire};
use attnd_base::pausepoints::{
    NOTEBOOK_REPORT_SENT, NOTEBOOK_STREAM_ERROR, NOTEBOOK_STREAM_ERROR_HANDLED,
    NOTEBOOK_STREAM_OPEN,
};
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::{End, Features};
use attnd_state::documents::notebook_sync::state::{FolderReport, NotebookState, Report};
use attnd_state::documents::notebook_sync::{Known, Stream};
use attnd_state::documents::sync_engine::SyncEngine;
use attnd_state::machines::bridge_session::BridgeSession;
use attnd_state::machines::outposts::Dial;

/// The engines do not understand each other, so each has a channel of its own.
const GO_CHANNEL: &str = "notebook";

const ATTNSYNC_CHANNEL: &str = "notebook-attnsync";

const RETRY_TIMER: &str = "notebook-stream-retry";

pub fn register(f: &mut Features) {
    f.commands
        .machine(false, Daemon::receive_notebook_sync_report);
    f.commands
        .machine(false, Daemon::receive_notebook_sync_verdict);
    f.bridge_channel(End::Outpost, GO_CHANNEL, |d, conn, incoming| async move {
        d.take_notebook_stream(conn, incoming, false);
    });
    f.bridge_channel(
        End::Outpost,
        ATTNSYNC_CHANNEL,
        |d, conn, incoming| async move {
            d.take_notebook_stream(conn, incoming, true);
        },
    );
}

fn update_first(name: &str) -> String {
    format!("{name} runs an attn without this sync engine; update it")
}

/// Why the home could not open the stream, in words for the user.
fn not_opened(err: &Error, name: &str) -> String {
    match err.kind() {
        Kind::Rejected(rejected) if rejected.code == Some(RejectReason::UnknownChannelType) => {
            update_first(name)
        }
        Kind::Rejected(rejected) if rejected.code == Some(RejectReason::Prohibited) => {
            rejected.reason.clone()
        }
        _ => err.to_string(),
    }
}

#[methods]
impl Known {
    /// The engine for a stream to the outpost. attnsync begins anew for other folders at both ends, so the outpost has to
    /// know of them before.
    fn engine_for(&self, peer: &str) -> Option<Arc<SyncEngine>> {
        let engine = &self.run.as_ref()?.engine;
        let (taken, listed) = (self.taken.get(peer), self.folders.as_deref());
        let knows = || {
            taken
                .zip(listed)
                .is_some_and(|(taken, listed)| tells_the_same(taken, &wire(listed)))
        };
        (engine.attnsync().is_none() || knows()).then(|| engine.clone())
    }

    /// What the outpost tells its home.
    fn report_to(&self, home: &str) -> Report {
        let mut report = Report {
            error: self.error.clone(),
            ..Report::default()
        };
        let Some(run) = &self.run else {
            return report;
        };
        for (id, entry) in self.state.iter().flat_map(NotebookState::folders) {
            let failed = run.failed.get(id);
            if failed.is_none() && !run.folders.contains_key(id) {
                continue;
            }
            let mut folder = FolderReport::of(entry, run.status(id, home));
            if let Some(reason) = failed {
                folder.error = reason.clone();
            }
            report.folders.insert(id.clone(), folder);
        }
        if let Some(stream) = run
            .streams
            .get(home)
            .filter(|stream| !stream.error.is_empty())
        {
            report.error = stream.error.clone();
        }
        report
    }
}

#[methods]
impl Daemon {
    fn take_notebook_stream(self: Arc<Self>, conn: Conn, incoming: NewChannel, of_attnsync: bool) {
        let session = self
            .machines
            .outpost
            .home()
            .filter(|session| session.conn().is(&conn));
        let Some(session) = session else {
            return incoming.reject(RejectReason::ConnectionFailed, "bridge session ended");
        };
        let (d, serving) = (self, session.clone());
        session.serve(
            "notebookStream",
            incoming,
            move |ctx, incoming| async move {
                d.notebook_move_over(&ctx).await;
                d.configure_notebook_sync().await;
                d.start_notebook_sync_reports(&serving);
                if of_attnsync == uses_attnsync() {
                    d.serve_notebook_sync(&ctx, serving.conn(), incoming).await;
                } else {
                    d.refuse_other_engine(serving.conn(), incoming, of_attnsync)
                        .await;
                }
            },
        );
    }

    /// Both machines show which of them has to be updated.
    async fn refuse_other_engine(
        self: &Arc<Self>,
        conn: &Conn,
        incoming: NewChannel,
        home_is_newer: bool,
    ) {
        let (reason, older) = match home_is_newer {
            true => (RejectReason::UnknownChannelType, "this machine"),
            false => (RejectReason::Prohibited, &*conn.peer().name),
        };
        let why = update_first(older);
        incoming.reject(reason, &why);
        if let Some(engine) = self.notebook_sync().engine() {
            let peer = &conn.peer().daemon_id;
            let id = self.begin_notebook_stream(&engine, peer);
            self.notebook_stream_failed(&engine, peer, id, &why).await;
        }
    }

    pub async fn keep_notebook_stream(self: &Arc<Self>, ctx: &CancelCtx, conn: &Conn) {
        let (sync, mut backoff) = (self.notebook_sync(), RECONNECT_INTERVAL);
        let engine_now = || sync.known.lock().engine_for(&conn.peer().daemon_id);
        while ctx.err().is_none() {
            let engine = engine_now();
            if let Some(engine) = &engine
                && !self.open_notebook_stream(ctx, conn, engine).await
            {
                let mut retry = self.clock.new_timer(RETRY_TIMER, backoff);
                backoff = (backoff * 2).min(REFUSED_RETRY_INTERVAL);
                if ctx.wait(retry.fired()).await.is_err() {
                    return;
                }
                continue;
            }
            let mut changed = sync.changed.subscribe();
            let is_the_same = match (&engine, &engine_now()) {
                (Some(before), Some(now)) => Arc::ptr_eq(before, now),
                (before, now) => before.is_none() && now.is_none(),
            };
            if is_the_same && ctx.wait(changed.changed()).await.is_err() {
                return;
            }
        }
    }

    /// What the user calls the outpost.
    async fn name_of_outpost(&self, conn: &Conn) -> String {
        let peer = conn.peer();
        let rows = self.store.list_outposts().await.unwrap_or_default();
        let row = rows.into_iter().find(|row| row.daemon_id == peer.daemon_id);
        row.map_or_else(|| peer.name.clone(), |row| row.name)
    }

    /// Syncs with an outpost until the stream ends. False when it failed.
    async fn open_notebook_stream(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        conn: &Conn,
        engine: &Arc<SyncEngine>,
    ) -> bool {
        pausepoint::at(NOTEBOOK_STREAM_OPEN).await;
        let peer = &conn.peer().daemon_id;
        if let Some(run) = self.notebook_sync().known.lock().run_of(engine) {
            run.reports.remove(peer);
        }
        let id = self.begin_notebook_stream(engine, peer);
        self.refresh_notebook_rows().await;
        let channel = match engine.attnsync() {
            Some(_) => ATTNSYNC_CHANNEL,
            None => GO_CHANNEL,
        };
        let opened = engine.ctx().wait(conn.open(ctx, channel, b"")).await;
        let synced = match opened {
            Err(ended) => Err(ended.to_string()),
            Ok(Err(err)) => Err(not_opened(&err, &self.name_of_outpost(conn).await)),
            Ok(Ok((channel, requests))) => {
                let stream = conn.bulk(engine.ctx(), channel, requests);
                engine.serve(ctx, peer, stream).await
            }
        };
        let failed = synced
            .err()
            .filter(|_| ctx.err().is_none() && engine.ctx().err().is_none());
        if let Some(err) = &failed {
            self.notebook_stream_failed(engine, peer, id, err).await;
        }
        self.forget_report_of_ended_stream(engine, peer, id).await;
        failed.is_none()
    }

    async fn serve_notebook_sync(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        conn: &Conn,
        incoming: NewChannel,
    ) {
        let Some(engine) = self.notebook_sync().engine() else {
            let reason = RejectReason::ResourceShortage;
            return incoming.reject(reason, "Notebook sync engine is not running");
        };
        let (channel, requests) = incoming.accept();
        let peer = &conn.peer().daemon_id;
        let id = self.begin_notebook_stream(&engine, peer);
        let stream = conn.bulk(engine.ctx(), channel, requests);
        if let Err(err) = engine.serve(ctx, peer, stream).await
            && ctx.err().is_none()
            && engine.ctx().err().is_none()
        {
            self.notebook_stream_failed(&engine, peer, id, &err).await;
        }
    }

    fn begin_notebook_stream(&self, engine: &Arc<SyncEngine>, peer: &str) -> u64 {
        let sync = self.notebook_sync();
        let mut known = sync.known.lock();
        let Some(run) = known.run_of(engine) else {
            return 0;
        };
        run.opened += 1;
        let (id, error) = (run.opened, String::new());
        run.streams.insert(peer.into(), Stream { id, error });
        sync.tell_changed();
        id
    }

    async fn notebook_stream_failed(
        self: &Arc<Self>,
        engine: &Arc<SyncEngine>,
        peer: &str,
        id: u64,
        err: &str,
    ) {
        pausepoint::at(NOTEBOOK_STREAM_ERROR).await;
        let sync = self.notebook_sync();
        let is_current = {
            let mut known = sync.known.lock();
            let stream = known
                .run_of(engine)
                .and_then(|run| run.streams.get_mut(peer));
            let stream = stream.filter(|stream| stream.id == id);
            stream.map(|stream| stream.error = err.into()).is_some()
        };
        if is_current {
            sync.tell_changed();
            self.logf(&format!("Notebook stream: {err}"));
            self.refresh_notebook_rows().await;
            self.publish_notebook_sync_settings().await;
        }
        pausepoint::at(NOTEBOOK_STREAM_ERROR_HANDLED).await;
    }

    async fn forget_report_of_ended_stream(
        self: &Arc<Self>,
        engine: &Arc<SyncEngine>,
        peer: &str,
        id: u64,
    ) {
        let sync = self.notebook_sync();
        {
            let mut known = sync.known.lock();
            let Some(run) = known.run_of(engine) else {
                return;
            };
            if run.streams.get(peer).is_none_or(|stream| stream.id != id) {
                return;
            }
            run.reports.remove(peer);
        }
        sync.tell_changed();
        self.refresh_notebook_rows().await;
    }

    async fn receive_notebook_sync_report(
        self: Arc<Self>,
        ctx: CancelCtx,
        m: NotebookSyncReportMessage,
    ) -> Result<Nothing, PartError> {
        let origin = self.origin_of(&ctx).filter(|_| ctx.err().is_none());
        let Some(origin) = origin else {
            return Err("notebook report requires the current outpost bridge".into());
        };
        let report: Report = gojson::parse(m.report.as_bytes()).map_err(|err| err.to_string())?;
        let row = self.known_machine(&origin.host).await?;
        let copies: Vec<(String, String)> = report
            .folders
            .iter()
            .filter(|(_, folder)| !folder.root.is_empty())
            .map(|(id, folder)| (id.clone(), folder.root.clone()))
            .collect();
        let sync = self.notebook_sync();
        if let Some(run) = &mut sync.known.lock().run {
            run.reports.insert(row.daemon_id.clone(), report);
            sync.tell_changed();
        }
        if let Err(err) = self.keep_notebook_copies(row.daemon_id, copies).await {
            self.logf(&format!(
                "keep where {} has its Notebook copies: {err}",
                row.name
            ));
        }
        self.refresh_notebook_rows().await;
        Ok(Nothing {})
    }

    async fn receive_notebook_sync_verdict(
        self: Arc<Self>,
        _: CancelCtx,
        m: NotebookSyncVerdictMessage,
    ) -> Result<Nothing, PartError> {
        if self.enrollment_status().is_home() {
            return Err("only the home sends its Notebook sync verdict".into());
        }
        self.notebook_sync().known.lock().home_verdict = m.notebook;
        self.publish_notebook_sync_settings().await;
        Ok(Nothing {})
    }

    /// Tells the outpost how the home sees its copies, each time that changes.
    pub async fn push_notebook_verdicts(&self, ctx: &CancelCtx, dial: &Arc<Dial>, conn: &Conn) {
        let mut sent: Option<OutpostNotebook> = None;
        while self.role.wait_active(ctx).await {
            let mut changed = self.machines.outposts.changes();
            let is_news = |now: &OutpostNotebook| {
                let sent = sent.as_ref();
                sent.is_none_or(|sent| (&sent.state, &sent.error) != (&now.state, &now.error))
            };
            if let Some(verdict) = dial.view().notebook.filter(is_news) {
                let message = NotebookSyncVerdictMessage {
                    notebook: verdict.clone(),
                    ..NotebookSyncVerdictMessage::default()
                };
                match conn.call(ctx, BRIDGE_CALL, &message, &Route::new()).await {
                    Ok(_) => sent = Some(verdict),
                    Err(_) if ctx.err().is_some() => return,
                    Err(err) => {
                        self.logf(&format!("Notebook verdict for {}: {err}", conn.peer().name));
                    }
                }
            }
            if ctx.wait(changed.changed()).await.is_err() {
                return;
            }
        }
    }

    fn start_notebook_sync_reports(self: &Arc<Self>, session: &Arc<BridgeSession>) {
        let now = Arc::downgrade(session);
        let before = std::mem::replace(
            &mut self.notebook_sync().known.lock().reporting,
            now.clone(),
        );
        if !before.ptr_eq(&now) {
            let (d, conn) = (self.clone(), session.conn().clone());
            session.start("notebookReports", |ctx| async move {
                d.send_notebook_sync_reports(&ctx, &conn).await;
            });
        }
    }

    async fn send_notebook_sync_reports(&self, ctx: &CancelCtx, conn: &Conn) {
        let sync = self.notebook_sync();
        while ctx.err().is_none() {
            let mut changed = sync.changed.subscribe();
            let report = sync.known.lock().report_to(&conn.peer().daemon_id);
            let sent = match golang::json(&report) {
                Err(err) => Err(err.to_string()),
                Ok(report) => {
                    let message = NotebookSyncReportMessage {
                        report,
                        ..NotebookSyncReportMessage::default()
                    };
                    let told = conn.call(ctx, BRIDGE_CALL, &message, &Route::new()).await;
                    let told = told.map(drop).map_err(|err| err.to_string());
                    pausepoint::done(NOTEBOOK_REPORT_SENT, told.as_ref().err().map(|err| &**err))
                        .await;
                    told
                }
            };
            if let Err(err) = sent {
                if ctx.err().is_none() {
                    self.logf(&format!("Notebook report: {err}"));
                }
                return;
            }
            if ctx.wait(changed.changed()).await.is_err() {
                return;
            }
        }
    }
}
