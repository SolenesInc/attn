//! What a picker offers: the folders and the files used of late.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use attn_foundation::config;
use attn_protocol::{
    FileActivity, FindMissingFilesMessage, GetRecentLocationsMessage, MissingFiles,
    RecentFilesMessage, RecentFilesResultMessage, RecentLocationsResultMessage,
};
use attn_rt::golang::quote;
use attn_rt::receive::{Beside, From, Holds, PartError, Recovery, Rules, own_view};
use attn_rt::{CancelCtx, files};
use attn_store::ProfileStore;
use futures_util::StreamExt;
use futures_util::future::join_all;
use futures_util::stream::FuturesUnordered;

use crate::daemon::{Daemon, Features};

const DEFAULT_LIMIT: usize = 20;

// Go's own limits. The checks of an outpost take one bridge round trip for each batch, 35 to 89 ms.
const STAT_DEADLINE: Duration = Duration::from_millis(500);
const OUTPOST_BUDGET: Duration = Duration::from_secs(1);

pub fn register(f: &mut Features) {
    f.commands.app(
        Daemon::get_recent_locations,
        Holds,
        own_view::<_, GetRecentLocationsMessage>(),
        Recovery::Served,
        Rules::default(),
    );
    f.commands.app(
        Daemon::recent_files_app,
        Beside,
        own_view::<_, RecentFilesMessage>(),
        Recovery::Served,
        Rules::default(),
    );
    f.commands.machine(true, Daemon::find_missing_files_here);
}

impl Daemon {
    async fn get_recent_locations(self: Arc<Self>, from: From<Self>, m: GetRecentLocationsMessage) {
        let limit = m.limit.unwrap_or(DEFAULT_LIMIT as i64);
        self.logf(&format!("Getting recent locations (limit={limit})"));
        let store = self.store.for_profile(&from.client.selected_profile());
        let limit = usize::try_from(limit).unwrap_or_default();
        let locations = store.recent_locations(limit, m.home_only.unwrap_or_default());
        let answer = RecentLocationsResultMessage {
            recent_locations: locations.await,
            request_id: m.request_id,
            home_path: Some(config::user_home_dir().unwrap_or_default()),
            success: true,
            ..RecentLocationsResultMessage::new()
        };
        self.send_to_client(&from.client, &answer);
    }

    async fn recent_files_app(self: Arc<Self>, from: From<Self>, m: RecentFilesMessage) {
        let limit = m.limit.and_then(|limit| usize::try_from(limit).ok());
        let limit = limit.filter(|limit| *limit > 0).unwrap_or(DEFAULT_LIMIT);
        let profile = from.client.selected_profile();
        let answer = RecentFilesResultMessage {
            files: self.openable_recent_files(limit, &profile).await,
            request_id: m.request_id.unwrap_or_default().trim().into(),
            success: true,
            ..RecentFilesResultMessage::new()
        };
        self.send_to_client(&from.client, &answer);
    }

    /// The files that are still there, at most `limit` of each machine. The others are forgotten.
    async fn openable_recent_files(
        self: &Arc<Self>,
        limit: usize,
        profile: &str,
    ) -> Vec<FileActivity> {
        let _one_at_a_time = self.sessions.forgetting_files.lock().await;
        let store = self.store.for_profile(profile);
        let mut ranked = store.recent_files().await;
        let mut by_machine: HashMap<String, Vec<String>> = HashMap::new();
        for file in &ranked {
            let host = file.host.clone().unwrap_or_default();
            by_machine.entry(host).or_default().push(file.path.clone());
        }
        let checks = by_machine.into_iter().map(async |(host, paths)| {
            let missing = self.forget_missing_files(&store, &host, paths, limit).await;
            missing.into_iter().map(move |path| (host.clone(), path))
        });
        let missing: HashSet<(String, String)> =
            join_all(checks).await.into_iter().flatten().collect();
        let mut listed: HashMap<String, usize> = HashMap::new();
        ranked.retain(|file| {
            let host = file.host.clone().unwrap_or_default();
            let of_host = listed.entry(host.clone()).or_default();
            if *of_host == limit || missing.contains(&(host, file.path.clone())) {
                return false;
            }
            *of_host += 1;
            true
        });
        ranked
    }

    async fn forget_missing_files(
        self: &Arc<Self>,
        store: &ProfileStore,
        host: &str,
        ranked: Vec<String>,
        limit: usize,
    ) -> Vec<String> {
        let (within_budget, _done) = self.life.ctx().with_timeout(OUTPOST_BUDGET);
        let ctx = match host.is_empty() {
            true => self.life.ctx(),
            false => &within_budget,
        };
        let machine = self.machine_for(host).id().to_string();
        let (mut missing, mut ranked) = (Vec::new(), ranked.as_slice());
        let (mut present, mut batch) = (0, limit);
        while present < limit && !ranked.is_empty() {
            let (paths, rest) = ranked.split_at(batch.min(ranked.len()));
            let gone = self.find_missing_files(ctx, host, paths).await;
            store.delete_file_activity(&machine, gone.clone()).await;
            present += paths.len() - gone.len();
            missing.extend(gone);
            ranked = rest;
            batch *= 2;
        }
        missing
    }

    async fn find_missing_files(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        host: &str,
        paths: &[String],
    ) -> Vec<String> {
        let ask = FindMissingFilesMessage {
            host: Some(host.to_string()).filter(|host| !host.is_empty()),
            paths: paths.into(),
            ..FindMissingFilesMessage::default()
        };
        let found: Result<MissingFiles, PartError> = self.call(ctx, ask).await;
        match found {
            Ok(found) => found.missing,
            Err(err) => {
                self.logf(&format!(
                    "recent_files: {host} did not check its files, listed unchecked: {err}"
                ));
                Vec::new()
            }
        }
    }

    async fn find_missing_files_here(
        self: Arc<Self>,
        _: CancelCtx,
        m: FindMissingFilesMessage,
    ) -> Result<MissingFiles, PartError> {
        let (deadline, _done) = CancelCtx::background().with_timeout(STAT_DEADLINE);
        let mut pending: HashSet<String> = m.paths.iter().cloned().collect();
        let mut stats: FuturesUnordered<_> = pending
            .clone()
            .into_iter()
            .map(async |path: String| {
                let looked = path.clone();
                let gone = files::outside(move |fs| fs.metadata(looked).is_err()).await;
                (path, gone)
            })
            .collect();
        let mut missing = Vec::new();
        loop {
            let (path, gone) = tokio::select! {
                biased;
                stat = stats.next() => match stat {
                    Some(stat) => stat,
                    None => break,
                },
                _ = deadline.done() => {
                    for path in pending.drain() {
                        let quoted = quote(&path);
                        self.logf(&format!(
                            "recent_files: stat {quoted} exceeded deadline=500ms; forgotten"
                        ));
                        missing.push(path);
                    }
                    break;
                }
            };
            pending.remove(&path);
            if gone {
                missing.push(path);
            }
        }
        Ok(MissingFiles { missing })
    }
}
