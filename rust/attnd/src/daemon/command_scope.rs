//! What a command may name, for the scope that each feature registers beside its commands.

use attn_rt::golang::quote;
use attn_rt::receive::Denied;

use super::Daemon;

impl Daemon {
    pub async fn session_profile_owner(&self, id: &str) -> String {
        let id = id.trim();
        if id.is_empty() {
            return String::new();
        }
        self.store.session_profile_id(id).await.unwrap_or_default()
    }

    pub async fn require_session_in_profile(&self, selected: &str, id: &str) -> Result<(), Denied> {
        let owner = self.session_profile_owner(id).await;
        if owner.is_empty() || owner == selected {
            Ok(())
        } else {
            Err(Denied {
                reason: format!("session {} belongs to another profile", id.trim()),
            })
        }
    }

    pub async fn require_terminal_in_profile(
        &self,
        selected: &str,
        terminal: &str,
    ) -> Result<(), Denied> {
        let terminal = terminal.trim();
        if terminal.is_empty() {
            return Ok(());
        }
        let session = self
            .terminals
            .showing(terminal)
            .unwrap_or_else(|| terminal.to_string());
        self.require_session_in_profile(selected, &session).await
    }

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
        })
    }

    pub async fn require_desktop_in_profile(
        &self,
        selected: &str,
        desktop: &str,
    ) -> Result<(), Denied> {
        let desktop = desktop.trim();
        if desktop.is_empty() {
            return Ok(());
        }
        match self.store.get_desktop(desktop).await {
            Ok(found) if !found.profile_id.is_empty() && found.profile_id != selected => {
                Err(Denied {
                    reason: format!(
                        "desktop {desktop} belongs to profile {}, not profile {}",
                        quote(&found.profile_id),
                        quote(selected)
                    ),
                })
            }
            _ => Ok(()),
        }
    }
}
