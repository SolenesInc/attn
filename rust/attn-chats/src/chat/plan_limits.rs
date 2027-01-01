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

/// A limit by its name and the length of its period.
pub(crate) struct Period {
    name: &'static str,
    minutes: i64,
}

const DAY: i64 = 24 * 60;

pub(crate) const FIVE_HOURS: Period = Period {
    name: "5-hour",
    minutes: 5 * 60,
};
pub(crate) const WEEK: Period = Period {
    name: "weekly",
    minutes: 7 * DAY,
};
pub(crate) const MONTH: Period = Period {
    name: "monthly",
    minutes: 30 * DAY,
};

impl Period {
    pub fn limit(&self, percent: i64, resets_at: i64) -> ChatLimit {
        ChatLimit {
            name: self.name.into(),
            serves: Vec::new(),
            percent,
            resets_at,
            minutes: Some(self.minutes),
        }
    }
}

/// How much of its plan's limits each harness's account has used. One chat asks for all of them, and a file keeps
/// the answer for the next daemon.
pub(crate) struct PlanLimits {
    read: OnceCell<()>,
    /// When a chat last asked each harness, in ms since the epoch.
    asked: ShortMutex<HashMap<String, i64>>,
    /// Held until the file has what was heard.
    heard: Mutex<HashMap<String, Heard>>,
    shown: watch::Sender<HashMap<String, Vec<ChatLimit>>>,
}

#[derive(Clone, Default, Serialize, Deserialize)]
struct Heard {
    /// When the harness said it, in ms since the epoch.
    at: i64,
    /// Empty once the account may be another one.
    #[serde(default)]
    limits: Vec<ChatLimit>,
    /// The weekly limit, the only one that the file of an older attn holds.
    #[serde(default, rename = "limit", skip_serializing)]
    only_week: Option<ChatLimit>,
}

impl Default for PlanLimits {
    fn default() -> PlanLimits {
        PlanLimits {
            read: OnceCell::new(),
            asked: ShortMutex::default(),
            heard: Mutex::default(),
            shown: watch::Sender::new(HashMap::new()),
        }
    }
}

fn load(fs: &Fs, path: &str) -> Result<HashMap<String, Heard>, String> {
    let kept = match fs.read(path) {
        Ok(kept) => kept,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(HashMap::new()),
        Err(err) => return Err(err.to_string()),
    };
    let mut kept: HashMap<String, Heard> =
        serde_json::from_slice(&kept).map_err(|err| err.to_string())?;
    for heard in kept.values_mut() {
        if let Some(week) = heard.only_week.take() {
            heard.limits = vec![WEEK.limit(week.percent, week.resets_at)];
        }
    }
    Ok(kept)
}

fn same(a: &[ChatLimit], b: &[ChatLimit]) -> bool {
    a.iter()
        .map(|limit| (&limit.name, limit.percent, limit.resets_at))
        .eq(b
            .iter()
            .map(|limit| (&limit.name, limit.percent, limit.resets_at)))
}

impl PlanLimits {
    pub async fn watch(&self, host: &Arc<dyn Host>) -> timeline::PlanLimits {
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
                Err(err) => host.logf(&format!("read the plan limits of the chats: {err}")),
            }
        };
        self.read.get_or_init(read).await;
    }

    fn show(&self, heard: &HashMap<String, Heard>) {
        let known = heard
            .iter()
            .map(|(harness, heard)| (harness.clone(), heard.limits.clone()));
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
        self.heard(host, harness, Vec::new(), now).await;
    }

    /// Takes what a harness said at that time, unless a chat brought something newer first.
    pub async fn heard(
        &self,
        host: &Arc<dyn Host>,
        harness: &str,
        mut limits: Vec<ChatLimit>,
        at: i64,
    ) {
        self.read(host).await;
        let mut heard = self.heard.lock().await;
        let last = heard.entry(harness.into()).or_default();
        if at < last.at {
            return;
        }
        limits.sort_by_key(|limit| limit.minutes);
        let news = !same(&last.limits, &limits);
        *last = Heard {
            at,
            limits,
            only_week: None,
        };
        if !news {
            return;
        }
        self.show(&heard);
        let kept = serde_json::to_vec(&*heard).expect("the plan limits are JSON");
        let path = join(&[host.data_dir(), FILE]);
        if let Err(err) = files::run(move |fs| write_file_atomically(fs, &path, &kept)).await {
            host.logf(&format!("keep the plan limits of the chats: {err}"));
        }
    }
}
