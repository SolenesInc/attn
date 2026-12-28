use rune::{El, row};

use crate::Tokens;
use crate::system::{Space, Type, door, struck_dot, words};

/// The strip under a terminal or a module's screen that says what its machine is up to, read as
/// `label`: each of `said`, keyed, on one line, the last ones giving way first. It is filled
/// with the warning color while the machine `is_away`: nothing a person does in the tile arrives.
pub fn machine_status(
    key: impl Into<String>,
    label: impl Into<String>,
    said: Vec<(String, String)>,
    is_away: bool,
    t: &Tokens,
) -> El {
    let (ground, ink) = if is_away {
        (t.warning, crate::ink_on(t.warning, t))
    } else {
        (t.bg_panel, t.text_secondary)
    };
    let strip = row()
        .key(key.into())
        .role("status")
        .label(label.into())
        .w_full()
        .items_center()
        .fill(ground)
        .children(is_away.then(|| struck_dot(ink, ink)))
        .children(said.into_iter().map(|(key, said)| {
            words(said.clone(), Type::Small, ink)
                .key(key)
                .label(said)
                .single_line()
                .truncate()
        }));
    door::gap(door::inset(strip, Space::S8, Space::S4), Space::S12)
}
