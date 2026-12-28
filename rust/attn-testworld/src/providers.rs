use std::io::{BufRead, BufReader, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;

use serde_json::json;

pub struct Providers {
    address: SocketAddr,
    refused: Arc<AtomicBool>,
}

impl Providers {
    pub fn serve() -> Self {
        let door = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = door.local_addr().unwrap();
        let providers = Self {
            address,
            refused: Arc::default(),
        };
        let refused = providers.refused.clone();
        thread::spawn(move || {
            while let Ok((mut client, _)) = door.accept() {
                let mut lines = BufReader::new(&client).lines().map_while(Result::ok);
                let Some(get) = lines.next() else { break };
                let balance = lines
                    .take_while(|line| !line.is_empty())
                    .any(|line| line.eq_ignore_ascii_case("authorization: Bearer balance"));
                let limit = |used| json!({"status": "ok", "percent": used, "resetsAt": "2099-12-27T04:25:12Z"});
                let (status, body) = match get.split_whitespace().nth(1) {
                    Some("/inference/go/v1/usage") if refused.load(Ordering::Relaxed) => {
                        ("401 Unauthorized", json!({}))
                    }
                    Some("/inference/go/v1/usage") if balance => (
                        "403 Forbidden",
                        json!({"error":{"type":"EntitlementError"}}),
                    ),
                    Some("/inference/go/v1/usage") => (
                        "200 OK",
                        json!({"usage": {"rolling": limit(1), "weekly": limit(14), "monthly": limit(5)}}),
                    ),
                    Some("/inference/v1/models" | "/v1/models") => ("200 OK", json!({"data":[]})),
                    _ => ("404 Not Found", json!({})),
                };
                let answer = format!("HTTP/1.1 {status}\r\nConnection: close\r\n\r\n{body}");
                client.write_all(answer.as_bytes()).unwrap();
            }
        });
        providers
    }

    pub fn refuse_opencode(&self, refused: bool) {
        self.refused.store(refused, Ordering::Relaxed);
    }

    pub fn url(&self) -> String {
        format!("http://{}", self.address)
    }
}

impl Drop for Providers {
    fn drop(&mut self) {
        let _ = TcpStream::connect(self.address);
    }
}
