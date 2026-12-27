use attn_session_monitor::Origin;

pub fn origin(source: &str, detail: &str) -> Origin {
    Origin {
        source: source.into(),
        detail: detail.into(),
        ..Origin::default()
    }
}
