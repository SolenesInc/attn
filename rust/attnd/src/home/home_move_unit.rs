//! The systemd unit that starts a home on Linux. A home that moved here gets one, and the home that left loses its own.

use std::fs::OpenOptions;
use std::io::{ErrorKind, Write};
use std::os::unix::fs::OpenOptionsExt;

use attn_foundation::config;
use attn_foundation::launchenv::look_path;
use attn_harness::harness::environ;
use attn_machine::daemonctl::{home_unit_name, home_unit_path, home_unit_text};
use attn_machine::run::{Ran, combined_output, combined_output_of, start_error};
use attn_rt::files::{self, Fs};
use attn_rt::golang::filepath;
use attn_rt::golang::text::PathError;
use attn_rt::{CancelCtx, process};

use crate::daemon::Daemon;

/// Whether anything is at the path, a link that leads nowhere included.
pub(super) fn is_there(fs: &Fs, path: &str) -> bool {
    fs.symlink_metadata(path).is_ok()
}

pub(super) fn at(op: &'static str, path: &str) -> impl FnOnce(std::io::Error) -> String {
    let path = path.to_string();
    move |err| PathError::new(op, &path, err).to_string()
}

/// Writes the file for its owner alone, or fills the one that is there.
pub(super) fn write_private(fs: &Fs, path: &str, content: &[u8]) -> Result<(), String> {
    let mut how = OpenOptions::new();
    how.create(true).write(true).truncate(true).mode(0o600);
    let mut file = fs.open(&how, path).map_err(at("open", path))?;
    file.write_all(content).map_err(at("write", path))?;
    files::close(file).map_err(at("close", path))
}

fn write_unit(fs: &Fs, path: &str, text: &str) -> Result<bool, String> {
    let dir = filepath::dir(path);
    fs.create_dir_all(&dir, 0o700).map_err(at("mkdir", &dir))?;
    let existed = is_there(fs, path);
    write_private(fs, path, text.as_bytes())?;
    Ok(existed)
}

impl Daemon {
    /// Runs a program of this machine with the environment of the user's login shell.
    pub(super) async fn run_with_login_env(
        &self,
        ctx: &CancelCtx,
        name: &'static str,
        args: &[&str],
    ) -> Ran {
        let env = self.latest_login_env().await;
        if env.is_empty() {
            return combined_output(ctx, name, args).await;
        }
        let found = files::outside(move |fs| look_path(fs, name)).await;
        let Some(found) = found else {
            return Ran::failed(start_error(name, &ErrorKind::NotFound.into()));
        };
        let mut command = process::command(&found);
        let env = env.iter().filter_map(|entry| entry.split_once('='));
        command.args(args).env_clear().envs(env);
        combined_output_of(ctx, name, command).await
    }

    pub(super) async fn run_on_this_machine(
        &self,
        ctx: &CancelCtx,
        name: &'static str,
        args: &[&str],
    ) -> Result<(), String> {
        let ran = self.run_with_login_env(ctx, name, args).await;
        let said = |err| format!("{name} {}: {err}: {}", args.join(" "), ran.output.trim());
        ran.ended.map_err(said)
    }

    pub(super) async fn install_home_unit(&self, ctx: &CancelCtx) -> Result<(), String> {
        if !cfg!(target_os = "linux") {
            return Ok(());
        }
        let executable = config::executable().ok_or("no path names this program")?;
        let path = home_unit_path()?;
        let mut env = environ();
        env.push(format!("ATTN_DATA_DIR={}", self.data_root.display()));
        let instance = config::instance();
        if !instance.is_empty() {
            env.push(format!("ATTN_INSTANCE={instance}"));
        }
        let login = self.latest_login_env().await.into_iter();
        env.extend(login.filter(|entry| {
            let name = entry.split('=').next();
            matches!(name, Some("PATH" | "SSH_AUTH_SOCK"))
        }));
        let text = home_unit_text(executable, &env);
        let to = path.clone();
        let existed = files::run(move |fs| write_unit(fs, &to, &text)).await?;
        for args in [
            &["--user", "daemon-reload"][..],
            &["--user", "enable", &home_unit_name()],
        ] {
            if let Err(err) = self.run_on_this_machine(ctx, "systemctl", args).await {
                if !existed {
                    let _ = files::run(move |fs| fs.remove_file(path)).await;
                }
                return Err(err);
            }
        }
        Ok(())
    }

    pub(super) async fn start_home_unit(&self, ctx: &CancelCtx) -> Result<(), String> {
        if !cfg!(target_os = "linux") {
            return Ok(());
        }
        let args = ["--user", "start", "--no-block", &home_unit_name()];
        self.run_on_this_machine(ctx, "systemctl", &args).await
    }

    pub(super) async fn keep_home_unit(&self, ctx: &CancelCtx) -> Result<(), String> {
        if !cfg!(target_os = "linux") {
            return Ok(());
        }
        let args = ["--user", "is-enabled", "--quiet", &home_unit_name()];
        match combined_output(ctx, "systemctl", &args).await.ended {
            Ok(()) => Ok(()),
            Err(_) => self.install_home_unit(ctx).await,
        }
    }

    pub(super) async fn remove_home_unit(&self, ctx: &CancelCtx) -> Result<(), String> {
        if !cfg!(target_os = "linux") {
            return Ok(());
        }
        let path = home_unit_path()?;
        let looked = path.clone();
        let is_gone = files::run(move |fs| {
            let found = fs.metadata(looked);
            found.is_err_and(|err| err.kind() == ErrorKind::NotFound)
        });
        if is_gone.await {
            return Ok(());
        }
        let args = ["--user", "disable", &home_unit_name()];
        self.run_on_this_machine(ctx, "systemctl", &args).await?;
        files::run(move |fs| fs.remove_file(&path).map_err(at("remove", &path))).await?;
        self.run_on_this_machine(ctx, "systemctl", &["--user", "daemon-reload"])
            .await
    }
}
