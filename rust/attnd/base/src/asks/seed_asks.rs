use std::fmt;

/// Stands behind the refusal to let go of a seed that an open ask is about.
#[derive(Debug)]
pub struct OpenAsksError;

impl fmt::Display for OpenAsksError {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        to.write_str("the seed has open asks")
    }
}

impl std::error::Error for OpenAsksError {}
