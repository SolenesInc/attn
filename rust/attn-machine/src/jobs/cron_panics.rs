use std::collections::BTreeMap;
use std::io;
use std::path::Path;

use attn_rt::files::{self, Fs};
use serde::{Deserialize, Serialize};

use super::MAX_ATTEMPTS;
use super::runner::Inner;

const RECORD: &str = "panicked-crons.json";

/// The panics of a cron kind that stopped the daemon since the kind's last good run.
#[derive(Clone, Serialize, Deserialize)]
pub(super) struct CronPanics {
    count: i64,
    last: String,
}

#[derive(Default, Serialize, Deserialize)]
struct Record {
    /// The one that started last. Another may have the fix, so it begins the count again.
    build: String,
    kinds: BTreeMap<String, CronPanics>,
}

impl CronPanics {
    /// Why the kind does not run any more, once it has used up a job's attempts.
    fn left_off(&self) -> Option<String> {
        let CronPanics { count, last } = self;
        (*count >= MAX_ATTEMPTS).then(|| {
            format!(
                "it stopped the daemon {count} times without a good run between, last: {last}; another build of attn tries it again"
            )
        })
    }
}

impl Inner {
    /// Returns whether the daemon's last start was by this build, so that a panic since then is this build's.
    pub(super) async fn read_cron_panics(&self) -> bool {
        let dir = self.data_dir.clone();
        let read = files::run(move |fs| read(fs, dir.as_ref())).await;
        let record = read.unwrap_or_else(|err| {
            (self.log)(format!("jobs: read which crons panicked: {err}"));
            Record::default()
        });
        let same_build = record.build == self.build;
        if same_build {
            self.state.lock().cron_panics = record.kinds;
        } else {
            self.write_cron_panics().await;
        }
        same_build
    }

    pub(super) async fn count_cron_panic(&self, kind: &str, error: &str) {
        {
            let mut state = self.state.lock();
            let count = state.cron_panics.get(kind).map_or(0, |panics| panics.count) + 1;
            let last = error.to_string();
            let panics = CronPanics { count, last };
            state.cron_panics.insert(kind.to_string(), panics);
        }
        self.write_cron_panics().await;
    }

    pub(super) async fn forget_cron_panics(&self, kind: &str) {
        let counted = self.state.lock().cron_panics.remove(kind);
        if counted.is_some() {
            self.write_cron_panics().await;
        }
    }

    pub(super) fn cron_left_off(&self, kind: &str) -> Option<String> {
        self.state.lock().cron_panics.get(kind)?.left_off()
    }

    async fn write_cron_panics(&self) {
        let record = Record {
            build: self.build.clone(),
            kinds: self.state.lock().cron_panics.clone(),
        };
        let dir = self.data_dir.clone();
        let written = files::run(move |fs| write(fs, dir.as_ref(), &record)).await;
        if let Err(err) = written {
            (self.log)(format!("jobs: write down which crons panicked: {err}"));
        }
    }
}

fn read(fs: &Fs, dir: &Path) -> io::Result<Record> {
    match fs.read(dir.join(RECORD)) {
        Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(Record::default()),
        Err(err) => Err(err),
    }
}

fn write(fs: &Fs, dir: &Path, record: &Record) -> io::Result<()> {
    let path = dir.join(RECORD);
    let staged = path.with_extension("json.new");
    fs.write(&staged, serde_json::to_vec(record)?, 0o600)?;
    fs.rename(&staged, &path)
}
