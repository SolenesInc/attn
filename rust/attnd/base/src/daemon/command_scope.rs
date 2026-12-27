use attn_rt::golang::quote;
use attn_rt::receive::Denied;

use attnd_macros::methods;
use attnd_state::daemon::Daemon;

#[methods]
impl Daemon {
    pub async fn require_client_profile(
        &self,
        selected: &str,
        requested: &str,
    ) -> Result<(), Denied> {
        let requested = requested.trim();
        if requested.is_empty() || requested == selected {
            return Ok(());
        }
        let profiles = self.store.list_profiles(false).await.unwrap_or_default();
        if profiles.iter().any(|profile| {
            profile.id == selected && profile.name.to_lowercase() == requested.to_lowercase()
        }) {
            return Ok(());
        }
        Err(Denied {
            reason: format!(
                "request targets profile {}; client belongs to profile {}",
                quote(requested),
                quote(selected)
            ),
            refusal: None,
        })
    }
}
