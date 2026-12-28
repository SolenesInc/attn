//! The user's comments on the files that a phone shows.

use std::sync::Arc;

use attn_documents::livedoc::{AuthorKind, Thread};
use attn_links::homegateway::*;
use attn_rt::golang::filepath;

use crate::prelude::*;
use attnd_base::desktops_files::file_copies::LinkedFile;
use attnd_base::documents::file_comments::{CommentReceiver, FileComment};
use attnd_base::phones::home_gateway_commands::{file_comment_unread, file_comments_unread};
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;

/// A file that the user can comment on, and who gets the comment or why nobody does.
pub struct Commentable {
    file: LinkedFile,
    receiver: Result<CommentReceiver, String>,
}

pub fn register(f: &mut Features) {
    f.gateway(
        "file_comment",
        file_comment_unread,
        |d, conn, asked: HomeGatewayFileCommentCommand| async move {
            let life = d.life.clone();
            life.go("homeGatewayFileComment", async move {
                let request_id = asked.request_id.clone();
                let commented = d.phone_comments(&conn.phone.profile_id, asked).await;
                let result = match commented {
                    Ok(result) => result,
                    Err(err) => HomeGatewayFileCommentResult {
                        error: Some(err),
                        ..HomeGatewayFileCommentResult::new()
                    },
                };
                let _ = conn
                    .send(&HomeGatewayFileCommentResult {
                        request_id,
                        ..result
                    })
                    .await;
            });
            Ok(())
        },
    );
    f.gateway(
        "file_comments",
        file_comments_unread,
        |d, conn, asked: HomeGatewayFileComments| async move {
            let life = d.life.clone();
            life.go("homeGatewayFileComments", async move {
                let request_id = asked.request_id.clone();
                let read = d.phone_reads_comments(&conn.phone.profile_id, asked).await;
                let result = match read {
                    Ok(result) => result,
                    Err(err) => HomeGatewayFileCommentsResult {
                        error: Some(err),
                        ..HomeGatewayFileCommentsResult::new()
                    },
                };
                let _ = conn
                    .send(&HomeGatewayFileCommentsResult {
                        request_id,
                        ..result
                    })
                    .await;
            });
            Ok(())
        },
    );
}

fn thread_for_phone(thread: Thread) -> HomeGatewayFileCommentThread {
    let messages = thread.messages.into_iter();
    HomeGatewayFileCommentThread {
        id: thread.id,
        quote: thread.quote,
        is_passage_gone: thread.orphan,
        is_resolved: thread.resolved,
        messages: messages
            .map(|message| HomeGatewayFileCommentMessage {
                id: message.id,
                is_user: message.author.kind == AuthorKind::User,
                by: message.author.name,
                text: message.text,
                at: message.created_at.at().into(),
            })
            .collect(),
    }
}

fn session_alone(session: &str) -> HomeGatewayFileShownBy {
    HomeGatewayFileShownBy {
        session_id: Some(session.to_owned()),
        ..HomeGatewayFileShownBy::default()
    }
}

#[methods]
impl Daemon {
    async fn commentable(
        self: &Arc<Self>,
        profile: &str,
        shown_by: &HomeGatewayFileShownBy,
        target: &str,
    ) -> Result<Commentable, String> {
        if let Some(session) = &shown_by.session_id
            && *shown_by == session_alone(session)
        {
            return Ok(Commentable {
                file: self.session_file(profile, session, target).await?,
                receiver: Ok(self.session_comment_receiver(session).await),
            });
        }
        let only_a_note = HomeGatewayFileShownBy {
            notebook: Some(String::new()),
            ..HomeGatewayFileShownBy::default()
        };
        if *shown_by != only_a_note {
            let takes = "this home takes comments on the notes of the Notebook and the files of a session only";
            return Err(takes.to_owned());
        }
        let address = self.notebook_link(profile, "", target).await;
        let note = address.map_err(|err| err.to_string())?.notebook_file;
        let note = note.ok_or("the Notebook holds no such note")?;
        let root = self.notebook_root(profile).await?;
        Ok(Commentable {
            file: LinkedFile {
                host: String::new(),
                path: filepath::join(&[&root, &note.path]),
            },
            receiver: self.note_comment_receiver(profile).await,
        })
    }

    async fn phone_comments(
        self: &Arc<Self>,
        profile: &str,
        asked: HomeGatewayFileCommentCommand,
    ) -> Result<HomeGatewayFileCommentResult, String> {
        let on = self.commentable(profile, &asked.shown_by, &asked.target);
        let Commentable { file, receiver } = on.await?;
        let comment = FileComment {
            id: asked.id,
            text: asked.text,
            passage: asked.passage.unwrap_or_default(),
            is_passage_unique: asked.is_passage_unique.unwrap_or_default(),
        };
        let commented = self.comment_on_file(profile, &file, receiver?, comment);
        let commented = commented.await?;
        Ok(HomeGatewayFileCommentResult {
            sent_to: commented.sent_to,
            is_on_passage: commented.is_on_passage,
            is_on_file: commented.is_on_file,
            ..HomeGatewayFileCommentResult::new()
        })
    }

    async fn phone_reads_comments(
        self: &Arc<Self>,
        profile: &str,
        asked: HomeGatewayFileComments,
    ) -> Result<HomeGatewayFileCommentsResult, String> {
        let on = self.commentable(profile, &asked.shown_by, &asked.target);
        let Commentable { file, receiver } = on.await?;
        let threads = self.file_comment_threads(profile, &file).await?;
        let (goes_to, no_receiver) = match receiver {
            Ok(receiver) => (
                self.comment_receivers(profile, &file, &receiver).await,
                None,
            ),
            Err(why) => (Vec::new(), Some(why)),
        };
        Ok(HomeGatewayFileCommentsResult {
            threads: threads.into_iter().map(thread_for_phone).collect(),
            goes_to,
            no_receiver,
            ..HomeGatewayFileCommentsResult::new()
        })
    }
}
