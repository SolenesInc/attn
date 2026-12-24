use attn_foundation::config;
use attn_rt::files::Fs;
use attn_rt::golang::filepath;
use attn_rt::{CancelCtx, files};

use super::HOME_UNIT_ENV;
use super::birth_env::{GRAPHICAL_LOGIN_ENV_NAMES, birth_env};
use crate::run::combined_output;

/// The systemd unit that keeps this instance's daemon running on a Linux home.
pub fn home_unit_name() -> String {
    match &config::instance()[..] {
        "" | "default" => "attn.service".into(),
        instance => format!("attn-{instance}.service"),
    }
}

pub fn home_unit_path() -> Result<String, String> {
    let dir = user_config_dir()?;
    Ok(filepath::join(&[
        &dir,
        "systemd",
        "user",
        &home_unit_name(),
    ]))
}

/// Go's os.UserConfigDir.
fn user_config_dir() -> Result<String, String> {
    let home = std::env::var("HOME").unwrap_or_default();
    if cfg!(target_os = "macos") {
        if home.is_empty() {
            return Err("$HOME is not defined".into());
        }
        return Ok(format!("{home}/Library/Application Support"));
    }
    match std::env::var("XDG_CONFIG_HOME").unwrap_or_default() {
        dir if !dir.is_empty() => {
            if filepath::is_abs(&dir) {
                Ok(dir)
            } else {
                Err("path in $XDG_CONFIG_HOME is relative".into())
            }
        }
        _ if home.is_empty() => Err("neither $XDG_CONFIG_HOME nor $HOME are defined".into()),
        _ => Ok(format!("{home}/.config")),
    }
}

pub fn home_unit_text(executable: &str, env: &[String]) -> String {
    let mut text = format!(
        "[Unit]\nDescription=attn home\nStartLimitIntervalSec=0\n\n[Service]\nExecStart={} daemon\n",
        systemd_quote(executable)
    );
    let mut set = |entry: &str| {
        text += &format!("Environment={}\n", systemd_quote(entry));
    };
    set(&format!("{HOME_UNIT_ENV}=1"));
    for entry in birth_env(env) {
        let name = entry.split('=').next().unwrap_or_default();
        if !GRAPHICAL_LOGIN_ENV_NAMES.contains(&name) {
            set(&entry);
        }
    }
    text + "Restart=always\nRestartSec=2\nKillMode=process\n\n[Install]\nWantedBy=default.target\n"
}

/// Whether the unit started this process. Call it before the process has threads.
pub fn take_home_unit_start() -> bool {
    let started = std::env::var(HOME_UNIT_ENV).is_ok_and(|value| value == "1");
    unsafe { std::env::remove_var(HOME_UNIT_ENV) };
    started
}

fn systemd_quote(value: &str) -> String {
    let mut quoted = String::from('"');
    for c in value.chars() {
        match c {
            '\\' | '"' => quoted.push('\\'),
            '%' | '$' => quoted.push(c),
            _ => {}
        }
        quoted.push(c);
    }
    quoted + "\""
}

/// The unit that runs the daemon of a data folder, when one is installed. Only Linux has them.
pub(super) fn installed_home_unit_for(fs: &Fs, data_dir: &str) -> Option<String> {
    if !cfg!(target_os = "linux") {
        return None;
    }
    let dir = filepath::join(&[&user_config_dir().ok()?, "systemd", "user"]);
    let data_dir = filepath::clean(data_dir);
    let target = systemd_quote(&format!("ATTN_DATA_DIR={data_dir}"));
    let target = format!("Environment={target}");
    let mut units = fs.list(dir).ok()?;
    units.sort();
    units.into_iter().find_map(|path| {
        let name = path.file_name()?.to_str()?;
        if !name.starts_with("attn") || !name.ends_with(".service") {
            return None;
        }
        let text = fs.read(&path).ok()?;
        let names_it = text
            .split(|b| *b == b'\n')
            .any(|line| line == target.as_bytes());
        names_it.then(|| name.to_string())
    })
}

pub(super) async fn installed_home_unit() -> Option<String> {
    files::run(|fs| installed_home_unit_for(fs, &config::data_dir())).await
}

async fn systemctl(ctx: &CancelCtx, what: &str, unit: &str) -> Result<(), String> {
    let ran = combined_output(ctx, "systemctl", &["--user", what, unit]).await;
    let output = ran.output;
    ran.ended
        .map_err(|err| format!("systemctl --user {what} {unit}: {err}: {}", output.trim()))
}

pub(super) async fn stop_home_unit(unit: &str) -> Result<(), String> {
    systemctl(&CancelCtx::background(), "stop", unit).await
}

pub(super) async fn start_home_unit(ctx: &CancelCtx, unit: &str) -> Result<(), String> {
    systemctl(ctx, "start", unit).await
}
