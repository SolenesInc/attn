use std::io::ErrorKind;
use std::sync::Arc;

use attn_foundation::command::HandlerError;
use attn_foundation::config;
use attn_foundation::config::canonical_runtime_path;
use attn_foundation::crashpoint;
use attn_foundation::protocol::RefusedError;
use attn_foundation::setting::NOTEBOOK_ROOT;
use attn_garden::crew::{CHARTER_FILE_NAME, HOMES_DIR_NAME, Member};
use attn_garden::garden;
use attn_garden::garden::{COLLECTION_DISPATCHES, Execution};
use attn_machine::jobs::{Failure, Job, State, encode};
use attn_protocol::go_values::{REFUSAL_CONFLICT, REFUSAL_WRONG_STATE};
use attn_protocol::{CrewMoveHomeResult, ProfileRef, SetSettingMessage};
use attn_rt::bus::Event;
use attn_rt::docstore::{Change, DocError, Write};
use attn_rt::files;
use attn_rt::files::Fs;
use attn_rt::golang::text::{PathError, os_error, to_lower};
use attn_rt::golang::{filepath, quote};
use attn_store::{CrewHomeMove, StoreError};
use serde::{Deserialize, Serialize};

use crate::crew_jobs::{job_of, unlimited};
use crate::crew_paths::resolve_crew_recorded_dir;
use crate::members::member_write;
use crate::prelude::*;
use attnd_base::crew::crew_jobs::{HOME_MOVE_KIND, HomeMove};
use attnd_base::crew::crew_paths::{path_within, require_crew_files, resolved_crew_root};
use attnd_base::crew::members::CrewAsker;
use attnd_base::daemon::facts::CREW_UPDATED;
use attnd_base::documents::notebook::expand_notebook_root;
use attnd_base::pausepoints::CREW_HOME_MOVED;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::{Features, Runs};

const HOME_MODE: u32 = 0o755;

pub fn register(f: &mut Features) {
    f.job(
        HOME_MOVE_KIND,
        Runs::AtHome,
        unlimited(),
        |d, _, job| async move {
            let asked: HomeMove = job.decode_payload()?;
            encode(&d.finish_home_move(&job.id, asked).await?)
        },
    );
}

#[derive(Serialize, Deserialize)]
pub struct HomeMoved {
    previous_name: String,
}

/// A member with its home at another path, the revision of its record, and the name that it had.
pub struct MovedHome {
    pub member: Member,
    pub revision: i64,
    pub previous_name: String,
}

/// Makes an empty folder for a member of that name, with a number behind the name when it is taken.
pub(super) fn reserve_crew_home(fs: &Fs, parent: &str, name: &str) -> Result<String, String> {
    let failed = |op, path: &str, err| PathError::new(op, path, err).to_string();
    filepath::mkdir_all(fs, parent, HOME_MODE).map_err(|err| err.to_string())?;
    let base = filepath::join(&[parent, &to_lower(name)]);
    let mut candidate = base.clone();
    for number in 2_u64.. {
        match fs.create_dir(&candidate, HOME_MODE) {
            Ok(()) => break,
            Err(err) if err.kind() == ErrorKind::AlreadyExists => {
                candidate = format!("{base}-{number}");
            }
            Err(err) => return Err(failed("mkdir", &candidate, err)),
        }
    }
    Ok(candidate)
}

pub(super) fn crew_home_named_for(home: &str, name: &str) -> bool {
    let (folder, base) = (filepath::base(home), to_lower(name));
    if folder == base {
        return true;
    }
    let suffix = folder.strip_prefix(&base);
    let Some(suffix) = suffix.and_then(|suffix| suffix.strip_prefix('-')) else {
        return false;
    };
    let number = suffix.parse::<i64>();
    number.is_ok_and(|number| number >= 2 && number.to_string() == suffix)
}

fn recorded_crew_home(member: &Member, data_root: &str, home: &str) -> String {
    match home == data_home(member, data_root) {
        true => String::new(),
        false => home.into(),
    }
}

fn data_home(member: &Member, data_root: &str) -> String {
    filepath::join(&[data_root, HOMES_DIR_NAME, &member.id])
}

fn rebase_crew_path(previous: &str, home: &str, path: &str) -> String {
    if path.is_empty() || !path_within(previous, path) {
        return path.into();
    }
    let way = filepath::rel(previous, path).unwrap_or_default();
    filepath::join(&[home, &way])
}

fn canonical(fs: &Fs, path: &str) -> Result<String, String> {
    canonical_runtime_path(fs, path).map_err(|err| err.to_string())
}

fn canonical_pair(fs: &Fs, a: &str, b: &str) -> Result<(String, String), String> {
    Ok((canonical(fs, a)?, canonical(fs, b)?))
}

fn same_dir(fs: &Fs, a: &str, b: &str) -> Result<bool, String> {
    canonical_pair(fs, a, b).map(|(a, b)| a == b)
}

fn same_dir_or_within(fs: &Fs, root: &str, path: &str) -> Result<bool, String> {
    canonical_pair(fs, root, path).map(|(root, path)| path_within(&root, &path))
}

fn works_from_home(member: &Member) -> RefusedError {
    let name = &member.name;
    let refusal = format!(
        "{name} is in session and works from its home; close its session first: {{attn crew close {name}}}"
    );
    RefusedError::new(REFUSAL_CONFLICT, refusal)
}

/// Where the member's home is now, without links, and the empty folder that it moves to.
fn prepare_move(
    fs: &Fs,
    data_root: &str,
    member: &Member,
    parent: &str,
    name: &str,
) -> Result<(String, String), String> {
    require_crew_files(fs, data_root, member)?;
    let source = canonical(fs, &member.home_dir(data_root))?;
    let destination = canonical(fs, parent)?;
    if path_within(&source, &destination) {
        return Err(format!(
            "cannot move {}'s home into {parent}, which is inside it",
            member.name
        ));
    }
    Ok((source, reserve_crew_home(fs, parent, name)?))
}

/// Puts the home in the place of the empty folder, or removes that again.
fn move_files(
    fs: &Fs,
    member: &str,
    source: &str,
    previous: &str,
    home: &str,
) -> Result<(), String> {
    let Err(err) = fs.replace_empty_dir(source, home) else {
        return Ok(());
    };
    let _ = fs.remove_dir(home);
    Err(match err.kind() {
        ErrorKind::CrossesDevices => format!(
            "cannot move {member}'s home from {previous} to {home}: they are on different volumes, and attn moves a home only within one volume; nothing changed"
        ),
        _ => format!(
            "move {member}'s home from {previous} to {home}: {}",
            os_error(&err)
        ),
    })
}

/// The folder that the user names as the member's home, once it has a charter and is where a home may be.
fn crew_home_at(
    fs: &Fs,
    data_root: &str,
    member: &Member,
    others: &[Member],
    dir: &str,
) -> Result<String, String> {
    let name = &member.name;
    let home = resolve_crew_recorded_dir(fs, data_root, dir)?;
    if home.is_empty() {
        return Err(format!(
            "--home needs the folder that holds {name}'s {CHARTER_FILE_NAME}"
        ));
    }
    let charter = filepath::join(&[&home, CHARTER_FILE_NAME]);
    match fs.metadata(&charter) {
        Ok(_) => {}
        Err(err) if err.kind() == ErrorKind::NotFound => {
            return Err(format!(
                "{home} has no {CHARTER_FILE_NAME}, so it is not {name}'s home; point --home at the folder that holds {name}'s charter"
            ));
        }
        Err(err) => return Err(PathError::new("stat", &charter, err).to_string()),
    }
    let target = canonical(fs, &home)?;
    let data_home = data_home(member, data_root);
    if same_dir(fs, &data_home, &target)? {
        return Ok(data_home);
    }
    if path_within(&resolved_crew_root(fs, data_root)?, &target) {
        return Err(format!(
            "{home} is in attn's data folder, where {name}'s home can only be {data_home}"
        ));
    }
    let current = member.home_dir(data_root);
    if canonical(fs, &current).is_ok_and(|current| current == target) {
        return Ok(current);
    }
    refuse_shared_crew_home(fs, data_root, member, others, &target)?;
    Ok(home)
}

fn refuse_shared_crew_home(
    fs: &Fs,
    data_root: &str,
    member: &Member,
    members: &[Member],
    target: &str,
) -> Result<(), String> {
    for other in members.iter().filter(|other| other.id != member.id) {
        let their_home = other.home_dir(data_root);
        let Ok(theirs) = canonical(fs, &their_home) else {
            continue;
        };
        if !path_within(&theirs, target) && !path_within(target, &theirs) {
            continue;
        }
        return Err(match other.profile_id == member.profile_id {
            false => format!(
                "{target} overlaps another crew member's home; each member needs a home of its own"
            ),
            true => format!(
                "{target} overlaps {}'s home at {their_home}; each member needs a home of its own",
                other.name
            ),
        });
    }
    Ok(())
}

#[derive(PartialEq, Eq)]
enum Found {
    AtSource,
    AtHome,
    Nowhere,
}

fn find_files(fs: &Fs, source: &str, home: &str) -> Found {
    if fs.metadata(source).is_ok() {
        return Found::AtSource;
    }
    match fs.remove_dir(home) {
        Err(err) if err.kind() == ErrorKind::DirectoryNotEmpty => Found::AtHome,
        _ => Found::Nowhere,
    }
}

async fn remove_reserved(home: String) {
    files::outside(move |fs| fs.remove_dir(home).ok()).await;
}

fn moved_home(name: &str, job: Option<Job>) -> Result<HomeMoved, HandlerError> {
    let why = match job {
        Some(job) if job.state == State::Done => {
            let moved: Result<HomeMoved, String> = serde_json::from_str(&job.result)?;
            return Ok(moved?);
        }
        Some(job) => return Err(job.last_error.into()),
        None => "the background jobs are stopped, and it is done when they run again",
    };
    Err(format!("{name}'s home was not moved: {why}").into())
}

#[methods]
impl Daemon {
    pub(super) async fn notebook_crew_homes(
        self: &Arc<Self>,
        profile: &str,
    ) -> Result<String, String> {
        let (root, _) = self
            .ensure_notebook_scaffold(profile)
            .await
            .map_err(|err| format!("prepare the Notebook for crew homes: {err}"))?;
        Ok(filepath::join(&[&root, HOMES_DIR_NAME]))
    }

    /// Moves the member's home into a folder of its name below `parent`, and gives the member the name `renamed` in the
    /// same step. What fails leaves the home where it was. The caller holds the lock of the starts.
    pub(super) async fn relocate_crew_home(
        &self,
        member: &Member,
        parent: &str,
        name: &str,
        renamed: Option<&str>,
    ) -> Result<MovedHome, HandlerError> {
        if self.crew_binding_live(member).await {
            return Err(works_from_home(member).into());
        }
        let data_root = self.data_root_text();
        let previous = member.home_dir(&data_root);
        let (source, home) = {
            let (member, parent, name) = (member.clone(), parent.to_string(), name.to_string());
            files::outside(move |fs| prepare_move(fs, &data_root, &member, &parent, &name)).await?
        };
        let asked = HomeMove {
            profile: member.profile_id.clone(),
            member: member.id.clone(),
            previous,
            source,
            home: home.clone(),
            renamed: renamed.map(String::from),
        };
        let job = job_of(HOME_MOVE_KIND, &asked)?;
        let id = job.id.clone();
        self.crew.moves_under_starts.lock().insert(id.clone());
        let saving = self.store.save_job(job);
        let followed = self.save_and_follow(&id, saving).await;
        self.crew.moves_under_starts.lock().remove(&id);
        let followed = match followed {
            Ok(((), followed)) => followed,
            Err(err) => {
                remove_reserved(home).await;
                return Err(err.into());
            }
        };
        let HomeMoved { previous_name } = moved_home(&member.name, followed)?;
        let (member, revision) = self.crew_member_record(&member.id).await?;
        Ok(MovedHome {
            member,
            revision,
            previous_name,
        })
    }

    /// Does what is left of a move, from wherever the files and the record are. A move that cannot be done ends here with
    /// both at the old place.
    async fn finish_home_move(
        &self,
        job: &str,
        asked: HomeMove,
    ) -> Result<Result<HomeMoved, String>, Failure> {
        let under_starts = self.crew.moves_under_starts.lock().contains(job);
        let _starting = match under_starts {
            true => None,
            false => Some(self.crew.starts.lock().await),
        };
        let HomeMove {
            previous,
            source,
            home,
            renamed,
            ..
        } = asked;
        let (member, revision) = self
            .crew_member_record(&asked.member)
            .await
            .map_err(|err| err.to_string())?;
        let current = member.home_dir(&self.data_root_text());
        if current == home {
            return Ok(Ok(HomeMoved {
                previous_name: member.name,
            }));
        }
        let found = {
            let (source, home) = (source.clone(), home.clone());
            files::outside(move |fs| find_files(fs, &source, &home)).await
        };
        let unmoved = found == Found::AtSource;
        let refusal = if current != previous {
            Some(format!("{}'s home is at {current} by now", member.name))
        } else if found == Found::Nowhere {
            Some(format!(
                "{}'s home is neither at {previous} nor at {home}",
                member.name
            ))
        } else if unmoved && self.crew_binding_live(&member).await {
            Some(works_from_home(&member).to_string())
        } else {
            None
        };
        if let Some(refusal) = refusal {
            remove_reserved(home).await;
            return Ok(Err(refusal));
        }
        let rehomed = self.rehomed_crew_record(&member, revision, &previous, &home);
        let documents = match rehomed.await {
            Ok((_, documents)) => documents,
            Err(err) if unmoved => {
                remove_reserved(home).await;
                return Ok(Err(err.to_string()));
            }
            Err(err) => return Err(err.to_string().into()),
        };
        if unmoved {
            let paths = (source.clone(), previous.clone(), home.clone());
            let named = member.name.clone();
            let moved =
                files::outside(move |fs| move_files(fs, &named, &paths.0, &paths.1, &paths.2));
            if let Err(err) = moved.await {
                return Ok(Err(err));
            }
        }
        crashpoint::at(CREW_HOME_MOVED).await;
        let moving = CrewHomeMove {
            documents,
            from: previous.clone(),
            to: home.clone(),
        };
        let updated = vec![Event::new(CREW_UPDATED, &member.id)];
        let now = self.clock.wall();
        let committed = match &renamed {
            Some(name) => {
                let renaming = self
                    .store
                    .rename_crew_member_moving_home(&member.id, name, moving, now, updated);
                renaming.await.map(|(previous, _)| previous)
            }
            None => {
                let written = self.store.move_crew_home(moving, now, updated).await;
                written.map(|_| member.name.clone())
            }
        };
        let previous_name = match committed {
            Ok(previous_name) => previous_name,
            Err(err) => {
                let (from, to) = (home.clone(), source.clone());
                let restored = files::outside(move |fs| fs.rename(from, to)).await;
                return match restored {
                    Ok(()) => Ok(Err(err.to_string())),
                    Err(restore) => Err(format!(
                        "{err}\nput {}'s home back from {home} to {previous}: rename {home} {source}: {}; its files are at {home}",
                        member.name,
                        os_error(&restore)
                    )
                    .into()),
                };
            }
        };
        self.announce_crew_home_move(&member, &previous, &home)
            .await;
        Ok(Ok(HomeMoved { previous_name }))
    }

    /// Records another folder, which already holds the member's charter, as its home.
    pub(super) async fn repoint_crew_home(
        &self,
        member: Member,
        revision: i64,
        dir: &str,
    ) -> Result<(Member, i64), HandlerError> {
        let _starting = self.crew.starts.lock().await;
        let data_root = self.data_root_text();
        let previous = member.home_dir(&data_root);
        if self.crew_binding_live(&member).await {
            let home = previous.clone();
            let there = files::outside(move |fs| match fs.metadata(home) {
                Err(err) => err.kind() != ErrorKind::NotFound,
                Ok(_) => true,
            });
            if there.await {
                return Err(works_from_home(&member).into());
            }
        }
        let others = self.read_crew_members().await;
        let (named, dir) = (member.clone(), dir.to_string());
        let home = files::outside(move |fs| {
            let others = others.map(|roster| roster.members);
            let others = others.map_err(|err| err.to_string())?;
            let home = crew_home_at(fs, &data_root, &named, &others, &dir)?;
            if home != named.home_dir(&data_root) {
                let pointed = Member {
                    home: recorded_crew_home(&named, &data_root, &home),
                    ..named
                };
                require_crew_files(fs, &data_root, &pointed)?;
            }
            Ok::<_, String>(home)
        })
        .await?;
        if home == previous {
            return Ok((member, revision));
        }
        let (moved, documents) = self
            .rehomed_crew_record(&member, revision, &previous, &home)
            .await?;
        let moving = CrewHomeMove {
            documents,
            from: previous.clone(),
            to: home.clone(),
        };
        let updated = vec![Event::new(CREW_UPDATED, &member.id)];
        let now = self.clock.wall();
        let written = self.store.move_crew_home(moving, now, updated).await?;
        self.announce_crew_home_move(&member, &previous, &home)
            .await;
        let revision = written[0].rev;
        if moved.in_data_dir() || crew_home_named_for(&moved.home, &moved.name) {
            return Ok((moved, revision));
        }
        let parent = filepath::dir(&moved.home);
        let named = self.relocate_crew_home(&moved, &parent, &moved.name, None);
        match named.await {
            Ok(named) => Ok((named.member, named.revision)),
            Err(err) => {
                self.logf(&format!(
                    "crew: {}'s home stays at {} until its next session renames it: {err}",
                    moved.name, moved.home
                ));
                Ok((moved, revision))
            }
        }
    }

    /// The member at its new home, and the documents that change with it: its own, and those of its saved sessions.
    async fn rehomed_crew_record(
        &self,
        member: &Member,
        revision: i64,
        previous: &str,
        home: &str,
    ) -> Result<(Member, Vec<Write>), HandlerError> {
        let rebased = |path: &String| rebase_crew_path(previous, home, path);
        let moved = Member {
            home: recorded_crew_home(member, &self.data_root_text(), home),
            cwd: attn_protocol::SavedPath::new(rebase_crew_path(
                previous,
                home,
                member.cwd.as_unverified_str(),
            )),
            awareness_dirs: member.awareness_dirs.iter().map(rebased).collect(),
            ..member.clone()
        };
        let mut documents = vec![member_write(&moved, revision)?];
        let following = self.dispatches_following_home(previous, home).await;
        documents.extend(following.map_err(|err| {
            format!(
                "find the saved sessions that move with {}'s home: {err}",
                member.name
            )
        })?);
        Ok((moved, documents))
    }

    async fn dispatches_following_home(
        &self,
        previous: &str,
        home: &str,
    ) -> Result<Vec<Write>, HandlerError> {
        let sessions = self.store.home_sessions_in_directory(previous).await?;
        if sessions.is_empty() {
            return Ok(Vec::new());
        }
        let dispatches = self
            .documents
            .collection(garden::NAMESPACE, COLLECTION_DISPATCHES)
            .await;
        let dispatches = match dispatches {
            Err(DocError::Undeclared { .. }) => return Ok(Vec::new()),
            dispatches => dispatches?,
        };
        let mut writes = Vec::new();
        for session in sessions {
            let Some(document) = self
                .documents
                .get(&dispatches, session.as_str().trim())
                .await?
            else {
                continue;
            };
            let execution = Execution::decode(document.body.as_bytes())?;
            let cwd = attn_protocol::SavedPath::new(rebase_crew_path(
                previous,
                home,
                execution.cwd.as_unverified_str(),
            ));
            if cwd == execution.cwd {
                continue;
            }
            writes.push(Write {
                namespace: garden::NAMESPACE.into(),
                collection: COLLECTION_DISPATCHES.into(),
                id: document.id,
                change: Change::Put(Execution { cwd, ..execution }.encode()?),
                expected: Some(document.rev),
            });
        }
        Ok(writes)
    }

    /// Renames the home after its member before a session starts in it. What fails leaves it where it is.
    pub(super) async fn move_home_to_its_name(&self, member: Member) -> Member {
        if member.in_data_dir() || crew_home_named_for(&member.home, &member.name) {
            return member;
        }
        let stays = |member: &Member, err: &HandlerError| {
            self.logf(&format!(
                "crew: {}'s home stays at {} for this session: {err}",
                member.name, member.home
            ));
        };
        let current = match self.crew_member(&member.id).await {
            Ok(current) => current,
            Err(err) => {
                stays(&member, &err);
                return member;
            }
        };
        let parent = filepath::dir(&current.home);
        let moved = self.relocate_crew_home(&current, &parent, &current.name, None);
        match moved.await {
            Ok(moved) => moved.member,
            Err(err) => {
                stays(&current, &err);
                current
            }
        }
    }

    async fn announce_crew_home_move(&self, member: &Member, previous: &str, home: &str) {
        self.announce_committed().await;
        self.logf(&format!(
            "crew: moved {}'s home from {previous} to {home}",
            member.id
        ));
    }

    pub(super) async fn crew_move_home(
        self: &Arc<Self>,
        asker: &CrewAsker,
        named: &str,
    ) -> Result<CrewMoveHomeResult, HandlerError> {
        let asked = self.crew_asked_member(asker, named).await?;
        let _starting = self.crew.starts.lock().await;
        let member = self.crew_member(&asked.id).await?;
        let previous_home = member.home_dir(&self.data_root_text());
        let parent = self.notebook_crew_homes(&member.profile_id).await?;
        let (root, home) = (parent.clone(), previous_home.clone());
        if files::outside(move |fs| same_dir_or_within(fs, &root, &home)).await? {
            return Err(format!(
                "{}'s home is already in its profile's Notebook, at {previous_home}",
                member.name
            )
            .into());
        }
        let moved = self
            .relocate_crew_home(&member, &parent, &member.name, None)
            .await?;
        Ok(CrewMoveHomeResult {
            member: self.crew_member_wire(&moved.member, moved.revision).await,
            previous_home,
        })
    }

    /// How many members of the profile, besides its Chief, would leave files behind if it were deleted.
    pub async fn crew_members_with_homes(&self, profile: &str) -> Result<i64, StoreError> {
        let mut members = match self.read_crew_members().await {
            Ok(roster) => roster.members,
            Err(err) if attnd_base::crew::members::undeclared(&err) => return Ok(0),
            Err(err) => return Err(StoreError::new(err.to_string())),
        };
        members.retain(|member| member.profile_id == profile && !member.retired && !member.chief);
        let data_root = self.data_root_text();
        let homes = move |fs: &Fs| {
            let homes = members.iter().map(|member| member.home_dir(&data_root));
            homes.filter(|home| fs.metadata(home).is_ok()).count()
        };
        Ok(files::outside(move |fs| homes(fs)).await as i64)
    }

    /// Gives the profile the Notebook folder that was picked while its Chief was set up, and moves the Chief's home into it.
    /// The caller holds the lock of the starts.
    pub(super) async fn place_chief_notebook(
        self: &Arc<Self>,
        member: Member,
        revision: i64,
        root: &str,
    ) -> Result<(Member, i64), HandlerError> {
        let key = &NOTEBOOK_ROOT.key;
        if !member.chief {
            let refusal = format!(
                "only the Chief's setup picks a Notebook folder; set this profile's folder with {{attn settings set {key} <folder>}}"
            );
            return Err(RefusedError::new(REFUSAL_WRONG_STATE, refusal).into());
        }
        if !member.agent.is_empty() {
            let refusal = format!(
                "{}'s Notebook folder is picked once, at setup; change the profile's folder with {{attn settings set {key} <folder>}}",
                member.name
            );
            return Err(RefusedError::new(REFUSAL_WRONG_STATE, refusal).into());
        }
        let profile = member.profile_id.clone();
        let previous = self.point_profile_notebook(&profile, root).await?;
        let moved = self.move_home_into_notebook(member, revision).await;
        let (Err(err), Some(previous)) = (&moved, previous) else {
            return moved;
        };
        let restored = self.set_profile_notebook_root(&profile, &previous).await;
        match restored {
            Ok(()) => moved,
            Err(restore) => Err(format!(
                "{err}\nput the profile's Notebook folder back to {}: {restore}",
                quote(&previous)
            )
            .into()),
        }
    }

    /// What the profile had chosen before, or None when it already has this folder.
    async fn point_profile_notebook(
        self: &Arc<Self>,
        profile: &str,
        root: &str,
    ) -> Result<Option<String>, HandlerError> {
        let current = self.notebook_root(profile).await?;
        let wanted = root.trim().to_string();
        let same = files::outside(move |fs| {
            let wanted = expand_notebook_root(&wanted)?;
            config::require_within_harness(fs, &NOTEBOOK_ROOT.key, &wanted)?;
            same_dir(fs, &current, &wanted)
        });
        if same.await? {
            return Ok(None);
        }
        let previous = self.profile_notebook_root(profile).await;
        self.set_profile_notebook_root(profile, root).await?;
        Ok(Some(previous))
    }

    async fn set_profile_notebook_root(
        self: &Arc<Self>,
        profile: &str,
        root: &str,
    ) -> Result<(), HandlerError> {
        let asked = SetSettingMessage {
            key: NOTEBOOK_ROOT.key.to_string(),
            value: root.into(),
            profile_id: Some(ProfileRef::new(profile)),
            ..SetSettingMessage::new()
        };
        self.set_setting(self.life.ctx(), asked).await?;
        Ok(())
    }

    async fn move_home_into_notebook(
        self: &Arc<Self>,
        member: Member,
        revision: i64,
    ) -> Result<(Member, i64), HandlerError> {
        let parent = self.notebook_crew_homes(&member.profile_id).await?;
        let (root, home) = (parent.clone(), member.home_dir(&self.data_root_text()));
        if files::outside(move |fs| same_dir_or_within(fs, &root, &home)).await? {
            return Ok((member, revision));
        }
        let moved = self
            .relocate_crew_home(&member, &parent, &member.name, None)
            .await?;
        Ok((moved.member, moved.revision))
    }
}
