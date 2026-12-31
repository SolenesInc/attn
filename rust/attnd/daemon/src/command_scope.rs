//! What a command may name, for the scope that each feature registers beside its commands.

use attn_rt::golang::quote;
use attn_rt::receive::Denied;

use crate::prelude::*;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

#[methods]
impl Daemon {
    pub async fn session_profile_owner(&self, id: &str) -> String {
        let id = id.trim();
        if id.is_empty() {
            return String::new();
        }
        self.store
            .session_profile_id(id)
            .await
            .unwrap_or_default()
            .into_inner()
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
            Ok(owner) if owner.is_empty() || owner.as_str() == selected => Ok(()),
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
        match self
            .store
            .across_profiles("checks which profile owns the desktop to refuse cross-profile access")
            .get_desktop(desktop)
            .await
        {
            Ok(found) if !found.profile_id.is_empty() && found.profile_id.as_str() != selected => {
                Err(Denied {
                    reason: format!(
                        "desktop {desktop} belongs to profile {}, not profile {}",
                        quote(found.profile_id.as_str()),
                        quote(selected)
                    ),
                    refusal: None,
                })
            }
            _ => Ok(()),
        }
    }
}
