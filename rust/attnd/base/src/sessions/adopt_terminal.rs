pub enum Adoption {
    /// The terminal does not say enough about its session.
    Unknown,
    /// Shells are not sessions of the last run.
    Passed,
    Adopted,
}
