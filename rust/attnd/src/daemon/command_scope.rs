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
        if self.terminals.has_move_check_session(id) {
            return Ok(());
        }
        let mut owner = self.session_profile_owner(id).await;
        if owner.is_empty()
            && !id.trim().is_empty()
            && let Ok(named) = self.resolve_session(id, "").await
        {
            owner = named.profile;
        }
        if owner.is_empty() || owner == selected {
            Ok(())
        } else {
            Err(Denied {
                reason: format!("session {} belongs to another profile", id.trim()),
                refusal: None,
            })
        }
    }

    pub async fn require_terminal_in_profile(
        &self,
        selected: &str,
        terminal: &str,
    ) -> Result<(), Denied> {
        let terminal = terminal.trim();
        if terminal.is_empty() || self.terminals.is_move_check(terminal) {
            return Ok(());
        }
        let session = match self.terminals.owner(terminal) {
            Some(session) => session,
            None => self.session_in_terminal(terminal).await,
        };
        let session = match session.is_empty() {
            true => terminal.to_string(),
            false => session,
        };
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
            refusal: None,
        })
    }

    pub async fn require_tile_in_profile(&self, selected: &str, tile: &str) -> Result<(), Denied> {
        let tile = tile.trim();
        if tile.is_empty() || selected.is_empty() {
            return Ok(());
        }
        let denied = |reason: String| {
            Err(Denied {
                reason,
                refusal: None,
            })
        };
        match self.store.tile_profile_id(tile).await {
            Ok(owner) if owner.is_empty() || owner == selected => Ok(()),
            Ok(_) => denied(format!("tile {tile} belongs to another profile")),
            Err(err) => denied(err.to_string()),
        }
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
                    refusal: None,
                })
            }
            _ => Ok(()),
        }
    }
}
