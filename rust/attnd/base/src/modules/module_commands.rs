use attn_foundation::command::{HandlerError, refuse};
use attn_markdown::json::Value;
use attn_modules::modules::{codes, decode_value};
use attn_protocol::ModuleRunTile;

pub struct ModuleCall {
    pub module: String,
    pub command: String,
    pub run_id: String,
    /// An object, or null for none.
    pub args: Value,
    /// The tile that it was called from.
    pub tile: Option<ModuleRunTile>,
}

pub fn argument_object(text: &str) -> Result<Value, HandlerError> {
    if text.is_empty() {
        return Ok(Value::Object(Default::default()));
    }
    let given = decode_value(text.as_bytes()).ok();
    let given = given.filter(|value| value.as_object().is_some());
    given.ok_or_else(|| {
        let message = format!("the arguments are not one JSON object: {text}");
        refuse(codes::BAD_VALUE, message).into()
    })
}
