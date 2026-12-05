use rune::{El, IconSource, col, el, row};

use crate::Tokens;
use crate::system::{Radius, Said, Space, Type, door, words};

/// The width of a setup's lines, as the a3 prototype draws its buttons and fields.
const LINES_WIDE: f32 = 300.0;
/// The side of the tile a provider's mark stands in, and of the mark in it, as the prototype
/// draws them.
const TILE: f32 = 56.0;
const TILE_MARK: f32 = 28.0;
/// The browser beside the mark while a sign-in waits on its page: the dashes between them.
const DASHES: usize = 6;
const DASH: f32 = 4.0;

/// What a provider needs before its models run, and the one thing to do next: its mark, its
/// name, how it stands, and the lines under them, such as a button, a field for what the page
/// gives back, or Cancel. A picker's pane and Settings → Agents show it.
pub struct Setup {
    key: String,
    mark: Option<IconSource>,
    toward: Option<IconSource>,
    name: Said,
    said: Said,
    lines: Vec<El>,
}

impl Setup {
    /// The setup keyed `key` of the provider `name`, keyed `{key}.name`, standing as `said`
    /// says, keyed `{key}.said`.
    pub fn new(key: impl Into<String>, name: impl Into<Said>, said: impl Into<Said>) -> Setup {
        Setup {
            key: key.into(),
            mark: None,
            toward: None,
            name: name.into(),
            said: said.into(),
            lines: Vec::new(),
        }
    }

    /// The provider's mark, in its tile above its name.
    pub fn mark(mut self, mark: impl Into<IconSource>) -> Self {
        self.mark = Some(mark.into());
        self
    }

    /// Where the setup goes on outside attn, such as the browser a sign-in page opened in,
    /// drawn beside the mark.
    pub fn toward(mut self, toward: impl Into<IconSource>) -> Self {
        self.toward = Some(toward.into());
        self
    }

    /// A line under the name, as wide as the others: a button, a field, or a row of them.
    pub fn line(mut self, line: impl Into<El>) -> Self {
        self.lines.push(line.into());
        self
    }

    /// Lines under the name, after those before them.
    pub fn lines(mut self, lines: impl IntoIterator<Item = El>) -> Self {
        self.lines.extend(lines);
        self
    }

    pub fn build(self, t: &Tokens) -> El {
        let tile = |icon: IconSource, key: String| {
            let mark = door::icon_at(icon, TILE_MARK).color(t.text_primary);
            door::corner(
                row()
                    .key(key)
                    .size(TILE, TILE)
                    .center()
                    .fill(t.bg_elevated)
                    .border(1.0, t.border_subtle)
                    .child(mark),
                Radius::Panel,
            )
        };
        let dashes = || {
            door::gap(row().items_center(), Space::S6)
                .a11y_hidden()
                .children((0..DASHES).map(|_| el().w(DASH).h(2.0).fill(t.accent)))
        };
        let hero = door::gap(row().items_center(), Space::S12)
            .children(
                self.mark
                    .map(|mark| tile(mark, format!("{}.mark", self.key))),
            )
            .children(self.toward.map(|toward| {
                door::gap(row().items_center(), Space::S12)
                    .child(dashes())
                    .child(tile(toward, format!("{}.toward", self.key)))
            }));
        let name = words(self.name.clone(), Type::Heading, t.text_primary)
            .key(format!("{}.name", self.key));
        let said = words(self.said, Type::Body, t.text_secondary)
            .key(format!("{}.said", self.key))
            .wrap()
            .max_w(LINES_WIDE);
        let lines = door::gap(col().w(LINES_WIDE).items_stretch(), Space::S8)
            .key(format!("{}.lines", self.key))
            .children(self.lines.into_iter().map(|line| line.w_full()));
        let head = door::gap(col().items_center(), Space::S4)
            .child(door::above(name, Space::S12))
            .child(said);
        door::gap(
            col().grow(1.0).w_full().items_center().justify_center(),
            Space::S16,
        )
        .key(self.key)
        .role("group")
        .label(self.name.text())
        .child(
            door::gap(col().items_center(), Space::S0)
                .child(hero)
                .child(head),
        )
        .child(lines)
    }
}

/// A terminal a setup runs in, filling its pane: a title bar naming the command it runs and the
/// machine it runs on, over the terminal `screen`.
pub fn setup_terminal(
    key: impl Into<String>,
    command: impl Into<Said>,
    machine: impl Into<Said>,
    screen: El,
    t: &Tokens,
) -> El {
    let key = key.into();
    let bar = door::gap(row().w_full().items_center(), Space::S8)
        .child(door::icon_at(&crate::icon::TERMINAL, 13.0).color(t.text_tertiary))
        .child(
            words(command, Type::Mono, t.text_secondary)
                .key(format!("{key}.command"))
                .single_line()
                .truncate()
                .grow(1.0)
                .min_w(0.0),
        )
        .child(crate::system::dot(
            t.success,
            crate::system::DotShape::Filled,
            crate::system::DotSize::Small,
        ))
        .child(words(machine, Type::Mono, t.text_secondary).key(format!("{key}.machine")));
    let bar = door::inset(bar, Space::S12, Space::S8)
        .fill(t.bg_elevated)
        .border_sides([0.0, 0.0, 1.0, 0.0], t.border_subtle);
    let framed = door::clip_corner(
        col()
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .border(1.0, t.border_subtle)
            .child(bar)
            .child(screen.w_full().grow(1.0).min_h(0.0)),
        Radius::Card,
    );
    door::inset(
        col().key(key).w_full().h_full().child(framed),
        Space::S12,
        Space::S12,
    )
}
