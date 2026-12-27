//! The apps of a machine that dials its home: it hands their connections on, and the home serves them.

use std::io;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use attn_foundation::config;
use attn_links::bridge::{self, Channel, NewChannel, RejectReason, Requests};
use attn_links::messages::Credentials;
use attn_network::answers::serve_answers;
use attn_protocol::{ClientHelloMessage, Command, HomeUnreachableMessage};
use attn_rt::{CancelCtx, files, gojson, golang};
use futures_util::{SinkExt, StreamExt};
use hyper::body::Incoming;
use hyper::{Request, Response, StatusCode};
use hyper_util::rt::TokioIo;
use serde::Serialize;
use tokio::io::{AsyncWriteExt, DuplexStream};
use tokio::net::UnixStream;
use tokio::sync::{oneshot, watch};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;
use tokio_tungstenite::tungstenite::protocol::{CloseFrame, WebSocketConfig};
use tokio_util::sync::CancellationToken;

use super::awaited::home_name;
use super::bridge_socket::REFUSED;
use super::forward::{copy_into, copy_out};
use crate::daemon::websocket::{
    CLOSE_HANDSHAKE_WAIT, HttpBody, Reached, Socket, WsClient, http_error, ws_write_timeout,
};
use crate::daemon::{Daemon, End, Features};
use crate::home::{Answered, exit_for_move, home_move_result};

const APP_RELAY: &str = "attn-app";
const RELAYS_NOW: &str = "this machine now relays its apps to its home";
const HOME_CHANGED: &str = "the home's state changed";
const HELLO_FIRST: &str = "send client_hello first";
// The limit of nhooyr.io/websocket, the library Go uses, when nobody sets one.
const AWAY_READ_BYTES: usize = 32 << 10;
const RELAY_BUFFER: usize = 32 << 10;

gojson::from_json! {
    struct AwayCommand {
        cmd: String,
        request_id: String,
    }
}

/// An app on another machine, which this home serves.
pub struct AppRelay {
    pub machine: String,
    pub credentials: Credentials,
    upgraded: AtomicBool,
    served: CancellationToken,
}

impl AppRelay {
    /// The connection became a WebSocket, so it lasts until `end`.
    pub fn upgrade(&self) {
        self.upgraded.store(true, Ordering::Release);
    }

    pub fn end(&self) {
        self.served.cancel();
    }
}

pub fn register(f: &mut Features) {
    f.commands.by_connection("retry_home");
    f.bridge_channel(End::Home, APP_RELAY, |d, conn, incoming| async move {
        let Some(session) = d.machines.outposts.session_of(&conn) else {
            return super::bridge_session::reject(incoming, d.life.ended());
        };
        let machine = session.host().to_string();
        session.serve("appRelay", incoming, |ctx, incoming| async move {
            d.serve_relayed_app(&ctx, machine, incoming).await;
        });
    });
}

fn refused_by(why: &str) -> CloseFrame {
    CloseFrame {
        code: CloseCode::Policy,
        reason: why.to_string().into(),
    }
}

/// Why nothing more is said to an app whose home is away.
enum Away {
    /// It comes back at once, and finds what has changed.
    Again,
    Gone,
}

impl Daemon {
    /// The outpost whose app the client is, empty for this machine's.
    pub fn relayed_from(&self, client: &WsClient) -> String {
        let relay = client.relay.as_ref();
        relay.map(|relay| relay.machine.clone()).unwrap_or_default()
    }

    /// Hands a connection of this machine's app to the home. The app hears why when the home cannot take it.
    pub async fn relay_app_to_home(
        self: &Arc<Self>,
        request: Request<Incoming>,
    ) -> Response<HttpBody> {
        let changed = self.machines.outpost.changes();
        let Some(home) = self.home_bridge() else {
            return self.answer_away_from_home(request, changed, None);
        };
        let credentials = Credentials {
            client_token: self.client_token.clone(),
            browser_host_token: files::run(config::browser_host_token).await,
        };
        let header = serde_json::to_vec(&credentials).unwrap_or_default();
        match home.open(self.life.ctx(), APP_RELAY, &header).await {
            Ok((channel, requests)) => self.relay_request(request, channel, requests).await,
            Err(err) => self.answer_away_from_home(request, changed, Some(err)),
        }
    }

    async fn relay_request(
        self: &Arc<Self>,
        mut request: Request<Incoming>,
        channel: Channel,
        requests: Requests,
    ) -> Response<HttpBody> {
        use http_body_util::BodyExt;
        let failed = |why: String| {
            self.logf(&format!(
                "app relay: send the app's request to the home: {why}"
            ));
            http_error(StatusCode::BAD_GATEWAY, "the home did not answer")
        };
        let away = CancellationToken::new();
        let stream = self.stream_of(channel, requests, away.clone());
        let app = hyper::upgrade::on(&mut request);
        let (mut sender, conn) =
            match hyper::client::conn::http1::handshake(TokioIo::new(stream)).await {
                Ok(made) => made,
                Err(err) => return failed(err.to_string()),
            };
        self.life.go("relayApp", async move {
            let _ = conn.with_upgrades().await;
        });
        let mut answer = match sender.send_request(request).await {
            Ok(answer) => answer,
            Err(err) => return failed(err.to_string()),
        };
        if answer.status() == StatusCode::SWITCHING_PROTOCOLS {
            let home = hyper::upgrade::on(&mut answer);
            let ctx = self.life.ctx().clone();
            self.life.go("relayApp", async move {
                if let (Ok(app), Ok(home)) = (app.await, home.await) {
                    let relayed = relay_streams(TokioIo::new(app), TokioIo::new(home), &away);
                    let _ = ctx.wait(relayed).await;
                }
            });
        }
        answer.map(|body| body.map_err(Into::into).boxed_unsync())
    }

    /// The channel as a stream. `away` is cancelled once the other end has gone.
    fn stream_of(
        &self,
        channel: Channel,
        mut requests: Requests,
        away: CancellationToken,
    ) -> DuplexStream {
        let (near, far) = tokio::io::duplex(RELAY_BUFFER);
        let ctx = self.life.ctx().clone();
        self.life.go("relayApp", async move {
            let (mut reads, mut writes) = tokio::io::split(far);
            let up = async {
                copy_into(&channel, &mut reads).await;
                channel.close_write();
            };
            let down = async {
                copy_out(&channel, &mut writes).await;
                let _ = writes.shutdown().await;
            };
            let discards = async {
                while requests.recv().await.is_some() {}
                away.cancel();
            };
            let _ = ctx.wait(async { tokio::join!(up, down, discards) }).await;
        });
        near
    }

    /// Tells an app of this machine that its home is away, until that changes.
    fn answer_away_from_home(
        self: &Arc<Self>,
        mut request: Request<Incoming>,
        changed: watch::Receiver<()>,
        refused: Option<bridge::Error>,
    ) -> Response<HttpBody> {
        let limits = WebSocketConfig::default()
            .max_message_size(Some(AWAY_READ_BYTES))
            .max_frame_size(Some(AWAY_READ_BYTES));
        let (response, accepted) = match self.accept_websocket(&mut request, limits) {
            Ok(accepted) => accepted,
            Err(refusal) => return refusal,
        };
        let d = self.clone();
        self.life.go("relayApp", async move {
            let Some(mut socket) = accepted.await else {
                return;
            };
            let ctx = d.life.ctx().clone();
            let serves = d.serve_app_away_from_home(&mut socket, changed, refused);
            if let Ok(Some(goodbye)) = ctx.wait(serves).await {
                let closes = async {
                    let _ = socket.close(Some(goodbye)).await;
                    while let Some(Ok(_)) = socket.next().await {}
                };
                #[expect(clippy::disallowed_methods, reason = "it limits a socket")]
                let _ = tokio::time::timeout(CLOSE_HANDSHAKE_WAIT, closes).await;
            }
        });
        response
    }

    /// Gives the frame to close with. None when the app has gone.
    async fn serve_app_away_from_home(
        self: &Arc<Self>,
        socket: &mut Socket,
        mut changed: watch::Receiver<()>,
        refused: Option<bridge::Error>,
    ) -> Option<CloseFrame> {
        let hello = serde_json::from_str::<ClientHelloMessage>(&next_text(socket).await?).ok();
        let Some(hello) = hello.filter(|hello| hello.cmd == ClientHelloMessage::CMD) else {
            return Some(refused_by(HELLO_FIRST));
        };
        if let Some(refusal) = self.hello_refusal(None, &hello) {
            say(socket, &refusal).await?;
            return Some(refused_by("unauthorized_client"));
        }
        say(socket, &self.home_unreachable_message(refused.as_ref())).await?;
        let ends = tokio::select! {
            changed = changed.changed() => match changed {
                Ok(()) => Away::Again,
                Err(_) => Away::Gone,
            },
            ends = self.hear_app_away_from_home(socket) => ends,
        };
        match ends {
            Away::Again => Some(CloseFrame {
                code: CloseCode::Again,
                reason: HOME_CHANGED.into(),
            }),
            Away::Gone => None,
        }
    }

    async fn hear_app_away_from_home(self: &Arc<Self>, socket: &mut Socket) -> Away {
        while let Some(text) = next_text(socket).await {
            let Ok(asked) = serde_json::from_str::<AwayCommand>(&text) else {
                continue;
            };
            match asked.cmd.as_str() {
                "retry_home" => {
                    self.redial_home();
                    return Away::Again;
                }
                "home_move_status" => {
                    let status = self.home_move_status().await;
                    say(socket, &home_move_result(asked.request_id, status)).await;
                }
                "home_move_rollback" => {
                    let (told, answered) = oneshot::channel();
                    let moved = self.roll_back_whatever_becomes_of_the_app(answered).await;
                    let moved = moved.map(|answer| answer.home_move);
                    say(socket, &home_move_result(asked.request_id, moved)).await;
                    drop(told);
                }
                _ => {}
            }
        }
        Away::Gone
    }

    /// A rollback that ends this process does so once the app has its answer, or has gone and dropped `answered`'s sender.
    async fn roll_back_whatever_becomes_of_the_app(
        self: &Arc<Self>,
        answered: oneshot::Receiver<()>,
    ) -> Answered {
        let (tell, told) = oneshot::channel();
        let d = self.clone();
        self.life.go("rollBackHomeMove", async move {
            let moved = d.roll_back_home_move(d.life.ctx()).await;
            let exits = moved.as_ref().is_ok_and(|answer| answer.exits);
            let _ = tell.send(moved);
            if exits {
                let _ = answered.await;
                exit_for_move();
            }
        });
        told.await
            .unwrap_or_else(|_| Err("attn is stopping".into()))
    }

    fn home_unreachable_message(&self, refused: Option<&bridge::Error>) -> HomeUnreachableMessage {
        let shown = self.machines.outpost.shown();
        let given = |text: String| Some(text).filter(|text| !text.is_empty());
        let (state, reason, refusal) = match refused {
            Some(err) => {
                let reason = match err.call_rejected() {
                    Some(rejected) => rejected.reason.clone(),
                    None => err.to_string(),
                };
                (REFUSED.to_string(), given(reason), None)
            }
            None => {
                let refusal = given(shown.refusal).filter(|_| shown.state == REFUSED);
                (shown.state, given(shown.last_error), refusal)
            }
        };
        HomeUnreachableMessage {
            home: home_name(&self.enrollment_status()),
            reason,
            refusal,
            state,
            ..HomeUnreachableMessage::new()
        }
    }

    /// Hangs up on the apps that this machine served itself, so that they come back and are relayed.
    pub fn send_local_apps_to_home(&self) {
        #[expect(
            clippy::disallowed_methods,
            reason = "it hangs up on every app and sends none of them a message"
        )]
        let clients = self.hub.clients();
        for client in clients {
            if !client.machine_link
                && client.close_send_channel_with_status(CloseCode::Again, RELAYS_NOW)
            {
                self.hang_up(&client, CloseCode::Again, RELAYS_NOW);
            }
        }
    }

    /// Serves an app that runs on an outpost, as one of this home's own.
    #[expect(clippy::disallowed_methods, reason = "it limits a socket")]
    async fn serve_relayed_app(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        machine: String,
        incoming: NewChannel,
    ) {
        let credentials = serde_json::from_slice::<Credentials>(incoming.header());
        let credentials = match credentials {
            Ok(credentials) if !credentials.client_token.is_empty() => credentials,
            _ => {
                let why = "an app relay carries the app machine's client token";
                return incoming.reject(RejectReason::Prohibited, why);
            }
        };
        let (served, relay) = match UnixStream::pair() {
            Ok(pair) => pair,
            Err(err) => return incoming.reject(RejectReason::ResourceShortage, err.to_string()),
        };
        let (channel, mut requests) = incoming.accept();
        let relayed = Arc::new(AppRelay {
            machine,
            credentials,
            upgraded: AtomicBool::default(),
            served: CancellationToken::new(),
        });
        let (mut reads, mut writes) = relay.into_split();
        let receives = async {
            copy_out(&channel, &mut writes).await;
            let _ = writes.shutdown().await;
        };
        let sends = copy_into(&channel, &mut reads);
        let serves = async {
            self.serve_relayed_stream(served, relayed.clone()).await;
            if relayed.upgraded.load(Ordering::Acquire) {
                relayed.served.cancelled().await;
            }
            tokio::time::sleep(ws_write_timeout()).await;
        };
        let discards = async { while requests.recv().await.is_some() {} };
        let _ = ctx
            .wait(async {
                tokio::select! {
                    () = sends => {}
                    () = serves => {}
                    _ = async { tokio::join!(receives, discards, std::future::pending::<()>()) } => {}
                }
            })
            .await;
    }

    async fn serve_relayed_stream(self: &Arc<Self>, served: UnixStream, relay: Arc<AppRelay>) {
        use std::os::fd::AsFd;
        let reached = Reached {
            peer: APP_RELAY.into(),
            raw: Arc::new(served.as_fd().try_clone_to_owned().ok()),
            relay: Some(relay),
        };
        serve_answers(served, |request| {
            let (d, reached) = (self.clone(), reached.clone());
            async move { d.serve_websocket(request, reached, false).await }
        })
        .await;
    }
}

/// Both directions until the home has said all. An app that does not read holds the end up only for so long.
#[expect(clippy::disallowed_methods, reason = "it limits a socket")]
async fn relay_streams<A, H>(mut app: A, mut home: H, away: &CancellationToken)
where
    A: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
    H: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    let (mut app_reads, mut app_writes) = tokio::io::split(&mut app);
    let (mut home_reads, mut home_writes) = tokio::io::split(&mut home);
    let up = async {
        let _: io::Result<u64> = tokio::io::copy(&mut app_reads, &mut home_writes).await;
        let _ = home_writes.shutdown().await;
        std::future::pending::<()>().await;
    };
    let stuck = async {
        away.cancelled().await;
        tokio::time::sleep(ws_write_timeout()).await;
    };
    tokio::select! {
        _ = tokio::io::copy(&mut home_reads, &mut app_writes) => {}
        () = up => {}
        () = stuck => {}
    }
    let _ = app_writes.shutdown().await;
}

/// The next message of the app. None once it has gone.
async fn next_text(socket: &mut Socket) -> Option<String> {
    loop {
        match socket.next().await?.ok()? {
            Message::Text(text) => return Some(text.to_string()),
            Message::Binary(data) => return Some(golang::tolerant_text(&data).into_owned()),
            Message::Close(_) => return None,
            _ => {}
        }
    }
}

/// None when the app does not take it in time.
#[expect(clippy::disallowed_methods, reason = "it limits a socket")]
async fn say(socket: &mut Socket, message: &impl Serialize) -> Option<()> {
    let text = serde_json::to_string(message).ok()?;
    let sent = socket.send(Message::Text(text.into()));
    tokio::time::timeout(ws_write_timeout(), sent)
        .await
        .ok()?
        .ok()
}
