use attn_protocol::ProfileRef;
use attn_rt::CancelCtx;
use attn_rt::receive::{Scope, within_profile};
use attn_rt::socket::Conn;

use crate::prelude::*;
use attnd_base::daemon::command_scope::profile_asked;
use attnd_state::daemon::Daemon;

/// For a command that may name a profile: only the caller's own.
pub fn of_client_profile<M: Sync + 'static>(
    named: fn(&M) -> &Option<ProfileRef>,
) -> Scope<Daemon, M> {
    within_profile(move |d: &Daemon, profile, m: &M| {
        Box::pin(d.require_client_profile(profile, profile_asked(named(m))))
    })
}

/// Runs the work until it ends, and ends its context once the caller hung up.
pub async fn while_connected<T>(
    d: &Daemon,
    conn: &mut Conn,
    work: impl AsyncFnOnce(CancelCtx) -> T,
) -> T {
    let (ctx, connected) = d.life.ctx().with_cancel();
    let work = work(ctx);
    tokio::pin!(work);
    tokio::select! {
        biased;
        done = &mut work => done,
        () = conn.hung_up() => {
            connected.cancel();
            work.await
        }
    }
}
