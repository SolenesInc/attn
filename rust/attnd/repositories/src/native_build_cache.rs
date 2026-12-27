use std::time::Duration;

use attn_foundation::toolhome;
use attn_git::native_build_cache::prune_caches_of_gone_checkouts;
use attn_machine::jobs;
use attn_machine::jobs::{HandlerConfig, Job};
use attn_rt::golang::filepath;
use attn_rt::{files, pausepoint};
use serde_json::json;

use crate::prelude::*;
use crate::worktree_sweep::interval;
use attnd_base::pausepoints::NATIVE_BUILD_CACHE_PRUNED;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::{Features, Runs};

pub const PRUNE_KIND: &str = "native_build_cache_prune";

// Go's own number.
const TIMEOUT: Duration = Duration::from_mins(30);

pub fn register(f: &mut Features) {
    let config = HandlerConfig {
        timeout: TIMEOUT,
        ..HandlerConfig::default()
    };
    let every = |_: &Daemon| Some(interval());
    f.cron(
        PRUNE_KIND,
        Runs::Everywhere,
        every,
        config,
        |d, ctx, _: Job| async move {
            let root = root()?;
            let (pruning, until) = (d.clone(), ctx.clone());
            let removed = files::outside(move |fs| {
                let logf = |line: &str| pruning.logf(line);
                prune_caches_of_gone_checkouts(fs, &until, root.as_ref(), "/".as_ref(), &logf)
            });
            let removed = removed.await;
            for cache in &removed {
                d.logf(&format!(
                    "native build cache: removed {}; its checkout is gone",
                    cache.display()
                ));
            }
            let ended = ctx.err().map(|err| err.to_string());
            pausepoint::done(NATIVE_BUILD_CACHE_PRUNED, ended.as_deref()).await;
            match ended {
                Some(err) => Err(err.into()),
                None => jobs::encode(&json!({"removed": removed.len()})),
            }
        },
    );
}

pub fn root() -> Result<String, String> {
    Ok(filepath::join(&[
        &toolhome::dir()?,
        ".cargo",
        "attn-native-build",
    ]))
}
