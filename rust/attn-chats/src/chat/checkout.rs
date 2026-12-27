//! The files of a chat's checkout before each of the user's messages, which going back can return.

use attn_foundation::protocol::AGENT_SHELL;
use attn_git::git::{Client, Preview, UNTRACKED_LIMITS};
use attn_harness::Error;
use attn_harness::chatlog::{CannotGoBack, GoBack, Input, MovedFiles};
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

fn told(changed: &[BString], went_back: bool) -> String {
    if changed.is_empty() {
        return String::new();
    }
    let names = changed.iter().take(NAMED_FILES);
    let mut names: Vec<String> = names.map(|path| path.escape_bytes().to_string()).collect();
    if changed.len() > NAMED_FILES {
        names.push(format!("and {} more", changed.len() - NAMED_FILES));
    }
    let how = match went_back {
        true => {
            "The files went back too: these changed after that message and are now as they were before it"
        }
        false => "The files did not go back: these changed after that message and stay changed",
    };
    format!(
        "The user went back to an earlier message in this chat. {how}: {}",
        names.join(", ")
    )
}

impl Chat {
    fn refs(&self) -> String {
        format!("refs/attn/chats/{}/", self.id)
    }

    fn before(&self, input: &str) -> String {
        named(&(self.refs() + "before/"), input)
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
        let input = self.log.point_input(point).await?;
        let root = self.checkout(ctx).await?;
        self.require_alone(ctx, &root).await?;
        let kept = self.kept(ctx, &root, &self.before(&input)).await?;
        Ok(Client
            .preview_restore(ctx, &root, &kept, UNTRACKED_LIMITS)
            .await?)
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
        let to = match asked.swap {
            true => self
                .log
                .moved_files(asked.to)
                .await?
                .map(|files| files.aside),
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
                told: told(&stay.restored.changed, false),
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
        Ok(Moved {
            files: Some(MovedFiles {
                aside,
                changed: restored.changed.len() as i64,
            }),
            told: match asked.swap {
                true => String::new(),
                false => told(&restored.changed, true),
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
