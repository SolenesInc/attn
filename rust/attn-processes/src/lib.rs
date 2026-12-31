//! The processes a program started, by the arguments it gave them, for the daemon and the native app.

#[cfg(target_os = "macos")]
mod darwin;

#[cfg(target_os = "macos")]
pub use darwin::{Arguments, child_arguments, children, listed, open_files, sysctl, vnode_path};

pub const ROLE_CHROMIUM_RENDERER: &str = "chromium_renderer";
pub const ROLE_CHROMIUM_GPU: &str = "chromium_gpu";
pub const ROLE_CHROMIUM_NETWORK: &str = "chromium_network";
pub const ROLE_CHROMIUM_STORAGE: &str = "chromium_storage";
pub const ROLE_CHROMIUM_UTILITY: &str = "chromium_utility";

#[cfg(not(target_os = "macos"))]
pub fn child_arguments(_: i32) -> Vec<(i32, Vec<String>)> {
    Vec::new()
}

/// The role that Chromium started a helper for, from its arguments.
pub fn chromium_role(args: &[String]) -> Option<&'static str> {
    let last = |flag: &str| args.iter().rev().find_map(|arg| arg.strip_prefix(flag));
    let service = last("--utility-sub-type=").unwrap_or_default();
    match last("--type=").unwrap_or_default() {
        "" => None,
        "renderer" => Some(ROLE_CHROMIUM_RENDERER),
        "gpu-process" => Some(ROLE_CHROMIUM_GPU),
        _ if service.starts_with("network.") => Some(ROLE_CHROMIUM_NETWORK),
        _ if service.starts_with("storage.") => Some(ROLE_CHROMIUM_STORAGE),
        _ => Some(ROLE_CHROMIUM_UTILITY),
    }
}
