//! The list of outposts that a client is shown.

use std::sync::Arc;

use attn_foundation::config;
use attn_foundation::who::Actor;
use attn_links::bridge::{ANSWER_WITHIN, Pin};
use attn_protocol::{OutpostInfo, OutpostsUpdatedMessage};
use attn_rt::bus::Event;
use attn_rt::pausepoint;
use attn_store::{Machine, SessionClose};
use serde_json::{Map, Value};

use crate::prelude::*;
use crate::reverse_bridge::refuse_reverse;
use attnd_base::daemon::facts::{OUTPOST_CHANGED, ROUTING_FACTS};
use attnd_base::daemon::fields_of;
use attnd_base::machines::outposts;
use attnd_base::machines::outposts::check_destination;
use attnd_base::machines::ws_outposts::EVENT;
use attnd_base::pausepoints::{OUTPOST_REMOVE_CLOSING_SESSION, OUTPOSTS_LIST_BUILT};
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;
use attnd_state::machines::outposts::{DialView, Outposts};

const STATE_CONNECTING: &str = "connecting";

const STATE_LOST: &str = "lost";

fn some(text: &str) -> Option<String> {
    (!text.is_empty()).then(|| text.into())
}

fn groups(row: &Machine) -> Option<Vec<String>> {
    (!row.groups.is_empty()).then(|| row.groups.clone())
}

/// The list without its rows, which is also what a client gets when they cannot be read.
pub fn message(own: Option<&Machine>) -> OutpostsUpdatedMessage {
    OutpostsUpdatedMessage {
        event: EVENT.into(),
        home_name: own.map(|own| own.name.clone()),
        home_groups: own.and_then(groups),
        outposts: Vec::new(),
    }
}

/// `home` says whether this machine is a home, which alone reaches outposts.
pub fn info(known: &Outposts, home: bool, row: &Machine) -> OutpostInfo {
    let paired = !row.daemon_id.is_empty();
    let pin = Pin {
        host_key: row.host_key.clone(),
        daemon_id: row.daemon_id.clone(),
    };
    let dial = known.dial(&row.id).map(|dial| dial.view());
    let mut info = OutpostInfo {
        id: row.id.clone(),
        name: row.name.clone(),
        destination: row.destination.clone(),
        state: STATE_CONNECTING.into(),
        state_since: row.added_at.clone(),
        home: some(&row.home),
        projects_directory: some(&row.projects_directory),
        groups: groups(row),
        dials_home: row.reverse().then_some(true),
        daemon_id: some(&row.daemon_id),
        host_key_fingerprint: paired.then(|| pin.fingerprint()),
        update: known.shown_push(&row.id),
        reach: outposts::reach(home, dial.as_ref()).1.into(),
        ..OutpostInfo::default()
    };
    if let Some(view) = dial {
        show(&mut info, view);
    }
    if !home {
        info.state = STATE_LOST.into();
    }
    info
}

fn show(info: &mut OutpostInfo, view: DialView) {
    info.connectable = view.connectable.then_some(true);
    info.notebook = view.notebook;
    info.state = view.state.as_str().into();
    info.state_since = view.since;
    info.build = some(&view.build);
    info.host_missing = view.host_missing.then_some(true);
    if let Some(err) = view.last_error {
        let ssh = crate::outposts::ssh_failure(&err).filter(|_| err.refusal().is_none());
        info.last_error = Some(ssh.map_or_else(|| err.to_string(), |ssh| ssh.stderr.clone()));
        info.last_error_at = Some(view.last_error_at);
    }
}

pub fn register(f: &mut Features) {
    f.snapshot_of_news_for_all(EVENT, |d| async move {
        let message = d.outposts_message().await;
        pausepoint::at(OUTPOSTS_LIST_BUILT).await;
        fields_of(&message)
    });
    f.first_screen(|d, _| async move {
        let mut fields: Map<String, Value> = fields_of(&d.outposts_message().await)?;
        fields.remove("event");
        Ok(fields)
    });
    f.projections.on([OUTPOST_CHANGED], |d, _| async move {
        d.project_snapshot(EVENT).await
    });
}

fn outpost_changed(id: &str) -> Vec<Event> {
    vec![Event::new(OUTPOST_CHANGED, id)]
}

fn words(err: impl std::fmt::Display) -> String {
    err.to_string()
}

#[methods]
impl Daemon {
    fn refuse_outpost_change(&self, action: &str) -> Result<(), String> {
        let not_home = format!("this machine is an outpost; {action} an outpost at its home");
        self.role.refusal(&not_home).map_or(Ok(()), Err)
    }

    pub async fn add_outpost_at(
        self: &Arc<Self>,
        name: &str,
        destination: &str,
    ) -> Result<(), String> {
        let _action = self.machines.outposts.actions.lock().await;
        self.refuse_outpost_change("add")?;
        let name = match name.trim() {
            "" => destination,
            name => name,
        };
        let taken = self.refuse_machine_name_taken(name).await;
        taken.map_err(|err| format!("{err}; choose another name"))?;
        check_destination(destination)?;
        let added = self.store.add_outpost(name, destination, outpost_changed);
        let row = added
            .await
            .map_err(|err| format!("add outpost {name} ({destination}): {err}"))?;
        self.start_outpost_dial(&row).await;
        self.announce_committed().await;
        Ok(())
    }

    /// Forgets how the outpost proved itself, so that the next dial pairs with it anew.
    pub async fn repair_outpost_row(self: &Arc<Self>, id: &str) -> Result<(), String> {
        let _action = self.machines.outposts.actions.lock().await;
        self.refuse_outpost_change("repair")?;
        let mut row = self.known_machine(id).await.map_err(words)?;
        if row.reverse() {
            return Err(refuse_reverse(&row, "re-pair"));
        }
        self.cancel_outpost_update(id).await;
        self.stop_outpost_dial(id).await;
        let cleared = self.store.clear_outpost_pins(id, outpost_changed(id)).await;
        if cleared.is_ok() {
            row.host_key.clear();
            row.daemon_id.clear();
        }
        self.start_outpost_dial(&row).await;
        cleared.map_err(words)?;
        self.configure_notebook_sync().await;
        self.announce_committed().await;
        Ok(())
    }

    /// Removes the outpost from this home. The error of an outpost that is removed here and could not be told says so.
    pub async fn remove_outpost_row(self: &Arc<Self>, id: &str) -> Result<(), String> {
        let _action = self.machines.outposts.actions.lock().await;
        self.refuse_outpost_change("remove")?;
        let row = self.known_machine(id).await.map_err(words)?;
        self.close_outpost_command(id).await;
        self.close_outpost_sessions(id).await?;
        self.cancel_outpost_update(id).await;
        self.end_programs_on_outpost(id).await;
        self.stop_outpost_dial(id).await;
        let mut stopped = Ok(());
        if row.reverse() {
            self.forget_reverse_arrivals(id).await;
        } else {
            stopped = self.stop_removed_outpost(&row).await;
        }
        let deleted = self
            .store
            .delete_outpost(id, outpost_changed(id), ROUTING_FACTS)
            .await;
        if let Err(err) = deleted {
            self.start_outpost_dial(&row).await;
            return Err(err.to_string());
        }
        self.machines.outposts.forget_dial(id);
        self.configure_notebook_sync().await;
        self.forget_notebook_sync_peer(&row.daemon_id).await;
        self.announce_committed().await;
        stopped
    }

    async fn close_outpost_sessions(self: &Arc<Self>, id: &str) -> Result<(), String> {
        for session in self
            .store
            .across_profiles("outpost removal closes sessions hosted on outpost across profiles")
            .sessions("")
            .await
        {
            if session.host.as_deref() != Some(id) {
                continue;
            }
            pausepoint::at(OUTPOST_REMOVE_CLOSING_SESSION).await;
            let closed = SessionClose {
                by: Some(Actor::ATTN),
                reason: "outpost removed".into(),
                delegation_knows_why: true,
                ..SessionClose::default()
            };
            let teardown = self
                .begin_session_close_or_abandon(&session.id, closed)
                .await;
            let teardown = teardown.map_err(|err| err.to_string())?;
            if let Some(teardown) = teardown {
                self.terminate_session_async(teardown, libc::SIGTERM)
                    .await
                    .cancelled()
                    .await;
                self.store
                    .clear_session_intentional_close(&session.id)
                    .await;
            }
        }
        Ok(())
    }

    async fn stop_removed_outpost(&self, row: &Machine) -> Result<(), String> {
        let remote = self.outpost_ssh(row);
        let dial = self.machines.outposts.dial(&row.id);
        let failed = dial.and_then(|dial| dial.view().last_error);
        let duplicate = failed.is_some_and(|err| {
            err.refusal()
                .is_some_and(|refusal| refusal.reason == "duplicate")
        });
        let mut stopped = Ok(());
        if !duplicate {
            let (ctx, _done) = self.life.ctx().with_timeout(ANSWER_WITHIN);
            let removed = remote.remove(&ctx, &self.enrollment_home()).await;
            stopped = removed.map_err(|err| {
                let (name, destination) = (&row.name, &row.destination);
                let (instance, path) = (config::instance_label(), remote.install_path());
                format!("removed {name} from this home, but could not stop it over ssh: {err}; its daemon and shells may still be running; on {destination} run ATTN_INSTANCE={instance} {path} enrollment leave && ATTN_INSTANCE={instance} {path} daemon stop")
            });
        }
        if let Err(err) = remote.exit_master(self.life.ctx()).await {
            self.logf(&format!("stop removed outpost master: {err}"));
        }
        stopped
    }

    pub async fn outposts_message(&self) -> OutpostsUpdatedMessage {
        let own = match self.store.self_machine().await {
            Ok(own) => own,
            Err(err) => {
                self.logf(&format!("outposts snapshot: {err}"));
                return message(None);
            }
        };
        let mut message = message(Some(&own));
        let home = self.enrollment_status().is_home();
        match self.store.list_outposts().await {
            Ok(rows) => {
                let known = &self.machines.outposts;
                message.outposts = rows.iter().map(|row| info(known, home, row)).collect();
            }
            Err(err) => self.logf(&format!("outposts snapshot: {err}")),
        }
        message
    }
}
