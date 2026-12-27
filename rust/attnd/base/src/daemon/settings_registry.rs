use std::path::Path;

use attn_foundation::setting::{Class, Setting};
use attn_foundation::{config, setting};
use attn_rt::files::Fs;
use attn_rt::golang::filepath;
use attn_rt::golang::text::to_lower;

use crate::desktops_files::notebooks_of_others::FolderOnDisk;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

pub const CONTEXT_WINDOW_CAPS: (i64, i64) = (10_000, 2_000_000);

pub fn lookup_setting(key: &str) -> Option<&'static Setting> {
    let spec = setting::lookup(key).filter(|spec| !spec.internal)?;
    let of_agents = [&setting::TERMINAL_EXECUTABLE, &setting::CHAT_EXECUTABLE];
    let names_an_agent = of_agents.iter().any(|family| family.key == spec.key) && spec.key != key;
    if names_an_agent && harness_of_executable_setting(key).is_none() {
        return None;
    }
    Some(spec)
}

/// The harness whose program the key names.
pub fn harness_of_executable_setting(key: &str) -> Option<String> {
    let key = to_lower(key);
    let named = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit();
    let kinds = ["_terminal_executable", "_chat_executable"].iter();
    let mut agents = kinds.filter_map(|kind| Some(key.trim().strip_suffix(kind)?.trim()));
    let agent = agents.find(|agent| {
        agent.starts_with(named) && agent.chars().all(|c| named(c) || c == '-' || c == '_')
    });
    agent.map(String::from)
}

pub fn whole(value: &str) -> Option<i64> {
    value.trim().parse().ok()
}

pub fn within(number: i64, (min, max): (i64, i64)) -> bool {
    (min..=max).contains(&number)
}

pub fn check_bounded_int(label: &str, value: &str, bounds: (i64, i64)) -> Result<(), String> {
    let number = whole(value).ok_or_else(|| format!("{label} must be a whole number"))?;
    match within(number, bounds) {
        true => Ok(()),
        false => Err(format!(
            "{label} must be between {} and {}",
            bounds.0, bounds.1
        )),
    }
}

pub fn in_home(path: &str) -> Result<String, String> {
    match path.strip_prefix("~/") {
        None => Ok(path.into()),
        Some(rest) => {
            let home = config::user_home_dir()
                .ok_or("cannot determine home directory: $HOME is not defined")?;
            Ok(filepath::join(&[&home, rest]))
        }
    }
}

/// The folder that somebody named, as an absolute path outside attn's own data folder. Empty for an empty one.
pub fn normalize_external_root(fs: &Fs, value: &str) -> Result<String, String> {
    let value = value.trim();
    if value.is_empty() {
        return Ok(String::new());
    }
    let path = in_home(value)?;
    if !filepath::is_abs(&path) {
        return Err("must be an absolute path".into());
    }
    let clean = filepath::clean(&path);
    if in_data_folder(fs, &clean) {
        return Err(format!(
            "must be outside the attn data dir ({})",
            config::data_dir()
        ));
    }
    Ok(clean)
}

pub fn in_data_folder(fs: &Fs, path: &str) -> bool {
    let data_folder = FolderOnDisk::at(fs, &config::data_dir());
    data_folder.holds(fs, path) || data_folder.holds(fs, &canonicalize_for_comparison(fs, path))
}

/// The path with its links resolved. The part that does not exist stays as it is written.
pub fn canonicalize_for_comparison(fs: &Fs, path: &str) -> String {
    let clean = filepath::clean(path);
    let there = Path::new(&clean)
        .ancestors()
        .find(|ancestor| fs.metadata(ancestor).is_ok());
    let Some(there) = there.and_then(Path::to_str) else {
        return clean;
    };
    match filepath::eval_symlinks(fs, there) {
        Ok(resolved) => filepath::join(&[&resolved, &clean[there.len()..]]),
        Err(_) => clean,
    }
}

#[methods]
impl Daemon {
    pub fn setting(&self, setting: &Setting) -> String {
        if setting.class == Class::Home {
            let status = self.enrollment_status();
            if !status.is_home() {
                let copied = self
                    .store
                    .copied_setting(&setting.key, status.copied_from());
                return setting.with_default(&copied).into();
            }
        }
        setting
            .with_default(&self.store.setting(&setting.key))
            .into()
    }

    pub fn on(&self, setting: &Setting) -> bool {
        setting::parse_bool(&self.setting(setting))
    }
}
