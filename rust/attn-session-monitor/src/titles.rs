use std::fmt;
use std::sync::Arc;

use attn_harness::Error;
use attn_protocol::{ProfileID, Session};
use attn_rt::{files, golang};
use attn_transcript::transcript::{ConversationSlice, SliceOptions, extract_conversation_slice};
use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::registry::{Locked, Monitor};

const SESSION_TITLE_BRIEF_CHAR_CAP: usize = 1500;

#[derive(Debug)]
pub enum TitleError {
    /// No runner takes title jobs, which nothing logs.
    NoRunner,
    Failed(Error),
}

impl fmt::Display for TitleError {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TitleError::NoRunner => to.write_str("no runner takes title jobs"),
            TitleError::Failed(err) => err.fmt(to),
        }
    }
}

impl std::error::Error for TitleError {}

impl Monitor {
    pub async fn title_from_transcript(self: &Arc<Self>, transcript_path: &str) {
        if !self.lock().wants_title() {
            return;
        }
        let path = self.transcript_path_for(transcript_path).await;
        if path.trim().is_empty() {
            return;
        }
        let options = SliceOptions {
            max_rescoping_turns: 2,
            max_agent_turns: 1,
            turn_char_cap: SESSION_TITLE_BRIEF_CHAR_CAP,
            summary_char_cap: 2000,
        };
        let slice = files::outside(move |fs| extract_conversation_slice(fs, &path, options));
        let Ok(slice) = slice.await else {
            return;
        };
        if !slice.is_empty() && !slice.brief.is_empty() {
            self.enqueue_title(&slice.render(), "transcript").await;
        }
    }

    pub async fn title_from_prompt(self: &Arc<Self>, prompt: &str, user_conversation: bool) {
        let prompt = prompt.trim();
        {
            let locked = self.lock();
            if prompt.is_empty()
                || !locked.wants_title()
                || !user_conversation && locked.title_initial_prompt != Some(fingerprint(prompt))
            {
                return;
            }
        }
        let slice = ConversationSlice {
            brief: prompt.chars().take(SESSION_TITLE_BRIEF_CHAR_CAP).collect(),
            human_count: 1,
            ..ConversationSlice::default()
        };
        self.enqueue_title(&slice.render(), "prompt").await;
    }

    pub fn remember_initial_prompt(self: &Arc<Self>, prompt: &str) {
        let prompt = prompt.trim();
        let mut locked = self.lock();
        locked.title_initial_prompt = (!prompt.is_empty()).then(|| fingerprint(prompt));
        locked.owed_initial_prompt = match locked.evidence.initial_prompt_owed {
            true => prompt.into(),
            false => String::new(),
        };
    }

    pub fn owed_initial_prompt(self: &Arc<Self>) -> String {
        self.lock().owed_initial_prompt.clone()
    }

    pub fn forget_initial_prompt(self: &Arc<Self>) {
        let mut locked = self.lock();
        locked.title_initial_prompt = None;
        locked.owed_initial_prompt.clear();
    }

    async fn enqueue_title(self: &Arc<Self>, conversation: &str, source: &str) {
        let (fingerprint, label) = {
            let mut locked = self.lock();
            if locked.title_attempted {
                return;
            }
            locked.title_attempted = true;
            (locked.title_initial_prompt.take(), locked.label.clone())
        };
        let host = &self.registry.host;
        let Err(err) = host.enqueue_title(self, conversation, source).await else {
            return;
        };
        if let TitleError::Failed(err) = &err {
            self.log(format!("session title {label}: enqueue: {err}"));
        }
        let mut locked = self.lock();
        locked.title_attempted = false;
        locked.title_initial_prompt = locked.title_initial_prompt.or(fingerprint);
    }

    /// The session to name, and whether it still wants a title.
    pub fn title_target(self: &Arc<Self>) -> (Session, bool) {
        let locked = self.lock();
        let session = Session {
            id: locked.session.clone(),
            agent: locked.agent.clone(),
            directory: locked.directory.clone(),
            profile_id: ProfileID::new(&locked.profile),
            ..Session::default()
        };
        let wanted = !locked.stopped && locked.policy.titles_allowed && locked.policy.headless;
        (session, wanted)
    }

    pub fn title_key(self: &Arc<Self>) -> String {
        #[derive(Serialize)]
        #[serde(rename_all = "PascalCase")]
        struct Named<'a> {
            terminal: &'a str,
            conversation: &'a str,
        }
        let locked = self.lock();
        let key = golang::json(&Named {
            terminal: locked.watch.terminal_id.as_str(),
            conversation: &locked.conversation,
        });
        key.unwrap_or_default()
    }
}

impl Locked<'_> {
    fn wants_title(&self) -> bool {
        self.policy.titles_allowed && self.policy.headless && !self.title_attempted
    }
}

fn fingerprint(prompt: &str) -> [u8; 32] {
    Sha256::digest(prompt).into()
}
