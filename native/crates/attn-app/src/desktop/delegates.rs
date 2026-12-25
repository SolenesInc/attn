use attn_client::Facts;
use attn_protocol::Session;
use attn_ui::Tokens;
use attn_ui::blocks::HeaderPiece;
use rune::{Color, El};

use super::fit::Widths;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Delegates {
    routing: String,
    source: String,
}

pub(crate) fn of(session: &Session, facts: &Facts) -> Option<Delegates> {
    if !crate::routing::shown(facts) || session.agent == "shell" {
        return None;
    }
    let (routing, source) = crate::routing::effective(session, facts);
    (!crate::routing::stays(&routing, session, facts)).then(|| Delegates {
        routing,
        source: source.said(),
    })
}

pub(super) fn piece(leaf: &str, delegates: &Delegates, t: &Tokens) -> El {
    face(delegates, t.text_secondary)
        .build(t)
        .key(format!("tile.{leaf}.routing"))
        .label(format!(
            "Delegates to {}, {}",
            delegates.routing, delegates.source
        ))
}

pub(super) fn widths(delegates: &Delegates) -> Widths {
    Widths {
        full: face(delegates, Color::TRANSPARENT).width(),
        short: None,
        icon: None,
    }
}

fn face(delegates: &Delegates, ink: Color) -> HeaderPiece {
    HeaderPiece::new().state(format!("delegates → {}", delegates.routing), ink)
}
