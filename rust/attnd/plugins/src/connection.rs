use std::sync::Arc;
use std::time::{Duration, SystemTime};

use attn_adapters::plugin::jsonrpc_peer::{INTERNAL_ERROR, INVALID_REQUEST, Message, PARSE_ERROR};
use attn_adapters::plugin::registration::log_value;
use attn_adapters::plugin::rpc::{Connection, FirstFrame, Hello, first_frame, read_frame};
use attn_harness::RawJson;
use attn_rt::golang::rfc3339_nano;
use attn_rt::socket::Conn;
use attn_rt::{CancelCtx, Clock, gojson};
use serde::Serialize;
use tokio::io::{AsyncRead, AsyncWrite, BufReader};

use crate::driver::ActiveRun;
use crate::prelude::*;
use attnd_base::daemon::facts::{PLUGIN_CONNECTED, PLUGIN_DISCONNECTED, PLUGIN_HEALTH_CHANGED};
use attnd_macros::methods;
use attnd_state::daemon::{Daemon, STOPPING};

const HEALTH_METHOD: &str = "attn.health";

const HEALTH_TIMER: &str = "plugin-health";

const HEALTH_ANSWER_TIMER: &str = "plugin-health-answer";

// Go's own limits.
const FIRST_HEALTH_CHECK: Duration = Duration::from_millis(500);

const HEALTH_INTERVAL: Duration = Duration::from_secs(15);

const HEALTH_TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Serialize)]
struct Welcome {
    ok: bool,
    active_runs: Vec<ActiveRun>,
}

#[derive(Serialize)]
struct HealthParams {
    now: String,
}

gojson::from_json! {
    struct HealthResult {
        ok: bool,
        message: String,
    }
}

#[methods]
impl Daemon {
    /// Gives the connection back when its first frame is a command.
    pub async fn converse_with_plugin(
        self: Arc<Self>,
        frame: &[u8],
        mut conn: Conn,
    ) -> Option<Conn> {
        match first_frame(frame) {
            FirstFrame::Command => return Some(conn),
            FirstFrame::Refused { id, why } => {
                let _ = conn
                    .send(&Message::failure(&id, INVALID_REQUEST, why))
                    .await;
            }
            FirstFrame::Hello { id, hello } => {
                let (reader, writer) = conn.into_halves();
                self.serve_plugin(reader, writer, id, hello).await;
            }
        }
        None
    }

    /// Serves a plugin until it leaves. Its methods run one after another, in the order they came.
    async fn serve_plugin(
        self: Arc<Self>,
        mut reader: BufReader<impl AsyncRead + Send + Unpin>,
        writer: impl AsyncWrite + Send + Unpin + 'static,
        hello_id: RawJson,
        hello: Hello,
    ) {
        let plugin = Arc::new(Connection::new(&hello, writer));
        let connecting = async {
            self.connect_plugin(&plugin, &hello).await?;
            Ok(self.active_plugin_runs(&plugin.name).await)
        };
        let connected: Option<Result<_, String>> = self.life.run("connectPlugin", connecting).await;
        let active_runs = match connected {
            Some(Ok(runs)) => runs,
            Some(Err(why)) => {
                let refused = Message::failure(&hello_id, INVALID_REQUEST, why);
                return plugin.send(&refused).await;
            }
            None => {
                let stopping = Message::failure(&hello_id, INTERNAL_ERROR, STOPPING);
                return plugin.send(&stopping).await;
            }
        };
        let welcome = Welcome {
            ok: true,
            active_runs,
        };
        plugin.send(&Message::result(&hello_id, &welcome)).await;
        if !plugin.peer.hung_up().is_cancelled() {
            self.life
                .run("connectPlugin", self.plugin_connected(&plugin))
                .await;
            while let Some(frame) = read_frame(&mut reader, &plugin).await {
                self.take_plugin_message(&plugin, &frame).await;
            }
        }
        self.plugin_left(&plugin).await;
        plugin.peer.close().await;
    }

    async fn connect_plugin(&self, plugin: &Arc<Connection>, hello: &Hello) -> Result<(), String> {
        let registry = self.plugins.registry();
        registry.register(plugin)?;
        let surfaces =
            registry.register_surfaces(plugin, &hello.surfaces, &hello.surface_timeouts_ms);
        if let Err(why) = surfaces {
            registry.unregister(plugin);
            return Err(why);
        }
        let supervisor = self.plugins.supervisor();
        if !supervisor
            .note_connected(&plugin.name, plugin.generation)
            .await
        {
            registry.unregister(plugin);
            return Err("plugin generation is no longer current".into());
        }
        Ok(())
    }

    async fn plugin_connected(self: &Arc<Self>, plugin: &Arc<Connection>) {
        #[expect(
            clippy::disallowed_methods,
            reason = "it tells of a connection, not of a store write"
        )]
        self.publish_fact(PLUGIN_CONNECTED, &plugin.name).await;
        let (d, plugin) = (self.clone(), plugin.clone());
        self.life.go("monitorPluginHealth", async move {
            d.monitor_plugin_health(&plugin).await
        });
    }

    async fn plugin_left(self: &Arc<Self>, plugin: &Arc<Connection>) {
        const LEFT: &str = "EOF";
        self.plugins.registry().unregister(plugin);
        let name = &plugin.name;
        let settling = async {
            self.plugins
                .supervisor()
                .note_disconnected(name, plugin.generation)
                .await;
            self.clone().push_monitor_policies().await;
            for run in self.store.agent_driver_runs(name).await {
                if let Some(monitor) = self.session_monitor(&run.session_id) {
                    monitor.resolve_soon();
                }
            }
            self.arm_plugin_driver_silence_watch(name).await;
            plugin.peer.close_pending(LEFT);
            #[expect(
                clippy::disallowed_methods,
                reason = "it tells of a connection, not of a store write"
            )]
            self.publish_fact(PLUGIN_DISCONNECTED, name).await;
        };
        if self
            .life
            .run("handlePluginConnection", settling)
            .await
            .is_none()
        {
            plugin.peer.close_pending(LEFT);
        }
    }

    async fn take_plugin_message(self: &Arc<Self>, plugin: &Arc<Connection>, frame: &[u8]) {
        let refuse = async |id: &RawJson, code, why: &str| {
            plugin.send(&Message::failure(id, code, why)).await;
        };
        let Some(message) = gojson::read::<Message>(frame) else {
            return refuse(&RawJson::default(), PARSE_ERROR, "parse JSON-RPC message").await;
        };
        let id = message.id.clone();
        if message.jsonrpc != "2.0" {
            return refuse(&id, INVALID_REQUEST, "jsonrpc must be \"2.0\"").await;
        }
        if !message.method.is_empty() {
            let handled = self.handle_plugin_method(plugin, message);
            if self.life.run("handlePluginMethod", handled).await.is_none() {
                refuse(&id, INTERNAL_ERROR, STOPPING).await;
            }
            return;
        }
        if !plugin.peer.route_response(message) {
            refuse(&id, INVALID_REQUEST, "response id is not pending").await;
        }
    }

    async fn monitor_plugin_health(&self, plugin: &Arc<Connection>) {
        let mut timer = Clock::default().new_timer(HEALTH_TIMER, FIRST_HEALTH_CHECK);
        loop {
            tokio::select! {
                biased;
                () = self.life.done().cancelled() => return,
                _ = timer.fired() => {}
            }
            if !self.plugins.registry().is_current(plugin) {
                return;
            }
            self.check_plugin_health(plugin).await;
            timer = self.clock.new_timer(HEALTH_TIMER, HEALTH_INTERVAL);
        }
    }

    async fn check_plugin_health(&self, plugin: &Connection) {
        let now = self.clock.wall();
        let params = HealthParams {
            now: rfc3339_nano(now),
        };
        let (ctx, _within_the_limit) = self.clock.with_timeout(
            &CancelCtx::background(),
            HEALTH_ANSWER_TIMER,
            HEALTH_TIMEOUT,
        );
        let answer: Result<HealthResult, _> = plugin.peer.ask(&ctx, HEALTH_METHOD, &params).await;
        let (status, message) = match answer {
            Ok(answer) if answer.ok => ("healthy", answer.message),
            Ok(answer) if answer.message.trim().is_empty() => {
                ("unhealthy", "plugin reported unhealthy".into())
            }
            Ok(answer) => ("unhealthy", answer.message),
            Err(err) => ("unhealthy", err.to_string()),
        };
        self.report_plugin_health(plugin, now, status, &message)
            .await;
    }

    async fn report_plugin_health(
        &self,
        plugin: &Connection,
        at: SystemTime,
        status: &str,
        message: &str,
    ) {
        if !plugin.set_health(status, message, at) {
            return;
        }
        let name = &plugin.name;
        let error = match status {
            "healthy" => String::new(),
            _ => format!(" error={}", log_value(message)),
        };
        self.logf(&format!(
            "plugin health plugin={name} status={status}{error}"
        ));
        #[expect(
            clippy::disallowed_methods,
            reason = "the health of a plugin is kept in memory"
        )]
        self.publish_fact(PLUGIN_HEALTH_CHANGED, name).await;
    }
}
