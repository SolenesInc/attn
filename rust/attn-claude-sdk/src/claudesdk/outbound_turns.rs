use super::opt::{Raw, parse};
use super::{Effects, Error, Resolve, State, UserMessage, check_stream_item};

pub(super) fn call_stream_input(
    s: &mut State,
    reference: &str,
    args: &[Raw],
    to: &mut dyn Effects,
) -> Result<(), Error> {
    if let Some(messages) = args.first() {
        let messages = parse::<Option<Vec<Raw>>>(messages.get()).map_err(|e| {
            Error::Other(format!(
                "claudesdk: streamInput takes a list of user messages: {e}"
            ))
        })?;
        for raw in messages.unwrap_or_default() {
            let message = UserMessage { raw };
            match check_stream_item(&message) {
                Err(error) => {
                    to.resolve(Resolve {
                        reference: reference.into(),
                        result: Err(error),
                    });
                    return Ok(());
                }
                Ok(true) => s.send(&message, to),
                Ok(false) => {}
            }
        }
    }
    s.end_input(to);
    to.resolve(Resolve {
        reference: reference.into(),
        result: Ok(None),
    });
    Ok(())
}
