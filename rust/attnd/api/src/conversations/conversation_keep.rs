use attn_harness::harness::Availability;
use attn_rt::files;
use attn_store::conversation_archive::path_of;

use crate::prelude::*;
use attnd_base::conversations::conversation_keep::ConversationKey;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

#[methods]
impl Daemon {
    /// Whether a resume could pick the conversation up, from the harness's own files, which `resumable` looks at, or from
    /// attn's copy.
    pub async fn stored_conversation(
        &self,
        agent: &str,
        resumable: impl Future<Output = bool> + Send,
        resume_id: &str,
    ) -> Availability {
        if self.conversation_known(agent, resumable, resume_id).await {
            return Availability {
                resumable: true,
                ..Availability::default()
            };
        }
        Availability {
            reason: self.gone_conversation_reason(agent, resume_id).await,
            gone: !resume_id.is_empty(),
            ..Availability::default()
        }
    }

    async fn conversation_known(
        &self,
        agent: &str,
        resumable: impl Future<Output = bool> + Send,
        resume_id: &str,
    ) -> bool {
        if resume_id.is_empty() {
            return false;
        }
        if resumable.await {
            return true;
        }
        let kept = self.store.kept_conversation(agent, resume_id).await;
        if kept.is_none_or(|kept| kept.deleted_at.is_some() || kept.agent != agent) {
            return false;
        }
        let path = path_of(agent, resume_id);
        files::run(move |fs| fs.metadata(path).is_ok()).await
    }

    /// As `conversation_ready`, for a harness whose conversations are files. `resumable` looks at them after attn's copy is
    /// back.
    pub async fn conversation_ready_in(
        &self,
        agent: &str,
        resumable: impl Future<Output = bool> + Send,
        resume_id: &str,
    ) -> bool {
        if resume_id.is_empty() {
            return false;
        }
        let kept = self.store.kept_conversation(agent, resume_id).await;
        if kept.is_some_and(|kept| kept.deleted_at.is_none() && kept.agent == agent) {
            let key = ConversationKey::new(agent, resume_id);
            if let Err(err) = self.restore_conversation(&key).await {
                self.logf(&format!("conversation keep: restore {key}: {err}"));
                return false;
            }
        }
        resumable.await
    }
}
