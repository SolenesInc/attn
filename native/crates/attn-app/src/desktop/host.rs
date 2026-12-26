use attn_protocol::{OutpostInfo, Session};

use crate::machine::Machines;
use attn_ui::Tokens;
use attn_ui::blocks::HeaderPiece;
use rune::{Color, El};

use super::fit::{Level, Widths};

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

fn face(leaf: &str, name: &str, offline: bool, level: Level, ink: Color) -> HeaderPiece {
    let full = level == Level::Full;
    let face = HeaderPiece::new();
    let face = if full {
        face.mark(&attn_ui::icon::MACHINE, ink)
    } else {
        face
    };
    let face = face.words_keyed(format!("tile.{leaf}.host.name"), name.to_owned(), ink, None);
    if full && offline {
        face.words("offline", ink)
    } else {
        face
    }
}

pub(super) fn piece(leaf: &str, name: &str, offline: bool, level: Level, t: &Tokens) -> El {
    let ink = if offline { t.warning } else { t.text_tertiary };
    face(leaf, name, offline, level, ink)
        .build(t)
        .key(format!("tile.{leaf}.host"))
        .label(name.to_owned())
        .shrink()
}

pub(super) fn widths(name: &str, offline: bool) -> Widths {
    let at = |level| face("", name, offline, level, Color::TRANSPARENT).width();
    Widths {
        full: at(Level::Full),
        short: Some(at(Level::Short)),
        icon: None,
    }
}
