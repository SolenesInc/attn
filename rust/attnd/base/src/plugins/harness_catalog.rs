use attn_harness::harness::Logo;

pub fn hash(logo: &Logo) -> Option<String> {
    Some(logo.hash()).filter(|hash| !hash.is_empty())
}
