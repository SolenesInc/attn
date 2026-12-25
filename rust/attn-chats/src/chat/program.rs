use std::os::unix::fs::PermissionsExt;
use std::sync::Arc;

use attn_adapters::chatdef::{Definition, Download};
use attn_foundation::launchenv;
use attn_harness::Error;
use attn_harness::harness::{Host, Kind, own_program, own_programs};
use attn_machine::run::combined_output_of;
use attn_network::download;
use attn_protocol::{ChatInstall, ChatInstallResult, ChatProvider};
use attn_rt::golang::filepath::{join, mkdir_all, split_list};
use attn_rt::{BoxFuture, CancelCtx, CtxError, files, process};
use tokio::sync::{Mutex, watch};

use super::{exists, remove_folder};

mod phase {
    pub const CANCELLED: &str = "cancelled";
    pub const FAILED: &str = "failed";
    pub const SUCCEEDED: &str = "succeeded";
}

/// The newest download of a program. It is looked up again when the caller asks for that.
pub type Newest = Arc<dyn Fn(CancelCtx, bool) -> BoxFuture<Result<Download, Error>> + Send + Sync>;

/// The program that attn downloads for a harness's chats.
#[derive(Clone)]
pub struct Program(Arc<Parts>);

struct Parts {
    def: Definition,
    host: Arc<dyn Host>,
    newest: Newest,
    /// Held while the program is removed, so that no download starts into the folder.
    running: Mutex<Option<Arc<Install>>>,
}

struct Install {
    ctx: CancelCtx,
    ended: watch::Sender<Option<ChatInstall>>,
}

impl Install {
    async fn ended(&self) -> ChatInstall {
        let mut ended = self.ended.subscribe();
        let ended = ended.wait_for(Option::is_some).await;
        let ended = ended.expect("the install holds its sender");
        ended.clone().expect("the wait is for an ended install")
    }
}

impl Program {
    pub fn new(def: Definition, host: Arc<dyn Host>, newest: Newest) -> Program {
        Program(Arc::new(Parts {
            def,
            host,
            newest,
            running: Mutex::default(),
        }))
    }

    fn name(&self) -> &str {
        &self.0.def.harness.display_name
    }

    /// Downloads the program, or cancels the download that runs, and asks the provider how it is now.
    pub async fn install<F: Future<Output = Result<ChatProvider, Error>>>(
        &self,
        ctx: &CancelCtx,
        cancel: bool,
        provider: impl FnOnce() -> F,
    ) -> Result<ChatInstallResult, Error> {
        let install = self.installed(ctx, cancel).await?;
        let provider = provider().await?;
        Ok(ChatInstallResult { install, provider })
    }

    /// Whether a newer program now runs in the place of the one attn downloaded.
    pub async fn update(&self, ctx: &CancelCtx) -> Result<bool, Error> {
        if !self.is_kept().await {
            return Ok(false);
        }
        let newest = self.newest(ctx, true).await?;
        if newest.version == self.version().await {
            return Ok(false);
        }
        let ended = self.installed(ctx, false).await?;
        match &ended.phase[..] {
            phase::FAILED => Err(ended.message.unwrap_or_default().into()),
            phase => Ok(phase == phase::SUCCEEDED),
        }
    }

    pub async fn remove(&self) -> Result<(), Error> {
        let running = self.0.running.lock().await;
        let name = self.name();
        if running.is_some() {
            return Err(format!("a download of {name} is running").into());
        }
        if !self.downloaded().await {
            return Err(format!("attn downloaded no {name} on this machine").into());
        }
        remove_folder(&self.dir()).await
    }

    async fn newest(&self, ctx: &CancelCtx, look_again: bool) -> Result<Download, Error> {
        (self.0.newest)(ctx.clone(), look_again).await
    }

    /// The version that attn can download, and whether it can on this machine.
    pub async fn downloadable(&self, ctx: &CancelCtx) -> (String, bool) {
        let Ok(newest) = self.newest(ctx, false).await else {
            return (String::new(), false);
        };
        let can = match newest.npm.is_empty() {
            true => newest.archives.contains_key(&platform()),
            false => {
                let env = self.0.host.login_env().await;
                look_path("npm", &env).await.is_some()
            }
        };
        (newest.version, can)
    }

    /// The version that attn can put in the place of the one it downloaded, or empty.
    pub async fn newer(&self, ctx: &CancelCtx) -> String {
        if !self.is_kept().await {
            return String::new();
        }
        match self.downloadable(ctx).await {
            (version, true) if version != self.version().await => version,
            _ => String::new(),
        }
    }

    pub async fn downloaded(&self) -> bool {
        exists(&self.path()).await.unwrap_or(false)
    }

    pub fn path(&self) -> String {
        let (def, data_dir) = (&self.0.def, self.0.host.data_dir());
        own_program(data_dir, def.id(), Kind::Chat, &def.executable)
    }

    fn dir(&self) -> String {
        own_programs(self.0.host.data_dir(), self.0.def.id(), Kind::Chat)
    }

    async fn version(&self) -> String {
        let dir = self.dir();
        files::run(move |fs| download::version(fs, &dir)).await
    }

    /// The version of the program that attn keeps at the newest release, empty when the harness runs another.
    pub async fn kept(&self) -> String {
        match self.is_kept().await {
            true => self.version().await,
            false => String::new(),
        }
    }

    async fn is_kept(&self) -> bool {
        let def = &self.0.def;
        let host = &self.0.host;
        let runs = host.executable(def.id(), Kind::Chat, &def.executable, "");
        runs.await.is_ok_and(|runs| runs == self.path()) && !def.updates_itself
    }

    async fn installed(&self, ctx: &CancelCtx, cancel: bool) -> Result<ChatInstall, Error> {
        let run = self.install_run(cancel).await?;
        tokio::select! {
            biased;
            ended = run.ended() => Ok(ended),
            err = ctx.done() => Err(err.into()),
        }
    }

    async fn install_run(&self, cancel: bool) -> Result<Arc<Install>, Error> {
        let mut running = self.0.running.lock().await;
        match &*running {
            None if cancel => {
                return Err(format!("no install of {} is running", self.name()).into());
            }
            Some(run) => {
                if cancel {
                    run.ctx.cancel();
                }
                return Ok(run.clone());
            }
            None => {}
        }
        let life = self.0.host.life();
        let (ctx, stop) = life.ctx().with_cancel();
        let run = Arc::new(Install {
            ctx,
            ended: watch::Sender::new(None),
        });
        let (program, installing) = (self.clone(), run.clone());
        let started = life.go("chatProgramInstall", async move {
            let _stop = stop;
            program.run_install(&installing).await;
        });
        if !started {
            return Err("attn is stopping".into());
        }
        *running = Some(run.clone());
        Ok(run)
    }

    async fn run_install(&self, run: &Install) {
        let mut ended = ChatInstall {
            provider: self.0.def.provider_id().into(),
            phase: phase::SUCCEEDED.into(),
            ..ChatInstall::default()
        };
        if let Err(err) = self.download(&run.ctx).await {
            if run.ctx.err() == Some(CtxError::Canceled) {
                ended.phase = phase::CANCELLED.into();
            } else {
                ended.phase = phase::FAILED.into();
                ended.message = Some(err.to_string());
                let id = self.0.def.id();
                self.0.host.logf(&format!("{id}: download: {err}"));
            }
        }
        *self.0.running.lock().await = None;
        run.ended.send_replace(Some(ended));
    }

    async fn download(&self, ctx: &CancelCtx) -> Result<(), Error> {
        let newest = self.newest(ctx, true).await?;
        if self.downloaded().await
            && (!self.is_kept().await || newest.version == self.version().await)
        {
            return Ok(());
        }
        let (name, own) = (self.name(), &self.0.def.executable.own);
        let fill = async |scratch: String, into: String| {
            match newest.npm.is_empty() {
                true => self.fetch_archive(ctx, &newest, &scratch, &into).await?,
                false => self.npm_install(ctx, &newest.npm, &into).await?,
            }
            match exists(&join(&[&into, own])).await {
                Ok(true) => Ok(()),
                _ => Err(format!("the download of {name} holds no {own}")),
            }
        };
        download::install(&self.dir(), &newest.version, fill).await?;
        Ok(())
    }

    async fn fetch_archive(
        &self,
        ctx: &CancelCtx,
        newest: &Download,
        scratch: &str,
        into: &str,
    ) -> Result<(), String> {
        let platform = platform();
        let archive = newest.archives.get(&platform).ok_or_else(|| {
            let name = self.name();
            format!("attn has no download of {name} for {platform}")
        })?;
        download::unpacked(ctx, archive, scratch, into).await
    }

    async fn npm_install(
        &self,
        ctx: &CancelCtx,
        packages: &[String],
        into: &str,
    ) -> Result<(), String> {
        let env = self.0.host.login_env().await;
        let Some(npm) = look_path("npm", &env).await else {
            let name = self.name();
            return Err(format!("downloading {name} needs npm on this machine"));
        };
        let dir = into.to_string();
        let made = files::run(move |fs| mkdir_all(fs, &dir, 0o755)).await;
        made.map_err(|err| err.to_string())?;
        let mut command = process::command(&npm);
        command
            .args(["install", "--prefix", into])
            .args(["--ignore-scripts", "--no-save", "--no-package-lock"])
            .args(["--no-audit", "--no-fund", "--omit=dev"])
            .args(packages)
            .current_dir(into)
            .env_clear()
            .envs(env.iter().filter_map(|entry| entry.split_once('=')));
        let ran = combined_output_of(ctx, &npm, command).await;
        if let Some(ended) = ctx.err() {
            return Err(ended.to_string());
        }
        ran.ended.map_err(|err| {
            let (packages, output) = (packages.join(" "), ran.output.trim());
            format!("npm install {packages}: {err}: {output}")
        })
    }
}

/// This machine by the names that Go gives its system and its processor.
fn platform() -> String {
    let os = match std::env::consts::OS {
        "macos" => "darwin",
        os => os,
    };
    let arch = match std::env::consts::ARCH {
        "x86_64" => "amd64",
        "aarch64" => "arm64",
        arch => arch,
    };
    format!("{os}-{arch}")
}

async fn look_path(name: &str, env: &[String]) -> Option<String> {
    let path = launchenv::lookup(env, "PATH");
    let dirs = split_list(path).into_iter();
    let candidates: Vec<String> = dirs.map(|dir| join(&[dir, name])).collect();
    files::outside(move |fs| {
        candidates.into_iter().find(|path| {
            let runs =
                |info: std::fs::Metadata| info.is_file() && info.permissions().mode() & 0o111 != 0;
            fs.metadata(path).is_ok_and(runs)
        })
    })
    .await
}
