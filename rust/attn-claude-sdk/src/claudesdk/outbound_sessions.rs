use serde::{Deserialize, Serialize};

use super::opt::{Raw, present};
use super::opt::{parse, parse_object};
use super::{Effects, Error, OutboundRequest, State};

#[derive(Debug, Clone, Default, Serialize)]
pub struct RewindFilesRequest {
    pub user_message_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dry_run: Option<bool>,
}

impl OutboundRequest for RewindFilesRequest {
    const SUBTYPE: &'static str = "rewind_files";
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct RewindFilesOptions {
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub dry_run: Option<bool>,
}

pub(super) fn call_rewind_files(
    s: &mut State,
    reference: &str,
    args: &[Raw],
    to: &mut dyn Effects,
) -> Result<(), Error> {
    let Some(id) = args.first() else {
        return Err(Error::Other(
            "claudesdk: rewindFiles takes the user message id".into(),
        ));
    };
    let user_message_id = parse::<Option<String>>(id.get())
        .map_err(|e| Error::Other(format!("claudesdk: rewindFiles: the user message id: {e}")))?
        .unwrap_or_default();
    let options = match args.get(1) {
        Some(options) => parse_object::<RewindFilesOptions>(options.get())
            .map_err(|e| Error::Other(format!("claudesdk: rewindFiles: the options: {e}")))?,
        None => RewindFilesOptions::default(),
    };
    let request = RewindFilesRequest {
        user_message_id,
        dry_run: options.dry_run,
    };
    s.call(reference.into(), request.into(), to);
    Ok(())
}
