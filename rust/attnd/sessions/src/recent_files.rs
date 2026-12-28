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
use futures_util::future::{join_all, ready};
use futures_util::stream;
use futures_util::stream::StreamExt;
use tokio::sync::oneshot;

use crate::prelude::*;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;

const DEFAULT_LIMIT: usize = 20;

// Go's own limits. The checks of an outpost take one bridge round trip for each batch, 35 to 89 ms.
const STAT_DEADLINE: Duration = Duration::from_millis(500);

const OUTPOST_BUDGET: Duration = Duration::from_secs(1);

// Each look has a thread of its own. 1,000 files took 525 ms at 16 threads and 496 ms at 64, at a load of 40 on oma
// (2026-12-25). A picker asks for 20.
const LOOKS: usize = 16;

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

#[methods]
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
        let (stop, _done) = CancelCtx::background().with_timeout(STAT_DEADLINE);
        let paths: HashSet<String> = m.paths.into_iter().collect();
        let looks = paths.into_iter().map(async |path| {
            let gone = stop.err().is_none() && self.is_missing_here(&stop, &path).await;
            gone.then_some(path)
        });
        let looks = stream::iter(looks).buffer_unordered(LOOKS);
        let missing = looks.filter_map(ready).collect().await;
        Ok(MissingFiles { missing })
    }

    /// Whether the file is gone, or its disk took the whole deadline to say. A look that did not start before `stop` says
    /// nothing, and the file counts as there.
    async fn is_missing_here(&self, stop: &CancelCtx, path: &str) -> bool {
        let looked = path.to_string();
        let (start, started) = oneshot::channel();
        let stat = files::outside(move |fs| {
            let _ = start.send(());
            !fs.metadata(looked).is_ok_and(|info| info.is_file())
        });
        let hangs = async {
            tokio::select! {
                biased;
                Ok(()) = started => {}
                _ = stop.done() => return false,
            }
            let (deadline, _done) = CancelCtx::background().with_timeout(STAT_DEADLINE);
            deadline.done().await;
            self.logf(&format!(
                "recent_files: stat {} exceeded deadline=500ms; forgotten",
                quote(path)
            ));
            true
        };
        tokio::select! {
            biased;
            gone = stat => gone,
            hung = hangs => hung,
        }
    }
}
