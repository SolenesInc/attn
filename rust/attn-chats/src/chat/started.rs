//! Chats that begin in a conversation which their harness started by itself.

use attn_foundation::launchmodel::LaunchModel;
use attn_harness::Error;
use attn_harness::chatlog::{Batch, Desired, Head};
use attn_rt::CancelCtx;

use super::Harness;

/// What a chat has of its conversation before its first agent.
pub(crate) struct Seed {
    pub agent_session: String,
    pub agent_config: String,
    pub state: Vec<u8>,
    pub model: String,
    pub effort: String,
    /// The chat whose agent started it.
    pub parent: String,
}

impl Harness {
    /// What the log of the chat says now, also of a closed one. None when it has no log.
    pub(crate) async fn kept_head(&self, session: &str) -> Result<Option<Head>, Error> {
        let log = (self.deps().log)().await?;
        let head = log.chat(session).head().await?;
        Ok((head.position > 0).then_some(head))
    }

    /// Whether the chat still holds words that its agent has not taken.
    pub(crate) async fn has_words_waiting(&self, session: &str) -> Result<bool, Error> {
        let log = (self.deps().log)().await?;
        Ok(!log.chat(session).stored().await?.is_empty())
    }

    /// Has the chat go on in the conversation, unless it has begun already.
    pub(crate) async fn seed(&self, session: &str, seed: Seed) -> Result<(), Error> {
        let chat = self.chat(session).await?;
        if !chat.log().head().await?.agent_session.is_empty() {
            return Ok(());
        }
        let above = self.kept_head(&seed.parent).await?;
        let desired = Desired {
            harness: self.id().clone(),
            model: LaunchModel::recorded(&seed.model),
            effort: seed.effort,
            instructions_version: chat.instructions_version().await,
            tools_hash: chat.tools_hash().await,
            permission_mode: above
                .map_or_else(Default::default, |above| above.desired.permission_mode),
            bot: false,
        };
        let batch = Batch {
            agent_session: seed.agent_session,
            agent_config: seed.agent_config,
            state: Some(seed.state),
            desired: Some(desired),
            ..Batch::default()
        };
        chat.log().commit(batch).await?;
        Ok(())
    }

    /// Has an agent follow the chat, whose conversation goes on by itself.
    pub(crate) async fn wake(&self, ctx: &CancelCtx, session: &str) -> Result<(), Error> {
        self.chat(session).await?.start(ctx).await
    }
}
