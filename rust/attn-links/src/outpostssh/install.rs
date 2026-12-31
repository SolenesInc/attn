use std::fs::File;
use std::io::{Seek, SeekFrom};
use std::time::Duration;

use attn_network::enrollment::{Home, Status};
use attn_rt::files::{self, Fs};
use attn_rt::golang::text::os_error;
use attn_rt::golang::{self, quote, tolerant_text};
use attn_rt::{CancelCtx, Clock, gojson};

use super::{Client, Error};
use crate::bridge::Build;
use crate::disk;
use crate::outpostbuild::{Binaries, HOST_BINARY};

/// Who sent a build, for the machine that installs it.
#[derive(Clone, Debug, Default)]
pub struct Pusher {
    pub machine_id: String,
    pub name: String,
}

/// How attn exits for a command it does not know, as a home on a build before stage-fleet does.
pub const UNKNOWN_COMMAND_EXIT: i32 = 2;

pub const REMOVE_STEP_TIMER: &str = "outpost-remove-step";

pub const REMOVE_STEP_TIMEOUT: Duration = Duration::from_secs(15);

struct StagedFile {
    file: File,
    size: u64,
    digest: String,
}

impl StagedFile {
    fn open(fs: &Fs, path: &str) -> Result<StagedFile, String> {
        let mut file = disk::open(fs, path)?;
        let read = disk::digest(&mut file);
        let (size, digest) = read
            .and_then(|read| file.seek(SeekFrom::Start(0)).map(|_| read))
            .map_err(|err| format!("read {path}: {}", os_error(&err)))?;
        Ok(StagedFile { file, size, digest })
    }
}

/// The programs of a build, held open, so that what is sent is what was measured.
struct StagedBinaries {
    attn: StagedFile,
    attnd: StagedFile,
    host: StagedFile,
}

impl StagedBinaries {
    async fn open(binaries: &Binaries) -> Result<StagedBinaries, Error> {
        let Binaries { attn, attnd, host } = binaries.clone();
        let opened = files::run(move |fs| {
            Ok::<_, String>(StagedBinaries {
                attn: StagedFile::open(fs, &attn)?,
                attnd: StagedFile::open(fs, &attnd)?,
                host: StagedFile::open(fs, &host)?,
            })
        });
        Ok(opened.await?)
    }

    fn install_arguments(&self, build: &Build) -> Result<String, Error> {
        let StagedBinaries { attn, attnd, host } = self;
        Ok(format!(
            r#" --size {} --sha256 {} --cli "$staged_cli" --cli-size {} --cli-sha256 {} --host "$staged_host" --host-size {} --host-sha256 {} --build {} --target "$target""#,
            attnd.size,
            attnd.digest,
            attn.size,
            attn.digest,
            host.size,
            host.digest,
            json_word(build)?,
        ))
    }
}

pub(super) fn shell_word(value: &str) -> String {
    let mut word = String::from('"');
    for c in value.chars() {
        if matches!(c, '\\' | '"' | '$' | '`') {
            word.push('\\');
        }
        word.push(c);
    }
    word + "\""
}

fn json_word(build: &Build) -> Result<String, Error> {
    let raw = golang::json(build).map_err(|err| err.to_string())?;
    Ok(shell_word(&raw))
}

impl Client {
    fn locate_install(&self) -> String {
        self.locate()
            + r#"install_dir="${target%/*}"; staged_host="$install_dir/.attn-pty-host-install"; staged_cli="$install_dir/.attn-cli-install"; "#
    }

    /// Sends the programs next to the installed ones, where the sent attnd checks them.
    pub async fn stage(
        &self,
        ctx: &CancelCtx,
        binaries: &Binaries,
        build: &Build,
        phase: &mut (dyn FnMut(&str) + Send),
    ) -> Result<(), Error> {
        let staged = StagedBinaries::open(binaries).await?;
        let arguments = staged.install_arguments(build)?;
        let locate = self.locate_install();
        phase("sending");
        let send_host = locate.clone()
            + r#"mkdir -p "$install_dir" && rm -f "$install_dir"/.attnd-install-* && cat > "$staged_host.part" && mv "$staged_host.part" "$staged_host" && chmod 755 "$staged_host""#;
        self.stream(ctx, &send_host, Some(staged.host.file), &mut |_| {})
            .await?;
        let send_cli = locate.clone()
            + r#"cat > "$staged_cli.part" && mv "$staged_cli.part" "$staged_cli" && chmod 755 "$staged_cli""#;
        self.stream(ctx, &send_cli, Some(staged.attn.file), &mut |_| {})
            .await?;
        let send_attnd = format!(
            r#"{locate}staged="$install_dir/.attnd-install-{}"; cat > "$staged.part" && mv "$staged.part" "$staged" && chmod 755 "$staged" && exec "$staged" _outpost-install{arguments}"#,
            staged.attnd.digest
        );
        let mut verifying = |line: &str| {
            if line == "verifying" {
                phase(line);
            }
        };
        self.stream(ctx, &send_attnd, Some(staged.attnd.file), &mut verifying)
            .await
    }

    /// Puts what `stage` sent in the place of the installed programs and restarts that machine's daemon.
    pub async fn switch(
        &self,
        ctx: &CancelCtx,
        binaries: &Binaries,
        build: &Build,
        mark_restart: bool,
        from: Option<&Pusher>,
    ) -> Result<(), Error> {
        let staged = StagedBinaries::open(binaries).await?;
        let mut arguments = staged.install_arguments(build)?;
        if mark_restart {
            arguments += " --mark-restart";
        }
        if let Some(from) = from {
            arguments += &from_arguments(from);
        }
        let command = format!(
            r#"{}exec "$install_dir/.attnd-install-{}" _outpost-switch{arguments}"#,
            self.locate_install(),
            staged.attnd.digest
        );
        self.stream(ctx, &command, None, &mut |_| {}).await
    }

    /// Gives a home the programs that it will install on its outposts.
    pub async fn put_cache(
        &self,
        ctx: &CancelCtx,
        binaries: &Binaries,
        build: &Build,
        platform: &str,
    ) -> Result<(), Error> {
        let staged = StagedBinaries::open(binaries).await?;
        let build = json_word(build)?;
        let programs = [
            ("attn", staged.attn),
            ("attnd", staged.attnd),
            (HOST_BINARY, staged.host),
        ];
        for (name, staged) in programs {
            let command = format!(
                r#"{}exec "${{target%/*}}/attnd" _outpost-cache-put --build {build} --platform {} --name {name} --size {} --sha256 {}"#,
                self.locate(),
                shell_word(platform),
                staged.size,
                staged.digest
            );
            let sent = self
                .stream(ctx, &command, Some(staged.file), &mut |_| {})
                .await;
            sent.map_err(|err| err.within(&format!("send {name} to the home's build cache")))?;
        }
        Ok(())
    }

    pub async fn stage_fleet(
        &self,
        ctx: &CancelCtx,
        build: &Build,
        from: &Pusher,
        without: &[String],
    ) -> Result<Vec<u8>, Error> {
        let mut command = format!(
            r#"{}exec "${{target%/*}}/attnd" update stage-fleet --build {}{}"#,
            self.locate(),
            json_word(build)?,
            from_arguments(from)
        );
        for outpost in without {
            command += &format!(" --without {}", shell_word(outpost));
        }
        self.run(ctx, &command).await
    }

    /// Releases that machine from `home` and stops its daemon. One that belongs to another home is left alone.
    pub async fn remove(&self, ctx: &CancelCtx, clock: &Clock, home: &Home) -> Result<(), Error> {
        {
            let (step, _limit) = clock.with_timeout(ctx, REMOVE_STEP_TIMER, REMOVE_STEP_TIMEOUT);
            self.control(&step, "check").await?;
        }
        let binary = self.binary_path();
        let out = {
            let (step, _limit) = clock.with_timeout(ctx, REMOVE_STEP_TIMER, REMOVE_STEP_TIMEOUT);
            self.run(&step, &format!("{binary} enrollment status --json"))
                .await?
        };
        let status: Status = gojson::parse(&out).map_err(|err| {
            let printed = quote(&tolerant_text(&out));
            format!("enrollment status printed {printed}: {err}")
        })?;
        if status.check_home(home).is_err() {
            return Ok(());
        }
        {
            let (step, _limit) = clock.with_timeout(ctx, REMOVE_STEP_TIMER, REMOVE_STEP_TIMEOUT);
            self.run(&step, &format!("{binary} enrollment leave --json"))
                .await?;
        }
        let (step, _limit) = clock.with_timeout(ctx, REMOVE_STEP_TIMER, REMOVE_STEP_TIMEOUT);
        self.stop_daemon(&step).await
    }

    pub async fn stop_daemon(&self, ctx: &CancelCtx) -> Result<(), Error> {
        let command = format!("{} daemon stop", self.binary_path());
        self.run(ctx, &command).await.map(drop)
    }
}

fn from_arguments(from: &Pusher) -> String {
    let (machine, name) = (shell_word(&from.machine_id), shell_word(&from.name));
    format!(" --from-machine {machine} --from-name {name}")
}
