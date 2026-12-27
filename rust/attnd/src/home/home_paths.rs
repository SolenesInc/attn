//! The folders and programs of the home's machine that its records name: which of them a move brings along, which are
//! missing, and the command that points each at another place.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use attn_asks::number::atoi;
use attn_foundation::command::{HandlerError, HomePathsArgs, Then};
use attn_foundation::who::MemberKey;
use attn_git::git::expand_path;
use attn_git::git_executor::{GitTask, GitTaskKind};
use attn_protocol::go_values::CREW_KEY_REF_PREFIX;
use attn_protocol::{
    CrewSetMessage, HomePath, HomePathSetMessage, HomePathSetResultMessage, HomePathsMessage,
    HomePathsResult, HomePathsResultMessage, SessionID,
};
use attn_rt::CancelCtx;
use attn_rt::files;
use attn_rt::golang::quote;
use attn_rt::receive::{Beside, Denied, From, Recovery, Rules, own_view, within_profile};
use attn_store::{
    HOME_BOUND_AUTOMATION, HOME_BOUND_CREW, HomeBoundPath, PathRemap, expand_from_home,
    follow_notebook,
};
use futures_util::future::join_all;

use crate::crew::CrewAsker;
use crate::daemon::facts::{AUTOMATION_CHANGED, CREW_REGISTERED, CREW_UPDATED};
use crate::daemon::websocket::WsClient;
use crate::daemon::{Daemon, Features};

const FOLLOWS: &str = "follows";
const SAME: &str = "same";
const MISSING: &str = "missing";

const AWARENESS_DIRS: &str = "awareness_dirs[";

pub(super) struct FoundPath {
    pub path: HomeBoundPath,
    /// Of the folder's clone, when it is one.
    pub remote: String,
}

/// One push of the list to the apps at a time, and one more when something changed meanwhile.
#[derive(Default)]
pub struct Push {
    running: bool,
    again: bool,
}

pub fn register(f: &mut Features) {
    f.commands.app(
        Daemon::home_paths_app,
        Beside,
        own_view(),
        Recovery::Served,
        Rules {
            unlogged: true,
            ..Rules::default()
        },
    );
    f.commands.app(
        Daemon::home_path_set_app,
        Beside,
        within_profile(|d: &Daemon, profile, m: &HomePathSetMessage| {
            Box::pin(d.require_home_path_in_profile(profile, m))
        }),
        Recovery::Served,
        Rules {
            refuses: Some(|d, client, m: &HomePathSetMessage, refusal| {
                let result = HomePathSetResultMessage {
                    request_id: m.request_id.clone(),
                    error: Some(refusal.reason().into()),
                    ..HomePathSetResultMessage::new()
                };
                d.send_to_client(client, &result);
            }),
            ..Rules::default()
        },
    );
    f.catalog("home paths", |d, _, caller, _: HomePathsArgs| async move {
        let paths = d.home_fix_list(&caller.profile).await?;
        let profile = d.resolve_garden_profile(&caller.session, &caller.profile, "");
        let fix_seed = match profile.await {
            Ok(profile) => d.fix_seed_id(&profile.id).await,
            Err(_) => None,
        };
        Then::answer(&HomePathsResult { fix_seed, paths })
    });
    f.projections.on(
        [CREW_REGISTERED, CREW_UPDATED, AUTOMATION_CHANGED],
        |d, _| async move { d.project_home_paths() },
    );
}

pub(super) async fn paths_exist(paths: Vec<String>) -> Vec<bool> {
    files::outside(move |fs| {
        let exists = paths
            .iter()
            .map(|path| fs.metadata(expand_path(path)).is_ok());
        exists.collect()
    })
    .await
}

/// What becomes of each path when the home moves. `exists` says for each whether the new machine has it.
pub(super) fn checked_home_paths(
    paths: &[FoundPath],
    remaps: &[PathRemap],
    exists: &[bool],
    source_home: &str,
    profile_names: &HashMap<String, String>,
) -> Vec<HomePath> {
    let all: Vec<&HomeBoundPath> = paths.iter().map(|found| &found.path).collect();
    let checked = paths.iter().enumerate().map(|(at, found)| {
        let row = home_path(&found.path, &all, profile_names);
        let expanded = expand_from_home(&found.path.path, source_home);
        if let Some(to) = follow_notebook(&expanded, remaps) {
            return HomePath {
                state: FOLLOWS.into(),
                to: Some(to),
                ..row
            };
        }
        if exists.get(at).copied().unwrap_or_default() {
            return HomePath {
                state: SAME.into(),
                ..row
            };
        }
        HomePath {
            state: MISSING.into(),
            remote: Some(found.remote.clone()).filter(|remote| !remote.is_empty()),
            ..row
        }
    });
    checked.collect()
}

fn home_path(
    path: &HomeBoundPath,
    all: &[&HomeBoundPath],
    profile_names: &HashMap<String, String>,
) -> HomePath {
    HomePath {
        record: path.record.into(),
        id: path.id.clone(),
        name: path.name.clone(),
        field: path.field.clone(),
        path: path.path.clone(),
        effect: effect(path),
        fix: fix(path, all, profile_names),
        ..HomePath::default()
    }
}

fn effect(path: &HomeBoundPath) -> String {
    let name = &path.name;
    match (path.record, path.field.as_str()) {
        (HOME_BOUND_CREW, "home_dir") => format!("{name} can't start or file its letter."),
        (HOME_BOUND_CREW, "cwd") => format!("{name} can't start."),
        (HOME_BOUND_CREW, _) => format!("{name} starts without this context folder."),
        (HOME_BOUND_AUTOMATION, "launch.executable") => {
            format!("{name}'s runs can't start their agent.")
        }
        _ => format!("{name}'s runs fail."),
    }
}

fn shell_quote(value: &str) -> String {
    let plain = |c: char| c.is_ascii_alphanumeric() || "-_./+@%".contains(c);
    if !value.is_empty() && value.chars().all(plain) {
        return value.into();
    }
    format!("'{}'", value.replace('\'', r"'\''"))
}

/// The command that points the record at another place.
fn fix(
    path: &HomeBoundPath,
    all: &[&HomeBoundPath],
    profile_names: &HashMap<String, String>,
) -> String {
    let profile = profile_names.get(&path.profile);
    let in_profile = profile.map_or_else(String::new, |name| {
        format!(" --profile {}", shell_quote(name))
    });
    if path.record != HOME_BOUND_CREW {
        let placeholder = match path.field.as_str() {
            "launch.executable" => "<file>",
            _ => "<folder>",
        };
        let (id, field) = (&path.id, &path.field);
        return format!("attn automation set {id}{in_profile} --path {field}={placeholder}");
    }
    let set = format!("attn crew set {}{in_profile}", shell_quote(&path.name));
    match path.field.as_str() {
        "home_dir" => return format!("{set} --home <folder>"),
        "cwd" => return format!("{set} --cwd <folder>"),
        _ => {}
    }
    let dirs = all.iter().filter(|other| {
        other.record == path.record
            && other.id == path.id
            && other.field.starts_with(AWARENESS_DIRS)
    });
    let dirs = dirs.map(|other| match other.field == path.field {
        true => " --awareness-dir <folder>".into(),
        false => format!(" --awareness-dir {}", shell_quote(&other.path)),
    });
    set + &dirs.collect::<String>()
}

fn same_home_path(a: &HomePath, b: &HomePath) -> bool {
    a.record == b.record && a.id == b.id && a.field == b.field && a.path == b.path
}

fn awareness_index(field: &str, count: usize) -> Result<usize, String> {
    let digits = field.strip_prefix(AWARENESS_DIRS);
    let digits = digits.and_then(|rest| rest.strip_suffix(']'));
    let at = digits.and_then(|digits| atoi(digits).ok());
    let at = at.and_then(|at| usize::try_from(at).ok());
    at.filter(|at| *at < count)
        .ok_or_else(|| format!("the member has no context folder {field}"))
}

impl Daemon {
    pub(super) async fn read_home_bound_paths(
        self: &Arc<Self>,
        ctx: &CancelCtx,
    ) -> Result<Vec<FoundPath>, HandlerError> {
        let paths = self.store.home_bound_paths().await?;
        let folders: Vec<String> = paths.iter().map(|path| expand_path(&path.path)).collect();
        let mut unique: Vec<&String> = folders.iter().collect();
        unique.sort();
        unique.dedup();
        let remotes = join_all(unique.into_iter().map(|folder| async move {
            let remote = self.life.run(
                "homeBoundPathRemote",
                self.folder_remote(ctx, folder.clone()),
            );
            (folder.clone(), remote.await.unwrap_or_default())
        }));
        let remotes: HashMap<String, String> = remotes.await.into_iter().collect();
        let found = paths.into_iter().zip(&folders).map(|(path, folder)| {
            let remote = remotes.get(folder).cloned().unwrap_or_default();
            FoundPath { path, remote }
        });
        Ok(found.collect())
    }

    async fn folder_remote(&self, ctx: &CancelCtx, folder: String) -> String {
        let looked = folder.clone();
        let is_folder = files::outside(move |fs| fs.metadata(looked).is_ok_and(|at| at.is_dir()));
        if !is_folder.await {
            return String::new();
        }
        let task = GitTask::interactive(GitTaskKind::RepositoryInfo);
        let origin = self
            .repositories
            .git
            .run(ctx, task, |ctx, client| async move {
                Ok(client.repository_origin(&ctx, &folder).await)
            });
        origin.await.unwrap_or_default()
    }

    /// The paths of the profile's records that this machine does not have. Without a profile, those of every one.
    pub(super) async fn home_fix_list(&self, profile: &str) -> Result<Vec<HomePath>, HandlerError> {
        let mut paths = self.store.home_bound_paths().await?;
        paths.retain(|path| {
            profile.is_empty() || path.profile.is_empty() || path.profile == profile
        });
        let profile_names = self.home_path_profile_names().await;
        let moved = self.latest_home_move().await.ok().flatten();
        let moved = moved.map(|record| record.paths).unwrap_or_default();
        let all: Vec<&HomeBoundPath> = paths.iter().collect();
        let exists = paths_exist(paths.iter().map(|path| path.path.clone()).collect()).await;
        let missing = all.iter().zip(exists).filter(|(_, exists)| !exists);
        let missing = missing.map(|(path, _)| {
            let mut row = home_path(path, &all, &profile_names);
            row.state = MISSING.into();
            let before = moved.iter().find(|moved| same_home_path(moved, &row));
            row.remote = before.and_then(|moved| moved.remote.clone());
            row
        });
        Ok(missing.collect())
    }

    /// The names that a command needs to tell the profiles apart, none while there is one.
    pub(super) async fn home_path_profile_names(&self) -> HashMap<String, String> {
        let live = self.store.list_profiles(false).await.unwrap_or_default();
        if live.len() <= 1 {
            return HashMap::new();
        }
        let named = live
            .into_iter()
            .map(|profile| match profile.name.is_empty() {
                true => (profile.id.clone(), profile.id),
                false => (profile.id, profile.name),
            });
        named.collect()
    }

    async fn home_paths_app(self: Arc<Self>, from: From<Self>, m: HomePathsMessage) {
        let read = self.home_paths_result(&from.profile).await;
        let mut result = match read {
            Ok(result) => result,
            Err(err) => {
                self.logf(&format!("home paths: {err}"));
                HomePathsResultMessage {
                    fix_seed: self.fix_seed_id(&from.profile).await,
                    ..HomePathsResultMessage::new()
                }
            }
        };
        result.request_id = m.request_id;
        self.send_to_client(&from.client, &result);
    }

    async fn home_paths_result(
        &self,
        profile: &str,
    ) -> Result<HomePathsResultMessage, HandlerError> {
        Ok(HomePathsResultMessage {
            paths: self.home_fix_list(profile).await?,
            fix_seed: self.fix_seed_id(profile).await,
            ..HomePathsResultMessage::new()
        })
    }

    /// Tells every app of the list, in a task of its own: a folder on a slow disk must not hold up what else is told.
    pub(super) fn project_home_paths(self: &Arc<Self>) {
        if !self.role.active() || !self.hub.has_clients() {
            return;
        }
        let mut push = self.home.paths_push.lock();
        if push.running {
            push.again = true;
            return;
        }
        let d = self.clone();
        push.running = self.life.go("home-paths-push", async move {
            loop {
                d.send_home_paths_to_each_app().await;
                let mut push = d.home.paths_push.lock();
                if !std::mem::take(&mut push.again) {
                    push.running = false;
                    return;
                }
            }
        });
    }

    pub async fn send_home_paths(&self, client: &Arc<WsClient>, profile: &str) {
        if self.role.active()
            && let Ok(result) = self.home_paths_result(profile).await
        {
            self.send_to_client(client, &result);
        }
    }

    async fn send_home_paths_to_each_app(self: &Arc<Self>) {
        let mut results: HashMap<String, Option<HomePathsResultMessage>> = HashMap::new();
        #[expect(
            clippy::disallowed_methods,
            reason = "each client gets the paths of the profile it shows"
        )]
        let clients = self.hub.clients();
        for client in clients {
            let profile = client.selected_profile();
            if !results.contains_key(&profile) {
                let read = self.home_paths_result(&profile).await;
                let read = read.inspect_err(|err| {
                    self.logf(&format!("home paths for profile {profile}: {err}"));
                });
                results.insert(profile.clone(), read.ok());
            }
            if let Some(Some(result)) = results.get(&profile) {
                self.send_to_client(&client, result);
            }
        }
    }

    async fn require_home_path_in_profile(
        &self,
        selected: &str,
        m: &HomePathSetMessage,
    ) -> Result<(), Denied> {
        match m.record.as_str() {
            HOME_BOUND_CREW => match self.crew_member(&m.id).await {
                Ok(member) if !member.profile_id.is_empty() && member.profile_id != selected => {
                    Err(Denied {
                        reason: format!(
                            "crew member {} belongs to profile {}, not profile {}",
                            m.id,
                            quote(&member.profile_id),
                            quote(selected)
                        ),
                        refusal: None,
                    })
                }
                _ => Ok(()),
            },
            HOME_BOUND_AUTOMATION => match m.id.parse() {
                Ok(id) => self.require_automation_in_profile(selected, id).await,
                Err(_) => Ok(()),
            },
            _ => Ok(()),
        }
    }

    async fn home_path_set_app(self: Arc<Self>, from: From<Self>, m: HomePathSetMessage) {
        let set = self.set_home_path(self.life.ctx(), &from.profile, &m).await;
        let result = HomePathSetResultMessage {
            request_id: m.request_id,
            success: set.is_ok(),
            error: set.err().map(|err| err.to_string()),
            ..HomePathSetResultMessage::new()
        };
        self.send_to_client(&from.client, &result);
    }

    async fn set_home_path(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        scope: &str,
        m: &HomePathSetMessage,
    ) -> Result<(), HandlerError> {
        match m.record.as_str() {
            HOME_BOUND_CREW => self.set_crew_path(scope, m).await,
            HOME_BOUND_AUTOMATION => {
                let id = atoi(&m.id);
                let id = id.map_err(|err| format!("automation id {}: {err}", quote(&m.id)))?;
                let paths = BTreeMap::from([(m.field.as_str(), m.path.as_str())]);
                let by = SessionID::default();
                self.set_automation_paths(ctx, id, scope, &paths, by)
                    .await?;
                Ok(())
            }
            record => Err(format!("record {} holds no home-bound path", quote(record)).into()),
        }
    }

    async fn set_crew_path(
        self: &Arc<Self>,
        scope: &str,
        m: &HomePathSetMessage,
    ) -> Result<(), HandlerError> {
        let member = self.crew_member(&m.id).await?;
        if !scope.is_empty() && member.profile_id != scope {
            return Err(format!("crew member {} belongs to another profile", m.id).into());
        }
        let key = member.key.as_ref().map(MemberKey::as_str);
        let mut set = CrewSetMessage {
            member: format!("{CREW_KEY_REF_PREFIX}{}", key.unwrap_or_default()),
            profile_id: Some(member.profile_id.clone()),
            ..CrewSetMessage::new()
        };
        match m.field.as_str() {
            "home_dir" => set.home = Some(m.path.clone()),
            "cwd" => set.cwd = Some(m.path.clone()),
            field => {
                let mut dirs = member.awareness_dirs;
                let at = awareness_index(field, dirs.len())?;
                dirs[at].clone_from(&m.path);
                set.awareness_dirs = Some(dirs);
            }
        }
        let asker = CrewAsker {
            profile: member.profile_id,
            ..CrewAsker::default()
        };
        if self.crew_set(&asker, &set).await?.conflict {
            return Err("the member changed while it was saved; try again".into());
        }
        Ok(())
    }
}
