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
