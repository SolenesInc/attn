use std::collections::HashMap;
use std::io;
use std::sync::Arc;

use attn_harness::harness::Host;
use attn_harness::timeline;
use attn_machine::daemonctl::write_file_atomically;
use attn_protocol::ChatLimit;
use attn_rt::files::{self, Fs};
use attn_rt::golang::filepath::join;
use parking_lot::Mutex as ShortMutex;
use serde::{Deserialize, Serialize};
use tokio::sync::{Mutex, OnceCell, watch};

const FILE: &str = "chat-weekly-limits.json";

const ASK_EVERY_MS: i64 = 5 * 60 * 1000;

/// How much of its weekly limit each harness's account has used. One chat asks for all of them, and a file keeps
/// the answer for the next daemon.
pub(crate) struct WeeklyLimits {
    read: OnceCell<()>,
    /// When a chat last asked each harness, in ms since the epoch.
    asked: ShortMutex<HashMap<String, i64>>,
    /// Held until the file has what was heard.
    heard: Mutex<HashMap<String, Heard>>,
    shown: watch::Sender<HashMap<String, ChatLimit>>,
}

#[derive(Clone, Default, Serialize, Deserialize)]
struct Heard {
    /// When the harness said it, in ms since the epoch.
    at: i64,
    /// None once the account may be another one.
    limit: Option<ChatLimit>,
}

impl Default for WeeklyLimits {
    fn default() -> WeeklyLimits {
        WeeklyLimits {
            read: OnceCell::new(),
            asked: ShortMutex::default(),
            heard: Mutex::default(),
            shown: watch::Sender::new(HashMap::new()),
        }
    }
}

fn load(fs: &Fs, path: &str) -> Result<HashMap<String, Heard>, String> {
    match fs.read(path) {
        Ok(kept) => serde_json::from_slice(&kept).map_err(|err| err.to_string()),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(HashMap::new()),
        Err(err) => Err(err.to_string()),
    }
}

fn same(a: Option<&ChatLimit>, b: Option<&ChatLimit>) -> bool {
    let of = |limit: &ChatLimit| (limit.percent, limit.resets_at);
    a.map(of) == b.map(of)
}

impl WeeklyLimits {
    pub async fn watch(&self, host: &Arc<dyn Host>) -> timeline::WeeklyLimits {
        self.read(host).await;
        self.shown.subscribe()
    }

    async fn read(&self, host: &Arc<dyn Host>) {
        let read = async || {
            let path = join(&[host.data_dir(), FILE]);
            match files::run(move |fs| load(fs, &path)).await {
                Ok(kept) => {
                    self.show(&kept);
                    *self.heard.lock().await = kept;
                }
                Err(err) => host.logf(&format!("read the weekly limits of the chats: {err}")),
            }
        };
        self.read.get_or_init(read).await;
    }

    fn show(&self, heard: &HashMap<String, Heard>) {
        let known = heard
            .iter()
            .filter_map(|(harness, heard)| Some((harness.clone(), heard.limit.clone()?)));
        self.shown.send_replace(known.collect());
    }

    /// Whether a chat is to ask the harness now, which counts as asked.
    pub fn due(&self, harness: &str, now: i64) -> bool {
        let mut asked = self.asked.lock();
        let due = (asked.get(harness)).is_none_or(|last| now - last >= ASK_EVERY_MS);
        if due {
            asked.insert(harness.into(), now);
        }
        due
    }

    /// The account may be another one from now on.
    pub async fn forget(&self, host: &Arc<dyn Host>, harness: &str, now: i64) {
        self.asked.lock().remove(harness);
        self.heard(host, harness, None, now).await;
    }

    /// Takes what a harness said at that time, unless a chat brought something newer first.
    pub async fn heard(
        &self,
        host: &Arc<dyn Host>,
        harness: &str,
        limit: Option<ChatLimit>,
        at: i64,
    ) {
        self.read(host).await;
        let mut heard = self.heard.lock().await;
        let last = heard.entry(harness.into()).or_default();
        if at < last.at {
            return;
        }
        let news = !same(last.limit.as_ref(), limit.as_ref());
        *last = Heard { at, limit };
        if !news {
            return;
        }
        self.show(&heard);
        let kept = serde_json::to_vec(&*heard).expect("the weekly limits are JSON");
        let path = join(&[host.data_dir(), FILE]);
        if let Err(err) = files::run(move |fs| write_file_atomically(fs, &path, &kept)).await {
            host.logf(&format!("keep the weekly limits of the chats: {err}"));
        }
    }
}
