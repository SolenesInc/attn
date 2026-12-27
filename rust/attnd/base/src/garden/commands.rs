pub fn some_text(text: &str) -> Option<String> {
    (!text.is_empty()).then(|| text.into())
}
