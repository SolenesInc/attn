use attn_git::Cause;
use attn_links::bridge;
use attn_network::enrollment::Status;
use attn_rt::receive::PartError;

/// What a machine that was reached refused with, once it is an error of git.
const ANSWERED: Cause = Cause::Named("answered by the other machine");

/// Whether the machine at the other end was reached, and refused.
pub fn refused_by_machine(err: &bridge::Error) -> bool {
    err.call_rejected().is_some_and(|said| !said.transient())
}

pub fn bridge_answered(err: &attn_git::Error) -> bool {
    *err.cause() == ANSWERED
}

/// The error of a bridge as one of git, which keeps whether the machine answered.
pub fn git_error_of(err: &bridge::Error) -> attn_git::Error {
    match refused_by_machine(err) {
        true => attn_git::Error::caused(err.to_string(), ANSWERED),
        false => attn_git::Error::new(err.to_string()),
    }
}

#[derive(Debug)]
pub struct OutpostUnreachable(pub String);

impl std::fmt::Display for OutpostUnreachable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for OutpostUnreachable {}

/// The error of an outpost that cannot be reached, which its caller may wait out.
pub fn outpost_lost(why: String) -> PartError {
    Box::new(OutpostUnreachable(why))
}

pub fn home_name(status: &Status) -> String {
    match status.home_name.as_str() {
        "" => status.copied_from().into(),
        name => name.into(),
    }
}
