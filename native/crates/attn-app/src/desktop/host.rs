use attn_protocol::{OutpostInfo, Session};

use crate::machine::Machines;
use attn_ui::Tokens;
use attn_ui::blocks::HeaderPiece;
use rune::{Color, El};

use super::fit::Widths;

pub(crate) fn name(session: &Session, machines: &Machines) -> Option<String> {
    machines.away(session.host.as_deref())
}

pub(crate) fn outpost_of(session: &Session, outposts: &[OutpostInfo]) -> Option<String> {
    let host = session.host.as_deref().filter(|h| !h.is_empty())?;
    Some(outpost_name(host, outposts))
}

pub(crate) fn outpost_name(host: &str, outposts: &[OutpostInfo]) -> String {
    outposts
        .iter()
        .find(|o| o.id == host)
        .map_or(host, |o| o.name.as_str())
        .to_owned()
}

pub(super) fn piece(leaf: &str, name: &str, cut: bool, t: &Tokens) -> El {
    let ink = t.text_secondary;
    let face = if cut {
        HeaderPiece::new().state_cut(name.to_owned(), ink)
    } else {
        HeaderPiece::new().state(name.to_owned(), ink)
    };
    let piece = face
        .build(t)
        .key(format!("tile.{leaf}.host"))
        .label(name.to_owned());
    if cut { piece.shrink() } else { piece }
}

pub(super) fn widths(name: &str) -> Widths {
    Widths {
        full: HeaderPiece::new()
            .state(name.to_owned(), Color::TRANSPARENT)
            .width(),
        short: None,
        icon: None,
    }
}
