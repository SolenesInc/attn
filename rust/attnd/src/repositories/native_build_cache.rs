use std::path::{Path, PathBuf};

use attn_foundation::toolhome;
use attn_git::disk;
use attn_rt::CancelCtx;
use attn_rt::files::Fs;
use attn_rt::golang::filepath;

pub const PRUNE_KIND: &str = "native_build_cache_prune";

/// The cache that every checkout shares.
const WORKSPACE: &str = "native";

pub fn root() -> Result<String, String> {
    Ok(filepath::join(&[
        &toolhome::dir()?,
        ".cargo",
        "attn-native-build",
    ]))
}

/// Removes each cache whose checkout is gone, and returns those. A cache lies at the path of its checkout, below
/// `cache_dir` as the checkout lies below `checkout_dir`.
pub fn prune_caches_of_gone_checkouts(
    fs: &Fs,
    ctx: &CancelCtx,
    cache_dir: &Path,
    checkout_dir: &Path,
    logf: &dyn Fn(&str),
) -> Vec<PathBuf> {
    let entries = match disk::read_dir(fs, cache_dir) {
        Ok(entries) => entries,
        Err(err) => {
            if !err.not_found() {
                logf(&format!(
                    "native build cache: reading {}: {err}",
                    cache_dir.display()
                ));
            }
            return Vec::new();
        }
    };
    let mut removed = Vec::new();
    for entry in entries {
        if ctx.err().is_some() {
            return removed;
        }
        let name = entry.file_name();
        if !entry.file_type().is_ok_and(|kind| kind.is_dir()) || name == WORKSPACE {
            continue;
        }
        let cache = cache_dir.join(&name);
        let mirrored = checkout_dir.join(&name);
        match disk::stat(fs, &mirrored) {
            Err(err) if err.not_found() => match disk::remove_all(fs, &cache) {
                Ok(()) => removed.push(cache),
                Err(err) => logf(&format!(
                    "native build cache: removing {}: {err}",
                    cache.display()
                )),
            },
            Ok(info) if info.is_dir() => removed.extend(prune_caches_of_gone_checkouts(
                fs, ctx, &cache, &mirrored, logf,
            )),
            _ => {}
        }
    }
    removed
}

#[cfg(test)]
mod tests {
    use attn_rt::files;

    use super::*;

    #[tokio::test]
    async fn only_the_caches_of_checkouts_that_are_gone_are_removed() {
        let root = tempfile::tempdir().unwrap();
        let at = |path: &str| root.path().join(path);
        let (caches, checkouts) = (at("caches"), at("checkouts"));
        let made = [
            at("caches/work/kept/target"),
            at("caches/work/gone/target"),
            at("caches/work/native"),
            at("checkouts/work/kept/target"),
        ];
        let removed = files::run(move |fs| {
            for dir in &made {
                fs.create_dir_all(dir, 0o755).unwrap();
            }
            let ctx = CancelCtx::background();
            let removed = prune_caches_of_gone_checkouts(fs, &ctx, &caches, &checkouts, &|line| {
                panic!("{line}")
            });
            assert!(fs.metadata(&made[0]).is_ok() && fs.metadata(&made[2]).is_ok());
            let ended = CancelCtx::background();
            ended.cancel();
            let none =
                prune_caches_of_gone_checkouts(fs, &ended, &caches, Path::new("/none"), &|_| {});
            assert!(none.is_empty());
            removed
        });
        assert_eq!(removed.await, [at("caches/work/gone")]);
    }
}
