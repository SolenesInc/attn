use std::collections::BTreeMap;
use std::future::Future;
use std::sync::Arc;

use attn_rt::CancelCtx;

use crate::daemon::Daemon;
use crate::monitor::presence::ClientPresence;

/// Settings, presence and work that a clock waits for, until the core does them.
impl Daemon {
    pub fn spawn_held<F: Future<Output = ()> + Send + 'static>(
        self: &Arc<Self>,
        name: &str,
        work: impl FnOnce(CancelCtx) -> F,
    ) {
        if let Some(home) = self.role.context() {
            let (home, held) = self.clock.hold_under(&home);
            let work = work(home);
            self.life.go(name, async move {
                work.await;
                drop(held);
            });
        }
    }

    pub fn on(&self, setting: &attn_foundation::setting::Setting) -> bool {
        attn_foundation::setting::parse_bool(&self.setting(setting))
    }

    pub async fn setting_values(&self) -> BTreeMap<String, String> {
        BTreeMap::new()
    }

    pub fn is_outpost(&self) -> bool {
        self.enrollment_status().is_outpost()
    }

    pub async fn session_host(&self, session: &str) -> String {
        self.session_place(session).await.outpost().into()
    }

    pub fn client_presences(&self) -> Vec<ClientPresence> {
        Vec::new()
    }
}
