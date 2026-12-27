#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DocBacking {
    Local {
        root: String,
        rel: String,
        abs: String,
        notebook: bool,
    },
    Remote {
        profile_id: String,
        host: String,
        path: String,
    },
    Seed {
        profile_id: String,
        seed_id: String,
        author: Option<attn_foundation::who::Actor>,
    },
}
