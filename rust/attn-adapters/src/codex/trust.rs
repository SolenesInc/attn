use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs::OpenOptions;
use std::io::{ErrorKind, Write as _};
use std::os::unix::fs::OpenOptionsExt;
use std::sync::Arc;

use attn_foundation::{launchenv, toolhome};
use attn_git::git::{repository_top, repository_worktrees};
use attn_harness::Error;
use attn_harness::harness::{Fix, FixableError, Host, user_env};
use attn_modules::toml_read::{self, Decoder, Failed};
use attn_rt::files::{self, Fs};
use attn_rt::golang::filepath;
use attn_rt::golang::text::PathError;
use parking_lot::Mutex;

use super::harness::CODEX_ID;

const TRUSTED: &str = "trusted";

/// Which folders Codex trusts, as the user's own Codex config lists them. One launch reads or extends the list at a time.
#[derive(Clone, Default)]
pub struct FolderTrusts(Arc<Mutex<()>>);

#[derive(Debug)]
pub struct CodexFolderTrust {
    path: String,
    repository: String,
    pub(super) saved: String,
}

pub async fn read_codex_folder_trust(
    host: &dyn Host,
    path: &str,
) -> Result<CodexFolderTrust, Error> {
    let (env, path) = (user_env(host).await, path.to_string());
    files::outside(move |fs| {
        let config = TrustConfig::read(fs, &codex_config_path(&env))?;
        Ok(CodexFolderTrust::assess(fs, &path, &config))
    })
    .await
}

impl CodexFolderTrust {
    fn assess(fs: &Fs, path: &str, config: &TrustConfig) -> CodexFolderTrust {
        let mut repository = path.to_string();
        let top = repository_top(fs, path);
        if !top.is_empty()
            && let Some(main) = repository_worktrees(fs, &top).into_iter().next()
        {
            repository = main;
        }
        let mut saved = config.level(fs, path);
        if saved.is_empty() {
            saved = config.level(fs, &repository);
        }
        CodexFolderTrust {
            path: path.into(),
            repository,
            saved,
        }
    }

    pub fn known(&self, user_trusts: bool) -> bool {
        self.saved == TRUSTED || self.saved.is_empty() && user_trusts
    }
}

impl FolderTrusts {
    pub async fn trust(&self, host: &dyn Host, folder: &str) -> Result<(), Error> {
        let (env, folder, alone) = (user_env(host).await, folder.to_string(), self.0.clone());
        files::outside(move |fs| {
            let _alone = alone.lock();
            let config = TrustConfig::read(fs, &codex_config_path(&env))?;
            match &config.level(fs, &folder)[..] {
                "" => config.add_trusted(fs, &folder),
                _ => Ok(()),
            }
        })
        .await
    }

    /// Refuses an unattended launch in a folder that neither Codex nor the user is known to trust.
    pub async fn refuse_unknown(
        &self,
        host: &dyn Host,
        dir: &str,
        user_trusts: bool,
    ) -> Result<(), Error> {
        let (env, dir, alone) = (user_env(host).await, dir.to_string(), self.0.clone());
        files::outside(move |fs| {
            let _alone = alone.lock();
            let config = TrustConfig::read(fs, &codex_config_path(&env))?;
            check_unattended_folder(fs, &dir, &config, user_trusts)
        })
        .await
    }
}

pub fn check_unattended_folder(
    fs: &Fs,
    path: &str,
    config: &TrustConfig,
    user_trusts: bool,
) -> Result<(), Error> {
    let CodexFolderTrust {
        path,
        repository,
        saved,
    } = CodexFolderTrust::assess(fs, path, config);
    match &saved[..] {
        TRUSTED => Ok(()),
        "" if user_trusts => Ok(()),
        "" => Err(FixableError {
            message: format!("{path} is outside the projects folder and the Notebook, no agent has worked in it, its repository or another checkout of that repository in attn, and Codex does not trust it, so an automation will not trust it for you; open Codex there once and choose to trust it, or work there with any agent first"),
            fix: Fix {
                harness: CODEX_ID.into(),
                dir: repository,
            },
        }
        .into()),
        saved => Err(format!("the Codex config saves {path} as {saved}, so an automation does not run Codex there; trust the folder in Codex to let it run").into()),
    }
}

/// Empty when there is no home folder.
pub fn codex_home(env: &[String]) -> String {
    let home = launchenv::lookup(env, "CODEX_HOME").trim();
    if !home.is_empty() {
        return home.into();
    }
    toolhome::dir().map_or_else(|_| String::new(), |home| filepath::join(&[&home, ".codex"]))
}

pub fn codex_config_path(env: &[String]) -> String {
    match &codex_home(env)[..] {
        "" => String::new(),
        home => filepath::join(&[home, "config.toml"]),
    }
}

/// None when the user has no config.
pub fn read_config(fs: &Fs, path: &str) -> Result<Option<Vec<u8>>, PathError> {
    let (op, err) = match fs.read(path) {
        Ok(raw) => return Ok(Some(raw)),
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(None),
        Err(err) if err.kind() == ErrorKind::IsADirectory => ("read", err),
        Err(err) => ("open", err),
    };
    Err(PathError::new(op, path, err))
}

pub struct TrustConfig {
    path: String,
    raw: Vec<u8>,
    levels: BTreeMap<String, String>,
}

impl TrustConfig {
    pub fn read(fs: &Fs, path: &str) -> Result<TrustConfig, Error> {
        if path.is_empty() {
            return Err("cannot find Codex's config to check folder trust: no CODEX_HOME and no home directory".into());
        }
        let raw = read_config(fs, path).map_err(|err| {
            Error::from(format!("read Codex's config to check folder trust: {err}"))
        })?;
        let raw = raw.unwrap_or_default();
        TrustConfig::parse(path, raw).map_err(|err| {
            let err = err.go_message();
            format!("parse Codex's config {path} to check folder trust: {err}").into()
        })
    }

    pub fn parse(path: &str, raw: Vec<u8>) -> Result<TrustConfig, Failed> {
        let mut levels = BTreeMap::new();
        let mut decoder = Decoder::default();
        let parsed = toml_read::parse_bytes(&raw)?;
        decoder.table_fields(&parsed.root, &["projects"], &mut |decoder, _, projects| {
            decoder.map(projects, |decoder, folder, project| {
                let mut level = String::new();
                decoder.fields(project, PROJECT, &["trust_level"], |decoder, _, saved| {
                    level = decoder.string(saved)?;
                    Ok(())
                })?;
                levels.insert(folder.to_string(), level);
                Ok(())
            })
        })?;
        Ok(TrustConfig {
            path: path.into(),
            raw,
            levels,
        })
    }

    fn level(&self, fs: &Fs, folder: &str) -> String {
        let saved = self.levels.get(folder).cloned();
        let saved = saved.or_else(|| {
            let resolved = filepath::eval_symlinks(fs, folder).ok()?;
            self.levels.get(&resolved).cloned()
        });
        saved.unwrap_or_default()
    }

    /// Appends the folder to the user's own file in one write, once the file is known to read well with it.
    pub fn add_trusted(&self, fs: &Fs, folder: &str) -> Result<(), Error> {
        let resolved = filepath::eval_symlinks(fs, folder);
        let folder = resolved.unwrap_or_else(|_| folder.into());
        let path = &self.path;
        let mut entry = String::new();
        if !self.raw.is_empty() {
            entry.push_str(match self.raw.ends_with(b"\n") {
                true => "\n",
                false => "\n\n",
            });
        }
        let key = toml_basic_string(&folder);
        let _ = write!(entry, "[projects.{key}]\ntrust_level = \"{TRUSTED}\"\n");
        let appended = TrustConfig::parse(path, [&self.raw[..], entry.as_bytes()].concat());
        let why = match appended {
            Ok(appended) if appended.level(fs, &folder) == TRUSTED => None,
            Ok(_) => Some("<nil>".to_string()),
            Err(err) => Some(err.go_message()),
        };
        if let Some(why) = why {
            return Err(
                format!("cannot add trust for {folder} to Codex's config {path}: {why}").into(),
            );
        }
        let failed = |err: PathError| {
            Error::from(format!("add trust for {folder} to Codex's config: {err}"))
        };
        filepath::mkdir_all(fs, &filepath::dir(path), 0o700).map_err(failed)?;
        let mut how = OpenOptions::new();
        let mut file = fs
            .open(how.append(true).create(true).mode(0o600), path)
            .map_err(|err| failed(PathError::new("open", path, err)))?;
        file.write_all(entry.as_bytes())
            .map_err(|err| failed(PathError::new("write", path, err)))?;
        files::close(file).map_err(|err| PathError::new("close", path, err).into())
    }
}

/// The struct that Go reads a project into, as its errors name it.
const PROJECT: &str = r#"struct { TrustLevel string "toml:\"trust_level\"" }"#;

pub fn toml_basic_string(text: &str) -> String {
    let mut quoted = String::from("\"");
    for c in text.chars() {
        match c {
            '"' | '\\' => quoted.extend(['\\', c]),
            '\0'..='\x1f' | '\x7f' => {
                let _ = write!(quoted, "\\u{:04X}", u32::from(c));
            }
            c => quoted.push(c),
        }
    }
    quoted.push('"');
    quoted
}
