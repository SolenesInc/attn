use std::collections::VecDeque;
use std::io::ErrorKind;

use attn_foundation::launchenv::merge_environment;
use attn_rt::files::{self, Fs};
use attn_rt::golang::filepath::{base, join};
use attn_rt::golang::text::PathError;

use super::launch::Command;

const ZSH_INTEGRATION_FILE: &str = "attn-osc133.zsh";
const BASH_INTEGRATION_FILE: &str = "attn-osc133.bash";
const BASH_STARTUP_FILE: &str = "attn-startup.bash";
const SH_STARTUP_FILE: &str = "attn-startup.sh";

/// Which startup files a shell reads, by its own name or by the name of what a link leads to.
fn shell_kind(fs: &Fs, shell: &str) -> &'static str {
    let resolved = fs.canonicalize(shell).ok();
    let resolved = resolved.map(|path| path.to_string_lossy().into_owned());
    let mut names = VecDeque::from([shell]);
    names.extend(resolved.as_deref());
    let kinds = ["zsh", "bash", "sh", "fish"];
    let mut found = names.iter().filter_map(|path| {
        let name = base(path);
        let name = name.strip_suffix(".exe").unwrap_or(name);
        kinds.into_iter().find(|kind| *kind == name)
    });
    found.next().unwrap_or("")
}

pub fn prepare_shell_pane_launch(
    fs: &Fs,
    shell: &str,
    env: &[String],
    attn_dir: &str,
) -> Result<Command, String> {
    match shell_kind(fs, shell) {
        "zsh" => prepare_zsh(fs, shell, env, attn_dir),
        "bash" => prepare_bash(fs, shell, env, attn_dir),
        "sh" => prepare_sh(fs, shell, env, attn_dir),
        "fish" if !attn_dir.is_empty() => {
            let dir = shell_quote(attn_dir);
            let set = format!("set -gx PATH {dir} (string match -v -- {dir} $PATH)");
            Ok(Command::new(&[shell, "-l", "-C", &set], env.to_vec()))
        }
        _ => Ok(Command::new(&[shell, "-l"], env.to_vec())),
    }
}

/// A folder with startup files that run the user's own.
fn overlay(fs: &Fs, shell: &str, files: &[(&str, &str)]) -> Result<String, String> {
    let above = files::temp_dir();
    let dir = fs
        .create_temp_dir(&above, &format!("attn-{shell}-startup-"))
        .map_err(|err| {
            let asked = if err.kind() == ErrorKind::NotFound {
                "stat"
            } else {
                "mkdir"
            };
            let why = PathError::new(asked, &above.to_string_lossy(), err);
            format!("create {shell} startup overlay: {why}")
        })?;
    let path = dir.to_string_lossy().into_owned();
    for (name, content) in files {
        let file = join(&[&path, name]);
        if let Err(err) = fs.write(&file, content, 0o600) {
            let _ = fs.remove_dir_all(&dir);
            let why = PathError::new("open", &file, err);
            return Err(format!("write {shell} startup overlay {name}: {why}"));
        }
    }
    Ok(path)
}

fn prepare_zsh(fs: &Fs, shell: &str, env: &[String], attn_dir: &str) -> Result<Command, String> {
    let files = [
        (".zshenv", include_str!("shell/zshenv")),
        (ZSH_INTEGRATION_FILE, include_str!("shell/attn-osc133.zsh")),
    ];
    let overlay_dir = overlay(fs, "zsh", &files)?;
    let mut start = vec![
        format!("ZDOTDIR={overlay_dir}"),
        format!("ATTN_SHELL_INIT_DIR={overlay_dir}"),
        format!("ATTN_SHELL_ATTN_DIR={attn_dir}"),
    ];
    if let Some(own) = lookup_env(env, "ZDOTDIR") {
        start.push(format!("ATTN_SHELL_USER_ZDOTDIR={own}"));
    }
    Ok(Command {
        overlay_dir,
        ..Command::new(&[shell, "-l"], merge_environment(env, &start))
    })
}

fn prepare_bash(fs: &Fs, shell: &str, env: &[String], attn_dir: &str) -> Result<Command, String> {
    let files = [
        (BASH_STARTUP_FILE, include_str!("shell/attn-startup.bash")),
        (
            BASH_INTEGRATION_FILE,
            include_str!("shell/attn-osc133.bash"),
        ),
    ];
    let overlay_dir = overlay(fs, "bash", &files)?;
    let startup = join(&[&overlay_dir, BASH_STARTUP_FILE]);
    let mut start = vec![
        format!("ATTN_SHELL_INIT_DIR={overlay_dir}"),
        format!("ATTN_SHELL_ATTN_DIR={attn_dir}"),
    ];
    // The bash 3.2 of macOS reads no ENV when it starts as a login shell in POSIX mode.
    let macos_system_bash = cfg!(target_os = "macos") && shell == "/bin/bash";
    let args: &[&str] = if macos_system_bash {
        &[shell, "--rcfile", &startup, "-i"]
    } else {
        start.extend(startup_env(env, &startup));
        &[shell, "--posix", "-l"]
    };
    Ok(Command {
        overlay_dir,
        ..Command::new(args, merge_environment(env, &start))
    })
}

fn prepare_sh(fs: &Fs, shell: &str, env: &[String], attn_dir: &str) -> Result<Command, String> {
    let files = [(SH_STARTUP_FILE, include_str!("shell/attn-startup.sh"))];
    let overlay_dir = overlay(fs, "sh", &files)?;
    let mut start = startup_env(env, &join(&[&overlay_dir, SH_STARTUP_FILE])).to_vec();
    start.push(format!("ATTN_SHELL_ATTN_DIR={attn_dir}"));
    Ok(Command {
        overlay_dir,
        ..Command::new(&[shell, "-i"], merge_environment(env, &start))
    })
}

fn startup_env(env: &[String], file: &str) -> [String; 3] {
    let own = lookup_env(env, "ENV");
    [
        format!("ENV={file}"),
        format!("ATTN_SHELL_USER_ENV={}", own.unwrap_or_default()),
        format!("ATTN_SHELL_USER_ENV_IS_SET={}", u8::from(own.is_some())),
    ]
}

/// The first value of a name, or None when it is not set.
fn lookup_env<'a>(env: &'a [String], name: &str) -> Option<&'a str> {
    env.iter()
        .find_map(|entry| entry.strip_prefix(name)?.strip_prefix('='))
}

/// Whether attn's startup files make a shell mark its prompts and commands.
pub fn shell_integration_expected(fs: &Fs, shell: &str, env: &[String]) -> bool {
    let refused = lookup_env(env, "ATTN_NO_SHELL_INTEGRATION").is_some_and(|off| !off.is_empty());
    !refused && ["fish", "zsh", "bash"].contains(&shell_kind(fs, shell))
}

pub fn shell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', r"'\''"))
}
