use attn_foundation::setting;
use attn_harness::harness::Kind;
use attn_rt::golang::text::to_lower;

use crate::daemon::Daemon;

impl Daemon {
    /// The tokens that the agent may fill before it compacts, 0 for as many as it takes.
    pub async fn launch_context_window_cap(&self, session: &str, agent: &str) -> i64 {
        let session = session.trim();
        if self.kind_of(session).await != Kind::Terminal {
            return 0;
        }
        let row = self.store.session(session).await;
        let own = row.and_then(|row| row.context_window_cap);
        if let Some(cap) = own.filter(|cap| *cap > 0) {
            return cap;
        }
        let by_agent = setting::DEFAULT_TERMINAL_CONTEXT_CAP.named(&to_lower(agent.trim()));
        let cap = self.setting(&by_agent).trim().parse();
        cap.ok().filter(|cap| *cap > 0).unwrap_or_default()
    }
}
