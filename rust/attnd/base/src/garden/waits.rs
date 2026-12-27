/// Whether to take for granted that a closed tender can come back.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Scrutiny {
    PresumeReturn,
    VerifyReturn,
}
