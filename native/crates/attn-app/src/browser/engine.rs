use std::path::{Path, PathBuf};

const LOCK: &str = include_str!("../../../../../internal/chromium/engine.lock");
pub const FRAMEWORK: &str = "Chromium Embedded Framework.framework";

/// The bundle folder that holds an app's Chromium engine and helpers, `Contents/Frameworks`, for its executable in
/// `Contents/MacOS`. Chromium's sandbox lets the helpers read only inside the app's bundle.
pub fn frameworks(executable: &Path) -> Option<PathBuf> {
    Some(executable.parent()?.parent()?.join("Frameworks"))
}

pub fn api_version() -> Option<i32> {
    pinned("api_version")?.parse().ok()
}

/// The Chromium version the pinned engine is built from, as the Chrome Web Store asks for it.
pub fn chromium_version() -> Option<&'static str> {
    pinned("version")?
        .split_once("chromium-")
        .map(|(_, chromium)| chromium)
}

fn pinned(key: &str) -> Option<&'static str> {
    LOCK.lines()
        .map(str::trim)
        .filter(|line| !line.starts_with('#'))
        .find_map(|line| line.strip_prefix(key)?.strip_prefix('='))
}
