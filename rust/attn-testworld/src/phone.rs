use std::collections::{HashMap, VecDeque};
use std::net::TcpStream;
use std::sync::Arc;
use std::thread;

use attn_foundation::protocol::{CourierFrame, FRAME_COURIER, FRAME_PART};
use attn_protocol::{
    ChatStopTarget, PhonePairBeginMessage, PhonePairBeginResultMessage, PhonesGetMessage,
    PhonesUpdatedMessage,
};
use base64::Engine;
use base64::prelude::BASE64_URL_SAFE_NO_PAD;
use ed25519_dalek::{Signer, SigningKey};
use hkdf::Hkdf;
use ml_kem::kem::{Decapsulate, Kem};
use ml_kem::{Ciphertext, KeyExport, MlKem768};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::Sha256;
use snow::{Builder, TransportState};
use tungstenite::protocol::{Role, WebSocketConfig};
use tungstenite::{Message, WebSocket};
use uuid::Uuid;

use crate::cloud::{
    FRAME_AUTH, FRAME_CHALLENGE, FRAME_DATA, FRAME_PRESENCE, FRAME_READY, decode_frame,
    encode_frame,
};
use crate::watched::Watched;
use crate::{App, ChatScreen, World};

const API_VERSION: i64 = 71;
const HANDSHAKE_PAIR: u8 = 4;
const PSK_PATTERN: &str = "Noise_IKpsk2_25519_ChaChaPoly_SHA256";
const MLKEM_CT_BYTES: usize = 1088;

#[derive(Deserialize)]
struct PhoneQr {
    home_id: String,
    home_noise_pub: String,
    pairing_id: String,
    secret: String,
}

#[derive(Default)]
struct Received {
    events: Vec<Event>,
    courier_frames: HashMap<String, VecDeque<Vec<u8>>>,
    closed: Option<String>,
}

struct Event {
    kind: String,
    value: Value,
    taken: bool,
}

/// A paired phone speaking Home Gateway through the stand-in Cloud Relay.
#[derive(Clone)]
pub struct Phone {
    conn_id: u32,
    out: Arc<Mutex<(WebSocket<TcpStream>, TransportState)>>,
    received: Arc<Watched<Received>>,
}

impl World {
    /// Pairs and welcomes a phone on the app's selected profile through the world's Cloud Relay stand-in.
    pub fn phone(&mut self, app: &App) -> Phone {
        self.phone_of_api(app, API_VERSION)
    }

    /// A phone whose app speaks Home Gateway `api`.
    pub fn phone_of_api(&mut self, app: &App, api: i64) -> Phone {
        let cloud_url = self
            .cloud_url()
            .expect("World::with_cloud is needed before pairing a phone");
        app.set("phone_access_enabled", "true");
        let trusted = self.trusted_app_on(&app.selected_profile());
        let profile_id = app
            .initial
            .selected_profile_id
            .clone()
            .expect("selected profile");
        trusted.request(
            &PhonesGetMessage::new(),
            "phones_updated",
            |m: &PhonesUpdatedMessage| m.link.state == attn_protocol::PhoneLinkState::Connected,
        );
        let request_id = Uuid::new_v4().to_string();
        let begun: PhonePairBeginResultMessage = trusted.request(
            &PhonePairBeginMessage {
                request_id: request_id.clone(),
                profile_id,
                ..PhonePairBeginMessage::new()
            },
            "phone_pair_begin_result",
            |m: &PhonePairBeginResultMessage| m.request_id == request_id,
        );
        assert!(begun.success, "phone_pair_begin: {:?}", begun.error);
        let qr: PhoneQr = serde_json::from_str(&begun.pairing_code.unwrap().qr).unwrap();
        let phone = Phone::pair(&cloud_url, &qr);
        phone.send(&json!({"cmd": "hello", "api": api}));
        phone.await_event("welcome", |_| true);
        phone
    }
}

impl Phone {
    fn pair(cloud_url: &str, qr: &PhoneQr) -> Phone {
        let seed = Uuid::new_v4().into_bytes();
        let mut sign_seed = [0u8; 32];
        sign_seed[..16].copy_from_slice(&seed);
        sign_seed[16..].copy_from_slice(&Uuid::new_v4().into_bytes());
        let sign = SigningKey::from_bytes(&sign_seed);
        let sign_pub = sign.verifying_key().to_bytes();
        let qr_secret = BASE64_URL_SAFE_NO_PAD.decode(&qr.secret).unwrap();
        let home_noise_pub = BASE64_URL_SAFE_NO_PAD.decode(&qr.home_noise_pub).unwrap();

        let ws_base = cloud_url.replacen("http://", "ws://", 1);
        let url = format!(
            "{ws_base}/v1/homes/{}/device?device_sign_pub={}",
            qr.home_id,
            BASE64_URL_SAFE_NO_PAD.encode(sign_pub)
        );
        let addr = cloud_url.strip_prefix("http://").unwrap();
        let stream = TcpStream::connect(addr).unwrap();
        let writing = stream.try_clone().unwrap();
        let limits = WebSocketConfig::default()
            .max_message_size(None)
            .max_frame_size(None);
        let (mut reading, _) =
            tungstenite::client::client_with_config(url, stream, Some(limits)).unwrap();
        let mut out_ws = WebSocket::from_raw_socket(writing, Role::Client, None);

        let (FRAME_CHALLENGE, _, challenge) = read_frame(&mut reading) else {
            panic!("phone: expected challenge frame");
        };
        let mut to_sign = format!("attn-cloud/v1 auth device\n{}\n", qr.home_id).into_bytes();
        to_sign.extend_from_slice(&challenge);
        let mut auth = sign.sign(&to_sign).to_bytes().to_vec();
        auth.extend_from_slice(&hkdf_32(&qr_secret, b"attn-cloud/v1 relay token"));
        out_ws
            .send(Message::Binary(encode_frame(FRAME_AUTH, 0, &auth).into()))
            .unwrap();
        let conn_id = loop {
            match read_frame(&mut reading) {
                (FRAME_READY, id, _) => break id,
                (FRAME_PRESENCE, _, _) => continue,
                (kind, _, _) => panic!("phone: unexpected frame {kind} while awaiting ready"),
            }
        };

        let noise_kp = Builder::new(PSK_PATTERN.parse().unwrap())
            .generate_keypair()
            .unwrap();
        let (dk, ek) = MlKem768::generate_keypair();
        let prologue = [&b"attn-cloud/v1 noise\n"[..], &sign_pub[..]].concat();
        let mut hs = Builder::new(PSK_PATTERN.parse().unwrap())
            .local_private_key(&noise_kp.private)
            .unwrap()
            .remote_public_key(&home_noise_pub)
            .unwrap()
            .prologue(&prologue)
            .unwrap()
            .build_initiator()
            .unwrap();
        let first = json!({
            "pairing_id": qr.pairing_id,
            "device_name": "phone",
            "mlkem_ek": BASE64_URL_SAFE_NO_PAD.encode(ek.to_bytes()),
        })
        .to_string();
        let mut msg1 = vec![0u8; first.len() + 256];
        let n = hs.write_message(first.as_bytes(), &mut msg1).unwrap();
        msg1.truncate(n);
        let mut frame1 = Vec::with_capacity(1 + msg1.len());
        frame1.push(HANDSHAKE_PAIR);
        frame1.extend_from_slice(&msg1);
        out_ws
            .send(Message::Binary(
                encode_frame(FRAME_DATA, conn_id, &frame1).into(),
            ))
            .unwrap();

        let reply = loop {
            match read_frame(&mut reading) {
                (FRAME_DATA, _, payload) => break payload,
                (FRAME_PRESENCE, _, _) => continue,
                (kind, _, _) => panic!("phone: unexpected frame {kind} during handshake"),
            }
        };
        assert!(
            reply.len() >= MLKEM_CT_BYTES,
            "home refused pairing handshake ({} bytes)",
            reply.len()
        );
        let ct: Ciphertext<MlKem768> = reply[..MLKEM_CT_BYTES].try_into().unwrap();
        let shared = dk.decapsulate(&ct);
        let psk = hkdf_32(
            &[&shared[..], &qr_secret[..]].concat(),
            b"attn-cloud/v1 noise psk",
        );
        hs.set_psk(2, &psk).unwrap();
        let mut ignored = vec![0u8; reply.len()];
        hs.read_message(&reply[MLKEM_CT_BYTES..], &mut ignored)
            .unwrap();
        let transport = hs.into_transport_mode().unwrap();

        let out = Arc::new(Mutex::new((out_ws, transport)));
        let received = Arc::new(Watched::<Received>::default());
        let (reader_out, told) = (out.clone(), received.clone());
        thread::spawn(move || read_loop(reading, reader_out, &told));
        Phone {
            conn_id,
            out,
            received,
        }
    }

    pub fn send(&self, message: &impl Serialize) {
        let plain = serde_json::to_vec(message).unwrap();
        let mut locked = self.out.lock();
        let mut sealed = vec![0u8; plain.len() + 16];
        let n = locked.1.write_message(&plain, &mut sealed).unwrap();
        sealed.truncate(n);
        locked
            .0
            .send(Message::Binary(
                encode_frame(FRAME_DATA, self.conn_id, &sealed).into(),
            ))
            .unwrap();
    }

    pub fn watch_chat(&self, chat: &str, courier: &str) -> ChatScreen {
        self.send(&json!({
            "cmd": "chat_watch",
            "session_id": chat,
            "courier": courier,
        }));
        ChatScreen::over_phone(self.clone(), courier.into())
    }

    pub fn submit_to_chat(
        &self,
        chat: &str,
        request_id: &str,
        text: &str,
        after_turn: bool,
    ) -> Value {
        let mut cmd = json!({
            "cmd": "submit_prompt",
            "request_id": request_id,
            "session_id": chat,
            "text": text,
        });
        if after_turn {
            cmd["after_turn"] = Value::Bool(true);
        }
        self.request(&cmd, "submit_result", request_id)
    }

    pub fn stop_chat(&self, chat: &str, request_id: &str, target: &ChatStopTarget) -> Value {
        self.request(
            &json!({
                "cmd": "chat_stop",
                "request_id": request_id,
                "session_id": chat,
                "target": {
                    "conversation": target.conversation,
                    "entry": target.entry,
                },
            }),
            "chat_result",
            request_id,
        )
    }

    pub fn continue_chat(&self, chat: &str, request_id: &str) -> Value {
        self.request(
            &json!({
                "cmd": "chat_continue",
                "request_id": request_id,
                "session_id": chat,
            }),
            "chat_result",
            request_id,
        )
    }

    pub fn courier_ended(&self, courier: &str) -> Value {
        self.await_event("courier_ended", |v| v["courier"] == courier)
    }

    pub fn request(&self, command: &impl Serialize, event: &str, request_id: &str) -> Value {
        self.send(command);
        self.await_event(event, |v| v["request_id"] == request_id)
    }

    pub fn await_event(&self, kind: &str, matches: impl Fn(&Value) -> bool) -> Value {
        let mut scanned = 0;
        self.received.wait(
            |_| format!("phone event {kind}"),
            |received| {
                while let Some(ev) = received.events.get_mut(scanned) {
                    scanned += 1;
                    if ev.taken || ev.kind != kind {
                        continue;
                    }
                    if matches(&ev.value) {
                        ev.taken = true;
                        return Some(ev.value.clone());
                    }
                }
                if let Some(why) = &received.closed {
                    panic!("phone socket ended while awaiting {kind}: {why}");
                }
                None
            },
        )
    }

    pub(crate) fn next_courier_frame(&self, courier: &str, shown: &Value) -> Vec<u8> {
        self.received.wait(
            |_| format!("phone courier {courier} (shown: {shown})"),
            |received| {
                if let Some(frame) = received
                    .courier_frames
                    .get_mut(courier)
                    .and_then(VecDeque::pop_front)
                {
                    return Some(frame);
                }
                if let Some(why) = &received.closed {
                    panic!("phone socket ended while awaiting courier {courier}: {why}");
                }
                None
            },
        )
    }
}

fn read_frame(ws: &mut WebSocket<TcpStream>) -> (u8, u32, Vec<u8>) {
    loop {
        match ws.read().unwrap() {
            Message::Binary(data) => {
                let (kind, conn_id, payload) = decode_frame(&data).unwrap();
                return (kind, conn_id, payload.to_vec());
            }
            Message::Close(_) => panic!("phone: closed unexpectedly"),
            _ => {}
        }
    }
}

fn read_loop(
    mut ws: WebSocket<TcpStream>,
    out: Arc<Mutex<(WebSocket<TcpStream>, TransportState)>>,
    received: &Watched<Received>,
) {
    let mut parts = Vec::new();
    let why = loop {
        let msg = match ws.read() {
            Ok(msg) => msg,
            Err(err) => break err.to_string(),
        };
        let Message::Binary(data) = msg else {
            if matches!(msg, Message::Close(_)) {
                break "closed".into();
            }
            continue;
        };
        let Some((FRAME_DATA, _, payload)) = decode_frame(&data) else {
            continue;
        };
        let mut plain = vec![0u8; payload.len()];
        let n = match out.lock().1.read_message(payload, &mut plain) {
            Ok(n) => n,
            Err(err) => break err.to_string(),
        };
        plain.truncate(n);
        let message = match plain.as_slice() {
            [FRAME_PART, last, rest @ ..] => {
                parts.extend_from_slice(rest);
                if *last == 0 {
                    continue;
                }
                std::mem::take(&mut parts)
            }
            _ => plain,
        };
        if message.first() == Some(&FRAME_COURIER) {
            if let Ok(frame) = CourierFrame::decode(&message) {
                let courier = frame.courier.to_owned();
                received.change(|r| {
                    r.courier_frames
                        .entry(courier)
                        .or_default()
                        .push_back(message)
                });
            }
            continue;
        }
        if let Ok(value) = serde_json::from_slice::<Value>(&message) {
            let kind = value["event"].as_str().unwrap_or_default().to_owned();
            received.change(|r| {
                r.events.push(Event {
                    kind,
                    value,
                    taken: false,
                })
            });
        }
    };
    received.change(|r| r.closed = Some(why));
}

fn hkdf_32(secret: &[u8], info: &[u8]) -> [u8; 32] {
    let mut key = [0u8; 32];
    Hkdf::<Sha256>::new(None, secret)
        .expand(info, &mut key)
        .unwrap();
    key
}
