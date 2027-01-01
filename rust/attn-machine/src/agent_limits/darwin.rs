use attn_rt::files::Fs;

use super::{Asked, Failure};

/// macOS can limit a program, but not what it starts.
pub struct Limiter;

impl Limiter {
    pub fn new(_: &str) -> Limiter {
        Limiter
    }

    pub async fn apply(&mut self, _: Asked) -> Vec<Failure> {
        Vec::new()
    }
}

pub async fn leave_agent(_: &str) -> Result<(), String> {
    Ok(())
}

pub fn end_as_before(_: &Fs, _: Option<i32>) -> Option<i32> {
    None
}
