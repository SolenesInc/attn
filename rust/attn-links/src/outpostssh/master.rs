use std::fs::Permissions;
use std::os::unix::fs::PermissionsExt;
use std::sync::Arc;

use attn_foundation::config;
use attn_rt::CancelCtx;
use attn_rt::files::{self, Fs};
use attn_rt::golang::text::PathError;
use attn_rt::golang::{filepath, pathmatch};

use super::Error;
use super::command::run;
use crate::bridge::Refusal;
use crate::disk;
use crate::process::Tool;

/// How attn reaches one machine.
#[derive(Clone, Debug, Default)]
pub struct Client {
    pub destination: String,
    pub control_path: String,
    pub instance: String,
    /// The machine is a home, whose attn may be installed anywhere on its PATH.
    pub home: bool,
}

/// So many characters of an id name a control socket, whose path has to stay short.
const MASTER_ID_PREFIX: usize = 12;

pub fn control_root() -> String {
    let root = config::env("ATTN_HARNESS_CONTROL_ROOT");
    if !config::env("ATTN_HARNESS_DATA_DIR").is_empty() && !root.is_empty() {
        return root;
    }
    format!("/tmp/attn-{}", unsafe { libc::getuid() })
}

fn named(instance: &str) -> &str {
    if instance.is_empty() {
        "default"
    } else {
        instance
    }
}

pub fn control_path(instance: &str, id: &str) -> String {
    let id: String = id.replace('-', "").chars().take(MASTER_ID_PREFIX).collect();
    filepath::join(&[&control_root(), &format!("{}-{id}.sock", named(instance))])
}

impl Client {
    pub fn new(destination: &str, control_path: &str, instance: &str) -> Client {
        Client {
            destination: destination.into(),
            control_path: control_path.into(),
            instance: instance.into(),
            home: false,
        }
    }

    pub(super) fn options(&self, batch: bool) -> Vec<String> {
        let control = format!("ControlPath={}", self.control_path);
        let mut settings = vec![
            &control[..],
            "RemoteCommand=none",
            "ClearAllForwardings=yes",
            "PermitLocalCommand=no",
        ];
        if batch {
            settings.push("BatchMode=yes");
        }
        let pairs = settings.into_iter().flat_map(|setting| ["-o", setting]);
        pairs.map(String::from).collect()
    }

    fn master_arguments(&self, batch: bool) -> Vec<String> {
        let mut args = self.options(batch);
        let settings = [
            "ControlMaster=yes",
            "ControlPersist=yes",
            "ConnectTimeout=15",
            "ServerAliveInterval=15",
            "ServerAliveCountMax=4",
        ];
        let settings = settings.into_iter().flat_map(|setting| ["-o", setting]);
        let rest = ["-N", "-T", "-a", "-x", &self.destination];
        args.extend(settings.chain(rest).map(String::from));
        args
    }

    /// The command that a person runs in a terminal to connect, where ssh can ask.
    pub fn master_command(&self) -> Vec<String> {
        let mut argv = vec!["ssh".to_string()];
        argv.extend(self.master_arguments(false));
        argv
    }

    pub(super) async fn control(&self, ctx: &CancelCtx, action: &str) -> Result<(), Error> {
        let mut args = self.options(true);
        args.extend(["-O", action, &self.destination].map(String::from));
        run(ctx, &Tool::new("ssh", args)).await.map(drop)
    }

    pub async fn ensure_master(&self, ctx: &CancelCtx) -> Result<(), Error> {
        let destination = &self.destination;
        if is_host_and_port(destination) && !destination.starts_with("ssh://") {
            let why = format!(
                "added by bridge address {destination}; remove it and add it again by the name you use with ssh"
            );
            return Err(Arc::new(Refusal::new("destination", why)).into());
        }
        if self.control(ctx, "check").await.is_ok() {
            return Ok(());
        }
        if let Some(err) = ctx.err() {
            return Err(Error::from(err));
        }
        let path = self.control_path.clone();
        files::run(move |fs| make_way(fs, &path)).await?;
        let args = self.master_arguments(true);
        run(ctx, &Tool::new("ssh", args)).await.map(drop)
    }

    pub async fn exit_master(&self, ctx: &CancelCtx) -> Result<(), Error> {
        self.control(ctx, "exit").await
    }
}

fn make_way(fs: &Fs, socket: &str) -> Result<(), String> {
    let dir = filepath::dir(socket);
    filepath::mkdir_all(fs, &dir, 0o700).map_err(|err| err.to_string())?;
    let closed = fs.set_permissions(&dir, Permissions::from_mode(0o700));
    closed.map_err(|err| PathError::new("chmod", &dir, err).to_string())?;
    disk::remove(fs, socket).map_err(|err| err.to_string())
}

/// Whether Go's net.SplitHostPort takes it apart.
pub(super) fn is_host_and_port(address: &str) -> bool {
    let Some(colon) = address.rfind(':') else {
        return false;
    };
    let (host, rest) = if let Some(host) = address.strip_prefix('[') {
        match address.find(']') {
            Some(end) if end + 1 == colon => (host, &address[end + 1..]),
            _ => return false,
        }
    } else if address[..colon].contains(':') {
        return false;
    } else {
        (address, address)
    };
    !host.contains('[') && !rest.contains(']')
}

pub async fn exit_instance_masters(ctx: &CancelCtx, instance: &str) -> Result<(), Error> {
    let (root, instance) = (control_root(), named(instance).to_string());
    let pattern = format!("{instance}-{}.sock", "?".repeat(MASTER_ID_PREFIX));
    let listed = files::run(move |fs| {
        let entries = fs.read_dir(&root).unwrap_or_default().into_iter();
        let names = entries.map(|entry| entry.file_name().to_string_lossy().into_owned());
        let mut paths = Vec::new();
        for name in names {
            let bad = |_| "syntax error in pattern".to_string();
            if pathmatch::matches(pattern.as_bytes(), name.as_bytes()).map_err(bad)? {
                paths.push(filepath::join(&[&root, &name]));
            }
        }
        Ok::<_, String>(paths)
    });
    for path in listed.await? {
        let master = Client::new("unused", &path, &instance);
        if master.exit_master(ctx).await.is_err() {
            files::run(move |fs| {
                let removed = disk::remove(fs, &path);
                removed.map_err(|err| format!("remove stale master {path}: {err}"))
            })
            .await?;
        }
    }
    Ok(())
}
