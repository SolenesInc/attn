use std::sync::Arc;
use std::time::Duration;

use attn_harness::harness::Adapter;
use attn_harness::sessionstate::{Claim, Observation, Source};

use crate::home::Shown;
use crate::registry::{Evidence, Locked, Monitor};

const FIRST_READ: Duration = Duration::from_secs(10);
const SECOND_READ: Duration = Duration::from_secs(90);
const READ_BUDGET: Duration = Duration::from_secs(5);
pub const FOLDER_TRUST_READ_TIMER: &str = "folder-trust-read";

impl Locked<'_> {
    pub(crate) fn watch_folder_trust_question(&mut self, agent: &str) {
        let adapter = self.host().adapter(&self.session, agent);
        if adapter.folder_trust_reader().is_some() {
            self.arm_folder_trust_read(agent, FIRST_READ, Some(SECOND_READ - FIRST_READ));
        }
    }

    fn arm_folder_trust_read(&mut self, agent: &str, delay: Duration, next: Option<Duration>) {
        let (monitor, agent) = (self.monitor.clone(), agent.to_string());
        let host = self.host();
        let read =
            host.life()
                .after_func(host.clock(), FOLDER_TRUST_READ_TIMER, delay, move || {
                    Box::pin(async move { monitor.read_folder_trust_question(&agent, next).await })
                });
        self.folder_trust_read = Some(read);
    }
}

impl Monitor {
    async fn read_folder_trust_question(self: &Arc<Self>, agent: &str, next: Option<Duration>) {
        let shown: Shown = {
            let mut locked = self.lock();
            if !locked.awaiting_harness || locked.stopped {
                return;
            }
            locked.folder_trust_read = None;
            if let Some(next) = next {
                locked.arm_folder_trust_read(agent, next, None);
            }
            locked.shown_terminal()
        };
        let terminal = self.pick(shown).await;
        if self
            .screen_shows_folder_trust_question(agent, &terminal)
            .await
        {
            self.record_folder_trust_question().await;
        }
    }

    async fn screen_shows_folder_trust_question(
        self: &Arc<Self>,
        agent: &str,
        terminal: &str,
    ) -> bool {
        let host = &self.registry.host;
        let (ctx, _guard) = host.life().ctx().with_timeout(READ_BUDGET);
        let screen = match host.read_screen(&ctx, terminal).await {
            Ok(screen) => screen,
            Err(err) => {
                let session = self.session();
                self.log(format!(
                    "folder trust read failed: session={session} err={err}"
                ));
                return false;
            }
        };
        let adapter = self.adapter(agent);
        let reader = adapter.folder_trust_reader();
        reader.is_some_and(|reader| reader.shows_folder_trust_question(&screen))
    }

    pub(crate) fn adapter(self: &Arc<Self>, agent: &str) -> Arc<dyn Adapter> {
        self.registry.host.adapter(&self.session(), agent)
    }

    async fn record_folder_trust_question(self: &Arc<Self>) {
        let at = self.registry.host.clock().wall();
        self.change_evidence(
            |e, locked| !locked.awaiting_harness || shows_folder_trust(e),
            |e, _| {
                e.conversation.last_harness_event = Some(Observation {
                    source: Source::HarnessEvent,
                    claim: Claim::FolderTrust,
                    detail: String::new(),
                    observed_at: at,
                });
                e.terminal.last_movement = Some(at);
            },
        )
        .await;
    }

    pub async fn resume_at_folder_trust_question(
        self: &Arc<Self>,
        agent: &str,
        terminal: &str,
    ) -> bool {
        if !self
            .screen_shows_folder_trust_question(agent, terminal)
            .await
        {
            return false;
        }
        self.harness_starting(agent).await;
        self.record_folder_trust_question().await;
        true
    }

    pub(crate) async fn clear_folder_trust_question(self: &Arc<Self>) {
        self.update_evidence(
            |e| !shows_folder_trust(e),
            |e| e.conversation.last_harness_event = None,
        )
        .await;
    }
}

fn shows_folder_trust(e: &Evidence) -> bool {
    let event = e.conversation.last_harness_event.as_ref();
    event.is_some_and(|event| event.claim == Claim::FolderTrust)
}
