use std::fs::File;

use attn_harness::harness::Resumable;
use attn_rt::files;

/// The transcript of a session, open.
pub struct OpenTranscript {
    pub path: String,
    pub file: File,
}

pub async fn resumable_here(resumable: Resumable, id: String) -> bool {
    files::outside(move |fs| resumable(fs, &id)).await
}
