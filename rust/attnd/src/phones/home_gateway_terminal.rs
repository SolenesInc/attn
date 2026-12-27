//! A terminal that a phone shows: its screen first, then its output as far as the phone has room for it.

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::time::Duration;

use attn_foundation::protocol::{encode_pty_output_frame, pty_output_frame_header_bytes};
use attn_harness::harness::Kind;
use attn_links::homegateway::*;
use attn_network::cloudlink::MAX_MESSAGE_BYTES;
use attn_protocol::{
    ChatSendMessage, GetScreenSnapshotMessage, GetScreenSnapshotResultMessage, TerminalWriteMessage,
};
use attn_rt::{CancelCtx, pausepoint};
use attn_session_monitor::{Delivery, Stage};
use attn_terminals::ptybackend::{AttachOptions, Error, OutputEvent};
use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use parking_lot::Mutex;
use tokio::sync::mpsc;

use super::home_gateway::PhoneConn;
use super::home_gateway_commands::{frame_of, submit_prompt_unread, terminal_command_unread};
use crate::daemon::{Daemon, Features};
use crate::pausepoints;
use crate::terminals::{MAX_PTY_DIM_VALUE, PtySize, TerminalStream, Unanswered};

/// Batches output so a streaming terminal sends about 60 frames a second, inside the Cloud Relay's measured 4,000
/// messages a second for a whole home (plan F2).
const OUTPUT_COALESCE: Duration = Duration::from_millis(16);

/// Bounds output held for a phone that stopped granting credit. Past it, a fresh screen replaces the backlog.
const PENDING_TRIPWIRE: usize = 1 << 20;

const MAX_MESSAGE: i64 = MAX_MESSAGE_BYTES as i64;

type Opened = (Arc<TerminalStream>, mpsc::Receiver<OutputEvent>);

/// The terminals that one phone shows, by id.
#[derive(Default)]
pub struct PhoneTerminals(Mutex<HashMap<String, Arc<PhoneTerminal>>>);

impl PhoneTerminals {
    fn get(&self, id: &str) -> Option<Arc<PhoneTerminal>> {
        self.0.lock().get(id).cloned()
    }

    fn insert(&self, terminal: Arc<PhoneTerminal>) {
        self.0.lock().insert(terminal.id.clone(), terminal);
    }

    fn take(&self, id: &str) -> Option<Arc<PhoneTerminal>> {
        self.0.lock().remove(id)
    }

    fn awaiting(&self) -> Vec<Arc<PhoneTerminal>> {
        let shown = self.0.lock();
        let awaiting = shown.values().filter(|terminal| terminal.take_awaiting());
        awaiting.cloned().collect()
    }

    /// Whether the phone still showed it.
    fn remove(&self, terminal: &Arc<PhoneTerminal>) -> bool {
        let mut shown = self.0.lock();
        let current = shown
            .get(&terminal.id)
            .is_some_and(|current| Arc::ptr_eq(current, terminal));
        if current {
            shown.remove(&terminal.id);
        }
        current
    }

    fn take_all(&self) -> Vec<Arc<PhoneTerminal>> {
        std::mem::take(&mut *self.0.lock()).into_values().collect()
    }
}

pub struct PhoneTerminal {
    id: String,
    held: Mutex<Held>,
}

/// `credit` is how many bytes the phone still has room for. A screen that covers `screens_asked` holds all output up to
/// `floor`.
#[derive(Default)]
struct Held {
    stream: Option<Arc<TerminalStream>>,
    pending: VecDeque<Chunk>,
    pending_bytes: usize,
    floor: u32,
    credit: i64,
    screens_asked: u64,
    screens_covered: u64,
    flushing: bool,
    detached: bool,
    /// Its machine went away. The terminal opens again once the machine answers.
    awaiting_host: bool,
}

enum Chunk {
    Output {
        data: Vec<u8>,
        sent: usize,
        seq: u32,
    },
    Resized(TerminalResized),
    Ended,
}

impl Held {
    fn needs_screen(&self) -> bool {
        self.screens_asked > self.screens_covered
    }

    fn has_work(&self) -> bool {
        if self.detached {
            return false;
        }
        if self.needs_screen() {
            return self.credit >= MAX_MESSAGE;
        }
        self.credit > 0 && !self.pending.is_empty()
    }

    fn ask_screen(&mut self) {
        self.pending.clear();
        self.pending_bytes = 0;
        self.screens_asked += 1;
    }

    /// Whether the phone fell too far behind for this output, and gets a screen instead.
    fn output(&mut self, seq: u32, data: Vec<u8>) -> bool {
        if self.detached || (!self.needs_screen() && seq <= self.floor) {
            return false;
        }
        if self.pending_bytes + data.len() > PENDING_TRIPWIRE {
            self.ask_screen();
            return true;
        }
        self.pending_bytes += data.len();
        self.pending.push_back(Chunk::Output { data, sent: 0, seq });
        false
    }

    fn queue(&mut self, chunk: Chunk) {
        if !self.detached {
            self.pending.push_back(chunk);
        }
    }

    /// The screen holds what the terminal printed up to its floor, so only what came after is still to send.
    fn cover(&mut self, floor: u32, screen_bytes: usize) {
        self.floor = floor;
        self.screens_covered = self.screens_asked;
        self.credit -= screen_bytes as i64;
        self.pending
            .retain(|chunk| !matches!(chunk, Chunk::Output { seq, .. } if *seq <= floor));
        let unsent = self.pending.iter().map(|chunk| match chunk {
            Chunk::Output { data, sent, .. } => data.len() - sent,
            _ => 0,
        });
        self.pending_bytes = unsent.sum();
    }

    /// The next message, and whether it is the terminal's last.
    fn next_message(&mut self, id: &str) -> Result<(Vec<u8>, bool), String> {
        match self.pending.pop_front() {
            Some(Chunk::Ended) => {
                let ended = TerminalEnded {
                    terminal_id: id.into(),
                    ..TerminalEnded::new()
                };
                return Ok((frame_of(&ended)?, true));
            }
            Some(Chunk::Resized(resized)) => return Ok((frame_of(&resized)?, false)),
            Some(output) => self.pending.push_front(output),
            None => {}
        }
        let room = MAX_MESSAGE_BYTES - pty_output_frame_header_bytes(id);
        let budget = usize::try_from(self.credit).unwrap_or_default().min(room);
        let (mut taken, mut last) = (Vec::new(), 0);
        while taken.len() < budget
            && let Some(Chunk::Output { data, sent, seq }) = self.pending.front_mut()
        {
            let unsent = &data[*sent..];
            let take = unsent.len().min(budget - taken.len());
            taken.extend_from_slice(&unsent[..take]);
            last = *seq;
            *sent += take;
            if *sent == data.len() {
                self.pending.pop_front();
            }
        }
        self.pending_bytes -= taken.len();
        self.credit -= taken.len() as i64;
        Ok((encode_pty_output_frame(id, last, &taken)?, false))
    }
}

impl PhoneTerminal {
    fn is_detached(&self) -> bool {
        self.held.lock().detached
    }

    /// Whether the phone still shows the terminal, whose screen it then gets anew.
    fn reopened(&self, stream: &Arc<TerminalStream>) -> bool {
        let mut held = self.held.lock();
        if held.detached {
            return false;
        }
        held.stream = Some(stream.clone());
        held.awaiting_host = false;
        held.ask_screen();
        true
    }

    async fn detach(&self) {
        let stream = {
            let mut held = self.held.lock();
            held.detached = true;
            held.pending.clear();
            held.stream.clone()
        };
        if let Some(stream) = stream {
            stream.close().await;
        }
    }

    fn await_host(&self) {
        let mut held = self.held.lock();
        held.stream = None;
        held.awaiting_host = !held.detached;
    }

    fn take_awaiting(&self) -> bool {
        std::mem::take(&mut self.held.lock().awaiting_host)
    }

    fn stop_flushing(&self) {
        self.held.lock().flushing = false;
    }

    async fn send(&self, conn: &PhoneConn, frame: &[u8]) -> Result<(), String> {
        conn.send_frame_if(frame, || !self.is_detached())
            .await
            .unwrap_or_else(|| Err("the phone closed this terminal".into()))
    }
}

pub fn register(f: &mut Features) {
    f.gateway(
        "terminal_attach",
        terminal_command_unread,
        |d, conn, asked| async move {
            d.phone_terminal_attach(&conn, asked).await;
            Ok(())
        },
    );
    f.gateway(
        "terminal_credit",
        terminal_command_unread,
        |d, conn, asked| async move {
            let TerminalCredit {
                terminal_id, bytes, ..
            } = asked;
            if let Some(terminal) = conn.terminals.get(&terminal_id) {
                let mut held = terminal.held.lock();
                held.credit = held.credit.saturating_add(bytes);
                drop(held);
                d.flush_phone_terminal_soon(&conn, &terminal, Duration::ZERO);
            }
            Ok(())
        },
    );
    f.gateway(
        "terminal_detach",
        terminal_command_unread,
        |d, conn, asked| async move {
            let TerminalDetach { terminal_id, .. } = asked;
            d.phone_terminal_detach(&conn, &terminal_id).await;
            Ok(())
        },
    );
    f.gateway(
        "terminal_input",
        terminal_command_unread,
        |d, conn, asked| async move {
            let TerminalInput {
                terminal_id, data, ..
            } = asked;
            if d.phone_shows(&conn, &terminal_id).await {
                d.phone_terminal_input(&conn, &terminal_id, data).await;
            }
            Ok(())
        },
    );
    f.gateway(
        "terminal_resize",
        terminal_command_unread,
        |d, conn, asked| async move {
            let TerminalResize {
                terminal_id,
                cols,
                rows,
                ..
            } = asked;
            if d.phone_shows(&conn, &terminal_id).await {
                d.phone_terminal_request_size(&conn, &terminal_id, cols, rows)
                    .await;
            }
            Ok(())
        },
    );
    f.gateway(
        "terminal_focus",
        terminal_command_unread,
        |d, conn, asked| async move {
            let TerminalFocus { terminal_id, .. } = asked;
            if d.phone_shows(&conn, &terminal_id).await {
                d.claim_pty_size(conn.id, &terminal_id).await;
                d.note_terminal_focus(&terminal_id).await;
            }
            Ok(())
        },
    );
    f.gateway(
        "submit_prompt",
        submit_prompt_unread,
        |d, conn, asked| async move {
            let life = d.life.clone();
            life.go("homeGatewaySubmitPrompt", async move {
                d.home_gateway_submit_prompt(&conn, asked).await;
            });
            Ok(())
        },
    );
}

impl Daemon {
    async fn home_gateway_submit_prompt(self: &Arc<Self>, conn: &PhoneConn, asked: SubmitPrompt) {
        let refused = self.submit_phone_prompt(conn, &asked).await.err();
        let result = SubmitResult {
            request_id: asked.request_id,
            delivered: refused.is_none(),
            message: refused,
            ..SubmitResult::new()
        };
        let _ = conn.send(&result).await;
    }

    async fn submit_phone_prompt(
        self: &Arc<Self>,
        conn: &PhoneConn,
        asked: &SubmitPrompt,
    ) -> Result<(), String> {
        let id = &*asked.session_id;
        let store = self.store.for_profile(&conn.phone.profile_id);
        let Some(session) = store.session(id).await else {
            return Err(format!(
                "session {id} is not a session of this pairing's profile"
            ));
        };
        let chat = session.kind == Kind::Chat.as_str();
        if asked.text.trim().is_empty() && (asked.pictures.is_empty() || !chat) {
            return Err("there is no text to send".into());
        }
        if chat {
            let sent = ChatSendMessage {
                request_id: asked.request_id.clone(),
                session_id: id.into(),
                text: asked.text.clone(),
                pictures: Some(asked.pictures.clone()).filter(|pictures| !pictures.is_empty()),
                after_turn: asked.after_turn,
                ..ChatSendMessage::new()
            };
            let ctx = CancelCtx::background();
            let sent = self.send_to_chat(&ctx, &conn.phone.profile_id, &sent).await;
            return sent.map_err(|err| {
                let why = err.to_string();
                if why == attn_chats::chat::CHOOSE_MODEL {
                    return "Choose a model for this chat on your computer. Your words stay here."
                        .into();
                }
                if why.ends_with(attn_chats::chat::NOT_SENT) {
                    return format!(
                        "{why} To answer with another model, open this chat on your computer."
                    );
                }
                why
            });
        }
        let delivery = Delivery::composed(&asked.request_id, &asked.text);
        let ctx = CancelCtx::background();
        let attempt = self.place_delivery(&ctx, id, &delivery).await;
        match attempt.stage {
            Stage::Placed => Ok(()),
            _ => Err(attempt.err.map(|err| err.to_string()).unwrap_or_default()),
        }
    }

    async fn phone_shows(&self, conn: &PhoneConn, id: &str) -> bool {
        let shown = conn.terminals.get(id).is_some();
        if !shown {
            let why =
                format!("terminal {id} is not open on this phone; send terminal_attach first");
            self.phone_terminal_error(conn, id, &why).await;
        }
        shown
    }

    pub async fn phone_terminal_error(&self, conn: &PhoneConn, id: &str, message: &str) {
        self.logf(&format!(
            "Home Gateway: phone {}, terminal {id}: {message}",
            conn.phone.id
        ));
        let error = TerminalError {
            terminal_id: id.into(),
            message: message.into(),
            ..TerminalError::new()
        };
        let _ = conn.send(&error).await;
    }

    async fn phone_terminal_attach(self: &Arc<Self>, conn: &Arc<PhoneConn>, asked: TerminalAttach) {
        let id = &asked.terminal_id;
        let profile = self.store.for_profile(&conn.phone.profile_id);
        let of_profile = match self.terminals.showing(id) {
            Some(session) => profile.session(&session).await.is_some(),
            None => false,
        };
        if !of_profile {
            let why = format!("terminal {id} is not a session terminal of this pairing's profile");
            return self.phone_terminal_error(conn, id, &why).await;
        }
        if let Some(before) = conn.terminals.take(id) {
            before.detach().await;
        }
        let sized = self.phone_terminal_request_size(conn, id, asked.cols, asked.rows);
        if !sized.await {
            return self.release_pty_size(conn.id, id).await;
        }
        let terminal = Arc::new(PhoneTerminal {
            id: id.clone(),
            held: Mutex::new(Held {
                credit: asked.credit,
                screens_asked: 1,
                ..Held::default()
            }),
        });
        let opened = match self.open_phone_terminal(conn, &terminal).await {
            Ok(opened) => opened,
            Err(err) => {
                let why = format!("could not open the terminal: {err}");
                self.phone_terminal_error(conn, id, &why).await;
                return self.release_pty_size(conn.id, id).await;
            }
        };
        terminal.held.lock().stream = Some(opened.0.clone());
        conn.terminals.insert(terminal.clone());
        let (d, on, shown) = (self.clone(), conn.clone(), terminal.clone());
        if !self.life.go("homeGatewayTerminal", async move {
            d.run_phone_terminal(&on, &shown, opened).await
        }) {
            return self.phone_terminal_detach(conn, id).await;
        }
        self.flush_phone_terminal_soon(conn, &terminal, Duration::ZERO);
    }

    async fn open_phone_terminal(
        &self,
        conn: &PhoneConn,
        terminal: &Arc<PhoneTerminal>,
    ) -> Result<Opened, Error> {
        let subscriber = format!("home-gateway:{}:{:p}", conn.phone.id, Arc::as_ptr(terminal));
        let opts = AttachOptions { omit_replay: true };
        let ctx = CancelCtx::background();
        let attached = self.attach_terminal(&ctx, &terminal.id, &subscriber, opts);
        let (_, stream, events) = attached.await?;
        Ok((Arc::new(stream), events))
    }

    async fn phone_terminal_detach(self: &Arc<Self>, conn: &PhoneConn, id: &str) {
        if let Some(terminal) = conn.terminals.take(id) {
            terminal.detach().await;
        }
        self.release_pty_size(conn.id, id).await;
    }

    async fn end_phone_terminal(self: &Arc<Self>, conn: &PhoneConn, terminal: &Arc<PhoneTerminal>) {
        let current = conn.terminals.remove(terminal);
        terminal.detach().await;
        if current {
            self.release_pty_size(conn.id, &terminal.id).await;
        }
    }

    pub async fn detach_phone_terminals(self: &Arc<Self>, conn: &PhoneConn) {
        for terminal in conn.terminals.take_all() {
            terminal.detach().await;
        }
        self.release_pty_sizes(conn.id).await;
    }

    async fn phone_terminal_request_size(
        self: &Arc<Self>,
        conn: &PhoneConn,
        id: &str,
        cols: i64,
        rows: i64,
    ) -> bool {
        let valid = 1..=MAX_PTY_DIM_VALUE;
        if !valid.contains(&cols) || !valid.contains(&rows) {
            let why = format!(
                "invalid terminal size cols={cols} rows={rows} (expected 1..{MAX_PTY_DIM_VALUE})"
            );
            self.phone_terminal_error(conn, id, &why).await;
            return false;
        }
        let size = PtySize {
            cols: cols as u16,
            rows: rows as u16,
            xpixel: 0,
            ypixel: 0,
        };
        self.request_pty_size(conn.id, id, size).await;
        true
    }

    async fn phone_terminal_input(self: &Arc<Self>, conn: &Arc<PhoneConn>, id: &str, data: String) {
        self.claim_pty_size(conn.id, id).await;
        let (d, on, terminal) = (self.clone(), conn.clone(), id.to_string());
        let write = |unanswered: Unanswered| async move {
            let write = TerminalWriteMessage {
                terminal_id: terminal.clone(),
                data,
                ..TerminalWriteMessage::new()
            };
            let heard = d.clone();
            d.send(write, move |written| async move {
                drop(unanswered);
                if let Err(err) = written {
                    let why = format!("the terminal refused input: {err}");
                    heard.phone_terminal_error(&on, &terminal, &why).await;
                }
            })
            .await;
        };
        self.send_in_terminal_order(conn, id, write).await;
    }

    async fn run_phone_terminal(
        self: &Arc<Self>,
        conn: &Arc<PhoneConn>,
        terminal: &Arc<PhoneTerminal>,
        mut opened: Opened,
    ) {
        loop {
            let (stream, events) = opened;
            self.read_phone_terminal(conn, terminal, &stream, events)
                .await;
            stream.close().await;
            if terminal.is_detached() {
                return;
            }
            if self.phone_terminal_gone(conn, &terminal.id).await {
                return self.phone_terminal_ended(conn, terminal);
            }
            let owner = self.terminals.owner(&terminal.id).unwrap_or_default();
            let host = self.session_host(&owner).await;
            if host.is_empty() && !self.terminal_needs_resync(&terminal.id).await {
                return self.phone_terminal_ended(conn, terminal);
            }
            opened = match self.open_phone_terminal(conn, terminal).await {
                Ok(opened) => opened,
                Err(err) if !host.is_empty() => {
                    terminal.await_host();
                    let name = self.outpost_name(&host).await;
                    let why = format!(
                        "lost the terminal on {name} ({err}); it comes back when {name} answers again"
                    );
                    return self.phone_terminal_error(conn, &terminal.id, &why).await;
                }
                Err(err) => {
                    let why = format!("lost the terminal and could not reopen it: {err}");
                    self.phone_terminal_error(conn, &terminal.id, &why).await;
                    return self.end_phone_terminal(conn, terminal).await;
                }
            };
            if !terminal.reopened(&opened.0) {
                return opened.0.close().await;
            }
            self.flush_phone_terminal_soon(conn, terminal, Duration::ZERO);
        }
    }

    fn phone_terminal_ended(
        self: &Arc<Self>,
        conn: &Arc<PhoneConn>,
        terminal: &Arc<PhoneTerminal>,
    ) {
        terminal.held.lock().queue(Chunk::Ended);
        self.flush_phone_terminal_soon(conn, terminal, Duration::ZERO);
    }

    /// Opens again the terminals whose machine went away, those of a machine that answers.
    pub fn resume_awaiting_phone_terminals(self: &Arc<Self>, conn: &Arc<PhoneConn>) {
        for terminal in conn.terminals.awaiting() {
            let (d, on) = (self.clone(), conn.clone());
            self.life.go("homeGatewayResumeTerminal", async move {
                if d.phone_terminal_gone(&on, &terminal.id).await {
                    return d.phone_terminal_ended(&on, &terminal);
                }
                let Ok(opened) = d.open_phone_terminal(&on, &terminal).await else {
                    return terminal.await_host();
                };
                if !terminal.reopened(&opened.0) {
                    return opened.0.close().await;
                }
                d.flush_phone_terminal_soon(&on, &terminal, Duration::ZERO);
                d.run_phone_terminal(&on, &terminal, opened).await;
            });
        }
    }

    async fn phone_terminal_gone(&self, conn: &PhoneConn, id: &str) -> bool {
        let Some(session) = self.terminals.showing(id) else {
            return true;
        };
        let profile = self.store.for_profile(&conn.phone.profile_id);
        profile.session_exit(&session).await.is_some()
    }

    async fn read_phone_terminal(
        self: &Arc<Self>,
        conn: &Arc<PhoneConn>,
        terminal: &Arc<PhoneTerminal>,
        stream: &TerminalStream,
        mut events: mpsc::Receiver<OutputEvent>,
    ) {
        while let Some(event) = events.recv().await {
            let desynced = matches!(event, OutputEvent::Desync { .. });
            match event {
                OutputEvent::Output { data, seq } => {
                    let fell_behind = terminal.held.lock().output(seq, data);
                    if fell_behind {
                        pausepoint::at(pausepoints::HOME_GATEWAY_PHONE_BEHIND).await;
                    }
                }
                OutputEvent::Resize { cols, rows, .. } => {
                    let resized = TerminalResized {
                        terminal_id: terminal.id.clone(),
                        cols: cols.into(),
                        rows: rows.into(),
                        ..TerminalResized::new()
                    };
                    terminal.held.lock().queue(Chunk::Resized(resized));
                }
                OutputEvent::Placements { .. } | OutputEvent::Desync { .. } => {}
            }
            stream.acknowledge();
            if desynced {
                return;
            }
            self.flush_phone_terminal_soon(conn, terminal, OUTPUT_COALESCE);
        }
    }

    #[expect(
        clippy::disallowed_methods,
        reason = "it gathers the output of a real terminal"
    )]
    fn flush_phone_terminal_soon(
        self: &Arc<Self>,
        conn: &Arc<PhoneConn>,
        terminal: &Arc<PhoneTerminal>,
        delay: Duration,
    ) {
        {
            let mut held = terminal.held.lock();
            if held.flushing || !held.has_work() {
                return;
            }
            held.flushing = true;
        }
        let (d, conn, terminal) = (self.clone(), conn.clone(), terminal.clone());
        self.life.go("homeGatewayFlush", async move {
            if !delay.is_zero()
                && let Err(_ended) = d.life.ctx().wait(tokio::time::sleep(delay)).await
            {
                return;
            }
            if let Err(err) = d.flush_phone_terminal(&conn, &terminal).await {
                terminal.stop_flushing();
                if let Unsent::Screen(why) = err {
                    let why = format!("could not read the terminal's screen: {why}");
                    d.phone_terminal_error(&conn, &terminal.id, &why).await;
                    d.end_phone_terminal(&conn, &terminal).await;
                }
            }
        });
    }

    async fn flush_phone_terminal(
        self: &Arc<Self>,
        conn: &PhoneConn,
        terminal: &Arc<PhoneTerminal>,
    ) -> Result<(), Unsent> {
        loop {
            let next = {
                let mut held = terminal.held.lock();
                if !held.has_work() {
                    held.flushing = false;
                    return Ok(());
                }
                let covered = !held.needs_screen();
                covered.then(|| held.next_message(&terminal.id))
            };
            let Some(next) = next else {
                self.send_phone_terminal_screen(conn, terminal).await?;
                continue;
            };
            let (frame, ended) = next.map_err(|_| Unsent::Left)?;
            let sent = terminal.send(conn, &frame).await;
            sent.map_err(|_| Unsent::Left)?;
            if ended {
                self.end_phone_terminal(conn, terminal).await;
                return Ok(());
            }
        }
    }

    async fn send_phone_terminal_screen(
        self: &Arc<Self>,
        conn: &PhoneConn,
        terminal: &PhoneTerminal,
    ) -> Result<(), Unsent> {
        let asked = terminal.held.lock().screens_asked;
        let ask = GetScreenSnapshotMessage {
            id: terminal.id.clone(),
            ..GetScreenSnapshotMessage::new()
        };
        let shot = self.call(&CancelCtx::background(), ask).await;
        pausepoint::at(pausepoints::HOME_GATEWAY_SCREEN_CAPTURED).await;
        let shot: GetScreenSnapshotResultMessage =
            shot.map_err(|err| Unsent::Screen(err.to_string()))?;
        if !shot.success {
            return Err(Unsent::Screen(shot.error.unwrap_or_default()));
        }
        let ansi = shot.screen_snapshot.unwrap_or_default();
        let bytes = BASE64_STANDARD.decode(&ansi);
        let bytes = bytes.map_err(|err| Unsent::Screen(err.to_string()))?.len();
        let size = |screen: Option<i64>, terminal: Option<i64>| {
            let screen = screen.filter(|&size| size > 0);
            screen.or(terminal).unwrap_or_default()
        };
        let last_seq = shot.last_seq.unwrap_or_default();
        let frame = frame_of(&TerminalScreen {
            terminal_id: terminal.id.clone(),
            cols: size(shot.screen_cols, shot.cols),
            rows: size(shot.screen_rows, shot.rows),
            ansi,
            seq: last_seq,
            ..TerminalScreen::new()
        })
        .map_err(Unsent::Screen)?;
        if frame.len() > MAX_MESSAGE_BYTES {
            return Err(Unsent::Screen(format!(
                "its screen is {} bytes as a gateway message, past the relay's {MAX_MESSAGE_BYTES}-byte message",
                frame.len()
            )));
        }
        {
            let mut held = terminal.held.lock();
            if held.screens_asked != asked {
                return Ok(());
            }
            held.cover(last_seq as u32, bytes);
        }
        let sent = terminal.send(conn, &frame).await;
        sent.map_err(|_| Unsent::Left)
    }
}

/// Why a terminal's messages stop.
enum Unsent {
    /// The phone left or closed the terminal.
    Left,
    Screen(String),
}
