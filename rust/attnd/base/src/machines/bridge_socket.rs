use std::sync::Arc;

use attn_links::bridge::Conn;
use attn_rt::Lifetime;

use crate::prelude::*;
use attnd_macros::methods;
use attnd_state::machines::bridge_session::BridgeSession;
use attnd_state::machines::bridge_socket::{Bridges, HomeState, Listener, Outpost};

pub const OFF: &str = "off";

#[methods]
impl Bridges {
    fn session(&mut self, life: &Lifetime, run: &Listener, conn: &Conn) -> Arc<BridgeSession> {
        self.sessions.retain(|session| session.active());
        let known = self.sessions.iter().find(|session| session.conn().is(conn));
        if let Some(session) = known {
            return session.clone();
        }
        let session = BridgeSession::new(life, &run.ctx, conn.clone(), "");
        self.sessions.push(session.clone());
        session
    }
}

#[methods]
impl Outpost {
    pub fn listen(&self, run: &Arc<Listener>) {
        let mut bridges = self.bridges.lock();
        bridges.listener = Some(run.clone());
        bridges.current = None;
    }

    pub fn shown(&self) -> HomeState {
        let mut shown = self.bridges.lock().shown.clone();
        if shown.state.is_empty() {
            shown.state = OFF.into();
        }
        shown
    }

    /// The session of a bridge on which the home asks for something.
    pub fn session(&self, life: &Lifetime, conn: &Conn) -> Option<Arc<BridgeSession>> {
        if conn.ctx().err().is_some() {
            return None;
        }
        let mut bridges = self.bridges.lock();
        let run = bridges.listener.clone()?;
        if run.ctx.err().is_some() {
            return None;
        }
        let session = bridges.session(life, &run, conn);
        session.active().then_some(session)
    }

    /// The bridge to the home, while it is in use.
    pub fn home(&self) -> Option<Arc<BridgeSession>> {
        let bridges = self.bridges.lock();
        bridges.listener.as_ref()?;
        bridges.current.clone().filter(|session| session.active())
    }
}
