use std::collections::HashSet;

use attn_harness::Error;
use attn_harness::harness::{Host, TerminalID, TerminalView};
use attn_rt::CancelCtx;

/// Starts the harness of each terminal again in the session that shows it.
pub async fn reload_terminals(host: &dyn Host, name: &str, terminals: &[TerminalID], reason: &str) {
    for terminal in terminals {
        if let Some(session) = host.sessions().showing(terminal.as_str()) {
            reload_terminal(host, name, terminal.as_str(), session.as_str(), reason).await;
        }
    }
}

/// Says whether the harness of the terminal was started again. The session tells the user when it could not be.
pub async fn reload_terminal(
    host: &dyn Host,
    name: &str,
    terminal: &str,
    session: &str,
    reason: &str,
) -> bool {
    if session.is_empty() {
        return false;
    }
    let ctx = CancelCtx::background();
    let sessions = host.sessions();
    let reloaded = match host.terminals().info(&ctx, terminal).await {
        Ok(None) => return false,
        Ok(Some(info)) => sessions.reload(session, info.cols, info.rows).await,
        Err(err) => Err(err),
    };
    let Err(err) = reloaded else {
        return true;
    };
    host.logf(&format!(
        "{name}: relaunch terminal {terminal} ({reason}): {err}"
    ));
    let told = format!("{reason} and attn could not relaunch this terminal: {err}");
    sessions.launch_unconfirmed(session, &told).await;
    false
}

/// The servers that a harness ran before the daemon started.
pub trait ServerProcesses: Send + Sync {
    fn terminal(&self, profile: &str) -> TerminalID;

    /// Whether the harness launched the session.
    fn launched(&self, session: &str) -> impl Future<Output = bool> + Send;

    fn reconnect(
        &self,
        ctx: &CancelCtx,
        profile: &str,
    ) -> impl Future<Output = Result<(), Error>> + Send;

    /// The profile's server no longer runs.
    fn missing(&self, profile: &str) -> impl Future<Output = ()> + Send;
}

pub async fn recover_processes(
    ctx: &CancelCtx,
    host: &dyn Host,
    name: &str,
    servers: &impl ServerProcesses,
) {
    let terminals = host.terminals();
    let live = terminals.live(ctx).await;
    let mut profiles = match host.profiles().list().await {
        Ok(profiles) => profiles,
        Err(err) => return host.logf(&format!("{name}: {err}")),
    };
    let mut known: HashSet<String> = profiles.iter().cloned().collect();
    for session in host.sessions().list().await {
        let session: attn_protocol::Session = session;
        let profile = session.profile_id;
        if !known.contains(profile.as_str()) && servers.launched(session.id.as_str()).await {
            known.insert(profile.to_string());
            profiles.push(profile.into_inner());
        }
    }
    let mut owned: HashSet<TerminalID> = HashSet::new();
    for profile in &profiles {
        let terminal = servers.terminal(profile);
        let running = live.contains(&terminal);
        owned.insert(terminal);
        if !running {
            servers.missing(profile).await;
        } else if let Err(err) = servers.reconnect(ctx, profile).await {
            host.logf(&format!(
                "{name}: reconnect to the server of profile {profile}: {err}"
            ));
        }
    }
    for terminal in terminals.local_live(ctx).await {
        if owned.contains(&terminal) || !terminals.owned(terminal.as_str()).await {
            continue;
        }
        if let Err(err) = terminals.remove(ctx, terminal.as_str()).await {
            host.logf(&format!(
                "{name}: remove server terminal {terminal} without an owning profile: {err}"
            ));
        }
    }
}

/// Opens the view of each terminal that still runs, and forgets the others.
pub async fn recover_views<F: Future<Output = Result<(), Error>> + Send>(
    ctx: &CancelCtx,
    host: &dyn Host,
    name: &str,
    kind: &str,
    mut reopen: impl FnMut(TerminalView) -> F + Send,
) {
    let live = host.terminals().live(ctx).await;
    let records = host.records();
    let views = match records.terminal_views(kind).await {
        Ok(views) => views,
        Err(err) => return host.logf(&format!("{name}: {err}")),
    };
    for view in views {
        let done = match live.contains(&view.terminal) {
            true => reopen(view).await,
            false => records.delete_terminal_view(view.terminal.as_str()).await,
        };
        if let Err(err) = done {
            host.logf(&format!("{name}: {err}"));
        }
    }
}
