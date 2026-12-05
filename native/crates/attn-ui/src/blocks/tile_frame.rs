use rune::{Color, El, col};

use crate::system::{Space, door};

/// The desktop's tile area, which draws nothing past its box while a row of tiles slides
/// through it.
pub fn tile_area(area: El) -> El {
    door::clip(area)
}

/// The tile area of island tiles, set `inset` in from its edges on `ground`.
pub fn island_area(area: El, inset: f32, ground: Color) -> El {
    door::padded(col().w_full().grow(1.0).min_w(0.0).min_h(0.0), inset)
        .fill(ground)
        .child(area)
}

/// A terminal's grid in an island tile, set in from the tile's rounded edge on `ground`, the
/// terminal's own background: on the left as far as an agent header's state dot, and less on
/// the right and at the foot, where the grid's last column and row already leave room.
pub fn island_terminal(body: El, ground: Color) -> El {
    let ground = col().w_full().grow(1.0).min_h(0.0).fill(ground);
    door::sides(
        door::rows(ground, Space::S0, Space::S6),
        Space::S8,
        Space::S4,
    )
    .child(body)
}

/// A tile's header and body, which draw nothing past the tile.
pub fn tile_content(content: El) -> El {
    door::clip(content)
}
