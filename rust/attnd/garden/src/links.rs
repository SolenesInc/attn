use std::sync::Arc;

use attn_foundation::who::Actor;
use attn_garden::garden::events::{EDGE_LINKED, EDGE_UNLINKED, EdgePayload};
use attn_garden::garden::{link, parse_edge_kind, unlink, validate_id};
use attn_protocol::go_values::{EDGE_PART_OF, REFUSAL_CONFLICT};
use attn_protocol::{SeedLinkResult, SessionID};

use crate::error::failure;
use crate::prelude::*;
use attnd_base::garden::error::{Result, refuse};
use attnd_base::garden::log::{SeedChange, actor_text};
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

const ATTEMPTS: usize = 3;

/// An edge to add between two seeds, or to take away.
#[derive(Debug, Clone, Default)]
pub struct EdgeAsked {
    pub from: String,
    pub kind: String,
    pub to: String,
    pub unlink: bool,
    pub profile: String,
    pub session: String,
}

#[methods]
impl Daemon {
    pub async fn seed_link(
        self: &Arc<Self>,
        asked: &EdgeAsked,
        by: Option<&Actor>,
    ) -> Result<SeedLinkResult> {
        let verb = if asked.unlink { "unlink" } else { "link" };
        self.change_edge(asked, verb, by)
            .await
            .map_err(failure(verb))
    }

    async fn change_edge(
        self: &Arc<Self>,
        asked: &EdgeAsked,
        verb: &str,
        by: Option<&Actor>,
    ) -> Result<SeedLinkResult> {
        let kind = parse_edge_kind(&asked.kind)?;
        let (from, to) = (asked.from.trim(), asked.to.trim());
        validate_id(from)?;
        validate_id(to)?;
        let joins_plot = !asked.unlink && kind == EDGE_PART_OF;
        let mut _numbering = None;
        if joins_plot {
            _numbering = Some(self.garden.check_ids.lock().await);
        }
        for _ in 0..ATTEMPTS {
            let read = self.read_garden(&asked.profile).await?;
            let next = match asked.unlink {
                true => Some(unlink(read.seeds(), from, kind, to)?),
                false => link(read.seeds(), from, kind, to)?,
            };
            let Some(mut next) = next else {
                let seed = read.plots().seed(from).cloned().unwrap_or_default();
                return Ok(SeedLinkResult {
                    changed: false,
                    seed: self.seed_with_body(&read, &seed, read.stamp(from)).await,
                });
            };
            if joins_plot {
                next.bed_id.clear();
            }
            let event = if asked.unlink {
                EDGE_UNLINKED
            } else {
                EDGE_LINKED
            };
            let session = SessionID::from(asked.session.trim());
            let payload = EdgePayload {
                edge_kind: kind.into(),
                target_seed_id: to.into(),
                caused_by_session_id: session.clone(),
                caused_by: actor_text(by),
            };
            let change = SeedChange {
                author: by.cloned(),
                cause: session,
                events: vec![event.occur(&next.id, &payload)?.into()],
                ..SeedChange::default()
            };
            let written = {
                let roles = self.lock_garden_roles().await;
                let rev = read.stamp(&next.id).rev;
                match self.write_seed_change(&next, rev, &change).await {
                    Ok(written) => {
                        let discarded = self.discard_all_ineligible_bells(&roles).await;
                        discarded.map(|()| written)
                    }
                    Err(err) => Err(err),
                }
            };
            match written {
                Ok(written) => {
                    return Ok(SeedLinkResult {
                        changed: true,
                        seed: self.seed_wire(&next, written.stamp).await,
                    });
                }
                Err(err) if err.is_conflict() => {}
                Err(err) => return Err(err),
            }
        }
        refuse(
            REFUSAL_CONFLICT,
            format!(
                "{from} was rewritten under all {ATTEMPTS} attempts to {verb} it; read it again with `{{attn seed show {from}}}` and decide from what it says now"
            ),
        )
    }
}
