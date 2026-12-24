use serde::{Deserialize, Serialize};

use super::opt::{Raw, parse, to_raw};
use super::{Effects, Error, OutboundRequest, State};

#[derive(Debug, Clone, Default, Serialize)]
pub struct BackgroundTasksRequest {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_use_id: Option<String>,
}

impl OutboundRequest for BackgroundTasksRequest {
    const SUBTYPE: &'static str = "background_tasks";
}

pub(super) fn call_background_tasks(
    s: &mut State,
    reference: &str,
    args: &[Raw],
    to: &mut dyn Effects,
) -> Result<(), Error> {
    let mut request = BackgroundTasksRequest::default();
    if let Some(id) = args.first() {
        request.tool_use_id = parse(id.get())
            .map_err(|e| Error::Other(format!("claudesdk: backgroundTasks: toolUseId: {e}")))?;
    }
    s.call(reference.into(), request.into(), to);
    Ok(())
}

pub(super) fn result_background_tasks(response: Option<&Raw>) -> Result<Option<Raw>, Error> {
    #[derive(Default, Deserialize)]
    #[serde(default)]
    struct Answer {
        backgrounded: Option<bool>,
    }
    let answer = match response {
        Some(response) => parse::<Option<Answer>>(response.get())
            .map_err(|e| Error::Other(e.to_string()))?
            .unwrap_or_default(),
        None => Answer::default(),
    };
    Ok(Some(to_raw(&answer.backgrounded.unwrap_or(true))))
}
