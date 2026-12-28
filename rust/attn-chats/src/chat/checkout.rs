//! The files of a chat's checkout before each of the user's messages, which going back can return. A chat with branches keeps
//! them once for each place, when it first goes on from there.

use attn_foundation::protocol::AGENT_SHELL;
use attn_git::git::{Client, Preview, UNTRACKED_LIMITS};
use attn_harness::Error;
use attn_harness::chatlog::{CannotGoBack, Data, GoBack, Input, MovedFiles};
use attn_harness::harness::FilesOf;
use attn_protocol::{ChatFileDiff, ChatPointFile, ChatPointFiles};
use attn_rt::golang::filepath::join;
use attn_rt::{CancelCtx, files};
use bstr::{BString, ByteSlice};
use sha2::{Digest, Sha256};

use super::Chat;

/// How many changed files an agent is told by name. Receipt (2026-12-27): of 7,619 commits that landed on attn's main in
/// 60 days, 99% changed at most 96 files.
const NAMED_FILES: usize = 100;

const NO_CHECKOUT: CannotGoBack = CannotGoBack("this chat's folder is not in a git repository");
const SHARED: CannotGoBack = CannotGoBack("another agent works in this folder");
const NO_COPY: CannotGoBack = CannotGoBack("attn kept no copy of the files at that message");

const NOT_CHANGED: CannotGoBack = CannotGoBack("that file does not change");

/// The longest change of one file that a client shows. The app's view of a file opens 10,000 lines in 0.31 s, 15,000 in 0.53 s and
/// 25,000 in 1.29 s, and most of that is their colors. 3,000 lines of 1,000 bytes open in 0.25 s (medians of 7, 2026-12-28).
const SHOWN_LINES: usize = 10_000;
const SHOWN_BYTES: usize = 3_000_000;

/// Two trees of a checkout.
struct Sides {
    root: String,
    before: String,
    after: String,
    left_out: i64,
    commits: i64,
}

const WENT_BACK: &str = "The user went back to an earlier message in this chat.";
const ON_BRANCH: &str = "The user goes on from an earlier point of this chat.";

/// What a go-back did with the files, until the chat's log holds it.
#[derive(Default)]
pub(super) struct Moved {
    pub files: Option<MovedFiles>,
    /// What the agent is told of the files that the turns which leave changed.
    pub told: String,
}

fn named(prefix: &str, input: &str) -> String {
    let sum = Sha256::digest(input);
    let id: String = sum[..16].iter().map(|byte| format!("{byte:02x}")).collect();
    [prefix, &id].concat()
}

fn told(changed: &[BString], went_back: bool, on_branch: bool) -> String {
    if changed.is_empty() {
        return String::new();
    }
    let names = changed.iter().take(NAMED_FILES);
    let mut names: Vec<String> = names.map(|path| path.escape_bytes().to_string()).collect();
    if changed.len() > NAMED_FILES {
        names.push(format!("and {} more", changed.len() - NAMED_FILES));
    }
    let (what, how) = match (on_branch, went_back) {
        (true, true) => (
            ON_BRANCH,
            "The files went back too: these changed after that point and are now as they were there",
        ),
        (true, false) => (
            ON_BRANCH,
            "The files did not go back: these are not as they were at that point",
        ),
        (false, true) => (
            WENT_BACK,
            "The files went back too: these changed after that message and are now as they were before it",
        ),
        (false, false) => (
            WENT_BACK,
            "The files did not go back: these changed after that message and stay changed",
        ),
    };
    format!("{what} {how}: {}", names.join(", "))
}

impl Chat {
    fn refs(&self) -> String {
        format!("refs/attn/chats/{}/", self.id)
    }

    fn before(&self, input: &str) -> String {
        named(&(self.refs() + "before/"), input)
    }

    fn at_place(&self, place: i64) -> String {
        format!("{}places/{place}", self.refs())
    }

    /// The tree that the files got when they went back.
    fn restored_at(&self, input: &str) -> String {
        named(&(self.refs() + "restored/"), input)
    }

    fn left_at(&self, input: &str) -> String {
        named(&(self.refs() + "left/"), input)
    }

    /// Names each repository that holds refs of the chat, one in a line.
    fn repositories(&self) -> String {
        join(&[&self.folder(), "repositories"])
    }

    async fn works_in(&self) -> String {
        let session = self.host().sessions().get(&self.id).await;
        session.map(|session| session.directory).unwrap_or_default()
    }

    async fn checkout(&self, ctx: &CancelCtx) -> Result<String, Error> {
        let folder = self.works_in().await;
        let root = Client.repo_root(ctx, &folder).await;
        root.map_err(|_| NO_CHECKOUT.into())
    }

    async fn require_alone(&self, ctx: &CancelCtx, root: &str) -> Result<(), Error> {
        let sessions = self.host().sessions();
        for other in sessions.list().await {
            if other.id == self.id || other.agent == AGENT_SHELL || sessions.remote(&other.id).await
            {
                continue;
            }
            let theirs = Client.repo_root(ctx, &other.directory).await;
            if theirs.is_ok_and(|theirs| theirs == root) {
                return Err(SHARED.into());
            }
        }
        Ok(())
    }

    /// Keeps the files as they are before the agent reads the input. Without a checkout of its own the chat keeps nothing.
    pub(super) async fn keep_files(&self, ctx: &CancelCtx, input: &Input) {
        if input.from.is_some() || !input.compact.is_empty() || !self.h.going_back_is_on().await {
            return;
        }
        let Ok(root) = self.checkout(ctx).await else {
            return;
        };
        if self.require_alone(ctx, &root).await.is_err() {
            return;
        }
        let kept: Result<(), Error> = async {
            self.name_repository(ctx, &root).await?;
            let (name, message) = (self.before(&input.id), "attn chat: before a message");
            Client
                .snapshot_to_restore(ctx, &root, &name, message, UNTRACKED_LIMITS)
                .await?;
            Ok(())
        }
        .await;
        if let Err(err) = kept {
            self.logf(&format!("keep the files of {root}: {err}"));
        }
    }

    /// Keeps the files as they are when the chat first moves on from the place that its live branch ends with.
    pub(super) async fn keep_files_of_place(&self, ctx: &CancelCtx) {
        if !self.h.going_back_is_on().await {
            return;
        }
        let Ok(root) = self.checkout(ctx).await else {
            return;
        };
        let kept: Result<(), Error> = async {
            let Some(place) = self.log.place_of_files().await? else {
                return Ok(());
            };
            let name = self.at_place(place);
            if Client.resolve_commit(ctx, &root, &name).await.is_ok()
                || self.require_alone(ctx, &root).await.is_err()
            {
                return Ok(());
            }
            self.name_repository(ctx, &root).await?;
            let message = "attn chat: after a message";
            Client
                .snapshot_to_restore(ctx, &root, &name, message, UNTRACKED_LIMITS)
                .await?;
            Ok(())
        }
        .await;
        if let Err(err) = kept {
            self.logf(&format!("keep the files of {root}: {err}"));
        }
    }

    async fn name_repository(&self, ctx: &CancelCtx, root: &str) -> Result<(), Error> {
        let repository = Client.common_dir(ctx, root).await?;
        let (folder, list) = (self.folder(), self.repositories());
        files::run(move |fs| {
            let mut named = fs.read_to_string(&list).unwrap_or_default();
            if named.lines().any(|line| line == repository) {
                return Ok(());
            }
            named.push_str(&repository);
            named.push('\n');
            fs.create_dir_all(&folder, 0o700)?;
            fs.write(&list, named, 0o600)
        })
        .await?;
        Ok(())
    }

    /// Lets git remove what it kept for the chat.
    pub(super) async fn forget_files(&self, ctx: &CancelCtx) {
        let list = self.repositories();
        let named = files::run(move |fs| fs.read_to_string(&list)).await;
        for repository in named.unwrap_or_default().lines() {
            if let Err(err) = Client.remove_refs(ctx, repository, &self.refs()).await {
                self.logf(&format!("remove its refs in {repository}: {err}"));
            }
        }
    }

    /// What returning the files to before that message would do now, or why they cannot go back.
    pub(super) async fn preview_files(
        &self,
        ctx: &CancelCtx,
        point: i64,
    ) -> Result<Preview, Error> {
        let name = match self.log.has_tree() {
            true => self.at_place(point),
            false => self.before(&self.log.point_input(point).await?),
        };
        let root = self.checkout(ctx).await?;
        self.require_alone(ctx, &root).await?;
        let kept = self.kept(ctx, &root, &name).await?;
        Ok(Client
            .preview_restore(ctx, &root, &kept, UNTRACKED_LIMITS)
            .await?)
    }

    /// The files before and after going on from that place, or before and after the message that did.
    async fn sides(&self, ctx: &CancelCtx, of: FilesOf) -> Result<Sides, Error> {
        let root = self.checkout(ctx).await?;
        let restored = match of {
            FilesOf::Message(point) | FilesOf::Place(point) => {
                let preview = self.preview_files(ctx, point).await?;
                let left_out = preview.restored.left_out.len() + preview.restored.kept.len();
                return Ok(Sides {
                    before: preview.now,
                    after: preview.restored.tree,
                    left_out: left_out as i64,
                    commits: self.commits_since(ctx, &root, point).await?,
                    root,
                });
            }
            FilesOf::Restored(entry) => entry,
        };
        let branch = self.store.branch(&self.id, restored).await?;
        let branch = branch.ok_or(NO_COPY)?;
        let message = branch.from(restored, 1).await?.entries;
        let message = message.first().map(|entry| entry.data.clone());
        let Some(Data::User(user)) = message.as_deref() else {
            return Err(NO_COPY.into());
        };
        let start = user.branch.as_ref();
        let files = start.and_then(|start| start.files.as_ref());
        Ok(Sides {
            before: files.ok_or(NO_COPY)?.aside.clone(),
            after: self.restored_at(&user.input),
            left_out: 0,
            commits: 0,
            root,
        })
    }

    /// How many commits HEAD has gained since the chat moved on from the place, 0 when it does not descend from the one then.
    async fn commits_since(&self, ctx: &CancelCtx, root: &str, place: i64) -> Result<i64, Error> {
        let then = format!("{}^", self.at_place(place));
        let Ok(then) = Client.resolve_commit(ctx, root, &then).await else {
            return Ok(0);
        };
        if !Client.is_ancestor(ctx, root, &then, "HEAD").await? {
            return Ok(0);
        }
        Ok(Client.commits_ahead(ctx, root, &then, "HEAD").await?)
    }

    pub(super) async fn moves(
        &self,
        ctx: &CancelCtx,
        of: FilesOf,
    ) -> Result<ChatPointFiles, Error> {
        let sides = self.sides(ctx, of).await?;
        let (root, before, after) = (&sides.root, &sides.before, &sides.after);
        let changes = Client.path_changes(ctx, root, before, after).await?;
        let files: Vec<_> = changes
            .into_iter()
            .map(|file| ChatPointFile {
                path: file.path.to_string(),
                added: file.added,
                removed: file.removed,
                how: match file.status {
                    b'D' => Some("goes_away".into()),
                    b'A' => Some("comes_back".into()),
                    _ => None,
                },
            })
            .collect();
        Ok(ChatPointFiles {
            changes: files.len() as i64,
            added: files.iter().map(|file| file.added).sum(),
            removed: files.iter().map(|file| file.removed).sum(),
            left_out: sides.left_out,
            commits: Some(sides.commits),
            files: Some(files),
        })
    }

    pub(super) async fn file_diff(
        &self,
        ctx: &CancelCtx,
        of: FilesOf,
        path: &str,
    ) -> Result<ChatFileDiff, Error> {
        let sides = self.sides(ctx, of).await?;
        let (root, before, after) = (&sides.root, &sides.before, &sides.after);
        let diff = Client.path_diff(ctx, root, before, after, path).await?;
        if diff.is_empty() {
            return Err(NOT_CHANGED.into());
        }
        let Some(start) = diff.find("\n@@") else {
            let binary = diff.contains_str("\nBinary files ");
            return Ok(ChatFileDiff {
                binary: binary.then_some(true),
                patch: (!binary).then(String::new),
                ..ChatFileDiff::default()
            });
        };
        let patch = diff[start + 1..].to_str_lossy();
        let lines = patch.lines().filter(|line| !line.starts_with('\\'));
        let lines: Vec<&str> = lines.take(SHOWN_LINES + 1).collect();
        let too_long = lines.len() > SHOWN_LINES || patch.len() > SHOWN_BYTES;
        Ok(ChatFileDiff {
            patch: (!too_long).then(|| lines.join("\n")),
            too_long: too_long.then_some(true),
            ..ChatFileDiff::default()
        })
    }

    /// Refuses a swap whose files cannot return now.
    pub(super) async fn require_files_return(
        &self,
        ctx: &CancelCtx,
        go_back: i64,
    ) -> Result<(), Error> {
        let Some(files) = self.log.moved_files(go_back).await? else {
            return Ok(());
        };
        let root = self.checkout(ctx).await?;
        self.require_alone(ctx, &root).await?;
        self.kept(ctx, &root, &files.aside).await.map(drop)
    }

    async fn kept(&self, ctx: &CancelCtx, root: &str, name: &str) -> Result<String, Error> {
        let kept = Client.resolve_commit(ctx, root, name).await;
        kept.map_err(|_| NO_COPY.into())
    }

    /// Moves the files to the side of the chat that is live next, when the input asks for that or they moved with the
    /// turns that return.
    pub(super) async fn move_files(
        &self,
        ctx: &CancelCtx,
        input: &Input,
        asked: &GoBack,
    ) -> Result<Moved, Error> {
        let on_branch = self.log.has_tree();
        let to = match asked.swap {
            true => self
                .log
                .moved_files(asked.to)
                .await?
                .map(|files| files.aside),
            false if asked.files && on_branch => Some(self.at_place(asked.to)),
            false if asked.files => Some(self.before(&self.log.point_input(asked.to).await?)),
            false => None,
        };
        let Some(to) = to else {
            let stay = match asked.swap {
                true => Preview::default(),
                false => self.preview_files(ctx, asked.to).await.unwrap_or_default(),
            };
            return Ok(Moved {
                files: None,
                told: told(&stay.restored.changed, false, on_branch),
            });
        };
        let root = self.checkout(ctx).await?;
        let aside = self.left_at(&input.id);
        let was_cut_off = Client.resolve_commit(ctx, &root, &aside).await.is_ok();
        if !was_cut_off {
            self.require_alone(ctx, &root).await?;
        }
        let kept = self.kept(ctx, &root, &to).await?;
        let message = "attn chat: before the files went back";
        let restored = Client
            .restore_worktree(
                ctx,
                &self.works_in().await,
                &kept,
                &aside,
                message,
                UNTRACKED_LIMITS,
            )
            .await?;
        if on_branch {
            let name = self.restored_at(&input.id);
            Client.update_ref(ctx, &root, &name, &restored.tree).await?;
        }
        Ok(Moved {
            files: Some(MovedFiles {
                aside,
                changed: restored.changed.len() as i64,
            }),
            told: match asked.swap {
                true => String::new(),
                false => told(&restored.changed, true, on_branch),
            },
        })
    }

    /// Returns the files of a go-back that failed after they had moved.
    pub(super) async fn return_files(
        &self,
        ctx: &CancelCtx,
        input: &Input,
        files: &MovedFiles,
        why: Error,
    ) -> Error {
        let returned: Result<(), Error> = async {
            let folder = self.works_in().await;
            let again = named(&(self.refs() + "undone/"), &input.id);
            let message = "attn chat: before the files returned";
            Client
                .restore_worktree(
                    ctx,
                    &folder,
                    &files.aside,
                    &again,
                    message,
                    UNTRACKED_LIMITS,
                )
                .await?;
            Ok(())
        }
        .await;
        match returned {
            Ok(()) => why,
            Err(err) => {
                let aside = &files.aside;
                format!(
                    "{why}; the files went back, and git keeps them as they were at {aside}: {err}"
                )
                .into()
            }
        }
    }
}
