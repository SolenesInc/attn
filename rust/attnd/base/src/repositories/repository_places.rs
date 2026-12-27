use attn_git::git::Identity;
use attn_store::RepositoryChoice;

/// The repository that a delegation names, and where it goes.
pub struct NamedRepository {
    pub identity: String,
    pub host: String,
    pub pinned: bool,
}

/// The machine that the repository is pinned to.
pub fn pin_of(choices: &[RepositoryChoice], id: &Identity) -> Option<String> {
    let id = id.to_string();
    let pin = choices
        .iter()
        .find(|choice| choice.pinned && choice.identity == id);
    pin.map(|choice| choice.host.clone())
}
