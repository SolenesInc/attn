/// What the asks keep in memory.
#[derive(Default)]
pub struct Asks {
    /// Held while the row of an attachment and its files change together.
    pub attachments: tokio::sync::Mutex<()>,
}
