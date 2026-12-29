use std::sync::Arc;

use attn_foundation::setting::{CHAT_EXECUTABLE, CHAT_IDLE_COMPACTION};
use attn_harness::chatlog::{Batch, Conflict, Desired, Head};
use attn_harness::harness::Refused;
use attn_harness::{Error, cause};
use sha2::{Digest, Sha256};

use super::{Chat, Harness, Pumping, Reach, Tools};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Convergence {
    #[default]
    Converged,
    Converging,
    InjectPrompt,
    RestartWhenIdle,
}

/// What of the chat's choices its agent does not run with yet.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Drift {
    pub model: bool,
    pub effort: bool,
    pub instructions: bool,
    pub tools: bool,
}

impl Drift {
    pub fn any(&self) -> bool {
        *self != Drift::default()
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ReconcilePlan {
    pub action: Convergence,
    pub instructions: String,
    pub instructions_version: i64,
}

impl From<Convergence> for ReconcilePlan {
    fn from(action: Convergence) -> ReconcilePlan {
        ReconcilePlan {
            action,
            ..ReconcilePlan::default()
        }
    }
}

pub(super) async fn reconcile(
    of: &mut impl Pumping,
    has_input: bool,
    is_command: bool,
) -> Result<ReconcilePlan, Error> {
    let st = of.turn().1;
    if st.ending() {
        return Ok(Convergence::RestartWhenIdle.into());
    }
    if st.switching() {
        st.stop();
        return Ok(Convergence::RestartWhenIdle.into());
    }
    let (desired, applied) = (&st.desired, &st.applied);
    let drift = Drift {
        model: !desired.model.is_unknown() && desired.model.id() != applied.model,
        effort: !desired.effort.is_empty() && desired.effort != applied.effort,
        instructions: !applied.instructed
            || desired.instructions_version != applied.instructions_version,
        tools: desired.tools_hash != applied.tools_hash,
    };
    let plan = of.reconcile(drift, has_input, is_command).await?;
    let st = of.turn().1;
    match plan.action {
        Convergence::RestartWhenIdle => st.restart(has_input),
        Convergence::Converged => {
            let generation = st.head.desired_gen;
            if st.applied.agent == st.agent.id
                && st.applied.harness == st.desired.harness
                && !drift.any()
                && st.applied.desired_gen != generation
            {
                let mut applied = st.applied.clone();
                applied.desired_gen = generation;
                st.set_applied(applied);
            }
        }
        _ => {}
    }
    Ok(plan)
}

/// What an agent's start depends on, one field after the other.
#[derive(Default)]
struct Fields(Sha256);

impl Fields {
    fn add(&mut self, name: &str, value: &str) {
        self.0.update(format!("{name}={}:{value}\n", value.len()));
    }

    fn add_all<'a>(
        &mut self,
        prefix: &str,
        values: impl IntoIterator<Item = (&'a String, &'a String)>,
    ) {
        for (name, value) in values {
            self.add(&format!("{prefix}.{name}"), value);
        }
    }

    fn add_list(&mut self, prefix: &str, values: &[String]) {
        for (i, value) in values.iter().enumerate() {
            self.add(&format!("{prefix}.{i}"), value);
        }
    }

    fn add_tools(&mut self, tools: &Tools) {
        if let Some(attn) = &tools.attn {
            self.add("attn.name", &attn.name);
            self.add("attn.url", &attn.url);
            self.add("attn.cred", &attn.credential);
            self.add("attn.map", &attn.instructions);
            self.add("attn.launch_map", &tools.launch_map);
        }
        for server in &tools.plugins {
            self.add("plugin.name", &server.name);
            match &server.reach {
                Reach::Url {
                    url,
                    headers,
                    expanded_headers,
                } => {
                    self.add("plugin.url", url);
                    self.add_all("plugin.header", headers);
                    self.add_all("plugin.header.expanded", expanded_headers);
                }
                Reach::Command {
                    command,
                    args,
                    env,
                    expanded_env,
                } => {
                    self.add("plugin.cmd", command);
                    self.add_list("plugin.arg", args);
                    self.add_all("plugin.env", env);
                    self.add_all("plugin.env.expanded", expanded_env);
                }
            }
        }
    }

    fn hash(self) -> String {
        let sum = self.0.finalize();
        sum[..16].iter().map(|b| format!("{b:02x}")).collect()
    }
}

impl Chat {
    pub(super) async fn tools_hash(&self) -> String {
        let named = CHAT_EXECUTABLE.named(self.h.id());
        let executable = self.host().setting(&named).await;
        let executable = executable.trim();
        let tools = self.tools().await;
        let extra_env = self.h.extra_env(tools.attn.as_ref());
        if executable.is_empty()
            && extra_env.is_empty()
            && tools.attn.is_none()
            && tools.plugins.is_empty()
        {
            return String::new();
        }
        let mut fields = Fields::default();
        fields.add("exe", executable);
        fields.add_list("env", &extra_env);
        fields.add_tools(&tools);
        fields.hash()
    }

    pub(super) async fn desired_from(&self, head: &Head) -> Desired {
        let mut desired = head.desired.clone();
        desired.bot = self.is_bots_own().await;
        if self.leaves_for(head).is_some() {
            return desired;
        }
        let id = self.h.id();
        if desired.harness.is_empty() {
            desired.harness = id.clone();
        }
        if desired.harness == *id {
            desired.instructions_version = self.instructions_version().await;
            desired.tools_hash = self.tools_hash().await;
        }
        desired
    }

    /// Marks a bot's own chat in its log, which an attn from before the mark wrote without it.
    pub(super) async fn mark_bots_own(&self) -> Result<(), Error> {
        let head = self.log.head().await?;
        if head.desired.bot || !self.is_bots_own().await {
            return Ok(());
        }
        let desired = Desired {
            bot: true,
            ..head.desired
        };
        let batch = Batch {
            desired: Some(desired),
            desired_expected_gen: Some(head.desired_gen),
            ..Batch::default()
        };
        self.log.commit(batch).await?;
        Ok(())
    }

    pub(super) async fn sync_desired(&self) -> Result<Head, Error> {
        let _syncing = self.syncing.lock().await;
        loop {
            let head = self.log.head().await?;
            let desired = self.desired_from(&head).await;
            if desired == head.desired {
                return Ok(head);
            }
            let batch = Batch {
                desired: Some(desired),
                desired_expected_gen: Some(head.desired_gen),
                ..Batch::default()
            };
            match self.log.commit(batch).await {
                Err(err) if cause::<Conflict>(&*err).is_some() => {}
                updated => return updated,
            }
        }
    }

    /// A chat that no launch reached keeps its harness open, so that its launch records the model too.
    /// Answers whether what the chat is to run with changed.
    async fn sync_launched(&self) -> Result<bool, Error> {
        let before = self.log.head().await?;
        if before.desired.harness.is_empty() {
            return Ok(false);
        }
        Ok(self.sync_desired().await?.desired_gen != before.desired_gen)
    }
}

impl Harness {
    pub async fn sync(&self, session: &str, refused: Refused) -> Result<(), Error> {
        let chat = self.held_chat(session).await?;
        let changed = chat.sync_launched().await?;
        if changed || refused == Refused::StartsAgain {
            chat.clear_start_refusal();
        }
        Ok(())
    }

    pub async fn setting_changed(&self, key: &str) {
        let compact_changed = key == CHAT_IDLE_COMPACTION.key;
        let executable = CHAT_EXECUTABLE.named(self.id());
        let desired_changed = key == executable.key;
        if !compact_changed && !desired_changed {
            return;
        }
        let chats: Vec<Arc<Chat>> = self.chats().lock().await.values().cloned().collect();
        let life = self.host().life();
        for chat in chats {
            if compact_changed {
                chat.sync_compact_timer(life.ctx()).await;
            }
            if desired_changed {
                chat.clear_start_refusal();
                life.go("chatSync", async move {
                    let _ = chat.sync_launched().await;
                });
            }
        }
    }
}
