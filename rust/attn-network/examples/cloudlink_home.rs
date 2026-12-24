//! A home on Attn Cloud whose phones hear what they say, for `internal/enginecompare`: it takes requests as lines of JSON,
//! and answers each with one.
#![allow(clippy::disallowed_methods, clippy::disallowed_types)]

use std::sync::Arc;

use attn_network::cloudlink::{
    Config, Home, Identity, Link, PAIRING_LIFETIME, Pairing, Phone, PushKey, Stream,
};
use attn_rt::files::here;
use attn_rt::{BoxFuture, CancelCtx, Lifetime};
use base64::Engine;
use base64::prelude::BASE64_URL_SAFE_NO_PAD;
use parking_lot::Mutex;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, BufReader, stdin};
use tokio_util::sync::CancellationToken;

const PROFILE: &str = "profile-1";

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
enum Asked {
    Connected,
    Pair,
    /// Stops waiting for a pairing code before the Cloud Relay has answered, and says how many codes are left.
    PairWithoutWaiting,
    Phones,
    Push {
        phone: String,
        text: String,
        silent: bool,
    },
    Revoke {
        phone: String,
    },
    /// Leaves the Cloud Relay, while the home goes on with each phone until `finish`.
    Leave,
    Finish,
}

struct Echo {
    pairings: Arc<Mutex<Vec<Pairing>>>,
    /// Cancelled unless the home still works for a phone that is gone.
    finished: Arc<Mutex<CancellationToken>>,
}

impl Echo {
    fn new() -> Echo {
        let finished = CancellationToken::new();
        finished.cancel();
        Echo {
            pairings: Arc::default(),
            finished: Arc::new(Mutex::new(finished)),
        }
    }
}

impl Home for Echo {
    fn pairings(&self) -> BoxFuture<Result<Vec<Pairing>, String>> {
        let pairings = self.pairings.lock().clone();
        Box::pin(async { Ok(pairings) })
    }

    fn add_pairing(&self, pairing: Pairing) -> BoxFuture<Result<(), String>> {
        self.pairings.lock().push(pairing);
        Box::pin(async { Ok(()) })
    }

    fn push_key(&self, phone: Phone, fresh: PushKey) -> BoxFuture<Result<PushKey, String>> {
        let pairings = self.pairings.clone();
        Box::pin(async move {
            let mut pairings = pairings.lock();
            let pairing = pairings.iter_mut().find(|p| p.phone_id == phone.id);
            let pairing = pairing.ok_or("the pairing is gone")?;
            Ok(pairing.push_key.get_or_insert(fresh).clone())
        })
    }

    fn serve(&self, _: Phone, stream: Stream, push_key: PushKey) -> BoxFuture<()> {
        let finished = self.finished.clone();
        Box::pin(async move {
            let text = |bytes: &[u8]| BASE64_URL_SAFE_NO_PAD.encode(bytes);
            let key = json!({"id": text(&push_key.id), "key": text(&push_key.key)});
            let profile = json!({"id": PROFILE, "name": "Work"});
            let welcome = json!({
                "event": "welcome", "api": 1, "home_name": "Desk", "profile": profile, "push_key": key,
            });
            if stream.recv().await.is_none()
                || stream.send(welcome.to_string().as_bytes()).await.is_err()
            {
                return;
            }
            while let Some(said) = stream.recv().await {
                if stream.send(&said).await.is_err() {
                    break;
                }
            }
            let finished = finished.lock().clone();
            finished.cancelled().await;
        })
    }

    fn changed(&self) {}

    fn logf(&self, line: &str) {
        eprintln!("{line}");
    }
}

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [cloud_url, dir] = &args[..] else {
        panic!("usage: cloudlink_home <cloud url> <folder>");
    };
    let home = Arc::new(Echo::new());
    let life = Lifetime::new();
    let link = Link::new(Config {
        cloud_url: cloud_url.clone(),
        home_name: "Desk".into(),
        identity: here(|fs| Identity::load(fs, dir)).unwrap(),
        home: home.clone(),
        pairing_lifetime: PAIRING_LIFETIME,
        life: life.clone(),
    })
    .await;
    let (ctx, guard) = CancelCtx::background().with_cancel();
    let mut connected = Some(guard);
    let mut next_connect = link.next_connect();
    let answering = async {
        let mut lines = BufReader::new(stdin()).lines();
        while let Some(line) = lines.next_line().await.unwrap() {
            let asked: Asked = serde_json::from_str(&line).unwrap();
            if let Asked::Connected = asked {
                next_connect.cancelled().await;
                next_connect = link.next_connect();
            }
            if let Asked::Leave = asked {
                *home.finished.lock() = CancellationToken::new();
                connected = None;
            }
            println!("{}", answer(&link, &home, asked).await);
        }
        home.finished.lock().cancel();
        drop(connected);
    };
    tokio::join!(link.run(&ctx), answering);
    life.end();
    life.wait(|line| eprintln!("{line}")).await;
}

async fn answer(link: &Arc<Link>, home: &Echo, asked: Asked) -> Value {
    match asked {
        Asked::Connected => {
            let (connected, silent) = link.push_capabilities();
            json!({"connected": connected, "push_silent": silent})
        }
        Asked::Leave => json!({}),
        Asked::Finish => {
            home.finished.lock().cancel();
            json!({})
        }
        Asked::Pair => match link.new_pairing_code(PROFILE, "Work", None).await {
            Ok(code) => json!({"qr": code.qr}),
            Err(err) => json!({"error": err}),
        },
        Asked::PairWithoutWaiting => {
            tokio::select! {
                biased;
                _ = link.new_pairing_code(PROFILE, "Work", None) => panic!("the relay answered"),
                () = std::future::poll_fn(|_| match link.pairing_codes().is_empty() {
                    true => std::task::Poll::Pending,
                    false => std::task::Poll::Ready(()),
                }) => {}
            }
            json!({"codes": link.pairing_codes().len()})
        }
        Asked::Phones => {
            let ids = |phones: std::collections::BTreeSet<Phone>| {
                phones.into_iter().map(|phone| phone.id).collect::<Vec<_>>()
            };
            json!({"connected": ids(link.connected()), "old_apps": ids(link.old_phone_apps())})
        }
        Asked::Push {
            phone,
            text,
            silent,
        } => {
            let pairings = home.pairings.lock().clone();
            let pairing = pairings.iter().find(|pairing| pairing.phone_id == phone);
            let (pairing, text) = (pairing.unwrap(), text.as_bytes());
            let pushed = if silent {
                link.push_silent(pairing, text, "clear").await
            } else {
                link.push(pairing, text, "note").await
            };
            json!({"error": pushed.err().map(|err| err.to_string())})
        }
        Asked::Revoke { phone } => {
            home.pairings.lock().retain(|kept| kept.phone_id != phone);
            let phone = Phone {
                id: phone,
                profile_id: PROFILE.into(),
            };
            link.revoked(&phone).await;
            json!({})
        }
    }
}
