use serde::{Deserialize, Serialize};

use super::opt::{Raw, present};
use super::{Effects, Error, OutboundRequest, State, zero_argument};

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
    const METHOD: &str = "rewindFiles";
    if args.is_empty() {
        return Err(Error::Other(
            "claudesdk: rewindFiles takes the user message id".into(),
        ));
    }
    let options: RewindFilesOptions = zero_argument(METHOD, args, 1)?;
    let request = RewindFilesRequest {
        user_message_id: zero_argument(METHOD, args, 0)?,
        dry_run: options.dry_run,
    };
    s.call(reference.into(), request.into(), to);
    Ok(())
}
