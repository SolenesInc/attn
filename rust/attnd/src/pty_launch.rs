use std::fs::OpenOptions;
use std::path::{Path, PathBuf};

use attn_rt::files::{self, Fs};
use attn_rt::golang::filepath;

use crate::pty::Error;
use crate::ptybackend::SpawnOptions;
use attn_foundation::launchcontract::PreparedLaunchAttempt;
use attn_foundation::launchenv::{self, merge_environment, without};

pub struct PreparedLaunch {
    pub agent: String,
    pub attempts: Vec<PreparedLaunchAttempt>,
}

impl PreparedLaunch {
    pub async fn cleanup_except(self, keep: Option<usize>) {
        files::run(move |fs| {
            for (index, attempt) in self.attempts.iter().enumerate() {
                if Some(index) != keep && !attempt.cleanup_dir.is_empty() {
                    let _ = fs.remove_dir_all(&attempt.cleanup_dir);
                }
            }
        })
        .await;
    }
}

impl SpawnOptions {
    pub fn validate(&self, fs: &Fs) -> Result<(), Error> {
        if self.cwd.trim().is_empty() {
            return Err(Error::other("missing cwd"));
        }
        match fs.metadata(&self.cwd) {
            Err(err) => Err(Error::Io(
                err.kind(),
                format!(
                    "working directory {:?}: stat {}: {}",
                    self.cwd,
                    self.cwd,
                    go_errno(&err)
                ),
            )),
            Ok(info) if !info.is_dir() => Err(Error::other(format!(
                "working directory {:?} is not a directory",
                self.cwd
            ))),
            Ok(_) => Ok(()),
        }
    }
}

pub fn go_errno(err: &std::io::Error) -> String {
    match err.kind() {
        std::io::ErrorKind::NotFound => "no such file or directory".to_string(),
        std::io::ErrorKind::PermissionDenied => "permission denied".to_string(),
        _ => err.to_string(),
    }
}

struct ShellPaneLaunch {
    args: Vec<String>,
    env: Vec<String>,
    overlay_dir: String,
}

pub fn prepare_launch(
    fs: &Fs,
    opts: &SpawnOptions,
    logf: &dyn Fn(String),
) -> Result<PreparedLaunch, Error> {
    if opts.agent != "shell" {
        return Err(Error::other("missing prepared agent command"));
    }
    let attn = launchenv::active_attn_executable(fs);
    let env = build_spawn_env(opts, &attn);
    let attn_dir = filepath::dir(&attn);
    let shells = if opts.shell.is_empty() {
        preferred_shell_candidates(&get_user_login_shell(fs))
    } else {
        vec![opts.shell.clone()]
    };
    let mut attempts = Vec::new();
    let mut failures = Vec::new();
    for shell in shells {
        match prepare_shell_pane_launch(fs, &shell, &env, &attn_dir) {
            Err(err) => {
                failures.push(format!("{shell}: {err}"));
                logf(format!(
                    "pty launch: could not prepare shell={shell}: {err}; trying fallback shell"
                ));
            }
            Ok(launch) => attempts.push(PreparedLaunchAttempt {
                executable: shell.clone(),
                args: launch.args,
                env: launch.env,
                cwd: opts.cwd.clone(),
                cleanup_dir: launch.overlay_dir,
                shell_path: shell,
            }),
        }
    }
    if attempts.is_empty() {
        return Err(Error::other(format!(
            "no terminal shell could be prepared: {}",
            failures.join("; ")
        )));
    }
    Ok(PreparedLaunch {
        agent: "shell".to_string(),
        attempts,
    })
}

/// A Mac asks the account first, because an app started from the Dock has the SHELL of launchd.
pub fn get_user_login_shell(fs: &Fs) -> String {
    let named = std::env::var("SHELL").unwrap_or_default();
    let chosen = if cfg!(target_os = "macos") {
        [account_shell(fs), named]
    } else {
        [named, account_shell(fs)]
    };
    let mut chosen = chosen.iter().map(|shell| shell.trim());
    chosen
        .find(|shell| !shell.is_empty())
        .unwrap_or("/bin/bash")
        .to_string()
}

/// The shell of the user's account, from wherever the system keeps accounts. It can read files, so it takes an Fs.
fn account_shell(_: &Fs) -> String {
    let mut account: libc::passwd = unsafe { std::mem::zeroed() };
    // 16 KiB is what getconf GETPW_R_SIZE_MAX's 1,024 becomes with room for the longest account fields.
    let mut text = vec![0; 16 << 10];
    let mut found = std::ptr::null_mut();
    unsafe {
        libc::getpwuid_r(
            libc::getuid(),
            &raw mut account,
            text.as_mut_ptr(),
            text.len(),
            &raw mut found,
        );
        if found.is_null() || account.pw_shell.is_null() {
            return String::new();
        }
        std::ffi::CStr::from_ptr(account.pw_shell)
            .to_string_lossy()
            .into_owned()
    }
}

fn preferred_shell_candidates(primary: &str) -> Vec<String> {
    let mut candidates: Vec<String> = Vec::new();
    let zsh = if cfg!(target_os = "macos") {
        "/bin/zsh"
    } else {
        ""
    };
    for shell in [primary, zsh, "/bin/bash", "/bin/sh"] {
        if !shell.is_empty() && !candidates.iter().any(|seen| seen == shell) {
            candidates.push(shell.to_string());
        }
    }
    candidates
}

fn environ() -> Vec<String> {
    std::env::vars_os()
        .map(|(key, value)| format!("{}={}", key.to_string_lossy(), value.to_string_lossy()))
        .collect()
}

fn lookup<'a>(env: &'a [String], key: &str) -> Option<&'a str> {
    let set = env.iter().filter_map(|entry| entry.split_once('='));
    set.filter(|(name, _)| *name == key)
        .map(|(_, value)| value)
        .next_back()
}

fn build_spawn_env(opts: &SpawnOptions, attn: &str) -> Vec<String> {
    let env = merge_environment(&environ(), &opts.login_shell_env);
    let env = without(
        &env,
        &[
            "ATTN_PAUSE_AT",
            "ATTN_PAUSE_SOCK",
            "NO_COLOR",
            "TERM_PROGRAM_VERSION",
        ],
    );
    let env = merge_environment(
        &env,
        &[
            "TERM=xterm-256color",
            "TERM_PROGRAM=ghostty",
            "COLORTERM=truecolor",
        ]
        .map(String::from),
    );
    let env = launchenv::with_active_attn_first(&env, attn);
    let env = without(&env, &["ATTN_TERMINAL_ID", "ATTN_SESSION_ID", "ATTN_AGENT"]);
    let env = without(
        &merge_environment(&env, &opts.daemon_env),
        &["ATTN_HOST", "ATTN_PTY_HOST_NAME"],
    );
    if opts.host_name.is_empty() {
        return env;
    }
    merge_environment(&env, &[format!("ATTN_HOST={}", opts.host_name)])
}

fn shell_kind(fs: &Fs, shell: &str) -> &'static str {
    let named = |path: &Path| {
        path.file_name()
            .map(|name| name.to_string_lossy().trim_end_matches(".exe").to_string())
            .unwrap_or_default()
    };
    let resolved = fs
        .canonicalize(shell)
        .unwrap_or_else(|_| PathBuf::from(shell));
    let names = [named(Path::new(shell)), named(&resolved)];
    names
        .iter()
        .find_map(|name| {
            ["zsh", "bash", "sh", "fish"]
                .into_iter()
                .find(|kind| kind == name)
        })
        .unwrap_or("")
}

fn overlay(fs: &Fs, name: &str, files: &[(&str, &str)]) -> Result<String, Error> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let dir = std::env::temp_dir().join(format!(
        "attn-{name}-startup-{}",
        uuid::Uuid::new_v4().simple()
    ));
    let create = || -> std::io::Result<()> {
        fs.create_dir(&dir, 0o700)?;
        for (file, content) in files {
            fs.open(
                OpenOptions::new().write(true).create_new(true).mode(0o600),
                dir.join(file),
            )?
            .write_all(content.as_bytes())?;
        }
        Ok(())
    };
    create().map_err(|err| {
        let _ = fs.remove_dir_all(&dir);
        Error::other(format!("write {name} startup overlay: {err}"))
    })?;
    Ok(dir.to_string_lossy().into_owned())
}

fn startup_env(env: &[String], file: &str) -> Vec<String> {
    let user = lookup(env, "ENV");
    vec![
        format!("ENV={file}"),
        format!("ATTN_SHELL_USER_ENV={}", user.unwrap_or_default()),
        format!("ATTN_SHELL_USER_ENV_IS_SET={}", u8::from(user.is_some())),
    ]
}

fn shell_quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}

fn prepare_shell_pane_launch(
    fs: &Fs,
    shell: &str,
    env: &[String],
    attn_dir: &str,
) -> Result<ShellPaneLaunch, Error> {
    let args = |rest: &[&str]| {
        std::iter::once(shell)
            .chain(rest.iter().copied())
            .map(String::from)
            .collect::<Vec<_>>()
    };
    match shell_kind(fs, shell) {
        "zsh" => {
            let dir = overlay(
                fs,
                "zsh",
                &[
                    (".zshenv", include_str!("shell/zshenv")),
                    ("attn-osc133.zsh", include_str!("shell/attn-osc133.zsh")),
                ],
            )?;
            let mut start = vec![
                format!("ZDOTDIR={dir}"),
                format!("ATTN_SHELL_INIT_DIR={dir}"),
                format!("ATTN_SHELL_ATTN_DIR={attn_dir}"),
            ];
            start
                .extend(lookup(env, "ZDOTDIR").map(|dir| format!("ATTN_SHELL_USER_ZDOTDIR={dir}")));
            Ok(ShellPaneLaunch {
                args: args(&["-l"]),
                env: merge_environment(env, &start),
                overlay_dir: dir,
            })
        }
        "bash" => {
            let dir = overlay(
                fs,
                "bash",
                &[
                    ("attn-startup.bash", include_str!("shell/attn-startup.bash")),
                    ("attn-osc133.bash", include_str!("shell/attn-osc133.bash")),
                ],
            )?;
            let mut start = vec![
                format!("ATTN_SHELL_INIT_DIR={dir}"),
                format!("ATTN_SHELL_ATTN_DIR={attn_dir}"),
            ];
            let startup = format!("{dir}/attn-startup.bash");
            // The bash 3.2 of macOS does not read ENV when it starts as a POSIX login shell.
            let args = if cfg!(target_os = "macos") && shell == "/bin/bash" {
                args(&["--rcfile", &startup, "-i"])
            } else {
                start.extend(startup_env(env, &startup));
                args(&["--posix", "-l"])
            };
            Ok(ShellPaneLaunch {
                args,
                env: merge_environment(env, &start),
                overlay_dir: dir,
            })
        }
        "sh" => {
            let dir = overlay(
                fs,
                "sh",
                &[("attn-startup.sh", include_str!("shell/attn-startup.sh"))],
            )?;
            let mut start = startup_env(env, &format!("{dir}/attn-startup.sh"));
            start.push(format!("ATTN_SHELL_ATTN_DIR={attn_dir}"));
            Ok(ShellPaneLaunch {
                args: args(&["-i"]),
                env: merge_environment(env, &start),
                overlay_dir: dir,
            })
        }
        "fish" if !attn_dir.is_empty() => {
            let dir = shell_quote(attn_dir);
            Ok(ShellPaneLaunch {
                args: args(&[
                    "-l",
                    "-C",
                    &format!("set -gx PATH {dir} (string match -v -- {dir} $PATH)"),
                ]),
                env: env.to_vec(),
                overlay_dir: String::new(),
            })
        }
        _ => Ok(ShellPaneLaunch {
            args: args(&["-l"]),
            env: env.to_vec(),
            overlay_dir: String::new(),
        }),
    }
}
