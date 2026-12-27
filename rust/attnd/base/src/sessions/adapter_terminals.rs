/// Whose terminal it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AdapterTerminal {
    No,
    Of(String),
    /// The store could not say, so it counts as an adapter's.
    Unread,
}
