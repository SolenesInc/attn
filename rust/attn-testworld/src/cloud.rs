use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::thread;

use base64::Engine;
use base64::prelude::BASE64_URL_SAFE_NO_PAD;
use parking_lot::Mutex;
use tungstenite::handshake::server::{Request, Response};
use tungstenite::protocol::{Role, WebSocketConfig};
use tungstenite::{Message, WebSocket};

pub(crate) const ENVELOPE_VERSION: u8 = 1;
pub(crate) const FRAME_CHALLENGE: u8 = 1;
pub(crate) const FRAME_AUTH: u8 = 2;
pub(crate) const FRAME_READY: u8 = 3;
pub(crate) const FRAME_OPEN: u8 = 4;
pub(crate) const FRAME_DATA: u8 = 5;
pub(crate) const FRAME_CLOSE: u8 = 6;
pub(crate) const FRAME_ALLOWLIST: u8 = 7;
pub(crate) const FRAME_PRESENCE: u8 = 8;

pub(crate) fn encode_frame(kind: u8, conn_id: u32, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(6 + payload.len());
    out.push(ENVELOPE_VERSION);
    out.push(kind);
    out.extend_from_slice(&conn_id.to_be_bytes());
    out.extend_from_slice(payload);
    out
}

pub(crate) fn decode_frame(data: &[u8]) -> Option<(u8, u32, &[u8])> {
    let &[version, kind, a, b, c, d, ref payload @ ..] = data else {
        return None;
    };
    (version == ENVELOPE_VERSION).then_some((kind, u32::from_be_bytes([a, b, c, d]), payload))
}

type Out = Arc<Mutex<WebSocket<TcpStream>>>;

#[derive(Default)]
struct State {
    home: Option<Out>,
    phones: HashMap<u32, Out>,
}

/// Stand-in Cloud Relay that registers one home and relays frames between the home and paired phones.
pub(crate) struct Cloud {
    url: String,
    stopped: Arc<AtomicBool>,
    state: Arc<Mutex<State>>,
}

impl Cloud {
    pub(crate) fn start() -> Cloud {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let stopped = Arc::new(AtomicBool::new(false));
        let state = Arc::new(Mutex::new(State::default()));
        let next_conn = Arc::new(AtomicU32::new(1));
        let (flag, shared) = (stopped.clone(), state.clone());
        thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                if flag.load(Ordering::Acquire) {
                    return;
                }
                let (shared, next_conn) = (shared.clone(), next_conn.clone());
                thread::spawn(move || serve(stream, shared, next_conn));
            }
        });
        Cloud {
            url: format!("http://{addr}"),
            stopped,
            state,
        }
    }

    pub(crate) fn url(&self) -> String {
        self.url.clone()
    }
}

impl Drop for Cloud {
    fn drop(&mut self) {
        self.stopped.store(true, Ordering::Release);
        let addr = self.url.strip_prefix("http://").unwrap();
        let _ = TcpStream::connect(addr);
        let state = self.state.lock();
        if let Some(home) = &state.home {
            let _ = home.lock().close(None);
        }
        for phone in state.phones.values() {
            let _ = phone.lock().close(None);
        }
    }
}

fn serve(mut stream: TcpStream, state: Arc<Mutex<State>>, next_conn: Arc<AtomicU32>) {
    let mut head = [0u8; 512];
    let n = match stream.peek(&mut head) {
        Ok(n) if n > 0 => n,
        _ => return,
    };
    let line = std::str::from_utf8(&head[..n])
        .unwrap_or_default()
        .lines()
        .next()
        .unwrap_or_default();
    if line.starts_with("GET /v1/version ") {
        drain_http_request(&mut stream);
        write_json(&mut stream, r#"{"push_silent":true}"#);
        return;
    }
    if line.starts_with("POST /v1/homes ") {
        drain_http_request(&mut stream);
        write_json(&mut stream, r#"{"home_id":"home-1"}"#);
        return;
    }
    let mut path = String::new();
    let limits = WebSocketConfig::default()
        .max_message_size(None)
        .max_frame_size(None);
    let writing = match stream.try_clone() {
        Ok(clone) => clone,
        Err(_) => return,
    };
    let mut reading = match tungstenite::accept_hdr_with_config(
        stream,
        |req: &Request, resp: Response| {
            path = req.uri().to_string();
            Ok(resp)
        },
        Some(limits),
    ) {
        Ok(ws) => ws,
        Err(_) => return,
    };
    let out = Arc::new(Mutex::new(WebSocket::from_raw_socket(
        writing,
        Role::Server,
        None,
    )));
    if path.ends_with("/home") {
        serve_home(&mut reading, out, state);
    } else if let Some((_, query)) = path.split_once("device_sign_pub=") {
        let encoded = query.split('&').next().unwrap_or_default();
        let Ok(sign_pub) = BASE64_URL_SAFE_NO_PAD.decode(encoded) else {
            return;
        };
        let conn_id = next_conn.fetch_add(1, Ordering::Relaxed);
        serve_phone(&mut reading, out, state, conn_id, sign_pub);
    }
}

fn serve_home(reading: &mut WebSocket<TcpStream>, out: Out, state: Arc<Mutex<State>>) {
    let challenge = [7u8; 32];
    if send_frame(&out, FRAME_CHALLENGE, 0, &challenge).is_err() {
        return;
    }
    let Some((FRAME_AUTH, _, _)) = read_binary(reading) else {
        return;
    };
    state.lock().home = Some(out.clone());
    if send_frame(&out, FRAME_READY, 0, &[]).is_err() {
        return;
    }
    while let Ok(msg) = reading.read() {
        match msg {
            Message::Binary(data) => {
                let Some((kind, conn_id, payload)) = decode_frame(&data) else {
                    continue;
                };
                match kind {
                    FRAME_ALLOWLIST => {
                        let _ = send_frame(&out, FRAME_ALLOWLIST, 0, &[]);
                    }
                    FRAME_DATA => {
                        let phone = state.lock().phones.get(&conn_id).cloned();
                        if let Some(phone) = phone {
                            let _ = send_frame(&phone, FRAME_DATA, conn_id, payload);
                        }
                    }
                    FRAME_CLOSE => {
                        if let Some(phone) = state.lock().phones.remove(&conn_id) {
                            let _ = phone.lock().close(None);
                        }
                    }
                    _ => {}
                }
            }
            Message::Text(text) if text.as_str() == "ping" => {
                let _ = out.lock().send(Message::text("pong"));
            }
            Message::Close(_) => break,
            _ => {}
        }
    }
}

fn serve_phone(
    reading: &mut WebSocket<TcpStream>,
    out: Out,
    state: Arc<Mutex<State>>,
    conn_id: u32,
    sign_pub: Vec<u8>,
) {
    let challenge = [9u8; 32];
    if send_frame(&out, FRAME_CHALLENGE, 0, &challenge).is_err() {
        return;
    }
    let Some((FRAME_AUTH, _, _)) = read_binary(reading) else {
        return;
    };
    let home = {
        let mut locked = state.lock();
        locked.phones.insert(conn_id, out.clone());
        locked.home.clone()
    };
    if send_frame(&out, FRAME_READY, conn_id, &[]).is_err() {
        state.lock().phones.remove(&conn_id);
        return;
    }
    if let Some(home) = &home {
        let _ = send_frame(home, FRAME_OPEN, conn_id, &sign_pub);
    }
    while let Ok(msg) = reading.read() {
        match msg {
            Message::Binary(data) => {
                let Some((FRAME_DATA, _, payload)) = decode_frame(&data) else {
                    continue;
                };
                let home = state.lock().home.clone();
                if let Some(home) = home {
                    let _ = send_frame(&home, FRAME_DATA, conn_id, payload);
                }
            }
            Message::Close(_) => break,
            _ => {}
        }
    }
    state.lock().phones.remove(&conn_id);
    if let Some(home) = state.lock().home.clone() {
        let _ = send_frame(&home, FRAME_CLOSE, conn_id, &[]);
    }
}

fn send_frame(out: &Out, kind: u8, conn_id: u32, payload: &[u8]) -> Result<(), tungstenite::Error> {
    out.lock()
        .send(Message::Binary(encode_frame(kind, conn_id, payload).into()))
}

fn read_binary(reading: &mut WebSocket<TcpStream>) -> Option<(u8, u32, Vec<u8>)> {
    loop {
        match reading.read().ok()? {
            Message::Binary(data) => {
                let (kind, conn_id, payload) = decode_frame(&data)?;
                return Some((kind, conn_id, payload.to_vec()));
            }
            Message::Close(_) => return None,
            _ => {}
        }
    }
}

fn drain_http_request(stream: &mut TcpStream) {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 1024];
    let header_end = loop {
        let Ok(n) = stream.read(&mut chunk) else {
            return;
        };
        if n == 0 {
            return;
        }
        buf.extend_from_slice(&chunk[..n]);
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos + 4;
        }
    };
    let headers = String::from_utf8_lossy(&buf[..header_end]);
    let content_len: usize = headers
        .lines()
        .find_map(|line| {
            let (k, v) = line.split_once(':')?;
            k.eq_ignore_ascii_case("content-length")
                .then(|| v.trim().parse().ok())?
        })
        .unwrap_or(0);
    let mut have = buf.len() - header_end;
    while have < content_len {
        let Ok(n) = stream.read(&mut chunk) else {
            return;
        };
        if n == 0 {
            return;
        }
        have += n;
    }
}

fn write_json(stream: &mut TcpStream, body: &str) {
    let response = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.write_all(response.as_bytes());
    let _ = stream.flush();
}
