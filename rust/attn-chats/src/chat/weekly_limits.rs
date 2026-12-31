use std::collections::HashMap;
use std::io;
use std::sync::Arc;

use attn_harness::harness::Host;
use attn_harness::timeline;
use attn_protocol::ChatWeeklyLimit;
use attn_rt::files::{self, Fs};
use attn_rt::golang::filepath::join;
use serde::{Deserialize, Serialize};
use tokio::sync::{Mutex, OnceCell, watch};

const FILE: &str = "chat-weekly-limits.json";

/// How much of its weekly limit each harness's account has used. A harness says it to one chat, and says it again only once
/// it changes, so all chats share it and a file keeps it for the next daemon.
pub(crate) struct WeeklyLimits {
    read: OnceCell<()>,
    /// Held until the file has what was heard.
    heard: Mutex<HashMap<String, Heard>>,
    shown: watch::Sender<HashMap<String, ChatWeeklyLimit>>,
}

#[derive(Clone, Default, Serialize, Deserialize)]
struct Heard {
    /// When the harness said it, in ms since the epoch.
    at: i64,
    /// None once the account may be another one.
    limit: Option<ChatWeeklyLimit>,
}

impl Default for WeeklyLimits {
    fn default() -> WeeklyLimits {
        WeeklyLimits {
            read: OnceCell::new(),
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

fn save(fs: &Fs, dir: &str, kept: &[u8]) -> io::Result<()> {
    let (file, unfinished) = fs.create_temp(dir, ".chat-weekly-limits-")?;
    let written = files::write_and_close(file, kept).map_err(|(_, err)| err);
    let saved = written.and_then(|()| fs.rename(&unfinished, join(&[dir, FILE])));
    if saved.is_err() {
        let _ = fs.remove_file(&unfinished);
    }
    saved
}

fn same(a: Option<&ChatWeeklyLimit>, b: Option<&ChatWeeklyLimit>) -> bool {
    let of = |limit: &ChatWeeklyLimit| (limit.percent, limit.resetsAt);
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

    /// Takes what a harness said at that time, unless a chat brought something newer first.
    pub async fn heard(
        &self,
        host: &Arc<dyn Host>,
        harness: &str,
        limit: Option<ChatWeeklyLimit>,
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
        let dir = host.data_dir().to_string();
        if let Err(err) = files::run(move |fs| save(fs, &dir, &kept)).await {
            host.logf(&format!("keep the weekly limits of the chats: {err}"));
        }
    }
}
