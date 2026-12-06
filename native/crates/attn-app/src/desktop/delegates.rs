//! The header's mark of where an agent's delegations go, while they leave the caller's machine.

use attn_client::Facts;
use attn_protocol::Session;
use attn_ui::Tokens;
use attn_ui::blocks::HeaderPiece;
use rune::{Color, El};

use super::fit::{Level, Widths};

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Delegates {
    routing: String,
    source: String,
}

/// Where `session`'s delegations go, when routing shows and they go anywhere but here.
pub(crate) fn of(session: &Session, facts: &Facts) -> Option<Delegates> {
    if !crate::routing::shown(facts) || session.agent == "shell" {
        return None;
    }
    let (routing, source) = crate::routing::effective(session, facts);
    (!crate::routing::same(&routing, crate::routing::HERE)).then(|| Delegates {
        routing,
        source: source.said(),
    })
}

/// "delegates → linux", or at `Level::Short` "→ linux".
pub(super) fn piece(leaf: &str, delegates: &Delegates, level: Level, t: &Tokens) -> El {
    face(delegates, level, t.text_secondary)
        .build(t)
        .key(format!("tile.{leaf}.routing"))
        .label(format!(
            "Delegates to {}, {}",
            delegates.routing, delegates.source
        ))
}

pub(super) fn widths(delegates: &Delegates) -> Widths {
    let at = |level| face(delegates, level, Color::TRANSPARENT).width();
    Widths {
        full: at(Level::Full),
        short: Some(at(Level::Short)),
        icon: None,
    }
}

fn face(delegates: &Delegates, level: Level, ink: Color) -> HeaderPiece {
    let shown = match level {
        Level::Short => format!("→ {}", delegates.routing),
        _ => format!("delegates → {}", delegates.routing),
    };
    HeaderPiece::new().state(shown, ink)
}
