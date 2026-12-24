use attn_rt::golang::tolerant_text;
use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use bytes::Bytes;
use futures_util::{SinkExt, StreamExt};
use reqwest::header::{
    CONNECTION, CONTENT_TYPE, SEC_WEBSOCKET_ACCEPT, SEC_WEBSOCKET_KEY, SEC_WEBSOCKET_VERSION,
    UPGRADE,
};
use reqwest::{Client, Response, StatusCode, Upgraded};
use serde::Serialize;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::handshake::derive_accept_key;
use tokio_tungstenite::tungstenite::protocol::{CloseFrame, Role, WebSocketConfig};
use tokio_tungstenite::tungstenite::{Error as SocketError, Message};

use super::{Identity, b64};
use crate::http::{innermost, read_up_to, status_line, unanswered};
use crate::json::{self, record};

const ENVELOPE_VERSION: u8 = 1;

pub(super) const FRAME_CHALLENGE: u8 = 1;
pub(super) const FRAME_AUTH: u8 = 2;
pub(super) const FRAME_READY: u8 = 3;
pub(super) const FRAME_OPEN: u8 = 4;
pub(super) const FRAME_DATA: u8 = 5;
pub(super) const FRAME_CLOSE: u8 = 6;
pub(super) const FRAME_ALLOWLIST: u8 = 7;
pub(super) const FRAME_PRESENCE: u8 = 8;
pub(super) const FRAME_ERROR: u8 = 9;
pub(super) const FRAME_PUSH: u8 = 10;

pub(super) const ENVELOPE_HEADER: usize = 6;

/// The home's cap on one frame, from the wire contract. It keeps a frame inside one Noise message (65,535 bytes).
pub(super) const MAX_CLOUD_RELAY_FRAME: usize = 64 << 10;

/// What the home reads of an answer that is only ever a few hundred bytes.
const MAX_ANSWER: usize = 4096;

const CLOSE_REPLACED: u16 = 4409;

pub(super) type Socket = WebSocketStream<Upgraded>;

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Frame {
    pub kind: u8,
    pub conn_id: u32,
    pub payload: Bytes,
}

pub(super) fn encode_frame(kind: u8, conn_id: u32, payload: &[u8]) -> Bytes {
    [
        &[ENVELOPE_VERSION, kind][..],
        &conn_id.to_be_bytes(),
        payload,
    ]
    .concat()
    .into()
}

pub(super) fn decode_frame(data: &Bytes) -> Result<Frame, String> {
    let &[version, kind, a, b, c, d, ..] = &data[..] else {
        let held = data.len();
        return Err(format!(
            "the Cloud Relay sent a {held}-byte frame; an envelope is at least {ENVELOPE_HEADER} bytes"
        ));
    };
    if version != ENVELOPE_VERSION {
        return Err(format!(
            "the Cloud Relay sent envelope version {version}; this home speaks {ENVELOPE_VERSION}"
        ));
    }
    Ok(Frame {
        kind,
        conn_id: u32::from_be_bytes([a, b, c, d]),
        payload: data.slice(ENVELOPE_HEADER..),
    })
}

record! {
    CloudError {
        code: String = "code",
        message: String = "message",
    }

    CloudRefusal {
        error: CloudError = "error",
    }

    RelayVersion {
        push_silent: bool = "push_silent",
    }

    Registered {
        home_id: String = "home_id",
    }
}

async fn read_cloud_error(mut answer: Response) -> String {
    let raw = read_up_to(&mut answer, MAX_ANSWER)
        .await
        .unwrap_or_default();
    let refusal: CloudRefusal = json::read_object(&raw).unwrap_or_default();
    let CloudError { code, message } = refusal.error;
    if code.is_empty() {
        let raw = tolerant_text(&raw);
        return format!(
            "the Cloud answered {}: {}",
            status_line(&answer),
            raw.trim()
        );
    }
    format!(
        "the Cloud answered {} {code}: {message}",
        answer.status().as_u16()
    )
}

/// Whether the Cloud Relay carries silent pushes.
pub(super) async fn fetch_push_silent(client: &Client, cloud_url: &str) -> Result<bool, String> {
    let url = format!("{cloud_url}/v1/version");
    let sent = client.get(&url).send().await;
    let mut answer = sent.map_err(|err| unanswered("Get", &url, &err))?;
    if answer.status() != StatusCode::OK {
        return Err(read_cloud_error(answer).await);
    }
    let raw = read_up_to(&mut answer, MAX_ANSWER).await?;
    let version: RelayVersion = json::read_object(&raw)?;
    Ok(version.push_silent)
}

#[derive(Serialize)]
struct Registering<'a> {
    home_sign_pub: &'a str,
    name: &'a str,
    sig: String,
}

/// The id that Attn Cloud gives this home.
pub(super) async fn register(
    client: &Client,
    cloud_url: &str,
    identity: &Identity,
    name: &str,
) -> Result<String, String> {
    let public = b64(&identity.sign_pub());
    let signed = format!("attn-cloud/v1 register\n{public}\n{name}");
    let body = json::write(&Registering {
        home_sign_pub: &public,
        name,
        sig: b64(&identity.sign(signed.as_bytes())),
    })?;
    let url = format!("{cloud_url}/v1/homes");
    let asked = client.post(&url).header(CONTENT_TYPE, "application/json");
    let answer = asked.body(body).send().await.map_err(|err| {
        let why = unanswered("Post", &url, &err);
        format!("registering with Attn Cloud at {cloud_url}: {why}")
    })?;
    if answer.status() != StatusCode::OK {
        return Err(read_cloud_error(answer).await);
    }
    let raw = answer.bytes().await.unwrap_or_default();
    let registered: Registered = json::read_object(&raw).unwrap_or_default();
    if registered.home_id.is_empty() {
        return Err(format!(
            "the Cloud at {cloud_url} answered registration without a home_id"
        ));
    }
    Ok(registered.home_id)
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum DialError {
    UnknownHome,
    Failed(String),
}

impl From<String> for DialError {
    fn from(why: String) -> DialError {
        DialError::Failed(why)
    }
}

/// Opens the home's connection and proves the home's identity on it.
pub(super) async fn dial_home(
    client: &Client,
    cloud_url: &str,
    identity: &Identity,
    home_id: &str,
) -> Result<Socket, DialError> {
    let url = format!("{cloud_url}/v1/homes/{home_id}/home");
    let mut socket = open_socket(client, &url).await?;
    let challenge = read_frame(&mut socket).await?;
    if challenge.kind != FRAME_CHALLENGE {
        let kind = challenge.kind;
        let why = format!("the Cloud Relay sent frame type {kind} before its challenge");
        return Err(why.into());
    }
    let signed = [
        format!("attn-cloud/v1 auth home\n{home_id}\n").as_bytes(),
        &challenge.payload,
    ]
    .concat();
    let auth = encode_frame(FRAME_AUTH, 0, &identity.sign(&signed));
    let sent = socket.send(Message::Binary(auth)).await;
    sent.map_err(|err| socket_error(&err))?;
    let ready = read_frame(&mut socket).await?;
    if ready.kind != FRAME_READY {
        let kind = ready.kind;
        let why = format!("the Cloud Relay answered auth with frame type {kind}, want ready");
        return Err(why.into());
    }
    Ok(socket)
}

/// Asks for a WebSocket over the client, so it goes through the proxies and the certificates of every other request.
async fn open_socket(client: &Client, url: &str) -> Result<Socket, DialError> {
    let failed = |why: String| {
        let at = url.strip_prefix("http").unwrap_or(url);
        DialError::Failed(format!("dialing the Cloud Relay at ws{at}: {why}"))
    };
    let key = BASE64_STANDARD.encode(attn_rt::random::bytes(16));
    let asked = client
        .get(url)
        .header(CONNECTION, "Upgrade")
        .header(UPGRADE, "websocket")
        .header(SEC_WEBSOCKET_VERSION, "13")
        .header(SEC_WEBSOCKET_KEY, &key);
    let answer = asked.send().await;
    let answer = answer.map_err(|err| failed(unanswered("Get", url, &err)))?;
    match answer.status() {
        StatusCode::SWITCHING_PROTOCOLS => {}
        StatusCode::NOT_FOUND => return Err(DialError::UnknownHome),
        status => {
            let status = status.as_u16();
            return Err(failed(format!(
                "expected handshake response status code 101 but got {status}"
            )));
        }
    }
    let accepted = answer.headers().get(SEC_WEBSOCKET_ACCEPT);
    if accepted.is_none_or(|accepted| accepted != &derive_accept_key(key.as_bytes())) {
        return Err(failed(
            "the answer accepts another Sec-WebSocket-Key".into(),
        ));
    }
    let upgraded = answer.upgrade().await;
    let upgraded = upgraded.map_err(|err| failed(innermost(&err)))?;
    let limits = WebSocketConfig::default()
        .max_message_size(Some(MAX_CLOUD_RELAY_FRAME))
        .max_frame_size(Some(MAX_CLOUD_RELAY_FRAME));
    Ok(WebSocketStream::from_raw_socket(upgraded, Role::Client, Some(limits)).await)
}

async fn read_frame(socket: &mut Socket) -> Result<Frame, String> {
    loop {
        if let Message::Binary(data) = read_message(socket.next().await)? {
            return decode_frame(&data);
        }
    }
}

/// A message, or why the connection carries no more of them.
pub(super) fn read_message(next: Option<Result<Message, SocketError>>) -> Result<Message, String> {
    match next {
        None => Err("the Cloud Relay's connection has ended".into()),
        Some(Err(err)) => Err(socket_error(&err)),
        Some(Ok(Message::Close(frame))) => Err(closed(frame)),
        Some(Ok(message)) => Ok(message),
    }
}

fn closed(frame: Option<CloseFrame>) -> String {
    match frame {
        None => "the Cloud Relay closed the connection".into(),
        Some(frame) if u16::from(frame.code) == CLOSE_REPLACED => {
            "another attn daemon with this home's identity connected to the Cloud Relay; two daemons share one data directory's cloud keys".into()
        }
        Some(CloseFrame { code, reason }) => {
            let code = u16::from(code);
            format!("the Cloud Relay closed the connection with status {code}: {reason}")
        }
    }
}

pub(super) fn socket_error(err: &SocketError) -> String {
    innermost(err)
}

#[derive(Serialize)]
pub(super) struct Allowlist {
    #[serde(rename = "devices")]
    pub phones: Vec<String>,
    pub pairings: Vec<PairingWindow>,
}

#[derive(Serialize)]
pub(super) struct PairingWindow {
    pub token_hash: String,
    pub until: i64,
}
