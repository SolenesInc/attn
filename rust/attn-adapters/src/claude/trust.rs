use std::collections::BTreeMap;
use std::io::{self, ErrorKind, Write};
use std::os::unix::fs::PermissionsExt;
use std::time::Duration;

use attn_foundation::{launchenv, toolhome};
use attn_git::git::{canonicalize_path, main_repo_from_worktree};
use attn_harness::Error;
use attn_harness::harness::{Fix, FixableError, LaunchRequest, user_env};
use attn_rt::files::{self, Fs};
use attn_rt::golang::text::PathError;
use attn_rt::golang::{self, compact_json, duration_string, filepath};
use serde_json::value::RawValue;

use super::ClaudeHarness;
use super::harness::CLAUDE_ID;

const CLAUDE_CONFIG_LOCK_WAIT: Duration = Duration::from_secs(2);

const NO_CONFIG: &str =
    "cannot find Claude Code's config: no CLAUDE_CONFIG_DIR and no home directory";

attn_rt::gojson::from_json! {
    pub(super) struct ClaudeProject {
        #[serde(rename = "hasTrustDialogAccepted")]
        has_trust_dialog_accepted: bool,
    }

    struct ClaudeConfig {
        projects: Projects,
    }
}

type Projects = BTreeMap<String, ClaudeProject>;

#[derive(Default)]
pub(super) struct ClaudeCheckout {
    pub(super) top: String,
    pub(super) repository: String,
}

struct Looked {
    folder: String,
    config: String,
    trusted: Result<bool, String>,
}

impl ClaudeHarness {
    pub(super) async fn settle_folder_trust(&self, req: &LaunchRequest) -> Result<(), Error> {
        let unattended = !req.unattended.is_zero();
        if !unattended && !req.trusted_folder {
            return Ok(());
        }
        let env = user_env(&*self.host).await;
        let dir = req.dir.clone();
        let looked = files::outside(move |fs| look(fs, &dir, &env)).await;
        let Looked {
            folder,
            config,
            trusted,
        } = looked;
        let dir = &req.dir;
        let trusted = match trusted {
            Ok(trusted) => trusted,
            Err(err) if unattended => {
                let refusal =
                    format!("an automation cannot check whether Claude trusts {dir}: {err}");
                return Err(refusal.into());
            }
            Err(err) => {
                self.host.logf(&format!(
                    "agent launch: Claude may ask whether to trust {dir}: {err}"
                ));
                return Ok(());
            }
        };
        if trusted {
            return Ok(());
        }
        if !req.trusted_folder {
            return Err(FixableError {
                message: format!("{dir} is outside the projects folder and the Notebook, no agent has worked in it or its repository in this profile, on any machine, and Claude does not trust it, so an automation will not trust it for you; open Claude there once and choose to trust it"),
                fix: Fix {
                    harness: CLAUDE_ID.into(),
                    dir: folder,
                },
            }
            .into());
        }
        match trust_claude_folder(config.clone(), folder.clone()).await {
            Err(err) if unattended => {
                return Err(format!("record Claude's trust for {folder}: {err}").into());
            }
            Err(err) => self.host.logf(&format!(
                "agent launch: Claude may ask whether to trust {folder}: {err}"
            )),
            Ok(()) => self.host.logf(&format!(
                "agent launch: saved {folder} as trusted in Claude's config {config}, since the user trusts it"
            )),
        }
        Ok(())
    }
}

fn look(fs: &Fs, dir: &str, env: &[String]) -> Looked {
    let cwd = canonicalize_path(fs, dir);
    let checkout = read_claude_checkout(fs, &cwd);
    let config = claude_config_path(env);
    let projects = read_claude_projects(fs, &config);
    Looked {
        trusted: projects.map(|projects| claude_has_trust(&projects, &cwd, &checkout)),
        folder: match checkout.repository.is_empty() {
            true => cwd,
            false => checkout.repository,
        },
        config,
    }
}

/// Unlike git, Claude Code 2.1.358 also stops at an empty .git folder and asks to trust the folder that holds it.
fn claude_repository_top(fs: &Fs, cwd: &str) -> String {
    let mut current = filepath::clean(cwd);
    loop {
        if fs.metadata(filepath::join(&[&current, ".git"])).is_ok() {
            return current;
        }
        let parent = filepath::dir(&current);
        if parent == current {
            return String::new();
        }
        current = parent;
    }
}

fn read_claude_checkout(fs: &Fs, cwd: &str) -> ClaudeCheckout {
    let top = claude_repository_top(fs, cwd);
    if top.is_empty() {
        return ClaudeCheckout::default();
    }
    let main = main_repo_from_worktree(fs, &top);
    ClaudeCheckout {
        repository: main.map_or_else(|| top.clone(), |main| canonicalize_path(fs, &main)),
        top,
    }
}

pub(super) fn read_claude_projects(fs: &Fs, path: &str) -> Result<Projects, String> {
    if path.is_empty() {
        return Err(NO_CONFIG.into());
    }
    let raw = fs.read(path).map_err(|err| {
        let err = PathError::new("open", path, err);
        format!("read Claude Code's config: {err}")
    })?;
    let config: ClaudeConfig = attn_rt::gojson::parse(&raw)
        .map_err(|err| format!("parse Claude Code's config {path}: {err}"))?;
    Ok(config.projects)
}

pub(super) fn claude_has_trust(projects: &Projects, cwd: &str, checkout: &ClaudeCheckout) -> bool {
    let trusted = |folder: &str| {
        let project = projects.get(folder);
        project.is_some_and(|project| project.has_trust_dialog_accepted)
    };
    if !checkout.repository.is_empty() && trusted(&checkout.repository) {
        return true;
    }
    let mut dir = cwd.to_string();
    loop {
        if trusted(&dir) {
            return true;
        }
        let above = filepath::dir(&dir);
        if dir == checkout.top || above == dir {
            return false;
        }
        dir = above;
    }
}

pub(super) fn claude_config_path(env: &[String]) -> String {
    match launchenv::lookup(env, "CLAUDE_CONFIG_DIR").trim() {
        "" => toolhome::dir().map_or_else(
            |_| String::new(),
            |home| filepath::join(&[&home, ".claude.json"]),
        ),
        dir => filepath::join(&[dir, ".claude.json"]),
    }
}

/// Leaves the config as it is when there is none, and when it trusts the folder already.
pub(super) async fn trust_claude_folder(path: String, folder: String) -> Result<(), Error> {
    if path.is_empty() {
        return Err(NO_CONFIG.into());
    }
    let named = folder.clone();
    let resolved = files::outside(move |fs| filepath::eval_symlinks(fs, &named)).await;
    let folder = resolved.unwrap_or(folder);
    let config = path.clone();
    let missing = files::outside(move |fs| {
        let found = fs.metadata(&config);
        found.is_err_and(|err| err.kind() == ErrorKind::NotFound)
    });
    if missing.await {
        return Ok(());
    }
    let lock = ConfigLock::take(&path).await?;
    let added = files::outside(move |fs| {
        let added = add_claude_trust(fs, &path, &folder);
        lock.release(fs);
        added
    });
    Ok(added.await?)
}

/// The folder that Claude Code takes to write its config, and that dropping this removes.
struct ConfigLock(String);

impl ConfigLock {
    async fn take(config: &str) -> Result<ConfigLock, String> {
        let lock = format!("{config}.lock");
        let acquired = attn_rt::realtime::poll_until(
            CLAUDE_CONFIG_LOCK_WAIT,
            Duration::from_millis(20),
            || {
                let asked = lock.clone();
                async move {
                    match files::outside(move |fs| match fs.create_dir(&asked, 0o700) {
                        Ok(()) => Ok(Some(ConfigLock(asked))),
                        Err(err) if err.kind() == ErrorKind::AlreadyExists => Ok(None),
                        Err(err) => {
                            let err = PathError::new("mkdir", &asked, err);
                            Err(format!("lock Claude Code's config: {err}"))
                        }
                    })
                    .await
                    {
                        Ok(Some(held)) => Some(Ok(held)),
                        Ok(None) => None,
                        Err(err) => Some(Err(err)),
                    }
                }
            },
        )
        .await;
        match acquired {
            Some(result) => result,
            None => {
                let limit = duration_string(CLAUDE_CONFIG_LOCK_WAIT);
                Err(format!("{lock} stayed held past the {limit} limit"))
            }
        }
    }

    fn release(mut self, fs: &Fs) {
        let _ = fs.remove_dir(std::mem::take(&mut self.0));
    }
}

impl Drop for ConfigLock {
    fn drop(&mut self) {
        let lock = std::mem::take(&mut self.0);
        if !lock.is_empty() {
            files::clean_up_outside(move |fs| {
                let _ = fs.remove_dir(lock);
            });
        }
    }
}

type Members = BTreeMap<String, Box<RawValue>>;

fn add_claude_trust(fs: &Fs, path: &str, folder: &str) -> Result<(), String> {
    let target = filepath::eval_symlinks(fs, path).map_err(|err| err.to_string())?;
    let failed = |op, err| PathError::new(op, &target, err).to_string();
    let raw = fs.read(&target).map_err(|err| failed("open", err))?;
    let Some(updated) = with_claude_trust(&raw, folder)
        .map_err(|(what, err)| format!("parse {what}Claude Code's config {target}: {err}"))?
    else {
        return Ok(());
    };
    let info = fs.metadata(&target).map_err(|err| failed("stat", err))?;
    let mode = PermissionsExt::from_mode(info.permissions().mode() & 0o777);
    let above = filepath::dir(&target);
    let beside = format!("{}.attn-", filepath::base(&target));
    let (mut file, temp) = fs
        .create_temp(&above, &beside)
        .map_err(|err| PathError::new("open", &above, err).to_string())?;
    let replace = || -> io::Result<()> {
        file.write_all(updated.as_bytes())?;
        files::close(file)?;
        fs.set_permissions(&temp, mode)?;
        fs.rename(&temp, &target)
    };
    replace().map_err(|err| {
        let _ = fs.remove_file(&temp);
        failed("replace", err)
    })
}

/// The config with the folder trusted, or None when it is already. An error says which part cannot be read.
pub(super) fn with_claude_trust(
    raw: &[u8],
    folder: &str,
) -> Result<Option<String>, (&'static str, serde_json::Error)> {
    let whole = |err| ("", err);
    let part = |err| ("the projects in ", err);
    let config: Option<Members> = serde_json::from_slice(raw).map_err(whole)?;
    let mut config = config.unwrap_or_default();
    let stored = config.get("projects").map_or("null", |stored| stored.get());
    let projects: Option<BTreeMap<String, Option<Members>>> =
        serde_json::from_str(stored).map_err(part)?;
    let mut projects = projects.unwrap_or_default();
    let project = projects.entry(folder.into()).or_default();
    let project = project.get_or_insert_default();
    let accepted = "hasTrustDialogAccepted";
    if project
        .get(accepted)
        .is_some_and(|said| said.get() == "true")
    {
        return Ok(None);
    }
    project.insert(accepted.into(), RawValue::TRUE.to_owned());
    let projects = golang::json(&projects).map_err(part)?;
    let projects = RawValue::from_string(projects).map_err(part)?;
    config.insert("projects".into(), projects);
    let updated = golang::json(&config).map_err(whole)?;
    Ok(Some(indented(&compact_json(&updated)) + "\n"))
}

/// Go's json.Indent with two spaces, of compact JSON.
fn indented(json: &str) -> String {
    let mut out = String::with_capacity(json.len() * 2);
    let (mut depth, mut in_string, mut escaped) = (0, false, false);
    let mut chars = json.chars().peekable();
    let line = |out: &mut String, depth: usize| {
        out.push('\n');
        out.extend(std::iter::repeat_n("  ", depth));
    };
    while let Some(c) = chars.next() {
        if in_string {
            out.push(c);
            match c {
                _ if escaped => escaped = false,
                '\\' => escaped = true,
                '"' => in_string = false,
                _ => {}
            }
            continue;
        }
        match c {
            '{' | '[' => {
                out.push(c);
                if let Some(end) = chars.next_if(|next| matches!(next, '}' | ']')) {
                    out.push(end);
                    continue;
                }
                depth += 1;
                line(&mut out, depth);
            }
            '}' | ']' => {
                depth -= 1;
                line(&mut out, depth);
                out.push(c);
            }
            ',' => {
                out.push(c);
                line(&mut out, depth);
            }
            ':' => out.push_str(": "),
            _ => {
                in_string = c == '"';
                out.push(c);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claude_has_trust_follows_the_measured_rule() {
        let checkout = |top: &str| ClaudeCheckout {
            top: top.into(),
            repository: "/code/shop".into(),
        };
        let (in_worktree, in_main) = (checkout("/code/shop--wt"), checkout("/code/shop"));
        let plain = ClaudeCheckout::default();
        for (trusted, cwd, checkout, want) in [
            ("/code/shop", "/code/shop--wt", &in_worktree, true),
            ("/code/shop", "/code/shop--wt/pkg", &in_worktree, true),
            ("/code/shop", "/code/shop/pkg", &in_main, true),
            ("/code/shop--wt", "/code/shop--wt", &in_worktree, true),
            ("/code/shop--wt", "/code/shop--wt/pkg", &in_worktree, true),
            ("/code/shop--wt", "/code/shop", &in_main, false),
            ("/code", "/code/shop", &in_main, false),
            ("/code", "/code/shop--wt", &in_worktree, false),
            ("/code", "/code/notes/today", &plain, true),
            ("", "/code/notes", &plain, false),
            ("", "/code/shop", &in_main, false),
        ] {
            let project = ClaudeProject {
                has_trust_dialog_accepted: true,
            };
            let projects = Projects::from([(trusted.into(), project)]);
            let covered = claude_has_trust(&projects, cwd, checkout);
            assert_eq!(covered, want, "{trusted:?} for {cwd}");
        }
    }
}
