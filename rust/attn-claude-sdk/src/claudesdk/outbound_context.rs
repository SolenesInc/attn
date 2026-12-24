use serde::{Deserialize, Serialize};

use super::opt::{Raw, parse, present};
use super::{Effects, Error, OutboundRequest, State};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct GetContextUsageRequest {
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

pub type GetContextUsageOptions = GetContextUsageRequest;

impl OutboundRequest for GetContextUsageRequest {
    const SUBTYPE: &'static str = "get_context_usage";
}

pub(super) fn call_get_context_usage(
    s: &mut State,
    reference: &str,
    args: &[Raw],
    to: &mut dyn Effects,
) -> Result<(), Error> {
    let request = match args.first() {
        Some(options) => parse::<Option<GetContextUsageRequest>>(options.get())
            .map_err(|e| Error::Other(format!("claudesdk: getContextUsage options: {e}")))?
            .unwrap_or_default(),
        None => GetContextUsageRequest::default(),
    };
    s.call(reference.into(), request.into(), to);
    Ok(())
}
