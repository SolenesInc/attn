use attn_foundation::config;
use attn_rt::files::Fs;

/// This daemon runs only a part of attn. On the data of an instance it would leave the work of the other parts undone, so
/// it starts only where a data directory and a port of its own are named.
pub fn check(fs: &Fs) -> Result<(), String> {
    for name in ["ATTN_DATA_DIR", "ATTN_WS_PORT"] {
        if config::trimmed_env(name).is_empty() {
            return Err(format!(
                "refusing to start: {name} is not set. This daemon runs only a part of attn, so it opens no instance's data and does not read ATTN_INSTANCE. Name a data directory of its own in ATTN_DATA_DIR and a port in ATTN_WS_PORT"
            ));
        }
    }
    let resolved = |path: &str| {
        config::canonical_runtime_path(fs, path)
            .map_err(|err| format!("refusing to start: resolve {path}: {err}"))
    };
    let database = format!("{}/home.db", config::data_dir());
    let named = config::db_path();
    if resolved(&named)? != resolved(&database)? {
        return Err(format!(
            "refusing to start: ATTN_DB_PATH is {named}, and this daemon opens only {database}"
        ));
    }
    let home = config::user_home_dir().ok_or(
        "refusing to start: HOME is not set, so this daemon cannot tell which folders hold an instance's data",
    )?;
    let home = resolved(&home)?;
    let home = home.trim_end_matches('/');
    for path in [config::data_dir(), config::socket_path()] {
        let at = resolved(&path)?;
        let holder = at
            .strip_prefix(home)
            .and_then(|below| below.strip_prefix('/'))
            .and_then(|below| below.split('/').next())
            .unwrap_or_default();
        if holder == ".attn" || holder.starts_with(".attn-") {
            return Err(format!(
                "refusing to start: {path} is in {home}/{holder}, where an attn instance keeps its data, and this daemon runs only a part of attn"
            ));
        }
    }
    Ok(())
}
