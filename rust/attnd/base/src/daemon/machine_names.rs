use attn_foundation::command::{HandlerError, refuse};
use attn_foundation::machinename::NameError;
use attn_protocol::go_values::{REFUSAL_INVALID_INPUT, REFUSAL_NOT_FOUND};

pub fn refuse_machine_name(err: &NameError) -> HandlerError {
    let code = match err {
        NameError::Unknown { .. } => REFUSAL_NOT_FOUND,
        NameError::Shared { .. } => REFUSAL_INVALID_INPUT,
    };
    refuse(code, err.to_string()).into()
}
