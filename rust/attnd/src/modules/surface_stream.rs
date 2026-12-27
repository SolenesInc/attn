//! A script that keeps a surface open over the socket: it writes the surface's lines and answers the calls that attn hands it.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use attn_foundation::setting::SURFACES_ENABLED;
use attn_garden::layouttree::TILE_KIND_SURFACE;
use attn_modules::surface::{self, Refusal, catalog};
use attn_protocol::SurfaceStreamMessage;
use attn_rt::gojson::{self, Decoded, Raw};
use attn_rt::golang::{self, quote, tolerant_text};
use attn_rt::receive::{Recovery, SocketCaller, within_profile};
use attn_rt::socket::Conn;
use attn_rt::{Lifetime, files};
use parking_lot::Mutex;
use serde::Serialize;
use serde_json::Value;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWriteExt};
use tokio::net::unix::OwnedWriteHalf;
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;

use super::module_programs::LINE_MAX;
use super::module_surfaces::{HelloReply, Refused, SurfaceRefusal};
use super::surface_session::{
    OK, REFUSED, SessionSurface, SessionSurfaces, SurfaceKey, UNKNOWN, encode_surface_tile_params,
    is_surface_id, or, surface_address, surface_meta_changes, title_change,
};
use crate::daemon::websocket::ws_write_timeout;
use crate::daemon::{Daemon, Features};
use crate::desktops_files::{AgentLocation, AgentTile};

const CLOSED: &str = "use of closed network connection";

/// How the script answered what the person did in its surface.
#[derive(Debug)]
pub struct CallOutcome {
    pub outcome: &'static str,
    pub reason: String,
}

impl CallOutcome {
    pub fn new(outcome: &'static str, reason: impl Into<String>) -> CallOutcome {
        CallOutcome {
            outcome,
            reason: reason.into(),
        }
    }
}

/// The script's side of the connection. One task writes, so a script that stops reading holds nobody else.
pub struct SurfaceStream {
    out: mpsc::Sender<String>,
    state: Mutex<StreamState>,
    /// The writer writes the farewell and ends.
    closing: CancellationToken,
    /// The writer writes what is queued and ends.
    draining: CancellationToken,
    /// The connection is gone, also in the middle of a write.
    cut: CancellationToken,
    written: CancellationToken,
}

#[derive(Default)]
struct StreamState {
    closed: bool,
    farewell: Option<String>,
    calls: HashMap<String, oneshot::Sender<CallOutcome>>,
}

impl SurfaceStream {
    fn open(life: &Lifetime, writer: OwnedWriteHalf) -> Arc<SurfaceStream> {
        let (out, queued) = mpsc::channel(1);
        let stream = Arc::new(SurfaceStream {
            out,
            state: Mutex::default(),
            closing: CancellationToken::new(),
            draining: CancellationToken::new(),
            cut: CancellationToken::new(),
            written: CancellationToken::new(),
        });
        let (writing, stopping) = (stream.clone(), life.clone());
        let started = life.go("surfaceStreamWrite", async move {
            writing.write_lines(&stopping, writer, queued).await;
            writing.cut.cancel();
            writing.written.cancel();
        });
        if !started {
            stream.abort("attn stopped");
            stream.written.cancel();
        }
        stream
    }

    async fn write_lines(
        &self,
        life: &Lifetime,
        mut writer: OwnedWriteHalf,
        mut queued: mpsc::Receiver<String>,
    ) {
        loop {
            let line = tokio::select! {
                biased;
                () = life.done().cancelled() => return self.abort("attn stopped"),
                () = self.closing.cancelled() => {
                    if let Ok(line) = queued.try_recv() {
                        self.write_line(life, &mut writer, &line).await;
                    }
                    let farewell = self.state.lock().farewell.take();
                    if let Some(line) = farewell {
                        self.write_line(life, &mut writer, &line).await;
                    }
                    return;
                }
                Some(line) = queued.recv() => line,
                () = self.draining.cancelled() => return,
            };
            if !self.write_line(life, &mut writer, &line).await {
                return self.abort(match life.ended() {
                    true => "attn stopped",
                    false => "the script stopped reading",
                });
            }
        }
    }

    #[expect(clippy::disallowed_methods, reason = "it limits a socket")]
    async fn write_line(&self, life: &Lifetime, writer: &mut OwnedWriteHalf, line: &str) -> bool {
        let within: Duration = ws_write_timeout();
        tokio::select! {
            biased;
            () = self.cut.cancelled() => false,
            () = life.done().cancelled() => false,
            written = tokio::time::timeout(within, writer.write_all(line.as_bytes())) => {
                matches!(written, Ok(Ok(())))
            }
        }
    }

    async fn say(&self, line: &impl Serialize) -> Result<(), String> {
        let mut line = golang::json(line).map_err(|err| err.to_string())?;
        line.push('\n');
        tokio::select! {
            biased;
            () = self.closing.cancelled() => Err(CLOSED.into()),
            () = self.draining.cancelled() => Err(CLOSED.into()),
            sent = self.out.send(line) => sent.map_err(|_| CLOSED.into()),
        }
    }

    /// Hands the script a call and waits for its answer. The answer is never when the script is gone first: then nobody knows
    /// what it did.
    pub async fn call(
        &self,
        life: &Lifetime,
        run_id: &str,
        command: &str,
        args: &Value,
        agent: Option<&str>,
    ) -> CallOutcome {
        #[derive(Serialize)]
        struct Call<'a> {
            run: &'a str,
            command: &'a str,
            args: Decoded<'a>,
            #[serde(skip_serializing_if = "Option::is_none")]
            agent: Option<&'a str>,
        }
        let ended = || CallOutcome::new(UNKNOWN, "the script stream ended");
        let (answer, answered) = oneshot::channel();
        {
            let mut state = self.state.lock();
            if state.closed {
                return ended();
            }
            state.calls.insert(run_id.into(), answer);
        }
        let args = Decoded(args);
        let call = Call {
            run: run_id,
            command,
            args,
            agent,
        };
        if let Err(err) = self.say(&call).await {
            self.state.lock().calls.remove(run_id);
            let reason = format!("could not hand the call to the script: {err}");
            return CallOutcome::new(UNKNOWN, reason);
        }
        tokio::select! {
            biased;
            answered = answered => answered.unwrap_or_else(|_| ended()),
            () = life.done().cancelled() => {
                self.state.lock().calls.remove(run_id);
                CallOutcome::new(UNKNOWN, "attn stopped while the script ran")
            }
        }
    }

    fn answered(&self, run_id: &str, outcome: &str, reason: String) {
        let Some(call) = self.state.lock().calls.remove(run_id) else {
            return;
        };
        let answer = match outcome {
            OK => CallOutcome::new(OK, reason),
            REFUSED => CallOutcome::new(REFUSED, reason),
            UNKNOWN if reason.is_empty() => {
                CallOutcome::new(UNKNOWN, "the script could not tell whether it acted")
            }
            UNKNOWN => CallOutcome::new(UNKNOWN, reason),
            _ => {
                let outcome = quote(outcome);
                let reason = format!(
                    "the script answered with outcome {outcome}, which is not ok, refused or unknown"
                );
                CallOutcome::new(UNKNOWN, reason)
            }
        };
        let _ = call.send(answer);
    }

    /// Ends the stream once, and answers the calls that the script has not.
    fn end(&self, how: &CancellationToken, farewell: Option<String>, reason: &str) {
        let calls = {
            let mut state = self.state.lock();
            if !state.closed {
                state.closed = true;
                state.farewell = farewell;
                how.cancel();
            }
            std::mem::take(&mut state.calls)
        };
        for call in calls.into_values() {
            let _ = call.send(CallOutcome::new(UNKNOWN, reason));
        }
    }

    fn abort(&self, reason: &str) {
        self.end(&self.closing, None, reason);
        self.cut.cancel();
    }

    async fn finish(&self, reason: &str) {
        self.end(&self.draining, None, reason);
        self.written.cancelled().await;
    }

    /// Tells the script that its surface closed, without waiting for it to read that.
    pub fn notify_closed(&self, name: &str) {
        #[derive(Serialize)]
        struct Closed<'a> {
            closed: &'a str,
        }
        let line = golang::json(&Closed { closed: name }).map(|line| line + "\n");
        self.end(&self.closing, line.ok(), "the surface tile closed");
    }
}

#[derive(Default, Serialize)]
struct Ack {
    ok: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    surface: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    address: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    desktop_id: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    tile_id: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    error: String,
}

impl Ack {
    fn refused(error: String) -> Ack {
        Ack {
            error,
            ..Ack::default()
        }
    }
}

gojson::from_json! {
    struct StreamLine {
        hello: i64,
        surface: String,
        title: String,
        ops: Option<Vec<Raw>>,
        run: String,
        done: String,
        outcome: String,
        reason: String,
        | nodes,
    }
}

/// The next line without its end, or None after the last one and for one that is too long.
async fn next_line(from: &mut (impl AsyncBufRead + Unpin)) -> Option<Vec<u8>> {
    let mut line = Vec::new();
    loop {
        let chunk = from.fill_buf().await.unwrap_or_default();
        if chunk.is_empty() {
            return Some(line).filter(|line| !line.is_empty());
        }
        let end = chunk.iter().position(|byte| *byte == b'\n');
        line.extend_from_slice(&chunk[..end.unwrap_or(chunk.len())]);
        let taken = end.map_or(chunk.len(), |end| end + 1);
        from.consume(taken);
        if line.len() >= LINE_MAX {
            return None;
        }
        if end.is_some() {
            return Some(line);
        }
    }
}

/// A surface that a script is about to draw.
struct Opening {
    key: SurfaceKey,
    created: bool,
    title: String,
    host: String,
    /// Whose surface it is. None stands behind it when this is empty.
    session: String,
    location: AgentLocation,
}

impl Daemon {
    async fn handle_surface_stream(
        self: Arc<Self>,
        caller: SocketCaller,
        msg: SurfaceStreamMessage,
        mut conn: Conn,
    ) {
        let opened = self.opening_surface(&caller, &msg).await;
        let opened = match opened {
            Ok(opening) => {
                let tile = self.open_stream_tile(&opening, msg.no_focus == Some(true));
                tile.await.map(|(desktop, tile)| (opening, desktop, tile))
            }
            Err(reason) => Err(reason),
        };
        let (opening, desktop, tile) = match opened {
            Ok(opened) => opened,
            Err(reason) => {
                let _ = conn.send(&Ack::refused(reason)).await;
                return;
            }
        };
        let (mut reader, writer) = conn.into_halves();
        let stream = SurfaceStream::open(&self.life, writer);
        let (key, id) = (&opening.key, &opening.key.id);
        let owning = self.with_surface(key, |s| {
            (s.desktop, s.tile) = (desktop.clone(), tile.clone());
            let before = s.stream.replace(stream.clone());
            before.map(|before| (before, or(&s.name, id).to_owned()))
        });
        let Ok(before) = owning else {
            let refused = Ack::refused(format!("surface {id} closed while opening"));
            let _ = stream.say(&refused).await;
            return stream.finish("surface closed while opening").await;
        };
        if let Some((before, name)) = before {
            before.notify_closed(&name);
        }
        let meta = surface_meta_changes(id, &opening.title, &opening.host);
        self.broadcast_surface_changes(key, meta.into());
        let ack = Ack {
            ok: true,
            surface: id.clone(),
            address: surface_address(id),
            desktop_id: desktop,
            tile_id: tile,
            error: String::new(),
        };
        if stream.say(&ack).await.is_err() {
            stream.finish("the script stopped reading").await;
            self.release_surface(key, &stream);
            if opening.created {
                self.close_session_surface(key).await;
            }
            return;
        }
        let directory = msg.directory.as_deref().unwrap_or_default().trim();
        loop {
            let line = tokio::select! {
                biased;
                () = stream.cut.cancelled(), if !reader.buffer().contains(&b'\n') => break,
                line = next_line(&mut reader) => line,
            };
            let Some(line) = line else {
                break;
            };
            let line = tolerant_text(&line);
            if !line.trim().is_empty() {
                self.script_said(key, &stream, directory, line.trim()).await;
            }
        }
        let is_left_empty = self.release_surface(key, &stream);
        stream.finish("the script ended before it answered").await;
        if is_left_empty {
            self.close_session_surface(key).await;
        }
    }

    /// Takes the stream from its surface, unless another has replaced it. Says whether that leaves a surface with nothing in
    /// it.
    fn release_surface(&self, key: &SurfaceKey, stream: &Arc<SurfaceStream>) -> bool {
        let released = self.with_surface(key, |s| {
            let owns = matches!(&s.stream, Some(held) if Arc::ptr_eq(held, stream));
            if owns {
                s.stream = None;
            }
            owns && s.tree.count() == 0
        });
        released.unwrap_or_default()
    }

    async fn opening_surface(
        &self,
        caller: &SocketCaller,
        msg: &SurfaceStreamMessage,
    ) -> Result<Opening, String> {
        let said = |text: &Option<String>| text.as_deref().unwrap_or_default().trim().to_owned();
        if !self.on(&SURFACES_ENABLED) {
            return Err(SURFACES_ENABLED.refusal().to_string());
        }
        let session = msg.session_id.as_deref().unwrap_or_default().trim();
        let session = or(session, &caller.session);
        let asked = said(&msg.profile_id);
        let profile = self.resolve_garden_profile(session, or(&asked, &caller.profile), "");
        let profile = profile.await.map_err(|err| err.to_string())?.id;
        let location = self.current_agent_in_profile(session, &profile).await;
        let location = location.map_err(|err| err.to_string())?;
        let host = self.origin_host(&caller.ctx);
        let (name, title) = (said(&msg.surface), said(&msg.title));
        if is_surface_id(&name) {
            let key = SurfaceKey { profile, id: name };
            let held = self.with_surface(&key, |s| {
                if !host.is_empty() {
                    s.host = host;
                }
                (s.title.clone(), s.host.clone())
            });
            let (title, host) = held.map_err(|err| err.to_string())?;
            return Ok(Opening {
                key,
                created: false,
                title,
                host,
                session: session.into(),
                location,
            });
        }
        let mut surfaces = self.modules.surfaces.0.lock();
        let id = SessionSurfaces::add(
            &mut surfaces,
            SessionSurface {
                name: name.clone(),
                profile: profile.clone(),
                session: session.into(),
                host: host.clone(),
                ..SessionSurface::default()
            },
        );
        let title = or(or(&title, &name), &id).to_owned();
        if let Some(s) = surfaces.get_mut(&id) {
            s.title.clone_from(&title);
        }
        Ok(Opening {
            key: SurfaceKey { profile, id },
            created: true,
            title,
            host,
            session: session.into(),
            location,
        })
    }

    async fn open_stream_tile(
        &self,
        opening: &Opening,
        no_focus: bool,
    ) -> Result<(String, String), String> {
        let opened = self.open_surface_tile(
            &opening.key,
            &opening.title,
            &opening.host,
            &opening.session,
            opening.location.clone(),
            !no_focus,
        );
        let opened = opened.await;
        if opened.is_err() && opening.created {
            self.modules.surfaces.0.lock().remove(&opening.key.id);
        }
        opened.map_err(|err| err.to_string())
    }

    /// Opens the surface's tile beside the agent. The answer is its desktop and the tile.
    pub(super) async fn open_surface_tile(
        &self,
        key: &SurfaceKey,
        title: &str,
        host: &str,
        session: &str,
        location: AgentLocation,
        focus: bool,
    ) -> Result<(String, String), attn_store::StoreError> {
        let held = {
            let surfaces = self.modules.surfaces.0.lock();
            surfaces.get(&key.id).map(|s| s.tile.clone())
        };
        let minted = super::surface_session::surface_tile_id(&key.id);
        let tile = AgentTile {
            id: held.filter(|tile| !tile.is_empty()).unwrap_or(minted),
            kind: TILE_KIND_SURFACE.into(),
            params: encode_surface_tile_params(&key.id, title, host),
            session: session.into(),
        };
        let (desktop, tile) = self.open_tile_beside_agent(location, &tile, focus).await?;
        Ok((desktop.id, tile))
    }

    async fn script_said(
        self: &Arc<Self>,
        key: &SurfaceKey,
        stream: &SurfaceStream,
        directory: &str,
        said: &str,
    ) {
        let name = |s: &mut SessionSurface| or(&s.name, &key.id).to_owned();
        let refuse = async |surface: &str, refused: &Refusal| {
            let refused = SurfaceRefusal {
                surface,
                refusal: refused,
            };
            let _ = stream.say(&Refused { refused }).await;
        };
        let because = |reason: String| Refusal {
            reason,
            ..Refusal::default()
        };
        let called = self.with_surface(key, name);
        let called = called.unwrap_or_else(|_| key.id.clone());
        let line: StreamLine = match gojson::parse_in_any_case(said.as_bytes()) {
            Ok(line) => line,
            Err(err) => return refuse(&called, &because(format!("not valid JSON: {err}"))).await,
        };
        if line.hello > 0 {
            let _ = stream
                .say(&HelloReply {
                    hello: 1,
                    version: catalog::VERSION,
                    kinds: match self.on(&SURFACES_ENABLED) {
                        true => surface::KINDS,
                        false => &[],
                    },
                })
                .await;
            return;
        }
        if !line.run.is_empty() {
            return stream.answered(&line.run, &line.outcome, line.reason);
        }
        if !line.done.is_empty() {
            let reason = r#""done" no longer answers an action: use "run" instead, such as {"run": "<run>", "outcome": "ok"}"#;
            return refuse(&called, &because(reason.into())).await;
        }
        if line.nodes.is_present() && line.ops.is_some() {
            let both = because("a surface line gives ops or nodes, not both".into());
            return refuse(or(&line.surface, &called), &both).await;
        }
        if !line.nodes.is_present() && line.ops.is_none() {
            let reason = "expected hello, surface (ops or nodes), or run";
            return refuse(&called, &because(reason.into())).await;
        }
        let (d, of, directory) = (self.clone(), key.clone(), directory.to_owned());
        let draw = move |s: &mut SessionSurface| {
            if s.name.is_empty() {
                s.name.clone_from(&line.surface);
            }
            let retitled = !line.title.is_empty() && line.title != s.title;
            if retitled {
                s.title.clone_from(&line.title);
            }
            let refused = match &line.ops {
                None => s.tree.replace(line.nodes.text().as_bytes()),
                Some(ops) => {
                    let ops: Vec<&str> = ops.iter().map(Raw::text).collect();
                    s.tree.apply(&ops)
                }
            };
            s.tree.resolve_media(&directory);
            let mut changes = s.tree.changes(&of.id);
            if retitled {
                changes.push(title_change(&of.id, &s.title));
            }
            s.tree.commit();
            let name = or(or(&line.surface, &s.name), &of.id).to_owned();
            (refused, changes, name)
        };
        let drawing = key.clone();
        let drawn = files::run(move |_| d.with_surface(&drawing, draw));
        let Ok((refused, changes, name)) = drawn.await else {
            return;
        };
        self.broadcast_surface_changes(key, changes);
        for one in &refused {
            refuse(&name, one).await;
        }
    }
}

pub fn register(f: &mut Features) {
    f.commands.socket_conn(
        Daemon::handle_surface_stream,
        within_profile(|d: &Daemon, profile, m: &SurfaceStreamMessage| {
            Box::pin(async move {
                let asked = m.profile_id.as_deref().unwrap_or_default();
                d.require_client_profile(profile, asked).await?;
                let session = m.session_id.as_deref().unwrap_or_default();
                d.require_session_in_profile(profile, session).await
            })
        }),
        Recovery::Served,
    );
}
