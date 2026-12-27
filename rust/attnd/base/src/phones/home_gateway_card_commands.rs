use attn_foundation::command::HandlerError;

pub const TWO_TO_63: f64 = 9_223_372_036_854_775_808.0;

pub type Said<T> = Result<T, HandlerError>;
