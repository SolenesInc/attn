use attn_rt::BoxFuture;

/// Tells of a clone that starts.
pub type Progress<'a> = &'a (dyn Fn(String) -> BoxFuture<()> + Send + Sync);
