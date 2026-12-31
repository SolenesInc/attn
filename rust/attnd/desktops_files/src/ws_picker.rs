//! The folders and files that a picker offers while somebody types a path.

use std::io::ErrorKind;
use std::sync::Arc;

use attn_foundation::config;
use attn_git::git::{Client, canonicalize_path};
use attn_git::git_executor::{GitTask, GitTaskKind};
use attn_protocol::{
    BrowseDirectoryMessage, BrowseDirectoryResultMessage, DirectoryEntry, InspectPathMessage,
    InspectPathResultMessage, PathInspection, ProfileID,
};
use attn_rt::files::Fs;
use attn_rt::golang::filepath;
use attn_rt::golang::text::{PathError, to_lower};
use attn_rt::receive::{Beside, From, PartError, Recovery, Rules};
use attn_rt::{CancelCtx, files};

use crate::fs::of_shown_profile;
use crate::fs_index::{matches_extension, normalize_extensions, skipped_dir_name};
use crate::notebooks_of_others::NotebooksOfOthers;
use crate::prelude::*;
use attnd_base::daemon::settings_registry::canonicalize_for_comparison;
use attnd_base::desktops_files::notebooks_of_others::file_id;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;

/// A path as somebody types it, and the home folder that `~` stands for.
struct Typed {
    path: String,
    home: String,
}

fn expand_picker_path(input: &str) -> Result<Typed, String> {
    let home = config::user_home_dir().ok_or("$HOME is not defined")?;
    let typed = input.trim();
    let path = match typed.strip_prefix('~') {
        None => typed.to_owned(),
        Some("") => home.clone(),
        Some(rest) => filepath::join(&[&home, rest]),
    };
    Ok(Typed { path, home })
}

/// What to list, and what the names of it hold. Without a folder there is nothing to list.
struct Browsed {
    directory: String,
    prefix: String,
    home: String,
}

fn parse_browse_input(input: &str) -> Result<Browsed, String> {
    let Typed { path, home } = expand_picker_path(input)?;
    if !path.is_empty() && input.trim().ends_with('/') {
        return Ok(Browsed {
            directory: filepath::clean(&path),
            prefix: String::new(),
            home,
        });
    }
    let (directory, prefix) = match path.rsplit_once('/') {
        Some((above, prefix)) => (filepath::clean(&format!("{above}/")), to_lower(prefix)),
        None => (String::new(), String::new()),
    };
    Ok(Browsed {
        directory,
        prefix,
        home,
    })
}

fn list_directory_entries(
    fs: &Fs,
    directory: &str,
    prefix: &str,
    extensions: &[String],
    others: &NotebooksOfOthers,
) -> Result<Vec<DirectoryEntry>, String> {
    let entries = fs
        .read_dir(directory)
        .map_err(|err| PathError::new("open", directory, err).to_string())?;
    let wanted = normalize_extensions(extensions);
    let resolved = canonicalize_for_comparison(fs, directory);
    let mut listed = Vec::new();
    for entry in entries {
        let name = entry.file_name().to_string_lossy().into_owned();
        let Ok(info) = fs.symlink_metadata(entry.path()) else {
            continue;
        };
        let is_dir = info.is_dir();
        let is_offered = if is_dir {
            let folder = filepath::join(&[&resolved, &name]);
            !skipped_dir_name(&name) && !others.start_at(&folder, Some(file_id(&info)))
        } else {
            !wanted.is_empty() && info.is_file() && matches_extension(&name, &wanted)
        };
        if !is_offered || !to_lower(&name).contains(prefix) {
            continue;
        }
        let is_repo = is_dir.then(|| {
            let git = filepath::join(&[directory, &name, ".git"]);
            fs.metadata(git).is_ok_and(|git| git.is_dir())
        });
        listed.push(DirectoryEntry {
            is_repo,
            path: filepath::join(&[directory, &name]),
            name,
            is_dir,
        });
    }
    listed.sort_by_cached_key(|entry| {
        let name = to_lower(&entry.name);
        (!entry.is_dir, !name.starts_with(prefix), name)
    });
    Ok(listed)
}

/// What is at the path. Without an entry there, only where the path leads.
fn look_at(fs: &Fs, input: &str) -> Result<PathInspection, String> {
    let Typed { path, home } = expand_picker_path(input)?;
    let resolved = canonicalize_path(fs, &path);
    let found = match fs.metadata(&resolved) {
        Ok(info) => Some(info.is_dir()),
        Err(err) if err.kind() == ErrorKind::NotFound => None,
        Err(err) => return Err(PathError::new("stat", &resolved, err).to_string()),
    };
    Ok(PathInspection {
        input_path: input.to_owned(),
        resolved_path: resolved,
        home_path: Some(home),
        exists: found.is_some(),
        is_directory: found.unwrap_or_default(),
        repo_root: None,
    })
}

async fn inspect_picker_path(
    ctx: &CancelCtx,
    client: Client,
    input: String,
) -> Result<PathInspection, String> {
    let mut inspection = files::outside(move |fs| look_at(fs, &input)).await?;
    if inspection.is_directory {
        let target = client.resolve_picker_repo_target(ctx, &inspection.resolved_path);
        inspection.repo_root = target.await.filter(|root| !root.is_empty());
    }
    Ok(inspection)
}

pub fn register(f: &mut Features) {
    f.commands.app(
        Daemon::browse_directory,
        Beside,
        of_shown_profile(),
        Recovery::Served,
        Rules::default(),
    );
    f.commands.app(
        Daemon::inspect_path,
        Beside,
        of_shown_profile(),
        Recovery::Served,
        Rules::default(),
    );
    f.commands.machine(true, Daemon::browse_directory_here);
    f.commands.machine(true, Daemon::inspect_path_here);
}

#[methods]
impl Daemon {
    async fn browse_directory(self: Arc<Self>, from: From<Self>, mut msg: BrowseDirectoryMessage) {
        let request_id = msg.request_id.clone();
        let input_path = msg.input_path.clone();
        let lists_files = msg.extensions.as_ref().is_some_and(|only| !only.is_empty());
        let listed = if lists_files && !from.client.is_trusted() {
            Err("listing files requires the authenticated attn app client".to_owned())
        } else {
            msg.profile_id = Some(ProfileID::new(&from.profile));
            let called = self.call(&CancelCtx::background(), msg).await;
            called.map_err(|err| err.to_string())
        };
        let mut answer = listed.unwrap_or_else(|err| BrowseDirectoryResultMessage {
            input_path,
            error: Some(err),
            ..BrowseDirectoryResultMessage::default()
        });
        answer.request_id = request_id;
        self.send_to_client(&from.client, &answer);
    }

    async fn browse_directory_here(
        self: Arc<Self>,
        _: CancelCtx,
        msg: BrowseDirectoryMessage,
    ) -> Result<BrowseDirectoryResultMessage, PartError> {
        let mut answer = BrowseDirectoryResultMessage {
            input_path: msg.input_path.clone(),
            ..BrowseDirectoryResultMessage::default()
        };
        let Browsed {
            directory,
            prefix,
            home,
        } = match parse_browse_input(&msg.input_path) {
            Ok(browsed) => browsed,
            Err(err) => {
                answer.error = Some(err);
                return Ok(answer);
            }
        };
        answer.home_path = Some(home);
        if directory.is_empty() {
            answer.success = true;
            return Ok(answer);
        }
        answer.directory.clone_from(&directory);
        let profile = msg.profile_id.unwrap_or_default();
        let others = self.notebooks_of_others(profile.as_str()).await;
        let extensions = msg.extensions.unwrap_or_default();
        let look = move |fs: &Fs| {
            others.refuse(fs, &directory).map_err(|err| (err, true))?;
            list_directory_entries(fs, &directory, &prefix, &extensions, &others)
                .map_err(|err| (err, false))
        };
        match files::outside(move |fs| look(fs)).await {
            Ok(entries) => (answer.success, answer.entries) = (true, entries),
            Err((err, refused)) => {
                answer.error = Some(err);
                answer.refused = refused.then_some(true);
            }
        }
        Ok(answer)
    }

    async fn inspect_path(self: Arc<Self>, from: From<Self>, mut msg: InspectPathMessage) {
        msg.profile_id = Some(ProfileID::new(&from.profile));
        let (request_id, input_path) = (msg.request_id.clone(), msg.path.clone());
        let inspected = self.call(&CancelCtx::background(), msg).await;
        let mut answer = inspected.unwrap_or_else(|err: PartError| InspectPathResultMessage {
            inspection: Some(PathInspection {
                input_path,
                ..PathInspection::default()
            }),
            error: Some(err.to_string()),
            ..InspectPathResultMessage::default()
        });
        answer.request_id = request_id;
        self.send_to_client(&from.client, &answer);
    }

    async fn inspect_path_here(
        self: Arc<Self>,
        ctx: CancelCtx,
        msg: InspectPathMessage,
    ) -> Result<InspectPathResultMessage, PartError> {
        let asked = expand_picker_path(&msg.path)?.path;
        let profile = msg.profile_id.unwrap_or_default();
        if let Err(err) = self
            .refuse_other_profiles_notebook(profile.as_str(), &asked)
            .await
        {
            return Ok(InspectPathResultMessage {
                error: Some(err),
                refused: Some(true),
                ..InspectPathResultMessage::default()
            });
        }
        let task = GitTask::interactive(GitTaskKind::Picker);
        let inspected = self
            .repositories
            .git
            .run(&ctx, task, |ctx, client| async move {
                Ok(inspect_picker_path(&ctx, client, msg.path).await)
            })
            .await??;
        Ok(InspectPathResultMessage {
            inspection: Some(inspected),
            success: true,
            ..InspectPathResultMessage::default()
        })
    }
}
