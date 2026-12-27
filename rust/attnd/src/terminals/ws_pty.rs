use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime};

use attn_links::bridge;
use attn_protocol::{
    AttachSessionMessage, DetachSessionMessage, GetScreenSnapshotMessage,
    GetScreenSnapshotResultMessage, KillSessionMessage, PtyInputMessage, PtyResizeMessage,
    SetTerminalThemeMessage, TerminalFocusMessage, TerminalKillMessage,
    TerminalPointerActivityMessage, TerminalThemeMessage, TerminalWriteMessage,
};
use attn_rt::keyed::Answered;
use attn_rt::receive::{
    Client, From, Holds, PartError, Recovery, Refusal, Rules, everyone, in_order, in_order_beside,
    send_in_order, within_profile,
};
use attn_rt::{CancelCtx, pausepoint};
use attn_terminals::pty::{AttachBlock, KittyPlacement, TerminalTheme};
use attn_terminals::ptybackend::{AttachInfo, AttachOptions, Error, Kind, OutputEvent};
use attn_terminals::ptyworker::ResizeParams;
use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use serde_json::{Value, json};
use tokio::sync::mpsc;

use super::pty_size_owner::{ClientId, PtySize};
use super::support_snapshot::error_class;
use super::terminal_end::{no_such_terminal, signal_name};
use super::terminal_stream::TerminalStream;
use crate::daemon::websocket::{Outbound, WsClient};
use crate::daemon::{Daemon, Features, Nothing, facts};
use crate::pausepoints;

const BINARY_FRAME_TYPE_PTY_OUTPUT: u8 = 1;
pub const MAX_PTY_DIM_VALUE: i64 = 65535;
const MAX_PTY_PIXEL_VALUE: i64 = 65535;
const ENDED_STREAM_PROBE_TIMEOUT: Duration = Duration::from_secs(10);

/// Held by a send to an outpost until its answer has come.
pub type Unanswered = Option<Answered<String>>;

fn unanswered(err: &PartError) -> bool {
    let bridged = err.downcast_ref::<bridge::Error>();
    bridged.is_some_and(|err| matches!(err.kind(), bridge::Kind::Unanswered))
}

pub fn register(f: &mut Features) {
    f.commands.app(
        Daemon::attach_session,
        Holds,
        within_profile(|d: &Daemon, profile, m: &AttachSessionMessage| {
            Box::pin(d.require_terminal_in_profile(profile, &m.id))
        }),
        Recovery::Refused,
        Rules {
            refuses: Some(Daemon::refuse_attach),
            ..Rules::default()
        },
    );
    f.commands.app(
        Daemon::detach,
        Holds,
        within_profile(|d: &Daemon, profile, m: &DetachSessionMessage| {
            Box::pin(d.require_terminal_in_profile(profile, &m.id))
        }),
        Recovery::Refused,
        Rules::default(),
    );
    f.commands.app(
        Daemon::get_screen_snapshot,
        Holds,
        within_profile(|d: &Daemon, profile, m: &GetScreenSnapshotMessage| {
            Box::pin(d.require_terminal_in_profile(profile, &m.id))
        }),
        Recovery::Served,
        Rules {
            refuses: Some(Daemon::refuse_screen_snapshot),
            ..Rules::default()
        },
    );
    f.commands.app(
        Daemon::pty_input,
        Holds,
        within_profile(|d: &Daemon, profile, m: &PtyInputMessage| {
            Box::pin(d.require_terminal_in_profile(profile, &m.id))
        }),
        Recovery::Refused,
        Rules {
            unlogged: true,
            refuses: Some(|d, client, m, refusal| {
                d.refuse_terminal(client, "pty_input", &m.id, refusal)
            }),
            ..Rules::default()
        },
    );
    f.commands.app(
        Daemon::pty_resize,
        Holds,
        within_profile(|d: &Daemon, profile, m: &PtyResizeMessage| {
            Box::pin(d.require_terminal_in_profile(profile, &m.id))
        }),
        Recovery::Refused,
        Rules {
            refuses: Some(|d, client, m, refusal| {
                d.refuse_terminal(client, "pty_resize", &m.id, refusal)
            }),
            ..Rules::default()
        },
    );
    f.commands.app(
        Daemon::terminal_focus,
        Holds,
        within_profile(|d: &Daemon, profile, m: &TerminalFocusMessage| {
            Box::pin(d.require_terminal_in_profile(profile, &m.id))
        }),
        Recovery::Served,
        Rules {
            unlogged: true,
            ..Rules::default()
        },
    );
    f.commands.app(
        Daemon::terminal_pointer_activity,
        Holds,
        within_profile(|d: &Daemon, profile, m: &TerminalPointerActivityMessage| {
            Box::pin(d.require_terminal_in_profile(profile, &m.id))
        }),
        Recovery::Served,
        Rules {
            unlogged: true,
            ..Rules::default()
        },
    );
    f.commands.app(
        Daemon::set_terminal_theme,
        Holds,
        everyone("terminal theme is app/daemon-wide"),
        Recovery::Served,
        Rules::default(),
    );
    f.client_gone(|d, client| async move { d.detach_all_sessions(&client).await });
    f.left_profile(|d, client| async move {
        if d.keeps_terminals_across_profiles(&client) {
            return;
        }
        let terminals: Vec<String> = client.attached.lock().keys().cloned().collect();
        for terminal in terminals {
            if !d.terminals.is_move_check(&terminal) {
                d.detach_session(&client, &terminal).await;
            }
        }
    });
}

fn trimmed(field: &Option<String>) -> &str {
    field.as_deref().unwrap_or_default().trim()
}

fn is_hex_color(value: &str) -> bool {
    value.len() == 7 && value.starts_with('#') && value[1..].bytes().all(|b| b.is_ascii_hexdigit())
}

fn known_signal(name: &str) -> i32 {
    match name.trim().to_uppercase().as_str() {
        "SIGINT" | "INT" => libc::SIGINT,
        "SIGHUP" | "HUP" => libc::SIGHUP,
        "SIGKILL" | "KILL" => libc::SIGKILL,
        _ => libc::SIGTERM,
    }
}

fn is_user_keystroke_source(source: &str) -> bool {
    !matches!(
        source,
        "agent" | "automation" | "attach_replay" | "pointer" | "response"
    )
}

fn placements_to_protocol(placements: &[KittyPlacement]) -> Value {
    placements
        .iter()
        .map(|p| {
            json!({
                "image_id": p.image_id, "placement_id": p.placement_id, "image_generation": p.image_generation, "virtual": p.r#virtual, "z": p.z,
                "viewport_row": p.viewport_row, "viewport_col": p.viewport_col, "viewport_visible": p.viewport_visible, "grid_cols": p.grid_cols, "grid_rows": p.grid_rows,
                "pixel_width": p.pixel_width, "pixel_height": p.pixel_height, "source_x": p.source_x, "source_y": p.source_y, "source_width": p.source_width, "source_height": p.source_height,
            })
        })
        .collect()
}

fn attach_blocks_to_protocol(blocks: &[AttachBlock]) -> Value {
    blocks
        .iter()
        .map(|b| {
            let mut block = json!({"id": b.id, "pending": b.pending, "prompt_row": b.prompt_row});
            for (name, value) in [
                ("input_row", b.input_row),
                ("input_col", b.input_col),
                ("output_start_row", b.output_start_row),
                ("end_row", b.end_row),
                ("exit_code", b.exit_code),
            ] {
                if let Some(value) = value {
                    block[name] = json!(value);
                }
            }
            if let Some(command) = &b.command {
                block["command"] = json!(command);
            }
            block
        })
        .collect()
}

fn encode_pty_output(client: &WsClient, terminal: &str, seq: u32, data: Vec<u8>) -> Outbound {
    if client.has_capability("binary_pty_output") && terminal.len() <= 255 {
        let mut frame = Vec::with_capacity(6 + terminal.len() + data.len());
        frame.extend([BINARY_FRAME_TYPE_PTY_OUTPUT, terminal.len() as u8]);
        frame.extend(terminal.as_bytes());
        frame.extend(seq.to_be_bytes());
        frame.extend(data);
        return Outbound::Binary(frame);
    }
    let encoded = BASE64_STANDARD.encode(data);
    Outbound::Text(
        json!({"event": "pty_output", "id": terminal, "data": encoded, "seq": seq}).to_string(),
    )
}

impl Daemon {
    pub async fn detach(self: Arc<Self>, from: From<Self>, m: DetachSessionMessage) {
        let (d, client, terminal) = (self.clone(), from.client.clone(), m.id.clone());
        let detach = async move { d.detach_session(&client, &terminal).await };
        self.in_terminal_order(&from.client, &m.id, detach).await;
    }

    async fn get_screen_snapshot(self: Arc<Self>, from: From<Self>, m: GetScreenSnapshotMessage) {
        let (d, client, terminal) = (self.clone(), from.client.clone(), m.id.clone());
        let show = async move {
            let asked = m.id.clone();
            let seen = d.call(&CancelCtx::background(), m).await;
            let result = seen.unwrap_or_else(|err: PartError| GetScreenSnapshotResultMessage {
                event: "get_screen_snapshot_result".into(),
                id: asked,
                error: Some(err.to_string()),
                ..GetScreenSnapshotResultMessage::default()
            });
            d.send_to_client(&client, &result);
        };
        self.in_terminal_order(&from.client, &terminal, show).await;
    }

    pub async fn terminal_focus(self: Arc<Self>, from: From<Self>, m: TerminalFocusMessage) {
        self.claim_pty_size(from.client.id, &m.id).await;
        self.note_terminal_focus(&m.id).await;
    }

    pub async fn note_terminal_focus(&self, terminal: &str) {
        let Some(session) = self.terminals.owner(terminal) else {
            return;
        };
        let Ok(profile) = self.store.session_profile_id(&session).await else {
            return;
        };
        let store = self.store.for_profile(&profile);
        let recorded = store.record_session_focus(&session, self.clock.wall());
        if let Err(err) = recorded.await {
            self.logf(&format!("session focus: {session}: {err}"));
        }
    }

    pub async fn terminal_pointer_activity(
        self: Arc<Self>,
        from: From<Self>,
        m: TerminalPointerActivityMessage,
    ) {
        let (d, terminal) = (self.clone(), m.id.clone());
        self.claim_pty_size(from.client.id, &terminal).await;
        let note = |unanswered: Unanswered| async move {
            d.send(m, |_| async move { drop(unanswered) }).await;
        };
        self.send_in_terminal_order(&from.client, &terminal, note)
            .await;
    }

    pub async fn kill_session(self: Arc<Self>, from: From<Self>, m: KillSessionMessage) {
        if self.session_host(&m.id).await.is_empty() {
            let (terminals, signal) = self.leave_terminals_to_kill(&from.client, &m).await;
            let d = self.clone();
            self.life.go("killSessionRuntimeAsync", async move {
                d.stop_terminals(&m.id, &terminals, signal).await
            });
            return;
        }
        let (d, client, id) = (self.clone(), from.client.clone(), m.id.clone());
        let work = async move {
            if let Err(err) = d.require_session_host(&m.id).await {
                d.send_command_error(&client, "kill_session", &err.to_string());
                return;
            }
            let (terminals, signal) = d.leave_terminals_to_kill(&client, &m).await;
            d.stop_terminals(&m.id, &terminals, signal).await;
        };
        self.beside_in_order_of(&from.client, &id, work).await;
    }

    async fn leave_terminals_to_kill(
        self: &Arc<Self>,
        client: &Arc<WsClient>,
        m: &KillSessionMessage,
    ) -> (Vec<String>, i32) {
        let terminals = self.terminals.of(&m.id);
        for terminal in &terminals {
            self.detach_session(client, terminal).await;
        }
        (
            terminals,
            known_signal(m.signal.as_deref().unwrap_or_default()),
        )
    }

    async fn stop_terminals(self: &Arc<Self>, session: &str, terminals: &[String], signal: i32) {
        let mut failed: Option<PartError> = None;
        for terminal in terminals {
            let kill = TerminalKillMessage {
                terminal_id: terminal.clone(),
                signal: signal_name(signal).into(),
                stop: Some(true),
                ..TerminalKillMessage::default()
            };
            let ctx = CancelCtx::background();
            let killed: Result<Nothing, _> = self.call(&ctx, kill).await;
            if let Err(err) = killed
                && failed.as_ref().is_none_or(no_such_terminal)
            {
                failed = Some(err);
            }
        }
        if let Some(err) = failed.filter(|err| !no_such_terminal(err)) {
            self.logf(&format!("kill_session failed for {session}: {err}"));
        }
    }

    pub async fn detach_session(self: &Arc<Self>, client: &Arc<WsClient>, terminal: &str) {
        let stream = client.attached.lock().remove(terminal);
        if let Some(stream) = stream {
            stream.close().await;
        }
        self.release_pty_size(client.id, terminal).await;
    }

    pub async fn release_pty_size(self: &Arc<Self>, client: ClientId, terminal: &str) {
        if let Some(next) = self.terminals.sizes.release(client, terminal) {
            self.apply_pty_size(next, terminal).await;
        }
    }

    pub async fn detach_all_sessions(&self, client: &WsClient) {
        let streams = std::mem::take(&mut *client.attached.lock());
        for stream in streams.into_values() {
            stream.close().await;
        }
    }

    pub async fn release_pty_sizes(self: &Arc<Self>, client: ClientId) {
        for (next, terminal) in self.terminals.sizes.release_all(client) {
            self.apply_pty_size(next, &terminal).await;
        }
        pausepoint::at(pausepoints::PTY_SIZES_RELEASED).await;
    }

    /// What ends a client's view of the terminal. One that every profile sees outlives the client's change of profile.
    fn client_terminal_ctx(&self, from: &From<Self>, terminal: &str) -> CancelCtx {
        if self.keeps_terminals_across_profiles(&from.client)
            || self.terminals.is_move_check(terminal)
        {
            self.life.ctx().clone()
        } else {
            from.ctx.clone()
        }
    }

    /// Whether the terminals that a client shows are those of a machine, whatever profile it shows.
    fn keeps_terminals_across_profiles(&self, client: &WsClient) -> bool {
        client.machine_link || self.enrollment_status().is_outpost()
    }

    pub async fn attach_session(self: Arc<Self>, from: From<Self>, m: AttachSessionMessage) {
        let (client, terminal) = (from.client.clone(), m.id.clone());
        let revives = m.attach_policy.as_deref() == Some("revive");
        let attach = self.clone().attach_client(from, m);
        if revives {
            in_order_beside(&self.life, &client, &terminal, attach).await;
        } else {
            self.in_terminal_order(&client, &terminal, attach).await;
        }
    }

    async fn attach_client(self: Arc<Self>, from: From<Self>, m: AttachSessionMessage) {
        static SUBSCRIBERS: AtomicU64 = AtomicU64::new(1);
        let client = &from.client;
        let terminal = m.id.as_str();
        let ctx = &self.client_terminal_ctx(&from, terminal);
        if ctx.err().is_some() {
            return;
        }
        let policy = m.attach_policy.as_deref().unwrap_or_default();
        let subscriber = format!(
            "{}:{terminal}:{}",
            client.id,
            SUBSCRIBERS.fetch_add(1, Ordering::Relaxed)
        );
        let omit_replay = policy == "fresh_spawn";
        let opts = AttachOptions { omit_replay };
        let mut attached = self.attach_terminal(ctx, terminal, &subscriber, opts).await;
        let mut revived = false;
        let not_found = |err: &Error| err.is(Kind::SessionNotFound);
        if attached.as_ref().is_err_and(not_found) && policy == "revive" && ctx.err().is_none() {
            match self.revive_session_for_attach(&m).await {
                Ok(()) => {
                    attached = self.attach_terminal(ctx, terminal, &subscriber, opts).await;
                    revived = attached.is_ok();
                }
                Err(err) => {
                    attached = Err(Error::new(format!(
                        "{}\n{err}",
                        attached
                            .err()
                            .map(|err| err.to_string())
                            .unwrap_or_default()
                    )))
                }
            }
        }
        if ctx.err().is_some() {
            if let Ok((_, stream, _)) = attached {
                stream.close().await;
            }
            return;
        }
        let (info, stream, events) = match attached {
            Ok((info, stream, events)) => (info, Arc::new(stream), events),
            Err(err) => {
                if err.is(Kind::SessionNotFound)
                    && policy != "revive"
                    && self.answer_with_exit_screen(client, terminal).await
                {
                    return;
                }
                self.send_to_client(client, &json!({"event": "attach_result", "id": terminal, "success": false, "error": err.to_string()}));
                return;
            }
        };
        self.logf(&format!(
            "PTY attach result: id={terminal} policy={policy} running={} last_seq={} snapshot_format={} scrollback_truncated={} size={}x{}",
            info.running, info.last_seq, info.ghostty_snapshot_format, info.ghostty_scrollback_truncated, info.cols, info.rows
        ));
        let previous = {
            let mut attached = client.attached.lock();
            if ctx.err().is_some() {
                Err(())
            } else {
                Ok(attached.insert(terminal.to_string(), stream.clone()))
            }
        };
        match previous {
            Err(()) => return stream.close().await,
            Ok(Some(previous)) => previous.close().await,
            Ok(None) => {}
        }
        self.send_to_client(
            client,
            &attach_result(terminal, &info, omit_replay, revived),
        );
        let (d, forwarding, ctx, id) = (
            self.clone(),
            client.clone(),
            ctx.clone(),
            terminal.to_string(),
        );
        if !self.life.go("forwardPTYStreamEvents", async move {
            d.forward_pty_stream_events(&forwarding, &ctx, &id, &stream, events)
                .await
        }) {
            self.detach_session(client, terminal).await;
        }
    }

    async fn answer_with_exit_screen(&self, client: &Arc<WsClient>, terminal: &str) -> bool {
        let Some(session) = self.terminals.showing(terminal) else {
            return false;
        };
        let store = self.client_store(client);
        let Some(screen) = store.session_exit_screen(&session).await else {
            return false;
        };
        let exit = screen.terminal_exit();
        self.send_to_client(client, &json!({"event": "attach_result", "id": terminal, "success": true, "running": false, "exit": exit, "screen": {"text": screen.text, "cols": screen.cols, "rows": screen.rows}}))
    }

    async fn forward_pty_stream_events(
        self: &Arc<Self>,
        client: &Arc<WsClient>,
        ctx: &CancelCtx,
        terminal: &str,
        stream: &Arc<TerminalStream>,
        mut events: mpsc::Receiver<OutputEvent>,
    ) {
        self.logf(&format!("pty stream forward start: id={terminal}"));
        self.forward_until_ended(client, ctx, terminal, stream, &mut events)
            .await;
        {
            let mut attached = client.attached.lock();
            if attached
                .get(terminal)
                .is_some_and(|current| Arc::ptr_eq(current, stream))
            {
                attached.remove(terminal);
            }
        }
        self.logf(&format!("pty stream forward stop: id={terminal}"));
    }

    async fn forward_until_ended(
        &self,
        client: &Arc<WsClient>,
        ctx: &CancelCtx,
        terminal: &str,
        stream: &Arc<TerminalStream>,
        events: &mut mpsc::Receiver<OutputEvent>,
    ) {
        loop {
            let event = tokio::select! {
                biased;
                _ = ctx.done() => return stream.close().await,
                event = events.recv() => event,
            };
            let Some(event) = event else { break };
            let message = match event {
                OutputEvent::Output { data, seq } => {
                    if self.debug_logging {
                        self.logf(&format!("pty_output forward: id={terminal} seq={seq} bytes={}", data.len()));
                    }
                    encode_pty_output(client, terminal, seq, data)
                }
                OutputEvent::Placements { .. } if !client.has_capability("kitty_images") => {
                    stream.acknowledge();
                    continue;
                }
                OutputEvent::Placements { seq, placements } => Outbound::Text(json!({"event": "kitty_placements", "id": terminal, "seq": seq, "placements": placements_to_protocol(&placements)}).to_string()),
                OutputEvent::Resize { cols, rows, xpixel, ypixel } => {
                    let mut resized = json!({"event": "pty_resized", "id": terminal, "cols": cols, "rows": rows});
                    if xpixel > 0 && ypixel > 0 {
                        (resized["xpixel"], resized["ypixel"]) = (json!(xpixel), json!(ypixel));
                    }
                    Outbound::Text(resized.to_string())
                }
                OutputEvent::Desync { reason } => {
                    self.send_pty_desync(client, terminal, &reason);
                    stream.acknowledge();
                    return stream.close().await;
                }
            };
            if !self.send_stream(client, message).await {
                self.logf(&format!(
                    "pty output send failed, closing stream: id={terminal}"
                ));
                stream.close().await;
                self.send_pty_desync(client, terminal, "stream_backpressure");
                return;
            }
            stream.acknowledge();
        }
        self.logf(&format!("pty stream events closed: id={terminal}"));
        let current = client
            .attached
            .lock()
            .get(terminal)
            .is_some_and(|current| Arc::ptr_eq(current, stream));
        if current && self.terminal_needs_resync(terminal).await {
            self.logf(&format!("pty stream ended while its terminal runs: id={terminal}; asking the app to reattach"));
            self.send_pty_desync(client, terminal, "runtime_stream_ended");
        }
    }

    pub async fn terminal_needs_resync(&self, terminal: &str) -> bool {
        if self.life.ended() {
            return false;
        }
        let (ctx, _done) = self.life.ctx().with_timeout(ENDED_STREAM_PROBE_TIMEOUT);
        match self.backend.session_info(&ctx, terminal).await {
            Err(err) if err.is(Kind::SessionNotFound) => return false,
            Ok(info) if !info.running => return false,
            _ => {}
        }
        let Some(session) = self.terminals.showing(terminal) else {
            return true;
        };
        self.store.session_exit_screen(&session).await.is_none()
    }

    fn send_pty_desync(&self, client: &Arc<WsClient>, terminal: &str, reason: &str) {
        self.send_to_client(
            client,
            &json!({"event": "pty_desync", "id": terminal, "reason": reason}),
        );
    }

    pub async fn pty_input(self: Arc<Self>, from: From<Self>, m: PtyInputMessage) {
        let (client, terminal) = (from.client, m.id.clone());
        if is_user_keystroke_source(trimmed(&m.source)) {
            self.claim_pty_size(client.id, &terminal).await;
        }
        let written = self.clock.hold();
        let (d, owner) = (self.clone(), client.clone());
        let write = |unanswered: Unanswered| async move {
            #[expect(
                clippy::disallowed_methods,
                reason = "it times a write to a real terminal, for the log"
            )]
            let (received, received_at) = (Instant::now(), d.clock.wall());
            let source = trimmed(&m.source);
            if d.debug_logging {
                let (id, bytes) = (&m.id, m.data.len());
                d.logf(&format!("pty_input: id={id} bytes={bytes} source={source}"));
            }
            let write = TerminalWriteMessage {
                terminal_id: m.id.clone(),
                data: m.data.clone(),
                source: source.into(),
                ..TerminalWriteMessage::new()
            };
            let (heard, on) = (d.clone(), owner);
            d.send(write, move |answer| async move {
                drop(unanswered);
                let failed = answer.as_ref().err().map(ToString::to_string);
                pausepoint::done(pausepoints::REMOTE_INPUT_ANSWERED, failed.as_deref()).await;
                let elapsed = received.elapsed();
                heard
                    .pty_input_answered(&on, &m, received_at, elapsed, answer)
                    .await;
                drop(written);
            })
            .await;
        };
        self.send_in_terminal_order(&client, &terminal, write).await;
    }

    async fn pty_input_answered(
        self: &Arc<Self>,
        client: &Arc<WsClient>,
        m: &PtyInputMessage,
        received_at: SystemTime,
        elapsed: Duration,
        written: Result<(), PartError>,
    ) {
        let (terminal, data, source) = (m.id.as_str(), m.data.as_str(), trimmed(&m.source));
        let failed = written.as_ref().err().map(|err| error_class(err.as_ref()));
        self.trace_input(m, received_at, elapsed, failed).await;
        if let Err(err) = &written {
            let missing = no_such_terminal(err);
            let refuses = !unanswered(err) && (!missing || self.on_outpost(terminal).await);
            if refuses && is_user_keystroke_source(source) {
                self.send_terminal_refusal(client, "pty_input", terminal, &err.to_string());
            }
            if !missing {
                self.logf(&format!("pty_input failed for {terminal}: {err}"));
            }
        } else if self.debug_logging {
            self.logf(&format!("pty_input ok: id={terminal} bytes={}", data.len()));
        }
        let probe = trimmed(&m.probe_id);
        if !probe.is_empty() {
            let mut result = json!({"event": "pty_input_probe_result", "id": terminal, "probe_id": probe, "success": written.is_ok(), "write_duration_us": elapsed.as_micros() as u64});
            if let Err(err) = written {
                result["error"] = json!(err.to_string());
            }
            self.send_to_client(client, &result);
        }
    }

    pub async fn claim_pty_size(self: &Arc<Self>, client: ClientId, terminal: &str) {
        if self.terminals.sizes.claim(client, terminal) {
            self.apply_pty_size(client, terminal).await;
        }
    }

    pub async fn request_pty_size(
        self: &Arc<Self>,
        client: ClientId,
        terminal: &str,
        size: PtySize,
    ) {
        if self.terminals.sizes.request(client, terminal, size) {
            self.apply_pty_size(client, terminal).await;
        }
    }

    pub async fn pty_resize(self: Arc<Self>, from: From<Self>, m: PtyResizeMessage) {
        let (client, cols, rows) = (&from.client, m.cols, m.rows);
        let valid = 1..=MAX_PTY_DIM_VALUE;
        if !valid.contains(&cols) || !valid.contains(&rows) {
            return self.send_command_error(client, "pty_resize", &format!("invalid terminal size cols={cols} rows={rows} (expected 1..{MAX_PTY_DIM_VALUE})"));
        }
        let size = PtySize {
            cols: cols as u16,
            rows: rows as u16,
            xpixel: m.xpixel.unwrap_or(0),
            ypixel: m.ypixel.unwrap_or(0),
        };
        self.request_pty_size(client.id, &m.id, size).await;
    }

    async fn on_outpost(&self, terminal: &str) -> bool {
        let session = self.terminals.owner(terminal).unwrap_or_default();
        !self.session_host(&session).await.is_empty()
    }

    /// Runs the work behind the client's earlier work on the terminal. The client's other commands wait for it only when the
    /// terminal is on this machine, so a slow outpost holds up its own terminals and nothing else.
    pub async fn in_terminal_order<C: Client>(
        self: &Arc<Self>,
        client: &Arc<C>,
        terminal: &str,
        work: impl Future<Output = ()> + Send + 'static,
    ) {
        if self.on_outpost(terminal).await {
            in_order_beside(&self.life, client, terminal, work).await;
        } else {
            in_order(client, terminal, work).await;
        }
    }

    /// Starts a send in the client's order on the terminal. A send to an outpost does not wait for the answers of those before
    /// it: `send` drops what it is given once its own answer has come, and other work on the terminal waits for that.
    pub async fn send_in_terminal_order<C: Client, F: Future<Output = ()> + Send + 'static>(
        self: &Arc<Self>,
        client: &Arc<C>,
        terminal: &str,
        send: impl FnOnce(Unanswered) -> F + Send + 'static,
    ) {
        if self.on_outpost(terminal).await {
            let send = |answered| send(Some(answered));
            send_in_order(&self.life, client, terminal, send).await;
        } else {
            in_order(client, terminal, send(None)).await;
        }
    }

    async fn apply_pty_size(self: &Arc<Self>, owner: ClientId, terminal: &str) {
        let (d, id) = (self.clone(), terminal.to_string());
        let apply = move |unanswered: Unanswered| async move {
            let sizes = &d.terminals.sizes;
            let send = |size| d.send_pty_size(owner, &id, size, unanswered);
            sizes.apply_if_owner(owner, &id, send).await
        };
        if let Some(client) = self.hub.client(owner) {
            self.send_in_terminal_order(&client, terminal, apply).await;
        } else if let Some(phone) = self.phones.conns.with_id(owner) {
            self.send_in_terminal_order(&phone, terminal, apply).await;
        } else {
            apply(None).await;
        }
    }

    async fn send_pty_size(
        self: &Arc<Self>,
        owner: ClientId,
        terminal: &str,
        size: PtySize,
        unanswered: Unanswered,
    ) {
        let resize = PtyResizeMessage {
            id: terminal.into(),
            cols: size.cols.into(),
            rows: size.rows.into(),
            xpixel: Some(size.xpixel),
            ypixel: Some(size.ypixel),
            ..PtyResizeMessage::new()
        };
        let (d, terminal) = (self.clone(), terminal.to_string());
        self.send(resize, move |resized| async move {
            drop(unanswered);
            if let Err(err) = resized {
                d.pty_size_refused(owner, &terminal, &err).await;
            }
        })
        .await;
    }

    async fn pty_size_refused(&self, owner: ClientId, terminal: &str, err: &PartError) {
        if no_such_terminal(err) {
            return;
        }
        self.logf(&format!("pty_resize failed for {terminal}: {err}"));
        if unanswered(err) || !self.on_outpost(terminal).await {
            return;
        }
        if let Some(client) = self.hub.client(owner) {
            self.send_terminal_refusal(&client, "pty_resize", terminal, &err.to_string());
        } else if let Some(phone) = self.phones.conns.with_id(owner) {
            self.phone_terminal_error(&phone, terminal, &err.to_string())
                .await;
        }
    }

    pub async fn resize_terminal(
        self: Arc<Self>,
        ctx: CancelCtx,
        m: PtyResizeMessage,
    ) -> Result<Nothing, PartError> {
        let (terminal, cols, rows) = (&*m.id, m.cols, m.rows);
        let (mut xpixel, mut ypixel) = (m.xpixel.unwrap_or(0), m.ypixel.unwrap_or(0));
        let valid = 0..=MAX_PTY_PIXEL_VALUE;
        if !valid.contains(&xpixel) || !valid.contains(&ypixel) {
            self.logf(&format!("pty_resize: id={terminal} ignoring pixel geometry xpixel={xpixel} ypixel={ypixel} (expected 0..{MAX_PTY_PIXEL_VALUE})"));
            (xpixel, ypixel) = (0, 0);
        }
        if xpixel == 0 || ypixel == 0 {
            (xpixel, ypixel) = (0, 0);
        }
        self.logf(&format!(
            "pty_resize: id={terminal} cols={cols} rows={rows} xpixel={xpixel} ypixel={ypixel}"
        ));
        let size = ResizeParams {
            cols: cols as u16,
            rows: rows as u16,
            xpixel: xpixel as u16,
            ypixel: ypixel as u16,
        };
        if !self
            .backend
            .resize(&ctx, terminal, size)
            .await?
            .stream_ordered
        {
            let mut geometry = json!({"cols": cols, "rows": rows});
            if xpixel > 0 {
                (geometry["xpixel"], geometry["ypixel"]) = (json!(xpixel), json!(ypixel));
            }
            #[expect(
                clippy::disallowed_methods,
                reason = "the size of a terminal is not in the store"
            )]
            self.publish_fact_with(facts::SESSION_PTY_RESIZED, terminal, &geometry)
                .await;
        }
        Ok(Nothing {})
    }

    pub async fn set_terminal_theme(self: Arc<Self>, _: From<Self>, m: SetTerminalThemeMessage) {
        let color = |value: &str| {
            if is_hex_color(value) {
                value.to_string()
            } else {
                String::new()
            }
        };
        let mut theme = TerminalTheme {
            foreground: color(&m.foreground),
            background: color(&m.background),
            cursor: color(&m.cursor),
            ..TerminalTheme::default()
        };
        let palette_ok = m.ansi_palette.len() == theme.ansi_palette.len()
            && m.ansi_palette.iter().all(|value| is_hex_color(value));
        if palette_ok {
            theme.ansi_palette.clone_from_slice(&m.ansi_palette);
        }
        if theme.foreground != m.foreground
            || theme.background != m.background
            || theme.cursor != m.cursor
            || !palette_ok
        {
            self.logf(&format!("set_terminal_theme: invalid color field(s) blanked, got fg={:?} bg={:?} cursor={:?} palette_len={}", m.foreground, m.background, m.cursor, m.ansi_palette.len()));
        }
        let message = theme_message(theme);
        let themed: Result<Nothing, _> = self.call(&CancelCtx::background(), message).await;
        if let Err(err) = themed {
            self.logf(&format!("set_terminal_theme: {err}"));
        }
        for outpost in self.outposts_message().await.outposts {
            if outpost.reach != "reachable" {
                continue;
            }
            let d = self.clone();
            self.life.go("outpostTheme", async move {
                let message = TerminalThemeMessage {
                    host: outpost.id,
                    ..theme_message(d.terminals.theme.lock().clone())
                };
                let themed: Result<Nothing, _> = d.call(d.life.ctx(), message).await;
                if let Err(err) = themed {
                    d.logf(&format!("outpost theme: {err}"));
                }
            });
        }
    }
}

fn theme_message(theme: TerminalTheme) -> TerminalThemeMessage {
    TerminalThemeMessage {
        foreground: theme.foreground,
        background: theme.background,
        cursor: theme.cursor,
        ansi_palette: theme.ansi_palette.to_vec(),
        ..TerminalThemeMessage::new()
    }
}

impl Daemon {
    fn refuse_screen_snapshot(
        &self,
        client: &Arc<WsClient>,
        m: &GetScreenSnapshotMessage,
        refusal: &Refusal,
    ) {
        self.send_to_client(client, &json!({"event": "get_screen_snapshot_result", "id": m.id, "success": false, "error": refusal.reason()}));
    }

    fn refuse_attach(&self, client: &Arc<WsClient>, m: &AttachSessionMessage, refusal: &Refusal) {
        match refusal {
            Refusal::Recovering => {
                self.send_command_error(client, "attach_session", refusal.reason())
            }
            Refusal::Denied(denied) => {
                self.send_to_client(client, &json!({"event": "attach_result", "id": m.id, "success": false, "error": denied.reason}));
            }
        }
    }

    fn send_terminal_refusal(&self, client: &Arc<WsClient>, cmd: &str, terminal: &str, why: &str) {
        self.send_to_client(client, &json!({"event": "command_error", "cmd": cmd, "success": false, "error": why, "terminal_id": terminal}));
    }

    fn refuse_terminal(
        &self,
        client: &Arc<WsClient>,
        cmd: &str,
        terminal: &str,
        refusal: &Refusal,
    ) {
        match refusal {
            Refusal::Recovering => self.send_command_error(client, cmd, refusal.reason()),
            Refusal::Denied(denied) => {
                self.send_terminal_refusal(client, cmd, terminal, &denied.reason);
            }
        }
    }
}

fn attach_result(terminal: &str, info: &AttachInfo, omit_replay: bool, revived: bool) -> Value {
    let mut result = json!({"event": "attach_result", "id": terminal, "success": true, "last_seq": info.last_seq, "cols": info.cols, "rows": info.rows, "pid": info.pid, "running": info.running});
    if revived {
        result["revived"] = json!(true);
    }
    if !omit_replay && !info.ghostty_snapshot.is_empty() {
        let mut snapshot = json!({"cols": info.cols, "rows": info.rows, "snapshot_b64": BASE64_STANDARD.encode(&info.ghostty_snapshot), "format": info.ghostty_snapshot_format, "scrollback_truncated": info.ghostty_scrollback_truncated});
        if !info.ghostty_blocks.is_empty() {
            snapshot["blocks"] = attach_blocks_to_protocol(&info.ghostty_blocks);
        }
        if !info.ghostty_placements.is_empty() {
            snapshot["placements"] = placements_to_protocol(&info.ghostty_placements);
        }
        result["snapshot"] = snapshot;
    }
    result
}
