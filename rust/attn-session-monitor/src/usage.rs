use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::Metadata;
use std::os::unix::fs::MetadataExt;
use std::sync::Arc;
use std::time::SystemTime;

use attn_rt::files::{self, Fs};
use attn_rt::golang::text::PathError;
use attn_rt::pausepoint;
use attn_transcript::sessioncost::{LEGACY_SOURCE, Observation, Usage};
use attn_transcript::transcript::{
    Error, Follower, Format, TokenUsage, UsageSource, UsageSourceResolver, head_cursor,
};

use crate::pausepoints;
use crate::registry::Monitor;

/// Which file a path led to, and its last change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct FileStamp {
    pub size: u64,
    modified: Option<SystemTime>,
    file: (u64, u64),
}

impl FileStamp {
    pub fn read(fs: &Fs, path: &str) -> Result<FileStamp, PathError> {
        let found = fs.metadata(path);
        let found = found.map_err(|err| PathError::new("stat", path, err))?;
        Ok(FileStamp::of(&found))
    }

    fn of(found: &Metadata) -> FileStamp {
        FileStamp {
            size: found.len(),
            modified: found.modified().ok(),
            file: (found.dev(), found.ino()),
        }
    }
}

/// Counts what a conversation and the agents below it used, from their transcripts.
pub(crate) struct UsageTracker {
    monitor: Arc<Monitor>,
    format: Format,
    resolver: Box<dyn UsageSourceResolver>,
    root_path: String,
    sources: HashMap<String, TrackedSource>,
}

struct TrackedSource {
    source: UsageSource,
    follower: Follower,
    seen: Option<FileStamp>,
}

impl UsageTracker {
    pub fn new(monitor: &Arc<Monitor>, agent: &str, root_path: &str) -> Option<UsageTracker> {
        let adapter = monitor.adapter(agent);
        let part = adapter.transcript()?;
        if !part.format().supports_usage() {
            return None;
        }
        Some(UsageTracker {
            monitor: monitor.clone(),
            format: part.format(),
            resolver: part.usage_sources(root_path)?,
            root_path: root_path.into(),
            sources: HashMap::new(),
        })
    }

    pub async fn reconcile(mut self) -> UsageTracker {
        let (tracker, changed) = files::outside(move |fs| {
            let changed = self.read_sources(fs);
            (self, changed)
        })
        .await;
        if changed {
            tracker.monitor.publish_cost().await;
        }
        tracker
    }

    fn log(&self, what: &str, path: &str, err: &dyn std::fmt::Display) {
        let label = self.monitor.label();
        let path = match path {
            "" => String::new(),
            path => format!(" path={path}"),
        };
        self.monitor.log(format!(
            "transcript watcher: {what} session={label}{path} err={err}"
        ));
    }

    fn read_sources(&mut self, fs: &Fs) -> bool {
        let sources = match self.resolver.discover(fs) {
            Ok(sources) => sources,
            Err(err) => {
                self.log("usage source discovery failed", "", &err);
                return self.mark_incomplete();
            }
        };
        let mut changed = false;
        let state = self.monitor.cost_state();
        let legacy = state.sources.get(LEGACY_SOURCE);
        let legacy = legacy.map(|legacy| legacy.cursor.clone());
        let legacy = legacy.filter(|cursor| !cursor.trim().is_empty());
        if !state.initialized || legacy.is_some() {
            let mut cursors = BTreeMap::new();
            let mut baseline_failed = false;
            for source in &sources {
                if let Some(legacy) = legacy.as_ref().filter(|_| source.root) {
                    cursors.insert(source.id.clone(), legacy.clone());
                    continue;
                }
                match head_cursor(fs, &source.path) {
                    Ok(cursor) => {
                        cursors.insert(source.id.clone(), cursor);
                    }
                    Err(err) => {
                        self.log("usage baseline failed", &source.path, &err);
                        changed |= self.mark_incomplete();
                        baseline_failed = true;
                    }
                }
            }
            if baseline_failed {
                return changed;
            }
            changed = self
                .monitor
                .initialize_cost_sources(cursors, legacy.is_some());
        }
        let discovered: HashSet<String> = sources.iter().map(|source| source.id.clone()).collect();
        for source in sources {
            changed |= self.read_source(fs, source);
        }
        let known = self.sources.len();
        self.sources.retain(|id, _| discovered.contains(id));
        if self.sources.len() < known {
            changed |= self.mark_incomplete();
        }
        changed
    }

    fn read_source(&mut self, fs: &Fs, source: UsageSource) -> bool {
        let mut changed = false;
        let known = self.monitor.cost_state();
        let known = known
            .sources
            .get(&source.id)
            .filter(|known| known.initialized);
        let cursor = match known {
            Some(known) => known.cursor.clone(),
            None => {
                let start = BTreeMap::from([(source.id.clone(), String::new())]);
                changed = self.monitor.initialize_cost_sources(start, false);
                String::new()
            }
        };
        let tracked = self.sources.remove(&source.id);
        let tracked = tracked.filter(|tracked| tracked.source.path == source.path);
        let mut tracked = match tracked {
            Some(tracked) => tracked,
            None => {
                let follower = Follower::after_cursor(fs, &source.path, self.format, &cursor);
                let follower = match follower {
                    Ok(follower) => Some(follower),
                    Err(err) if is_cursor_error(&err) => {
                        let (reset, follower) = self.reset_at_head(fs, &source);
                        changed |= reset;
                        follower
                    }
                    Err(err) => {
                        self.log("usage follower init failed", &source.path, &err);
                        changed |= self.mark_incomplete();
                        None
                    }
                };
                let Some(follower) = follower else {
                    return changed;
                };
                TrackedSource {
                    source,
                    follower,
                    seen: None,
                }
            }
        };
        changed |= self.read_if_moved(fs, &mut tracked);
        self.sources.insert(tracked.source.id.clone(), tracked);
        changed
    }

    fn read_if_moved(&self, fs: &Fs, tracked: &mut TrackedSource) -> bool {
        let source = &tracked.source;
        let seen = match FileStamp::read(fs, &source.path) {
            Ok(seen) => seen,
            Err(err) => {
                self.log("usage source unavailable", &source.path, &err);
                return self.mark_incomplete();
            }
        };
        if tracked.seen == Some(seen) {
            return false;
        }
        let batch = match tracked.follower.read(fs) {
            Ok(batch) => batch,
            Err(err) if is_cursor_error(&err) => {
                let (changed, follower) = self.reset_at_head(fs, source);
                if let Some(follower) = follower {
                    tracked.follower = follower;
                }
                tracked.seen = None;
                return changed;
            }
            Err(err) => {
                self.log("usage source read failed", &source.path, &err);
                return self.mark_incomplete();
            }
        };
        tracked.seen = Some(seen);
        if batch.usage().next().is_some() {
            pausepoint::at_blocking(pausepoints::TRANSCRIPT_USAGE_READ);
        }
        let observations = batch.usage().map(|usage| observation(source, usage));
        self.monitor.apply_cost_observations(
            &source.id,
            source.root,
            tracked.follower.cursor(),
            observations.collect(),
        )
    }

    fn reset_at_head(&self, fs: &Fs, source: &UsageSource) -> (bool, Option<Follower>) {
        let changed = self.mark_incomplete();
        let Ok(cursor) = head_cursor(fs, &source.path) else {
            return (changed, None);
        };
        let marked = Some(cursor.clone());
        let moved = self
            .monitor
            .mark_cost_source(&source.id, true, false, marked);
        let follower = Follower::after_cursor(fs, &source.path, self.format, &cursor);
        (changed || moved, follower.ok())
    }

    fn mark_incomplete(&self) -> bool {
        self.monitor
            .mark_cost_source(&self.root_path, true, false, None)
    }
}

fn observation(source: &UsageSource, usage: &TokenUsage) -> Observation {
    let model = match usage.model.trim() {
        "" => "<unknown>",
        model => model,
    };
    let purpose = match usage.purpose.is_empty() {
        true => &source.purpose,
        false => &usage.purpose,
    };
    Observation {
        observation_id: match source.root {
            true => usage.key.clone(),
            false => format!("native:{}:{}", source.id, usage.key),
        },
        is_final: usage.is_final,
        model: model.into(),
        purpose: purpose.clone(),
        fast_mode: usage.fast_mode,
        usage: Usage {
            input_tokens: usage.input_tokens,
            output_tokens: usage.output_tokens,
            cache_read_input_tokens: usage.cache_read_tokens,
            cache_write_5m_input_tokens: usage.cache_write_5m_tokens,
            cache_write_1h_input_tokens: usage.cache_write_1h_tokens,
            unclassified_cache_write_tokens: usage.cache_write_unclassified_tokens,
            reported_cost_usd: usage.reported_cost_usd,
        },
    }
}

fn is_cursor_error(err: &Error) -> bool {
    !matches!(err, Error::File(_))
}
