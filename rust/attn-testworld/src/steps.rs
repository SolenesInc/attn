use attn_protocol::go_values::STATE_LAUNCHING;
use attn_protocol::{Session, SessionRegisteredMessage, SnoozeTurnMessage};
use jiff::Timestamp;

use crate::{App, CLAUDE, Client, World};

pub fn register_sessions(world: &World, client: &Client, ids: &[&str]) {
    for id in ids {
        client.inject_session(Session {
            id: (*id).into(),
            label: (*id).into(),
            directory: world.path(id).to_str().unwrap().into(),
            agent: CLAUDE.into(),
            state: STATE_LAUNCHING.into(),
            ..Session::default()
        });
    }
}

pub fn queried_session(client: &Client, id: &str) -> Session {
    let mut listed = client.query().into_iter();
    let found = listed.find(|session| session.id == id);
    found.unwrap_or_else(|| panic!("session {id} is not listed"))
}

pub fn snooze_until(app: &App, session: &str, until: Timestamp) {
    app.send(&SnoozeTurnMessage {
        session_id: session.into(),
        until: until.to_string(),
        ..SnoozeTurnMessage::new()
    });
}

pub fn await_successor(app: &App, predecessor: &str) -> Session {
    let succeeds = |registered: &SessionRegisteredMessage| {
        registered.session.succeeds.as_deref() == Some(predecessor)
    };
    app.await_event("session_registered", succeeds).session
}
