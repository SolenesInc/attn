use std::fmt;
use std::sync::Arc;

use attn_foundation::crashpoint;
use attn_harness::chatlog::{
    Batch, CouldNot, GoBack, Head, Input, InputChange, InputState, Next, Ready, TaskStep,
    is_storage_failure, starts_over, stays,
};
use attn_harness::{Error, cause};
use attn_rt::{CancelCtx, pausepoint};

use super::Chat;
use super::checkout::Moved;
use crate::points;

/// Why a harness did not cut a session or put turns back into it, which is as it was.
#[derive(Debug)]
pub(crate) struct Uncut(pub Error);

impl fmt::Display for Uncut {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(to)
    }
}

impl std::error::Error for Uncut {}

/// Why the files did not go back. They are as they were, or the reason names the ones that are not.
#[derive(Debug)]
struct FilesStay(Error);

impl fmt::Display for FilesStay {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(to)
    }
}

impl std::error::Error for FilesStay {}

/// What a step of a go-back brings about.
enum Reached {
    Noted(InputChange),
    Ready,
}

impl Chat {
    /// Takes the chat to another place when an input waits for that, and says whether one did. The chat has no
    /// agent, and the caller has the state. What cannot be done gives the input's words back to the person.
    pub(super) async fn go_back(self: &Arc<Self>, ctx: &CancelCtx) -> Result<bool, Error> {
        let mut ran = false;
        loop {
            let head = self.log.head().await?;
            if head.harness != *self.h.id() {
                return Ok(ran);
            }
            if !head.undoes.is_empty() {
                self.outlast(ctx, &head).await?;
                self.run_go_back(&head.undoes).await?;
                ran = true;
                continue;
            }
            let Some(input) = self.log.going_back().await? else {
                return Ok(ran);
            };
            self.outlast(ctx, &head).await?;
            self.run_go_back(&input.id).await?;
            ran = true;
            if self.log.head().await?.undoes.is_empty() {
                return Ok(true);
            }
        }
    }

    async fn run_go_back(self: &Arc<Self>, input: &str) -> Result<(), Error> {
        let life = self.host().life().ctx();
        let gone = life.wait(self.log.go_back(input, self.clone())).await?;
        let Err(err) = gone else {
            self.return_words().await;
            return Ok(());
        };
        if is_storage_failure(&err) {
            return Err(err);
        }
        self.logf(&format!("go back: {err}"));
        self.return_words().await;
        Ok(())
    }

    /// Takes the next step of the input's go-back, or of what returns after one that failed.
    pub(super) async fn step_back(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        id: &str,
        step: TaskStep,
    ) -> Result<(), Error> {
        let head = self.log.head().await?;
        let known = self.log.inputs_with_prefix(id).await?.into_iter();
        let mut known = known.filter(|input| input.id == id);
        let Some(input) = known.next() else {
            return Ok(());
        };
        let asked = input.go_back.clone().unwrap_or_default();
        if head.undoes == id || asked.failed.is_some() {
            return self.come_back(ctx, &head, &input, &asked, step).await;
        }
        if input.state != InputState::STORED || input.go_back.is_none() {
            return Ok(());
        }
        let after = Next::GoOn(step.from.offset + 1);
        let failed = match self.go_on_to_place(ctx, &input, &asked, step.again).await {
            Ok(Reached::Noted(change)) => {
                step.commit(noted(change), after).await?;
                return Ok(());
            }
            Ok(Reached::Ready) => match step.turn(id, self.h.id()).await {
                Ok(_) => {
                    pausepoint::at(points::CHAT_WENT_BACK).await;
                    crashpoint::at(points::CHAT_WENT_BACK).await;
                    self.remove_journal(&head.journal.host).await;
                    return Ok(());
                }
                Err(err) => err,
            },
            Err(err) => err,
        };
        if ctx.err().is_some() || is_storage_failure(&failed) {
            return Err(failed);
        }
        let files_stay = cause::<FilesStay>(&*failed).is_some();
        let failed = CouldNot {
            is_uncut: files_stay || cause::<Uncut>(&*failed).is_some(),
            files_stay,
            why: failed.to_string(),
        };
        let id = id.into();
        step.commit(noted(InputChange::CouldNot { id, failed }), after)
            .await?;
        Ok(())
    }

    /// Gets the harness's sessions and the files ready for the place, one after the other.
    async fn go_on_to_place(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        input: &Input,
        asked: &GoBack,
        again: bool,
    ) -> Result<Reached, Error> {
        if asked.ready.is_some() {
            pausepoint::at(points::CHAT_GOING_BACK).await;
            crashpoint::at(points::CHAT_GOING_BACK).await;
            return Ok(Reached::Ready);
        }
        let way = self.log.way(asked.to).await?;
        let id = input.id.clone();
        if !asked.begun {
            let kept = match &way.keeps {
                Some(session) => self.mapper().keep(ctx, session).await?,
                None => None,
            };
            return Ok(Reached::Noted(InputChange::Keep { id, kept }));
        }
        self.keep_files_of_place(ctx).await;
        let moved = self.move_files(ctx, input, asked).await;
        let Moved { files, told } = moved.map_err(FilesStay)?;
        crashpoint::at(points::CHAT_FILES_WENT_BACK).await;
        let restores = way.restores.as_ref().filter(|_| !asked.restored);
        let open = match (restores, &way.cuts) {
            (Some(copy), cuts) => {
                let restored = self.mapper().restore(ctx, copy.clone(), again).await;
                let restored = restored.map_err(Uncut)?;
                if cuts.is_some() {
                    let kept = self.mapper().keep(ctx, &restored.session).await?;
                    return Ok(Reached::Noted(InputChange::KeepRestored { id, kept }));
                }
                Some(restored)
            }
            (None, Some(cut)) => {
                let mut mapper = self.mapper();
                Some(mapper.cut(ctx, &cut.session, &cut.at, again).await?)
            }
            (None, None) => None,
        };
        let ready = Ready {
            open,
            files,
            told_files: told,
        };
        Ok(Reached::Noted(InputChange::Ready { id, ready }))
    }

    /// Returns the sessions and the files to where the log has the chat, and then the words to the person. After a go-back
    /// that was given up they have the words already.
    async fn come_back(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        head: &Head,
        input: &Input,
        asked: &GoBack,
        step: TaskStep,
    ) -> Result<(), Error> {
        let way = self.log.way(asked.to).await?;
        let kept = asked.kept.clone().filter(|kept| !kept.at.is_empty());
        let is_uncut = asked.failed.as_ref().is_some_and(|failed| failed.is_uncut);
        let may_be_restored = kept.is_some() && !asked.restored && !is_uncut;
        if let Some(copy) = way.restores.filter(|_| may_be_restored) {
            let restored = self.mapper().restore(ctx, copy, true).await?;
            let kept = self.mapper().keep(ctx, &restored.session).await?;
            let id = input.id.clone();
            let change = noted(InputChange::KeepRestored { id, kept });
            let after = Next::GoOn(step.from.offset + 1);
            step.commit(change, after).await?;
            return Ok(());
        }
        let lost = match (kept, &way.cuts) {
            _ if !asked.begun => None,
            (Some(kept), _) => {
                let session = kept.session.clone();
                let restored = self.mapper().restore(ctx, kept, true).await;
                restored.err().map(|err| (session, err.to_string()))
            }
            (None, Some(cut)) if asked.kept.is_none() && !is_uncut => {
                let name = &self.h.def().harness.display_name;
                let why = format!("{name} may have dropped turns of the last one.");
                Some((cut.session.clone(), why))
            }
            _ => None,
        };
        let files_moved = asked.files && !asked.failed.as_ref().is_some_and(|it| it.files_stay);
        let unreturned = match files_moved {
            true => self.return_files(ctx, input).await.err(),
            false => None,
        };
        if ctx.err().is_some() {
            return Err("the daemon stops".into());
        }
        crashpoint::at(points::CHAT_COMING_BACK).await;
        let is_given_up = head.undoes == input.id;
        let mut why = asked.failed.clone().unwrap_or_default().why;
        if let Some(err) = &unreturned {
            why = format!("{why}; {err}");
        }
        let mut batch = match is_given_up {
            true => Batch {
                undone: true,
                ..Batch::default()
            },
            false => stays(input, &why, self.now()),
        };
        let told = lost.as_ref().map(|(_, why)| why.clone());
        let told = told.or_else(|| unreturned.filter(|_| is_given_up));
        if let Some((session, _)) = lost {
            batch.lost_session = session;
        }
        if let Some(told) = told {
            let said = starts_over(&input.id, &told, self.now());
            batch.entries.push(said);
        }
        let after = match is_given_up {
            true => Next::Done,
            false => Next::Failed(why),
        };
        step.commit(batch, after).await?;
        self.forget_allowed(std::slice::from_ref(&input.id));
        Ok(())
    }
}

fn noted(change: InputChange) -> Batch {
    Batch {
        inputs: vec![change],
        ..Batch::default()
    }
}
