//! Socket commands that belong at the home: this machine sends them there, and a home runs them for its outposts.

use std::sync::Arc;

use attn_foundation::command::{CODE_NOT_ALLOWED, Caller, Refusal, Then, as_refusal, refuse};
use attn_links::bridge::{Channel, NewChannel, RejectReason, Request, Requests};
use attn_links::messages::ForwardRequest;
use attn_protocol::RunCommandMessage;
use attn_protocol::go_values::REFUSAL_UNCLASSIFIED;
use attn_rt::receive::PartError;
use attn_rt::socket::Conn;
use attn_rt::{CancelCtx, CtxError, pausepoint, socket};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::UnixStream;

use crate::prelude::*;
use attnd_base::agents::agent_script::call_limit;
use attnd_base::machines::awaited::home_name;
use attnd_base::machines::forward::{HomeForwardError, Out, home_forward_refusal};
use attnd_base::machines::outpost_terminal::Origin;
use attnd_base::pausepoints::{FORWARD_CHANNEL_OPENING, FORWARD_SOCKET_CREATED};
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::{End, Features};
use attnd_state::machines::bridge_session::BridgeSession;

const FORWARD: &str = "forward";

const FORWARD_COMPLETE: &str = "forward-complete";

const FORWARD_CALL_LIMIT: &str = "forward-call-limit";

// As much as Go's io.Copy moves at once.
const COPIED_AT_ONCE: usize = 32 << 10;

pub fn register(f: &mut Features) {
    f.bridge_channel(End::Home, FORWARD, |d, conn, incoming| async move {
        let Some(session) = d.machines.outposts.session_of(&conn) else {
            return attnd_base::machines::bridge_session::reject(incoming, d.life.ended());
        };
        let from = session.clone();
        session.serve("forwardConnection", incoming, |ctx, incoming| async move {
            d.serve_forwarded(&ctx, from, incoming).await;
        });
    });
}

/// Writes into the channel until the reader ends or either side fails.
pub(super) async fn copy_into(channel: &Channel, reader: &mut (impl AsyncRead + Unpin)) {
    let mut held = vec![0; COPIED_AT_ONCE];
    while let Ok(count) = reader.read(&mut held).await
        && count > 0
        && channel.write(&held[..count]).await.is_ok()
    {}
}

/// Writes what the channel gives until it ends or either side fails.
pub(super) async fn copy_out(channel: &Channel, writer: &mut (impl AsyncWrite + Unpin)) {
    let mut held = vec![0; COPIED_AT_ONCE];
    while let Ok(count) = channel.read(&mut held).await
        && count > 0
        && writer.write_all(&held[..count]).await.is_ok()
    {}
}

/// The answers of a command that runs at the home.
struct Answering<'a> {
    channel: &'a Channel,
    requests: Requests,
    completed: bool,
    held: Vec<u8>,
    looked_at: usize,
}

impl Answering<'_> {
    fn take(&mut self, request: Request) {
        let completes = request.name == FORWARD_COMPLETE;
        self.completed |= completes;
        if request.want_reply {
            request.reply(completes);
        }
    }

    fn whole_line(&mut self) -> Option<Vec<u8>> {
        let end = self.held[self.looked_at..]
            .iter()
            .position(|byte| *byte == b'\n');
        match end {
            Some(end) => {
                let rest = self.held.split_off(self.looked_at + end + 1);
                self.looked_at = 0;
                Some(std::mem::replace(&mut self.held, rest))
            }
            None => {
                self.looked_at = self.held.len();
                None
            }
        }
    }

    /// The next line with its end. None when the home sends no more, which `completed` tells from a home that was lost.
    async fn next(&mut self) -> Option<Vec<u8>> {
        let mut read = vec![0; COPIED_AT_ONCE];
        let mut requests_end = false;
        loop {
            if let Some(line) = self.whole_line() {
                return Some(line);
            }
            let count = tokio::select! {
                request = self.requests.recv(), if !requests_end => {
                    match request {
                        Some(request) => self.take(request),
                        None => requests_end = true,
                    }
                    continue;
                }
                read = self.channel.read(&mut read) => read.unwrap_or(0),
            };
            if count == 0 {
                break;
            }
            self.held.extend_from_slice(&read[..count]);
        }
        self.channel.close();
        while let Some(request) = self.requests.recv().await {
            self.take(request);
        }
        None
    }
}

#[methods]
impl Daemon {
    pub(super) fn unreachable_home(&self) -> HomeForwardError {
        HomeForwardError::Unreachable {
            home: home_name(&self.enrollment_status()),
            message: self.home_unreachable().message,
        }
    }

    /// Has the home answer a socket command that belongs there. `heard` gets the answers too.
    pub async fn forward(
        &self,
        ctx: &CancelCtx,
        frame: &[u8],
        conn: &mut Conn,
        heard: Option<&mut Vec<u8>>,
    ) -> Result<(), PartError> {
        let from = self.socket_caller_of(ctx, frame).await;
        let request = ForwardRequest {
            caller: from.session,
            caller_profile: from.profile,
        };
        self.forward_frame(ctx, frame, &request, Out::Caller(conn, heard))
            .await
    }

    async fn forward_frame(
        &self,
        ctx: &CancelCtx,
        frame: &[u8],
        request: &ForwardRequest,
        out: Out<'_>,
    ) -> Result<(), PartError> {
        let home = home_name(&self.enrollment_status());
        let conn = self.home_conn().await?;
        let header = serde_json::to_vec(request)?;
        pausepoint::at(FORWARD_CHANNEL_OPENING).await;
        let opened = conn.open(self.life.ctx(), FORWARD, &header).await;
        let (channel, requests) = match opened {
            Ok(opened) => opened,
            Err(err) if err.call_rejected().is_some() => return Err(err.into()),
            Err(_) => return Err(self.unreachable_home().into()),
        };
        let tells_limit = async {
            if ctx.done().await == CtxError::Cause(call_limit()) {
                let _ = channel.notify(FORWARD_CALL_LIMIT, &[]).await;
            }
        };
        let mut answering = Answering {
            channel: &channel,
            requests,
            completed: false,
            held: Vec::new(),
            looked_at: 0,
        };
        let (input, mut out) = match out {
            Out::Caller(conn, heard) => {
                let (input, answers) = conn.sides();
                (Some(input), Lines::Caller(answers, heard))
            }
            Out::Kept(lines) => (None, Lines::Kept(lines)),
        };
        let feeds = async {
            if channel.write(frame).await.is_ok()
                && let Some(input) = input
            {
                copy_into(&channel, input).await;
                channel.close_write();
            }
        };
        let answers = async {
            while let Some(line) = answering.next().await {
                if !out.take(line).await {
                    return true;
                }
            }
            answering.completed
        };
        let completed = tokio::select! {
            completed = answers => completed,
            _ = async { tokio::join!(tells_limit, feeds, std::future::pending::<()>()) } => false,
        };
        match completed {
            true => Ok(()),
            false => {
                let mut message = format!("lost {home} during this call; it may have run");
                if let Some(notice) = self.home_update_notice_text(&home) {
                    message = format!("{message}; {notice}");
                }
                Err(HomeForwardError::Lost { home, message }.into())
            }
        }
    }

    /// Has the home run a command of the catalog.
    pub async fn forward_command(
        &self,
        ctx: &CancelCtx,
        caller: &Caller,
        name: &str,
        args: &str,
    ) -> Result<Then, Refusal> {
        if caller.client.is_some() {
            let why =
                "external client commands run only on the home daemon and cannot be forwarded";
            return Err(refuse(CODE_NOT_ALLOWED, why));
        }
        let given = |field: &String| (!field.is_empty()).then(|| field.clone());
        let args = match args {
            "" => None,
            args => Some(serde_json::from_str(args).map_err(|err| as_refusal(&err))?),
        };
        let message = RunCommandMessage {
            command: name.into(),
            args,
            session_id: given(&caller.session).map(attn_protocol::SessionID::new),
            profile_id: given(&caller.profile).map(attn_protocol::ProfileRef::new),
            caller_id: given(&caller.terminal).map(attn_protocol::TerminalID::new),
            directory: given(&caller.directory),
            git_environment: (!caller.git_environment.is_empty())
                .then(|| caller.git_environment.clone()),
            only_reads: caller.only_reads.then_some(true),
            ..RunCommandMessage::default()
        };
        let reply = self.home_reply(ctx, &caller.session, &message, name).await;
        let reply = reply.map_err(|err| home_forward_refusal(&*err))?;
        if reply.ok {
            let answer = Then::answer::<attn_foundation::command::HandlerError>(
                &reply.command_result.unwrap_or_default(),
            );
            return Ok(Then {
                shown_once: reply.command_shown_once.unwrap_or_default(),
                ..answer.map_err(|err| as_refusal(&*err))?
            });
        }
        Err(match reply.command_refusal {
            Some(refusal) => Refusal {
                code: refusal.code,
                message: refusal.message,
                fix: refusal.fix.unwrap_or_default(),
                arguments: false,
            },
            None => Refusal {
                code: REFUSAL_UNCLASSIFIED.into(),
                message: reply.error.unwrap_or_default(),
                ..Refusal::default()
            },
        })
    }

    /// Runs a socket command here for a caller on an outpost.
    async fn serve_forwarded(
        self: &Arc<Self>,
        bridge: &CancelCtx,
        session: Arc<BridgeSession>,
        incoming: NewChannel,
    ) {
        let request = match serde_json::from_slice::<ForwardRequest>(incoming.header()) {
            Ok(request) => request,
            Err(err) => return incoming.reject(RejectReason::Prohibited, err.to_string()),
        };
        let row = match self.known_machine(session.host()).await {
            Ok(row) => row,
            Err(err) => return incoming.reject(RejectReason::Prohibited, err.to_string()),
        };
        let (server, relay) = match UnixStream::pair() {
            Ok(pair) => pair,
            Err(err) => return incoming.reject(RejectReason::ResourceShortage, err.to_string()),
        };
        pausepoint::at(FORWARD_SOCKET_CREATED).await;
        let (channel, mut requests) = incoming.accept();
        let (ctx, ends) = bridge.with_cancel();
        let ctx = ctx.with_value(Arc::new(Origin {
            host: session.host().into(),
            name: row.name,
            caller: request.caller,
            caller_profile: request.caller_profile,
            session,
        }));
        let hears_limit = async {
            while let Some(request) = requests.recv().await {
                if request.name == FORWARD_CALL_LIMIT {
                    ends.cancel_cause(CtxError::Cause(call_limit()));
                }
                if request.want_reply {
                    request.reply(false);
                }
            }
        };
        let (mut answers, mut input) = relay.into_split();
        let feeds = async {
            let _ = bridge.wait(copy_out(&channel, &mut input)).await;
            drop(input);
        };
        let limits = Daemon::socket_limits();
        let serves = async {
            let returns = async {
                let _ = bridge.wait(copy_into(&channel, &mut answers)).await;
                drop(answers);
            };
            tokio::join!(
                socket::handle_connection(self, &ctx, server, &limits),
                returns
            );
            if bridge.err().is_none() {
                let _ = channel.ask(FORWARD_COMPLETE, &[]).await;
            }
        };
        tokio::select! {
            () = serves => {}
            _ = async { tokio::join!(hears_limit, feeds, std::future::pending::<()>()) } => {}
        }
        channel.close_write();
    }
}

enum Lines<'a> {
    Caller(socket::Answers<'a>, Option<&'a mut Vec<u8>>),
    Kept(&'a mut Vec<Vec<u8>>),
}

impl Lines<'_> {
    /// False when the caller has gone.
    async fn take(&mut self, line: Vec<u8>) -> bool {
        match self {
            Lines::Caller(answers, heard) => {
                if let Some(heard) = heard {
                    heard.extend_from_slice(&line);
                }
                answers.write(&line).await.is_ok()
            }
            Lines::Kept(lines) => {
                lines.push(line);
                true
            }
        }
    }
}
