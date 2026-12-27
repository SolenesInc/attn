use attn_garden::garden::{COLLECTION_BEDS, COLLECTION_SEEDS, NAMESPACE};

fn is_in(collection: &str, subject: &str) -> bool {
    let inside = subject.strip_prefix(NAMESPACE);
    let inside = inside.and_then(|rest| rest.strip_prefix('/')?.strip_prefix(collection));
    inside.is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// Whether a changed document or collection is one of the seeds.
pub fn is_seeds_fact(subject: &str) -> bool {
    is_in(COLLECTION_SEEDS, subject)
}

/// Whether a changed document or collection is one of the beds.
pub fn is_beds_fact(subject: &str) -> bool {
    is_in(COLLECTION_BEDS, subject)
}
