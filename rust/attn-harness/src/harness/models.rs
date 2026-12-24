use std::time::UNIX_EPOCH;

use attn_protocol::HarnessModel;
use attn_rt::CancelCtx;
use attn_rt::files::Fs;
use attn_rt::golang::filepath;
use futures_util::future::BoxFuture;

use super::Models;
use crate::Error;
use crate::scratch::Scratch;

pub trait ModelDiscoverer: Send + Sync {
    fn discover_harness_models<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        executable: &'a str,
        dir: &'a str,
    ) -> BoxFuture<'a, Result<Vec<HarnessModel>, Error>>;
}

pub async fn discover_models(
    ctx: &CancelCtx,
    discoverer: &dyn ModelDiscoverer,
    executable: &str,
) -> Result<Models, Error> {
    let dir = Scratch::dir("attn-model-discovery-").await?;
    let list = discoverer
        .discover_harness_models(ctx, executable, dir.path())
        .await?;
    Ok(Models {
        list,
        detail:
            "Models reported by this harness. Catalog membership does not confirm account access."
                .into(),
    })
}

/// Names the file an absolute executable path runs and its size and modification time, so an update that swaps the link
/// target or rewrites the file gives a new stamp. Empty when the path names no file.
pub fn executable_stamp(fs: &Fs, path: &str) -> String {
    let stamp = || {
        let resolved = filepath::eval_symlinks(fs, path).ok()?;
        let info = fs.metadata(&resolved).ok()?;
        let modified = info.modified().ok()?;
        let nanos = match modified.duration_since(UNIX_EPOCH) {
            Ok(after) => after.as_nanos() as i128,
            Err(before) => -(before.duration().as_nanos() as i128),
        };
        Some(format!("{resolved}\0{}\0{nanos}", info.len()))
    };
    match filepath::is_abs(path) {
        true => stamp().unwrap_or_default(),
        false => String::new(),
    }
}
