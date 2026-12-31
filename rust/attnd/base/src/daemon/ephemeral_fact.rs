use attn_harness::runtime::{RuntimeCore, session_runtime_fact};
use attn_protocol::{LaunchDesktopKind, SessionID};
use attn_rt::bus::Event;
use attn_session_monitor::Settler;
use serde::Serialize;
use serde_json::json;

use crate::daemon::facts::{
    BACKUP_WRITTEN, GIT_OPERATION_FINISHED, GIT_OPERATION_STARTED, GITHUB_HOST_ADDED,
    GITHUB_HOST_REMOVED, OUTPOST_CHANGED, PHONES_CHANGED, PLUGIN_CONNECTED, PLUGIN_DISCONNECTED,
    PLUGIN_DRIVER_REGISTERED, PLUGIN_HEALTH_CHANGED, RATE_LIMITED, SEED_WAIT_VIEW_CHANGED,
    SENDERS_CHANGED, SESSION_ASSISTANT_WINDOW_CHANGED, SESSION_BACKGROUND_LAUNCH,
    SESSION_BRANCH_CHANGED, SESSION_COST_CHANGED, SESSION_LIVE_CHANGED,
    SESSION_MODEL_REQUEST_STARTED, SESSION_PTY_EXITED, SESSION_PTY_RESIZED, SESSION_RENAMED,
    SESSION_REREGISTERED, SESSION_RESPAWNED, SESSION_STATE_CHANGED, SESSION_TERMINAL_BUILD_CHANGED,
    SESSION_TITLE_CHANGED, SETTING_CHANGED,
};
use crate::repositories::git_operation::GitOperationPayload;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MonitorRuntimeFactKind {
    LiveChanged,
    Renamed,
    BranchChanged,
    ModelRequestStarted,
    StateChanged,
}

impl MonitorRuntimeFactKind {
    pub fn fact_name(self) -> &'static str {
        match self {
            MonitorRuntimeFactKind::LiveChanged => SESSION_LIVE_CHANGED,
            MonitorRuntimeFactKind::Renamed => SESSION_RENAMED,
            MonitorRuntimeFactKind::BranchChanged => SESSION_BRANCH_CHANGED,
            MonitorRuntimeFactKind::ModelRequestStarted => SESSION_MODEL_REQUEST_STARTED,
            MonitorRuntimeFactKind::StateChanged => SESSION_STATE_CHANGED,
        }
    }
}

pub enum EphemeralFact {
    OutpostChanged {
        id: String,
    },
    PluginConnected {
        name: String,
    },
    PluginDisconnected {
        name: String,
    },
    PluginHealthChanged {
        name: String,
    },
    PluginDriverRegistered {
        name: String,
    },
    RuntimeSettingChanged {
        key: String,
    },
    PhonesLinkChanged {
        profile_id: String,
    },
    PendingSenderPairingChanged,
    BackupWritten {
        path: String,
    },
    TerminalBuildChanged {
        session: String,
    },
    PtyResized {
        terminal: String,
        cols: i64,
        rows: i64,
        xpixel: i64,
        ypixel: i64,
    },
    PtyExited {
        session: String,
        terminal: String,
        exit_code: i64,
        signal: String,
    },
    SessionRespawned {
        session: String,
        terminal: String,
    },
    SessionAssistantWindowChanged {
        session: String,
    },
    SessionTitleChanged {
        session: String,
    },
    SessionBackgroundLaunch {
        desktop_id: String,
        desktop_label: String,
        kind: LaunchDesktopKind,
        name: String,
        profile_id: String,
        requested_by: String,
        session_id: SessionID,
    },
    ForkOfferChanged {
        session: String,
    },
    SessionPricesChanged {
        session: String,
    },
    SeedWaitViewChanged {
        seed: String,
    },
    GitHubHostAdded {
        host: String,
    },
    GitHubHostRemoved {
        host: String,
    },
    RateLimited {
        resource: String,
        reset_at: String,
    },
    GitOperationStarted {
        id: String,
        payload: GitOperationPayload,
    },
    GitOperationFinished {
        id: String,
        payload: GitOperationPayload,
    },
    MonitorRuntimeObservation {
        kind: MonitorRuntimeFactKind,
        session: String,
        core: Box<RuntimeCore>,
        settled_by: Option<Settler>,
    },
}

#[derive(Serialize)]
struct PtyExit<'a> {
    #[serde(skip_serializing_if = "str::is_empty")]
    terminal: &'a str,
    exit_code: i64,
    #[serde(skip_serializing_if = "str::is_empty")]
    signal: &'a str,
}

#[derive(Serialize)]
struct Respawned<'a> {
    #[serde(skip_serializing_if = "str::is_empty")]
    terminal: &'a str,
}

#[derive(Serialize)]
struct BackgroundLaunch<'a> {
    desktop_id: &'a str,
    desktop_label: &'a str,
    event: &'static str,
    kind: &'a LaunchDesktopKind,
    name: &'a str,
    profile_id: &'a str,
    requested_by: &'a str,
    session_id: &'a SessionID,
}

#[derive(Serialize)]
struct RateLimitWindow<'a> {
    reset_at: &'a str,
}

impl EphemeralFact {
    pub fn into_event(self) -> Event {
        match self {
            EphemeralFact::OutpostChanged { id } => Event::new(OUTPOST_CHANGED, &id),
            EphemeralFact::PluginConnected { name } => Event::new(PLUGIN_CONNECTED, &name),
            EphemeralFact::PluginDisconnected { name } => Event::new(PLUGIN_DISCONNECTED, &name),
            EphemeralFact::PluginHealthChanged { name } => Event::new(PLUGIN_HEALTH_CHANGED, &name),
            EphemeralFact::PluginDriverRegistered { name } => {
                Event::new(PLUGIN_DRIVER_REGISTERED, &name)
            }
            EphemeralFact::RuntimeSettingChanged { key } => Event::new(SETTING_CHANGED, &key),
            EphemeralFact::PhonesLinkChanged { profile_id } => {
                Event::new(PHONES_CHANGED, &profile_id)
            }
            EphemeralFact::PendingSenderPairingChanged => Event::new(SENDERS_CHANGED, ""),
            EphemeralFact::BackupWritten { path } => Event::new(BACKUP_WRITTEN, &path),
            EphemeralFact::TerminalBuildChanged { session } => {
                Event::new(SESSION_TERMINAL_BUILD_CHANGED, &session)
            }
            EphemeralFact::PtyResized {
                terminal,
                cols,
                rows,
                xpixel,
                ypixel,
            } => {
                let mut geometry = json!({"cols": cols, "rows": rows});
                if xpixel > 0 {
                    (geometry["xpixel"], geometry["ypixel"]) = (json!(xpixel), json!(ypixel));
                }
                Event::with_payload(SESSION_PTY_RESIZED, &terminal, &geometry)
            }
            EphemeralFact::PtyExited {
                session,
                terminal,
                exit_code,
                signal,
            } => {
                let exited = PtyExit {
                    terminal: &terminal,
                    exit_code,
                    signal: &signal,
                };
                Event::with_payload(SESSION_PTY_EXITED, &session, &exited)
            }
            EphemeralFact::SessionRespawned { session, terminal } => {
                let respawned = Respawned {
                    terminal: &terminal,
                };
                Event::with_payload(SESSION_RESPAWNED, &session, &respawned)
            }
            EphemeralFact::SessionAssistantWindowChanged { session } => {
                Event::new(SESSION_ASSISTANT_WINDOW_CHANGED, &session)
            }
            EphemeralFact::SessionTitleChanged { session } => {
                Event::new(SESSION_TITLE_CHANGED, &session)
            }
            EphemeralFact::SessionBackgroundLaunch {
                desktop_id,
                desktop_label,
                kind,
                name,
                profile_id,
                requested_by,
                session_id,
            } => {
                let launch = BackgroundLaunch {
                    desktop_id: &desktop_id,
                    desktop_label: &desktop_label,
                    event: "background_launch",
                    kind: &kind,
                    name: &name,
                    profile_id: &profile_id,
                    requested_by: &requested_by,
                    session_id: &session_id,
                };
                Event::with_payload(SESSION_BACKGROUND_LAUNCH, session_id.as_str(), &launch)
            }
            EphemeralFact::ForkOfferChanged { session } => {
                Event::new(SESSION_REREGISTERED, &session)
            }
            EphemeralFact::SessionPricesChanged { session } => {
                Event::new(SESSION_COST_CHANGED, &session)
            }
            EphemeralFact::SeedWaitViewChanged { seed } => {
                Event::new(SEED_WAIT_VIEW_CHANGED, &seed)
            }
            EphemeralFact::GitHubHostAdded { host } => Event::new(GITHUB_HOST_ADDED, &host),
            EphemeralFact::GitHubHostRemoved { host } => Event::new(GITHUB_HOST_REMOVED, &host),
            EphemeralFact::RateLimited { resource, reset_at } => {
                let window = RateLimitWindow {
                    reset_at: &reset_at,
                };
                Event::with_payload(RATE_LIMITED, &resource, &window)
            }
            EphemeralFact::GitOperationStarted { id, payload } => {
                Event::with_payload(GIT_OPERATION_STARTED, &id, &payload)
            }
            EphemeralFact::GitOperationFinished { id, payload } => {
                Event::with_payload(GIT_OPERATION_FINISHED, &id, &payload)
            }
            EphemeralFact::MonitorRuntimeObservation {
                kind,
                session,
                core,
                settled_by,
            } => session_runtime_fact(kind.fact_name(), &session, *core, settled_by),
        }
    }
}
