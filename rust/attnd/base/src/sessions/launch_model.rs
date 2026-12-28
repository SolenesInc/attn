use attn_harness::harness::Kind;

/// Where a session is to run, which decides the models it can run on.
#[derive(Clone, Debug)]
pub struct LaunchTarget {
    pub host: String,
    pub profile: String,
    pub harness: String,
    pub kind: Kind,
}
