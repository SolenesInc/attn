use attn_links::bridge;
use attn_rt::receive::PartError;
use attn_terminals::ptybackend;
use attn_terminals::ptybackend::Kind;

pub fn no_such_terminal(err: &PartError) -> bool {
    if let Some(err) = err.downcast_ref::<ptybackend::Error>() {
        return err.is(Kind::SessionNotFound);
    }
    let rejected = err.downcast_ref::<bridge::Error>().map(bridge::Error::kind);
    matches!(rejected, Some(bridge::Kind::Rejected(call)) if call.reason.contains("session not found"))
}

pub fn gone(err: &PartError) -> bool {
    let local = err.downcast_ref::<ptybackend::Error>();
    no_such_terminal(err) || local.is_some_and(ptybackend::Error::gone)
}

pub fn signal_name(signal: i32) -> &'static str {
    match signal {
        libc::SIGINT => "SIGINT",
        libc::SIGHUP => "SIGHUP",
        libc::SIGKILL => "SIGKILL",
        _ => "SIGTERM",
    }
}
