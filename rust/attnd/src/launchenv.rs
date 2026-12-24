use std::collections::HashMap;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use attn_rt::files::Fs;

pub fn is_executable_file(fs: &Fs, path: &Path) -> bool {
    fs.metadata(path)
        .is_ok_and(|info| info.is_file() && info.permissions().mode() & 0o111 != 0)
}

pub fn environ() -> Vec<String> {
    std::env::vars_os()
        .map(|(key, value)| format!("{}={}", key.to_string_lossy(), value.to_string_lossy()))
        .collect()
}

pub fn lookup<'a>(env: &'a [String], key: &str) -> Option<&'a str> {
    env.iter().find_map(|entry| {
        entry
            .split_once('=')
            .filter(|(name, _)| *name == key)
            .map(|(_, value)| value)
    })
}

pub fn without(env: Vec<String>, keys: &[&str]) -> Vec<String> {
    env.into_iter()
        .filter(|entry| !keys.contains(&entry.split('=').next().unwrap_or_default()))
        .collect()
}

pub fn merge_environment(base: Vec<String>, overlay: Vec<String>) -> Vec<String> {
    let mut merged: Vec<String> = Vec::with_capacity(base.len() + overlay.len());
    let mut index: HashMap<String, usize> = HashMap::new();
    for entry in base.into_iter().chain(overlay) {
        let key = entry.split('=').next().unwrap_or_default().to_string();
        match index.get(&key) {
            Some(at) => merged[*at] = entry,
            None => {
                index.insert(key, merged.len());
                merged.push(entry);
            }
        }
    }
    merged
}

pub fn active_attn_executable(fs: &Fs) -> PathBuf {
    let mut candidates: Vec<PathBuf> = Vec::new();
    candidates.extend(
        std::env::var("ATTN_WRAPPER_PATH")
            .ok()
            .map(|path| path.trim().to_string())
            .filter(|path| !path.is_empty())
            .map(PathBuf::from),
    );
    if let Ok(executable) = std::env::current_exe() {
        candidates.extend(executable.parent().map(|dir| dir.join("attn")));
        candidates.push(executable);
    }
    candidates
        .extend(std::env::var_os("HOME").map(|home| Path::new(&home).join(".local/bin/attn")));
    candidates.extend(
        std::env::var_os("PATH")
            .iter()
            .flat_map(std::env::split_paths)
            .map(|dir| dir.join("attn")),
    );
    candidates
        .into_iter()
        .find(|path| is_executable_file(fs, path))
        .unwrap_or_else(|| PathBuf::from("attn"))
}

pub fn with_active_attn_first(env: Vec<String>, executable: &Path) -> Vec<String> {
    let Some(dir) = executable
        .parent()
        .filter(|dir| !dir.as_os_str().is_empty())
        .map(|dir| dir.to_string_lossy().into_owned())
    else {
        return env;
    };
    let path = lookup(&env, "PATH").unwrap_or_default().to_string();
    let mut entries = vec![dir];
    for entry in path.split(':').filter(|_| !path.is_empty()) {
        if !entries.iter().any(|seen| seen == entry) {
            entries.push(entry.to_string());
        }
    }
    merge_environment(env, vec![format!("PATH={}", entries.join(":"))])
}
