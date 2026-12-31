//! Paths and evidence that a caller names, read on the machine and from the folder that it calls from.

use std::collections::HashMap;
use std::io::ErrorKind;
use std::sync::Arc;

use attn_documents::files::from_home_folder;
use attn_foundation::command::{Caller, HandlerError};
use attn_git::git::Operation;
use attn_git::git_executor::{GitTask, GitTaskKind};
use attn_protocol::{
    CallerPath, CallerPaths, InspectCallerPathsMessage, InspectFolderMessage, InspectFolderResult,
};
use attn_rt::files::Fs;
use attn_rt::golang::text::os_error;
use attn_rt::golang::{filepath, quote};
use attn_rt::receive::PartError;
use attn_rt::{CancelCtx, files};

use crate::prelude::*;
use attnd_base::desktops_files::caller_paths::{CallerAsk, refuse_caller_problems};
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;

fn is_absolute_caller_path(value: &str) -> bool {
    filepath::is_abs(value) || value == "~" || value.starts_with("~/")
}

fn looks_like_url(value: &str) -> bool {
    value.split_once("://").is_some_and(|(scheme, rest)| {
        let is_web = ["http", "https"]
            .iter()
            .any(|web| scheme.eq_ignore_ascii_case(web));
        is_web && !rest.is_empty() && !rest.starts_with('/')
    })
}

struct CallerPathsHere {
    folder: String,
    session_folder: bool,
    /// The folder, and what it is when the caller did not say it.
    place: String,
    found: CallerPaths,
}

impl CallerPathsHere {
    fn new(folder: String, session_folder: bool) -> CallerPathsHere {
        let said = match session_folder {
            true => ", the folder the session started in",
            false => "",
        };
        CallerPathsHere {
            place: format!("{folder}{said}"),
            folder,
            session_folder,
            found: CallerPaths::default(),
        }
    }

    fn problem(&mut self, problem: String) {
        self.found.problems.push(problem);
    }

    fn path(&mut self, fs: &Fs, asked: &CallerPath) -> String {
        let CallerPath { arg, value, .. } = asked;
        if is_absolute_caller_path(value) {
            return value.clone();
        }
        let named = quote(value);
        if self.folder.is_empty() {
            self.problem(format!("{{{arg}}} {named} is relative, and this caller has no session folder to resolve it against; pass an absolute path"));
            return String::new();
        }
        let resolved = filepath::join(&[&self.folder, value]);
        if !self.session_folder {
            return resolved;
        }
        let not_found = format!(
            "{{{arg}}} {named} is not found in {}; pass an absolute path",
            self.place
        );
        if asked.destination.unwrap_or_default() {
            if fs.metadata(filepath::dir(&resolved)).is_err() {
                self.problem(not_found);
            }
        } else if fs.metadata(&resolved).is_err() {
            self.found.absent.push(not_found);
        }
        resolved
    }

    pub fn evidence(&mut self, fs: &Fs, evidence: &[String]) {
        let mut by_name: HashMap<String, String> = HashMap::new();
        for value in evidence {
            let value = value.trim();
            let path = match self.evidence_file(fs, value) {
                Evidence::Cited => {
                    self.found.evidence.push(value.to_owned());
                    continue;
                }
                Evidence::Refused => continue,
                Evidence::File(path) => path,
            };
            let name = filepath::base(&path).to_owned();
            match by_name.get(&name) {
                None => {
                    self.found.evidence.push(path.clone());
                    by_name.insert(name, path);
                }
                Some(earlier) if *earlier != path => {
                    let problem = format!(
                        "{{evidence}} {earlier} and {path} are both named {name}, and a seed keeps one file per name; rename one"
                    );
                    self.problem(problem);
                }
                Some(_) => {}
            }
        }
    }

    fn evidence_file(&mut self, fs: &Fs, value: &str) -> Evidence {
        if looks_like_url(value) {
            return Evidence::Cited;
        }
        let is_abs = filepath::is_abs(value);
        let is_explicit = is_abs || value.starts_with("./") || value.starts_with("../");
        if !is_abs && self.folder.is_empty() {
            if !is_explicit {
                return Evidence::Cited;
            }
            self.problem(format!("{{evidence}} {value} is relative, and this caller has no session folder to resolve it against; pass an absolute path"));
            return Evidence::Refused;
        }
        let path = match is_abs {
            true => value.to_owned(),
            false => filepath::join(&[&self.folder, value]),
        };
        let problem = match fs.metadata(&path) {
            Ok(info) if info.is_file() => return Evidence::File(path),
            Ok(_) => format!(
                "{{evidence}} {value} is not a regular file; cite a file, a seed file, or an http(s) URL"
            ),
            Err(err) if err.kind() != ErrorKind::NotFound => {
                format!("{{evidence}} {value}: stat {path}: {}", os_error(&err))
            }
            Err(_) if !is_explicit => return Evidence::Cited,
            Err(_) if is_abs || !self.session_folder => {
                format!("{{evidence}} {value}: no file at that path")
            }
            Err(_) => format!(
                "{{evidence}} {value} is not found in {}; pass an absolute path",
                self.place
            ),
        };
        self.problem(problem);
        Evidence::Refused
    }
}

enum Evidence {
    /// Something other than a file here, such as a web address or a seed's file.
    Cited,
    File(String),
    Refused,
}

pub fn register(f: &mut Features) {
    f.commands.machine(true, Daemon::inspect_caller_paths);
    f.commands.machine(true, Daemon::inspect_folder);
}

#[methods]
impl Daemon {
    /// The folder that relative paths of the caller start at, and whether it is only the one that its session started in.
    pub async fn caller_folder(&self, caller: &Caller) -> (String, bool) {
        let folder = self.caller_directory(caller).await;
        (folder, caller.directory.is_empty())
    }

    /// The path as an absolute one, with what to add to a failure of the command. See `explain`.
    pub async fn caller_path(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        caller: &Caller,
        asked: CallerPath,
    ) -> Result<(String, Vec<String>), HandlerError> {
        if asked.value.is_empty() {
            return Ok(Default::default());
        }
        let ask = CallerAsk {
            paths: vec![asked],
            ..CallerAsk::default()
        };
        let mut found = self.ask_callers_machine(ctx, caller, ask).await?;
        refuse_caller_problems(&found.problems)?;
        Ok((found.paths.remove(0), found.absent))
    }

    pub async fn ask_callers_machine(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        caller: &Caller,
        ask: CallerAsk,
    ) -> Result<CallerPaths, HandlerError> {
        let is_relative = |path: &CallerPath| !is_absolute_caller_path(&path.value);
        let needs_folder = ask.paths.iter().any(is_relative);
        if !needs_folder && ask.evidence.is_empty() && ask.commit.is_empty() {
            return Ok(CallerPaths {
                paths: ask.paths.into_iter().map(|path| path.value).collect(),
                ..CallerPaths::default()
            });
        }
        let (folder, session_folder) = self.caller_folder(caller).await;
        let git_environment = &caller.git_environment;
        let names_repository = !ask.commit.is_empty() && !git_environment.is_empty();
        let host = if session_folder && !folder.is_empty() {
            let place = self.session_place(&caller.session).await;
            match place.known() {
                true => place.outpost().to_owned(),
                false => self.origin_host(ctx),
            }
        } else {
            self.origin_host(ctx)
        };
        let message = InspectCallerPathsMessage {
            host: Some(host).filter(|host| !host.is_empty()),
            folder,
            session_folder: session_folder.then_some(true),
            paths: (!ask.paths.is_empty()).then_some(ask.paths),
            evidence: (!ask.evidence.is_empty()).then_some(ask.evidence),
            commit: (!ask.commit.is_empty()).then_some(ask.commit),
            git_environment: names_repository.then(|| git_environment.clone()),
            ..InspectCallerPathsMessage::default()
        };
        self.call(ctx, message).await
    }

    async fn inspect_caller_paths(
        self: Arc<Self>,
        ctx: CancelCtx,
        msg: InspectCallerPathsMessage,
    ) -> Result<CallerPaths, PartError> {
        let here = CallerPathsHere::new(msg.folder, msg.session_folder.unwrap_or_default());
        let paths = msg.paths.unwrap_or_default();
        let evidence = msg.evidence.unwrap_or_default();
        let look = move |fs: &Fs| {
            let mut here = here;
            for asked in &paths {
                let path = here.path(fs, asked);
                here.found.paths.push(path);
            }
            here.evidence(fs, &evidence);
            here
        };
        let mut here = files::outside(move |fs| look(fs)).await;
        let commit = msg.commit.unwrap_or_default();
        let commit = commit.trim();
        if !commit.is_empty() {
            let environment = msg.git_environment.unwrap_or_default();
            let environment: Vec<(String, String)> = environment.into_iter().collect();
            self.caller_commit(&ctx, &mut here, environment, commit)
                .await;
        }
        Ok(here.found)
    }

    async fn inspect_folder(
        self: Arc<Self>,
        _ctx: CancelCtx,
        msg: InspectFolderMessage,
    ) -> Result<InspectFolderResult, PartError> {
        let expanded = from_home_folder(&msg.path);
        let path = filepath::clean(&expanded);
        if !filepath::is_abs(&path) {
            return Ok(InspectFolderResult {
                path: Some(path),
                error: Some("not_found".into()),
            });
        }
        if let Err(err) = self
            .refuse_other_profiles_notebook(msg.profile_id.as_str(), &path)
            .await
        {
            return Ok(InspectFolderResult {
                path: Some(path),
                error: Some(err.to_string()),
            });
        }
        let named = path.clone();
        let meta = files::outside(move |fs| fs.metadata(&named)).await;
        match meta {
            Ok(info) if info.is_dir() => Ok(InspectFolderResult {
                path: Some(path),
                error: None,
            }),
            Ok(_) => Ok(InspectFolderResult {
                path: Some(path),
                error: Some("not_folder".into()),
            }),
            Err(err) if err.kind() == ErrorKind::NotFound => Ok(InspectFolderResult {
                path: Some(path),
                error: Some("not_found".into()),
            }),
            Err(err) => Ok(InspectFolderResult {
                path: Some(path),
                error: Some(os_error(&err)),
            }),
        }
    }

    async fn caller_commit(
        &self,
        ctx: &CancelCtx,
        here: &mut CallerPathsHere,
        environment: Vec<(String, String)>,
        rev: &str,
    ) {
        if here.folder.is_empty() {
            here.problem(format!("{{commit}} {} resolves in the session's repository, and this caller has no session folder", quote(rev)));
            return;
        }
        let (folder, commit) = (here.folder.clone(), format!("{rev}^{{commit}}"));
        let task = GitTask::interactive(GitTaskKind::SeedFile);
        let resolved = self
            .repositories
            .git
            .run(ctx, task, |ctx, client| async move {
                let environment: Vec<(&str, &str)> = environment
                    .iter()
                    .map(|(name, value)| (name.as_str(), value.as_str()))
                    .collect();
                let args = ["rev-parse", "--verify", &commit];
                let out = client.output_in_repository(
                    &ctx,
                    Operation::Metadata,
                    &folder,
                    &environment,
                    &args,
                );
                Ok(out.await?)
            });
        match resolved.await {
            Ok(out) => {
                here.found.commit = Some(String::from_utf8_lossy(&out).trim().to_owned());
            }
            Err(err) => {
                let problem = format!(
                    "{{commit}} {} is not a commit in the repository of {} (git rev-parse): {err}",
                    quote(rev),
                    here.place
                );
                here.problem(problem);
            }
        }
    }
}
