use std::collections::HashMap;
use std::ffi::CString;
use std::os::unix::fs::PermissionsExt;

use attn_rt::files::{Fs, Outside};
use attn_rt::golang::filepath;

use crate::config;

const WRAPPER_PATH_ENV: &str = "ATTN_WRAPPER_PATH";
const ATTN_BINARY_NAME: &str = "attn";

/// What an agent's process gets on top of its machine's environment. Entries are NAME=value.
#[derive(Clone, Debug, Default)]
pub struct Agent {
    pub name: String,
    pub caller: String,
    pub attn: String,
    pub own: Vec<String>,
    pub routing: Vec<String>,
}

impl Agent {
    pub fn env(&self, env: &[String]) -> Vec<String> {
        let mut env = with_active_attn_first(env, &self.attn);
        env = without(&env, &["ATTN_TERMINAL_ID", "ATTN_SESSION_ID", "ATTN_AGENT"]);
        if !self.name.is_empty() {
            let mut inside = vec![
                "ATTN_INSIDE_APP=1".into(),
                format!("ATTN_TERMINAL_ID={}", self.caller),
                format!("ATTN_AGENT={}", self.name),
            ];
            if !self.attn.is_empty() {
                inside.push(format!("{WRAPPER_PATH_ENV}={}", self.attn));
            }
            env = merge_environment(&env, &inside);
        }
        merge_environment(&merge_environment(&env, &self.own), &self.routing)
    }
}

fn name_of(entry: &str) -> &str {
    entry.split_once('=').map_or(entry, |(name, _)| name)
}

pub fn without(env: &[String], names: &[&str]) -> Vec<String> {
    let kept = env.iter().filter(|entry| !names.contains(&name_of(entry)));
    kept.cloned().collect()
}

pub fn attn_beside(fs: &Fs, daemon_binary: &str) -> String {
    let beside = filepath::join(&[&filepath::dir(daemon_binary), ATTN_BINARY_NAME]);
    first_executable_path(fs, [beside]).unwrap_or_else(|| daemon_binary.to_string())
}

/// PATH comes last and is read only when nothing before it runs: a folder on it can lie on a disk that never answers.
pub fn active_attn_executable(fs: &Outside) -> String {
    let mut candidates = vec![config::env(WRAPPER_PATH_ENV)];
    if let Some(executable) = config::executable() {
        let beside = filepath::join(&[&filepath::dir(executable), ATTN_BINARY_NAME]);
        candidates.extend([beside, executable.to_string()]);
    }
    if let Some(home) = config::user_home_dir() {
        candidates.push(filepath::join(&[&home, ".local", "bin", "attn"]));
    }
    first_executable_path(fs, candidates)
        .or_else(|| first_executable_path(fs, look_path(fs, ATTN_BINARY_NAME)))
        .unwrap_or_else(|| ATTN_BINARY_NAME.into())
}

/// Go's exec.LookPath: the program of that name on PATH. A match in a relative folder of PATH ends the search with none.
pub fn look_path(fs: &Outside, name: &str) -> Option<String> {
    let runs = |path: &str| {
        let is_file = fs.metadata(path).is_ok_and(|info| !info.is_dir());
        is_file && CString::new(path).is_ok_and(|path| may_execute(&path))
    };
    if name.contains('/') {
        return runs(name).then(|| name.to_string());
    }
    let path = config::env("PATH");
    let mut found = filepath::split_list(&path)
        .into_iter()
        .map(|dir| filepath::join(&[if dir.is_empty() { "." } else { dir }, name]));
    found
        .find(|path| runs(path))
        .filter(|path| filepath::is_abs(path))
}

fn may_execute(path: &CString) -> bool {
    let answer =
        unsafe { libc::faccessat(libc::AT_FDCWD, path.as_ptr(), libc::X_OK, libc::AT_EACCESS) };
    answer == 0
}

pub fn with_active_attn_first(env: &[String], executable: &str) -> Vec<String> {
    let dir = match executable.trim() {
        "" => return env.to_vec(),
        executable => filepath::dir(executable),
    };
    if dir == "." {
        return env.to_vec();
    }
    let mut out: Vec<String> = Vec::with_capacity(env.len() + 1);
    let mut path_at = None;
    for entry in env {
        if entry.starts_with("PATH=") {
            if path_at.is_some() {
                continue;
            }
            path_at = Some(out.len());
        }
        out.push(entry.clone());
    }
    let path = path_at.map_or("", |at| &out[at]["PATH=".len()..]);
    let key = |entry: &str| match entry {
        "" => String::new(),
        entry => filepath::clean(entry),
    };
    let mut seen = vec![key(&dir)];
    let mut entries = vec![&dir[..]];
    for entry in filepath::split_list(path) {
        if !seen.contains(&key(entry)) {
            seen.push(key(entry));
            entries.push(entry);
        }
    }
    let path = format!("PATH={}", entries.join(":"));
    match path_at {
        Some(at) => out[at] = path,
        None => out.push(path),
    }
    out
}

pub fn first_executable_path(
    fs: &Fs,
    candidates: impl IntoIterator<Item = String>,
) -> Option<String> {
    let runs = |path: &str| {
        let info = fs.metadata(path);
        info.is_ok_and(|info| !info.is_dir() && info.permissions().mode() & 0o111 != 0)
    };
    let mut candidates = candidates.into_iter().map(|path| path.trim().to_string());
    candidates.find(|path| !path.is_empty() && runs(path))
}

/// Each name once, where it first stood, with its last value.
pub fn merge_environment(base: &[String], overlay: &[String]) -> Vec<String> {
    if overlay.is_empty() {
        return base.to_vec();
    }
    let mut merged: Vec<String> = Vec::with_capacity(base.len() + overlay.len());
    let mut index = HashMap::new();
    for entry in base.iter().chain(overlay) {
        match index.get(name_of(entry)) {
            Some(at) => merged[*at] = entry.clone(),
            None => {
                index.insert(name_of(entry), merged.len());
                merged.push(entry.clone());
            }
        }
    }
    merged
}

/// Empty when the environment does not set it.
pub fn lookup<'a>(env: &'a [String], name: &str) -> &'a str {
    let set = env.iter().rev().filter_map(|entry| entry.split_once('='));
    let mut values = set.filter(|(key, _)| *key == name);
    values.next().map_or("", |(_, value)| value)
}
