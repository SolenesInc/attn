use std::sync::Arc;

/// An install fails with the error of the build or of ssh, whichever it was.
pub type InstallError = Arc<dyn std::error::Error + Send + Sync>;
