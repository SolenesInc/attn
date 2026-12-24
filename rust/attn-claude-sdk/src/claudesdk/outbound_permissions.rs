use serde::{Deserialize, Serialize};

use super::opt::parse;
use super::opt::{Obj, Raw, to_raw};
use super::{Effects, Error, OutboundRequest, State};

pub const PERMISSION_MODE_DEFAULT: &str = "default";
pub const PERMISSION_MODE_ACCEPT_EDITS: &str = "acceptEdits";
pub const PERMISSION_MODE_BYPASS_PERMISSIONS: &str = "bypassPermissions";
pub const PERMISSION_MODE_PLAN: &str = "plan";
pub const PERMISSION_MODE_DONT_ASK: &str = "dontAsk";
pub const PERMISSION_MODE_AUTO: &str = "auto";

pub const PERMISSION_MODES: [&str; 6] = [
    PERMISSION_MODE_DEFAULT,
    PERMISSION_MODE_ACCEPT_EDITS,
    PERMISSION_MODE_BYPASS_PERMISSIONS,
    PERMISSION_MODE_PLAN,
    PERMISSION_MODE_DONT_ASK,
    PERMISSION_MODE_AUTO,
];

#[derive(Debug, Clone, Default, Serialize)]
pub struct SetPermissionModeRequest {
    pub mode: String,
}

impl OutboundRequest for SetPermissionModeRequest {
    const SUBTYPE: &'static str = "set_permission_mode";
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SetPermissionModeResponse {
    pub mode: String,
}

pub(super) fn call_set_permission_mode(
    s: &mut State,
    reference: &str,
    args: &[Raw],
    to: &mut dyn Effects,
) -> Result<(), Error> {
    let [mode] = args else {
        return Err(Error::Other(format!(
            "claudesdk: setPermissionMode takes one mode, not {} arguments",
            args.len()
        )));
    };
    let mode = parse::<Option<String>>(mode.get())
        .map_err(|e| Error::Other(format!("claudesdk: setPermissionMode takes a mode: {e}")))?
        .unwrap_or_default();
    s.call(
        reference.into(),
        SetPermissionModeRequest { mode }.into(),
        to,
    );
    Ok(())
}

pub(super) fn result_set_permission_mode(response: Option<&Raw>) -> Result<Option<Raw>, Error> {
    let mode = response
        .map(|r| Obj::lossy(r.get()).text("mode"))
        .unwrap_or_default();
    if !PERMISSION_MODES.contains(&mode.as_str()) {
        return Ok(Some(to_raw(&())));
    }
    Ok(Some(to_raw(&SetPermissionModeResponse { mode })))
}
