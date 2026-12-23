use std::sync::Arc;

use attn_protocol::{
    AttachSessionMessage, DetachSessionMessage, KillSessionMessage, PtyInputMessage,
    PtyResizeMessage, QueryMessage, RunCommandMessage, SocketCaller as CallerFields,
    SpawnSessionMessage, TerminalFocusMessage, TerminalPointerActivityMessage,
    TerminalReadTextMessage, UnregisterMessage,
};
use attn_rt::golang::quote;
use attn_rt::receive::{
    Arrival, Beside, Client, Commands, Denied, Holds, Host, Recovery, Refusal, Rules, Scope,
    SocketCaller, Way, everyone, within_profile,
};
use attn_rt::{KeyedOrder, Lifetime};
use serde_json::json;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;

use super::Daemon;
use super::websocket::WsClient;

pub fn commands() -> Commands<Daemon> {
    let mut r = Commands::default();
    terminals(&mut r);
    sessions(&mut r);
    log(&mut r);
    documents(&mut r);
    r
}

fn terminals(r: &mut Commands<Daemon>) {
    let revives = |_: &Daemon, m: &AttachSessionMessage| {
        if m.attach_policy.as_deref() == Some("revive") {
            Way::InOrderBeside(m.id.clone())
        } else {
            Way::InOrder(m.id.clone())
        }
    };
    r.app(
        Daemon::attach_session,
        revives,
        within_profile(|d: &Daemon, profile, m: &AttachSessionMessage| {
            Box::pin(d.require_terminal_in_profile(profile, &m.id))
        }),
        Recovery::Refused,
        Rules {
            refuses: Some(Daemon::refuse_attach),
            ..Rules::default()
        },
    );
    r.app(
        Daemon::detach,
        |_: &Daemon, m: &DetachSessionMessage| Way::InOrder(m.id.clone()),
        within_profile(|d: &Daemon, profile, m: &DetachSessionMessage| {
            Box::pin(d.require_terminal_in_profile(profile, &m.id))
        }),
        Recovery::Refused,
        Rules::default(),
    );
    r.app(
        Daemon::pty_input,
        Holds,
        within_profile(|d: &Daemon, profile, m: &PtyInputMessage| {
            Box::pin(d.require_terminal_in_profile(profile, &m.id))
        }),
        Recovery::Refused,
        Rules {
            unlogged: true,
            refuses: Some(|d, client, m, refusal| {
                d.refuse_terminal(client, "pty_input", &m.id, refusal)
            }),
            ..Rules::default()
        },
    );
    r.app(
        Daemon::pty_resize,
        Holds,
        within_profile(|d: &Daemon, profile, m: &PtyResizeMessage| {
            Box::pin(d.require_terminal_in_profile(profile, &m.id))
        }),
        Recovery::Refused,
        Rules {
            refuses: Some(|d, client, m, refusal| {
                d.refuse_terminal(client, "pty_resize", &m.id, refusal)
            }),
            ..Rules::default()
        },
    );
    r.app(
        Daemon::terminal_focus,
        Holds,
        within_profile(|d: &Daemon, profile, m: &TerminalFocusMessage| {
            Box::pin(d.require_terminal_in_profile(profile, &m.id))
        }),
        Recovery::Served,
        Rules {
            unlogged: true,
            ..Rules::default()
        },
    );
    r.app(
        Daemon::terminal_pointer_activity,
        Holds,
        within_profile(|d: &Daemon, profile, m: &TerminalPointerActivityMessage| {
            Box::pin(d.require_terminal_in_profile(profile, &m.id))
        }),
        Recovery::Served,
        Rules {
            unlogged: true,
            ..Rules::default()
        },
    );
    r.app(
        Daemon::terminal_read_text,
        Beside,
        within_profile(|d: &Daemon, profile, m: &TerminalReadTextMessage| {
            Box::pin(d.require_terminal_in_profile(profile, &m.terminal_id))
        }),
        Recovery::Served,
        Rules {
            unlogged: true,
            refuses: Some(Daemon::refuse_terminal_read_text),
            ..Rules::default()
        },
    );
    r.app(
        Daemon::set_terminal_theme,
        Holds,
        everyone("terminal theme is app/daemon-wide"),
        Recovery::Served,
        Rules::default(),
    );
}

fn sessions(r: &mut Commands<Daemon>) {
    r.app(
        Daemon::client_hello,
        Holds,
        everyone("initial handshake before profile selection"),
        Recovery::Served,
        Rules {
            announces: true,
            ..Rules::default()
        },
    );
    r.app(
        Daemon::spawn_session,
        Beside,
        within_profile(|d: &Daemon, profile, m: &SpawnSessionMessage| {
            Box::pin(d.allow_spawn(profile, m))
        }),
        Recovery::Refused,
        Rules {
            refuses: Some(Daemon::refuse_spawn),
            ..Rules::default()
        },
    );
    r.app(
        Daemon::kill_session,
        Holds,
        within_profile(|d: &Daemon, profile, m: &KillSessionMessage| {
            Box::pin(d.require_session_in_profile(profile, &m.id))
        }),
        Recovery::Refused,
        Rules::default(),
    );
    r.app(
        Daemon::unregister,
        Holds,
        within_profile(|d: &Daemon, profile, m: &UnregisterMessage| {
            Box::pin(d.require_session_in_profile(profile, &m.id))
        }),
        Recovery::Refused,
        Rules {
            refuses: Some(Daemon::refuse_unregister),
            ..Rules::default()
        },
    );
    r.socket(
        Daemon::query,
        everyone::<_, QueryMessage>("the handler shows the caller's own profile"),
    );
    r.socket(
        Daemon::run_command,
        within_profile(|d: &Daemon, profile, m: &RunCommandMessage| {
            Box::pin(d.require_client_profile(profile, m.profile_id.as_deref().unwrap_or_default()))
        }),
    );
}

fn log(r: &mut Commands<Daemon>) {
    r.app(
        Daemon::bus_set_consumer_enabled,
        Holds,
        everyone("event bus consumer state is daemon-wide"),
        Recovery::Served,
        Rules::default(),
    );
    r.app(
        Daemon::bus_status_get,
        Beside,
        everyone("event bus status is daemon-wide"),
        Recovery::Served,
        Rules {
            unlogged: true,
            ..Rules::default()
        },
    );
}

fn documents(r: &mut Commands<Daemon>) {
    fn owned_refused<M>() -> Scope<Daemon, M> {
        everyone("the handler refuses the namespaces of profile items")
    }
    r.socket(Daemon::doc_define, owned_refused());
    r.socket(Daemon::doc_undefine, owned_refused());
    r.socket(
        Daemon::doc_collections,
        everyone("declarations hold no profile's items"),
    );
    r.socket(Daemon::doc_put, owned_refused());
    r.socket(Daemon::doc_get, owned_refused());
    r.socket(Daemon::doc_delete, owned_refused());
    r.socket(Daemon::doc_query, owned_refused());
    r.socket(Daemon::doc_count, owned_refused());
    r.socket_conn(Daemon::doc_subscribe, owned_refused());
}

impl Host for Daemon {
    type Client = WsClient;

    fn commands(&self) -> &Commands<Daemon> {
        &self.commands
    }

    fn life(&self) -> &Lifetime {
        &self.life
    }

    fn logf(&self, line: &str) {
        self.log.logf(line);
    }

    fn recovering(&self) -> bool {
        self.is_recovering()
    }

    fn command_error(&self, client: &Arc<WsClient>, cmd: &str, error: &str) {
        self.send_command_error(client, cmd, error);
    }

    fn hang_up_unannounced(&self, client: &Arc<WsClient>, reason: &str) {
        client.close_send_channel_with_status(CloseCode::Policy, reason);
    }

    fn socket_caller<'a>(
        &'a self,
        frame: &'a [u8],
    ) -> std::pin::Pin<Box<dyn Future<Output = SocketCaller> + Send + 'a>> {
        Box::pin(async move {
            let fields: CallerFields = serde_json::from_slice(frame).unwrap_or_default();
            let session = fields
                .caller_id
                .and_then(|terminal| self.terminals.showing(terminal.trim()))
                .unwrap_or_default();
            let profile = self.session_profile_owner(&session).await;
            SocketCaller { session, profile }
        })
    }
}

impl Client for WsClient {
    fn announced(&self) -> bool {
        self.identity.lock().said_hello
    }

    fn arrival(&self) -> Arrival {
        Arrival {
            profile: self.selected_profile(),
            ctx: self.profile_ctx.clone(),
        }
    }

    fn order(&self) -> &KeyedOrder<String> {
        &self.terminal_order
    }
}

fn cross_profile(reason: String) -> Denied {
    Denied {
        code: "cross_profile".into(),
        reason,
    }
}

impl Daemon {
    async fn session_profile_owner(&self, id: &str) -> String {
        let id = id.trim();
        if id.is_empty() {
            return String::new();
        }
        self.store
            .session_profile_id(id)
            .await
            .unwrap_or_default()
            .unwrap_or_default()
    }

    async fn require_session_in_profile(&self, selected: &str, id: &str) -> Result<(), Denied> {
        let owner = self.session_profile_owner(id).await;
        if owner.is_empty() || owner == selected {
            Ok(())
        } else {
            Err(cross_profile(format!(
                "session {} belongs to another profile",
                id.trim()
            )))
        }
    }

    async fn require_terminal_in_profile(
        &self,
        selected: &str,
        terminal: &str,
    ) -> Result<(), Denied> {
        let terminal = terminal.trim();
        if terminal.is_empty() {
            return Ok(());
        }
        let session = self
            .terminals
            .showing(terminal)
            .unwrap_or_else(|| terminal.to_string());
        self.require_session_in_profile(selected, &session).await
    }

    async fn require_client_profile(&self, selected: &str, requested: &str) -> Result<(), Denied> {
        let requested = requested.trim();
        if requested.is_empty() || requested == selected {
            return Ok(());
        }
        let profiles = self.store.list_profiles().await.unwrap_or_default();
        if profiles.iter().any(|profile| {
            profile.id == selected && profile.name.to_lowercase() == requested.to_lowercase()
        }) {
            return Ok(());
        }
        Err(cross_profile(format!(
            "request targets profile {}; client belongs to profile {}",
            quote(requested),
            quote(selected)
        )))
    }

    async fn require_desktop_in_profile(
        &self,
        selected: &str,
        desktop: &str,
    ) -> Result<(), Denied> {
        let desktop = desktop.trim();
        if desktop.is_empty() {
            return Ok(());
        }
        match self.store.desktop_profile_id(desktop).await {
            Ok(Some(owner)) if !owner.is_empty() && owner != selected => {
                Err(cross_profile(format!(
                    "desktop {desktop} belongs to profile {}, not profile {}",
                    quote(&owner),
                    quote(selected)
                )))
            }
            _ => Ok(()),
        }
    }

    async fn allow_spawn(&self, selected: &str, m: &SpawnSessionMessage) -> Result<(), Denied> {
        self.require_client_profile(selected, &m.profile_id).await?;
        self.require_session_in_profile(selected, m.spawned_from.as_deref().unwrap_or_default())
            .await?;
        match m
            .placement
            .as_ref()
            .and_then(|placement| placement.desktop_id.as_deref())
        {
            Some(desktop) => self.require_desktop_in_profile(selected, desktop).await,
            None => Ok(()),
        }
    }

    fn refuse_attach(&self, client: &Arc<WsClient>, m: &AttachSessionMessage, refusal: &Refusal) {
        match refusal {
            Refusal::Recovering => {
                self.send_command_error(client, "attach_session", refusal.reason())
            }
            Refusal::Denied(denied) => {
                self.send_to_client(client, &json!({"event": "attach_result", "id": m.id, "success": false, "error": denied.reason}));
            }
        }
    }

    fn refuse_terminal(
        &self,
        client: &Arc<WsClient>,
        cmd: &str,
        terminal: &str,
        refusal: &Refusal,
    ) {
        match refusal {
            Refusal::Recovering => self.send_command_error(client, cmd, refusal.reason()),
            Refusal::Denied(denied) => {
                self.send_to_client(client, &json!({"event": "command_error", "cmd": cmd, "error": denied.reason, "terminal_id": terminal}));
            }
        }
    }

    fn refuse_terminal_read_text(
        &self,
        client: &Arc<WsClient>,
        m: &TerminalReadTextMessage,
        refusal: &Refusal,
    ) {
        self.send_to_client(client, &json!({"event": "terminal_read_text_result", "request_id": m.request_id.clone().unwrap_or_default(), "success": false, "error": refusal.reason()}));
    }

    fn refuse_spawn(&self, client: &Arc<WsClient>, m: &SpawnSessionMessage, refusal: &Refusal) {
        match refusal {
            Refusal::Recovering => {
                self.send_command_error(client, "spawn_session", refusal.reason())
            }
            Refusal::Denied(denied) => {
                self.send_to_client(client, &json!({"event": "spawn_result", "id": m.id, "success": false, "error": denied.reason}));
            }
        }
    }

    fn refuse_unregister(&self, client: &Arc<WsClient>, m: &UnregisterMessage, refusal: &Refusal) {
        let answered = matches!(refusal, Refusal::Denied(_))
            && self.answer_command(client, m.request_id.as_deref(), Err(refusal.reason()));
        if !answered {
            self.send_command_error(client, "unregister", refusal.reason());
        }
        self.answer_session_close(client, &m.id, Some(refusal.reason()));
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use crate::unconverted::{APP, BETWEEN_MACHINES, SOCKET};

    #[test]
    fn every_command_is_registered_or_listed_as_unconverted_on_each_of_its_routes() {
        let (app, socket) = super::commands().names();
        for (route, registered, unconverted) in [("app", app, APP), ("socket", socket, SOCKET)] {
            let both: Vec<_> = registered
                .iter()
                .filter(|cmd| unconverted.contains(cmd))
                .collect();
            assert!(
                both.is_empty(),
                "registered on the {route} route and listed as unconverted: {both:?}"
            );
        }
        let (app, socket) = super::commands().names();
        let known: BTreeSet<&str> = [&app[..], &socket, APP, SOCKET, BETWEEN_MACHINES]
            .concat()
            .into_iter()
            .collect();
        let all: BTreeSet<&str> = attn_protocol::COMMANDS.iter().copied().collect();
        assert_eq!(known, all);
    }
}
