use std::sync::LazyLock;

use attn_protocol::{ProfileID, ProfileRef};
use attn_rt::golang::quote;
use attn_rt::receive::Denied;

use attnd_macros::methods;
use attnd_state::daemon::Daemon;

pub fn profile_asked(named: &Option<ProfileRef>) -> &ProfileRef {
    static NONE: LazyLock<ProfileRef> = LazyLock::new(ProfileRef::default);
    named.as_ref().unwrap_or(&NONE)
}

pub fn profile_named_by_home(named: &ProfileRef) -> ProfileID {
    ProfileID::new(named.as_str())
}

#[methods]
impl Daemon {
    pub async fn require_client_profile_id(
        &self,
        selected: &str,
        requested: &ProfileID,
    ) -> Result<(), Denied> {
        self.require_client_profile(selected, &ProfileRef::new(requested.as_str()))
            .await
    }

    pub async fn require_client_profile(
        &self,
        selected: &str,
        requested: &ProfileRef,
    ) -> Result<(), Denied> {
        let requested = requested.as_str().trim();
        if requested.is_empty() || requested == selected {
            return Ok(());
        }
        let profiles = self.store.list_profiles(false).await.unwrap_or_default();
        if profiles.iter().any(|profile| {
            profile.id.as_str() == selected
                && profile.name.to_lowercase() == requested.to_lowercase()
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
