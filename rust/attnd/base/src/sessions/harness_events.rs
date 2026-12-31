use attn_harness::Error;
use attn_harness::harness::Receipt;

/// A receipt of something that was refused.
pub fn refused(err: Error) -> Receipt {
    Box::new(move |_| Box::pin(async move { Err(err) }))
}
