use rune::{El, IconSource, col, row};

use crate::Tokens;
use crate::system::{Radius, Said, Space, Type, door, words};

/// The width of a setup's lines, as the a3 prototype draws its buttons and fields.
const LINES_WIDE: f32 = 300.0;
/// The side of the tile a provider's mark stands in, and of the mark in it, as the prototype
/// draws them.
const TILE: f32 = 56.0;
const TILE_MARK: f32 = 28.0;

/// What a provider needs before its models run, and the one thing to do next: its mark, its
/// name, how it stands, and the lines under them, such as a button or Cancel. A picker's pane and
/// Settings → Agents show it.
pub struct Setup {
    key: String,
    mark: Option<IconSource>,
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

    /// A line under the name, as wide as the others: a button, or a row of them.
    pub fn line(mut self, line: impl Into<El>) -> Self {
        self.lines.push(line.into());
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
        let hero = door::gap(row().items_center(), Space::S12).children(
            self.mark
                .map(|mark| tile(mark, format!("{}.mark", self.key))),
        );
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
        let head_key = format!("{}.head", self.key);
        door::gap(
            col().grow(1.0).w_full().items_center().justify_center(),
            Space::S16,
        )
        .key(self.key)
        .role("group")
        .label(self.name.text())
        .child(
            door::gap(col().items_center(), Space::S0)
                .key(head_key)
                .child(hero)
                .child(head),
        )
        .child(lines)
    }
}

/// A terminal a setup runs in, filling its pane: a header bar naming the command it runs and the
/// machine it runs on, a padded viewport over `screen`, and an optional footer hint.
pub struct SetupTerminal {
    key: String,
    command: Said,
    machine: Said,
    screen: El,
    ground: Option<rune::Color>,
    focused: bool,
    hint: Option<Said>,
    inset: bool,
}

impl SetupTerminal {
    pub fn new(
        key: impl Into<String>,
        command: impl Into<Said>,
        machine: impl Into<Said>,
        screen: El,
    ) -> SetupTerminal {
        SetupTerminal {
            key: key.into(),
            command: command.into(),
            machine: machine.into(),
            screen,
            ground: None,
            focused: false,
            hint: None,
            inset: false,
        }
    }

    pub fn ground(mut self, color: rune::Color) -> Self {
        self.ground = Some(color);
        self
    }

    pub fn focused(mut self, focused: bool) -> Self {
        self.focused = focused;
        self
    }

    pub fn hint(mut self, hint: impl Into<Said>) -> Self {
        self.hint = Some(hint.into());
        self
    }

    pub fn inset(mut self, inset: bool) -> Self {
        self.inset = inset;
        self
    }

    pub fn build(self, t: &Tokens) -> El {
        let key = self.key;
        let bar = door::gap(row().w_full().items_center(), Space::S8)
            .child(
                door::icon_at(&crate::icon::TERMINAL, 13.0)
                    .color(t.text_tertiary)
                    .a11y_hidden(),
            )
            .child(
                words(self.command, Type::Mono, t.text_secondary)
                    .key(format!("{key}.command"))
                    .single_line()
                    .truncate()
                    .grow(1.0)
                    .shrink_by(crate::system::FIRST_TO_SHRINK)
                    .min_w(0.0),
            )
            .child(
                crate::system::dot(
                    t.success,
                    crate::system::DotShape::Filled,
                    crate::system::DotSize::Small,
                )
                .a11y_hidden(),
            )
            .child(
                words(self.machine, Type::Mono, t.text_secondary)
                    .key(format!("{key}.machine"))
                    .single_line()
                    .truncate()
                    .shrink()
                    .min_w(0.0)
                    .max_w_frac(0.5),
            );
        let bar = door::inset(bar, Space::S12, Space::S8)
            .fill(t.bg_panel)
            .border_sides([0.0, 0.0, 1.0, 0.0], t.border_subtle)
            .border_layout();
        let ground = self.ground.unwrap_or(t.bg_tile);
        let viewport = door::inset(
            col()
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .fill(ground)
                .child(self.screen.w_full().grow(1.0).min_h(0.0)),
            Space::S12,
            Space::S8,
        );
        let footer = self.hint.map(|hint| {
            let line = words(hint, Type::Small, t.text_tertiary)
                .key(format!("{key}.hint"))
                .single_line()
                .truncate()
                .min_w(0.0);
            door::rule_above(
                door::inset(
                    row().w_full().items_center().child(line),
                    Space::S12,
                    Space::S4,
                )
                .fill(t.bg_panel),
                t.border_subtle,
            )
        });
        let edge = if self.focused {
            t.border_focus
        } else {
            t.border
        };
        let inner = door::clip_inside_corner(
            col()
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .child(bar)
                .child(viewport)
                .children(footer),
            Radius::Card,
        );
        let framed = door::corner(
            door::inside_edge(
                col()
                    .key(format!("{key}.frame"))
                    .w_full()
                    .grow(1.0)
                    .min_h(0.0)
                    .border(1.0, edge)
                    .child(inner),
            ),
            Radius::Card,
        );
        let root = col().key(key).w_full().grow(1.0).min_h(0.0).child(framed);
        if self.inset {
            door::inset(root, Space::S12, Space::S12)
        } else {
            root
        }
    }
}
