use std::sync::Arc;

use attn_links::bridge::State;
use attn_protocol::{OutpostNotebook, SessionID};
use attn_rt::CancelCtx;
use attn_store::Machine;
use parking_lot::{Mutex, MutexGuard};
use tokio::sync::{mpsc, watch};
use tokio_util::sync::CancellationToken;

use crate::documents::notebook_sync::progress::Shown;
use crate::prelude::*;
use attnd_macros::methods;
use attnd_state::machines::bridge_session::BridgeSession;
use attnd_state::machines::outposts::{Dial, DialView, Known, Outposts};

pub const REACHABLE: &str = "reachable";

pub const REACH_CONNECTING: &str = "connecting";

pub const UNREACHABLE: &str = "unreachable";

#[methods]
impl Dial {
    pub fn view(&self) -> DialView {
        self.view.lock().clone()
    }
}

/// The bridge that is in use, and what a client is told about the outpost.
pub fn reach(home: bool, dial: Option<&DialView>) -> (Option<Arc<BridgeSession>>, &'static str) {
    let Some(view) = dial.filter(|_| home) else {
        return (None, UNREACHABLE);
    };
    if matches!(view.state, State::Lost | State::Refused) {
        return (None, UNREACHABLE);
    }
    match &view.session {
        Some(session) if session.active() => (Some(session.clone()), REACHABLE),
        None if view.state == State::Connecting => (None, REACH_CONNECTING),
        _ => (None, UNREACHABLE),
    }
}

#[methods]
impl Outposts {
    /// Hears of each change after this call. Ask before reading what the change is waited for on.
    pub fn changes(&self) -> watch::Receiver<()> {
        self.changed.subscribe()
    }

    fn notify(&self, _known: &MutexGuard<'_, Known>) {
        self.changed.send_replace(());
    }

    pub fn dial(&self, id: &str) -> Option<Arc<Dial>> {
        self.known.lock().dials.get(id).cloned()
    }

    pub fn dials(&self) -> Vec<(String, Arc<Dial>)> {
        let known = self.known.lock();
        let dials = known.dials.iter();
        dials.map(|(id, dial)| (id.clone(), dial.clone())).collect()
    }

    /// Makes the dial of an outpost and puts it in the place of the one before, whose outcome it keeps showing. The
    /// caller holds `commands`. The receiver is there when the dial has to wait for a connection terminal.
    pub fn begin(
        &self,
        parent: &CancelCtx,
        row: &Machine,
        commands: &[SessionID],
        now: String,
    ) -> (Arc<Dial>, Option<mpsc::Receiver<i32>>) {
        let (ctx, cancel) = parent.with_cancel();
        let (command_exit, exits) = mpsc::channel(1);
        let mut view = DialView {
            state: match row.reverse() {
                true => State::Lost,
                false => State::Connecting,
            },
            since: now,
            build: String::new(),
            host_missing: false,
            last_error: None,
            last_error_at: String::new(),
            connectable: false,
            notebook: None,
            platform: row.platform.clone(),
            session: None,
            command: commands.first().cloned(),
            still_starting: 0,
        };
        let mut known = self.known.lock();
        if let Some(previous) = known.dials.get(&row.id) {
            let previous = previous.view();
            view.build = previous.build;
            view.last_error = previous.last_error;
            view.last_error_at = previous.last_error_at;
            view.connectable = previous.connectable;
            if !previous.platform.is_empty() {
                view.platform = previous.platform;
            }
            if !commands.is_empty() && previous.state == State::Refused {
                (view.state, view.since) = (previous.state, previous.since);
            }
        }
        let waits = view.command.is_some();
        let dial = Arc::new(Dial {
            ctx,
            cancel,
            done: CancellationToken::new(),
            command_exit,
            view: Mutex::new(view),
        });
        known.dials.insert(row.id.clone(), dial.clone());
        (dial, waits.then_some(exits))
    }

    /// Shows how the outpost's copies of the Notebook are.
    pub fn set_notebook(&self, id: &str, now: OutpostNotebook) -> Shown {
        let known = self.known.lock();
        let Some(dial) = known.dials.get(id) else {
            return Shown::Same;
        };
        let shown = {
            let mut view = dial.view.lock();
            let shown = Shown::between(view.notebook.as_ref(), &now);
            view.notebook = Some(now);
            shown
        };
        if shown == Shown::Changed {
            self.notify(&known);
        }
        shown
    }
}

pub fn check_destination(destination: &str) -> Result<(), String> {
    let refused = destination.is_empty()
        || destination.trim() != destination
        || destination.starts_with('-')
        || destination.contains(['\r', '\n', '\0']);
    match refused {
        true => Err("ssh destination must be nonempty, must not start with a dash, and must not contain surrounding whitespace or control characters".into()),
        false => Ok(()),
    }
}
