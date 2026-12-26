use rune::{Color, El, col, row};

use crate::Tokens;
use crate::system::{
    DotShape, DotSize, IconSize, Radius, Size, Space, TextInput, Type, door, dot, focus, icon,
    keys_hint, words,
};

/// An agent's header: its headline, and the subline drawn up into the headline's foot, as design
/// A on s-1kgw4h sets them.
const AGENT_HEADLINE: f32 = 26.0;
const SUBLINE: f32 = 16.0;
const SUBLINE_PULL: f32 = 2.0;
/// The one line of a header folded in an accordion stack.
const FOLDED_LINE: f32 = 30.0;
/// A document's or a browser's header: a compact control and the room above and below it.
const TILE_HEADLINE: f32 = 36.0;
/// The line that closes a header off from the tile's body.
const RULE: f32 = 1.0;

/// The header across the top of a tile: an agent's, two lines that each start with what it is
/// and end with facts about it, or a document's or a browser's, with its title and its actions.
pub struct TileHeader {
    key: String,
    agent: bool,
    leading: f32,
    mark: Option<El>,
    before: Vec<El>,
    title: Option<El>,
    beside_title: Option<El>,
    hover: Vec<El>,
    hover_ground: Color,
    hover_over_title: bool,
    facts: Vec<El>,
    signals: Vec<El>,
    items: Vec<El>,
    subline: Option<Subline>,
    track: Option<El>,
    folded: bool,
}

struct Subline {
    key: String,
    about: Vec<El>,
    facts: Vec<El>,
    opacity: f32,
}

impl TileHeader {
    /// An agent's header, keyed `key`.
    pub fn agent(key: impl Into<String>) -> TileHeader {
        TileHeader::new(key, true)
    }

    /// A document's or a browser's header, keyed `key`.
    pub fn tile(key: impl Into<String>) -> TileHeader {
        TileHeader::new(key, false)
    }

    fn new(key: impl Into<String>, agent: bool) -> TileHeader {
        TileHeader {
            key: key.into(),
            agent,
            leading: 0.0,
            mark: None,
            before: Vec::new(),
            title: None,
            beside_title: None,
            hover: Vec::new(),
            hover_ground: Color::TRANSPARENT,
            hover_over_title: false,
            facts: Vec::new(),
            signals: Vec::new(),
            items: Vec::new(),
            subline: None,
            track: None,
            folded: false,
        }
    }

    /// How tall a header stands, its rule included: an agent's or a document's.
    pub fn height(agent: bool) -> f32 {
        if agent {
            if let Some(height) = super::proto_height() {
                return height;
            }
            AGENT_HEADLINE + SUBLINE - SUBLINE_PULL + RULE
        } else {
            TILE_HEADLINE + RULE
        }
    }

    /// How tall a folded header's one line stands.
    pub fn folded_height() -> f32 {
        FOLDED_LINE
    }

    /// A header folded to its one line, as a tile folded in an accordion stack shows it: the
    /// line fills whatever height the tile has, with no rule under it.
    pub fn folded(mut self) -> Self {
        self.folded = true;
        self
    }

    /// The room each line of an agent's header leaves its parts in a tile `width` wide, past the
    /// insets and the state's dot.
    pub fn agent_room(width: f32) -> f32 {
        width - subline_start() - AGENT_INSET
    }

    /// How many actions fit a document's or a browser's header `width` wide, with `before`
    /// controls before its title and the title kept `title` wide.
    pub fn actions_that_fit(width: f32, before: usize, title: f32) -> usize {
        let step = Size::Compact.height() + Space::S2.pt();
        let gaps = 2.0 * Space::S8.pt() - 2.0 * Space::S2.pt();
        let taken = TILE_START.pt() + TILE_END.pt() + before as f32 * step + gaps + title;
        ((width - taken) / step).max(0.0) as usize
    }

    /// The room between two facts at the end of an agent's line, the widest gap a line has.
    pub fn fact_gap() -> f32 {
        FACT_GAP
    }

    /// Room at the header's start for what the window draws there, such as its own buttons in
    /// a tile that fills a window.
    pub fn leading(mut self, points: f32) -> Self {
        self.leading = points;
        self
    }

    /// The agent's state, as a dot before its name.
    pub fn mark(mut self, mark: El) -> Self {
        self.mark = Some(mark);
        self
    }

    /// Controls before the title, close together, such as a browser's Back, Forward and favorite.
    pub fn before_title(mut self, controls: Vec<El>) -> Self {
        self.before = controls;
        self
    }

    /// The tile's name in `ink`, cut short with an ellipsis where the header runs out of room.
    pub fn title(mut self, said: impl Into<String>, ink: Color) -> Self {
        let title = words(said.into(), Type::Name, ink).single_line().truncate();
        self.title = Some(if self.agent {
            title.shrink().min_w(0.0)
        } else {
            title.grow(1.0)
        });
        self
    }

    /// What stands right after an agent's name, such as its role.
    pub fn beside_title(mut self, piece: El) -> Self {
        self.beside_title = Some(piece);
        self
    }

    /// Quiet facts at the end of an agent's headline, such as its machine.
    pub fn facts(mut self, facts: Vec<El>) -> Self {
        self.facts = facts;
        self
    }

    /// The chips that ask for the person, at the very end of an agent's headline.
    pub fn signals(mut self, signals: Vec<El>) -> Self {
        self.signals = signals;
        self
    }

    /// What stands in the title's place and takes its room, such as a browser's address.
    pub fn title_control(mut self, control: impl Into<El>) -> Self {
        self.title = Some(control.into().grow(1.0).min_w(0.0));
        self
    }

    /// A field in the title's place that the title is edited in, such as a browser's address:
    /// compact, its value in `Mono`, taking the title's room. `end` stands inside the field after
    /// its text, such as a browser's New tab, [`Size::Small`] so it fits the field's edge.
    pub fn title_field(self, input: TextInput, end: Option<El>, t: &Tokens) -> Self {
        let size = Size::Compact;
        let field = door::line(input.plain(), Type::Mono)
            .width(None)
            .height(size.height())
            .build(crate::system::kit(t))
            .grow(1.0)
            .min_w(0.0);
        let after = if end.is_some() {
            Space::S2
        } else {
            size.inset()
        };
        let frame = row()
            .w_full()
            .h(size.height())
            .items_center()
            .fill(t.bg_input)
            .border(1.0, t.border)
            .child(field)
            .children(end);
        let frame = door::corner(door::sides(frame, size.inset(), after), Radius::Control);
        self.title_control(focus::ring_within(
            frame.hover(crate::system::layers::hover_layer(t.bg_input, t)),
            t,
        ))
    }

    /// Controls shown at the end of the title's room while the pointer is on the header, on
    /// `ground` so the title they cover does not show through.
    pub fn hover(mut self, controls: Vec<El>, ground: Color) -> Self {
        self.hover = controls;
        self.hover_ground = ground;
        self
    }

    /// Moves the hover controls onto the title itself, clear of what stands beside it, for a
    /// headline with less than [`TileHeader::hover_room`] left over.
    pub fn hover_over_title(mut self, over: bool) -> Self {
        self.hover_over_title = over;
        self
    }

    /// The room `controls` hover controls take between an agent's title and its facts.
    pub fn hover_room(controls: usize) -> f32 {
        let gaps = Space::S2.pt() * controls.saturating_sub(1) as f32;
        Size::Small.height() * controls as f32 + gaps + Space::S4.pt()
    }

    /// The least a title stands wide with `controls` hover controls over it, which also reach
    /// back over the state's dot and the inset before it.
    pub fn title_under_hover(controls: usize) -> f32 {
        (Size::Small.height() * controls as f32 - subline_start()).max(0.0)
    }

    /// The room an agent's headline has left in `room` once its title, `beside` it, its facts and
    /// its signals stand at these widths.
    pub fn spare_room(room: f32, title: f32, beside: f32, facts: &[f32], signals: &[f32]) -> f32 {
        let group = |widths: &[f32], gap: f32| match widths.len() {
            0 => 0.0,
            n => widths.iter().sum::<f32>() + gap * (n - 1) as f32 + Space::S8.pt(),
        };
        room - title
            - Space::S6.pt()
            - beside
            - group(facts, FACT_GAP)
            - group(signals, Space::S6.pt())
    }

    /// A chip or a control after the title, such as a turn settling.
    pub fn push(mut self, item: impl Into<El>) -> Self {
        self.items.push(item.into());
        self
    }

    pub fn push_all(mut self, items: impl IntoIterator<Item = El>) -> Self {
        self.items.extend(items);
        self
    }

    /// The header's own actions at its end, such as Pop out and Close, close together.
    pub fn actions(mut self, actions: Vec<El>) -> Self {
        if !actions.is_empty() {
            self.items
                .push(door::gap(row().items_center(), Space::S2).children(actions));
        }
        self
    }

    /// The agent's second line keyed `key`, at `opacity`: what it is about from the title's
    /// start, cut short where the line runs out of room, and its `facts` at the line's end.
    pub fn subline(
        mut self,
        key: impl Into<String>,
        about: Vec<El>,
        facts: Vec<El>,
        opacity: f32,
    ) -> Self {
        self.subline = Some(Subline {
            key: key.into(),
            about,
            facts,
            opacity,
        });
        self
    }

    /// A line along the header's foot, such as how long a turn has before it settles.
    pub fn track(mut self, track: El) -> Self {
        self.track = Some(track);
        self
    }

    pub fn build(self) -> El {
        let height = TileHeader::height(self.agent);
        let headline = row().w_full().items_center();
        let headline = if self.folded {
            door::sides_at(headline.h_full(), AGENT_INSET, AGENT_INSET)
        } else if self.agent {
            door::sides_at(headline.h(AGENT_HEADLINE), AGENT_INSET, AGENT_INSET)
        } else {
            door::sides(headline.h(TILE_HEADLINE), TILE_START, TILE_END)
        };
        let controls = self.hover.len();
        let (between, before) = if self.hover_over_title {
            (Space::S0, Space::S0)
        } else {
            (Space::S2, Space::S4)
        };
        let hover = (!self.hover.is_empty()).then(|| {
            door::sides(door::gap(row().items_center(), between), before, Space::S0)
                .key(format!("{}.actions", self.key))
                .pin(None, Some(0.0), Some(0.0), Some(0.0))
                .fill(self.hover_ground)
                .group_opacity(0.0, 1.0)
                .children(self.hover)
        });
        let (title, hover) = if self.hover_over_title {
            let covered = row()
                .h_full()
                .items_center()
                .shrink()
                .min_w(TileHeader::title_under_hover(controls))
                .children(self.title)
                .children(hover);
            (Some(covered), None)
        } else {
            (self.title, hover)
        };
        let title = door::gap(row().h_full().items_center(), Space::S6)
            .grow(1.0)
            .flex_basis(0.0)
            .min_w(0.0)
            .children(title)
            .children(self.beside_title)
            .children(hover);
        let before = (!self.before.is_empty())
            .then(|| door::gap(row().items_center(), Space::S2).children(self.before));
        let headline = door::gap(headline, Space::S8)
            .children(self.mark)
            .children(before)
            .child(title)
            .children(facts_at_the_end(&self.key, self.facts))
            .children((!self.signals.is_empty()).then(|| {
                door::gap(row().items_center(), Space::S6)
                    .key(format!("{}.signals", self.key))
                    .children(self.signals)
            }))
            .children(self.items);
        let subline = self.subline.map(|subline| {
            let about = door::gap(row().items_center(), Space::S4)
                .grow(1.0)
                .flex_basis(0.0)
                .min_w(0.0)
                .children(subline.about);
            let facts = facts_at_the_end(&subline.key, subline.facts);
            let line = row().key(subline.key).h(SUBLINE).items_center();
            let line = door::sides_at(line, subline_start(), AGENT_INSET);
            door::gap_at(line, FACT_GAP)
                .child(about)
                .children(facts)
                .opacity(subline.opacity)
                .absolute(0.0, AGENT_HEADLINE - SUBLINE_PULL)
                .w_full()
        });
        let track = self.track.map(|track| {
            col()
                .absolute(0.0, height - track_height())
                .w_full()
                .h(track_height())
                .child(track)
        });
        let header = col()
            .key(format!("{}.header", self.key))
            .keeps_press_from_within()
            .w_full();
        let header = if self.folded {
            header.h_full()
        } else {
            header.h(height)
        };
        let header = header
            .hover_group()
            .child(headline)
            .children(subline)
            .children(track);
        door::inset_start(header, self.leading)
    }
}

fn facts_at_the_end(key: &str, facts: Vec<El>) -> Option<El> {
    (!facts.is_empty()).then(|| {
        door::gap_at(row().items_center(), FACT_GAP)
            .key(format!("{key}.facts"))
            .shrink()
            .min_w(0.0)
            .children(facts)
    })
}

/// How far an agent's lines keep their parts from the header's sides, and their facts from each
/// other, in design A on s-1kgw4h.
const AGENT_INSET: f32 = 10.0;
const FACT_GAP: f32 = 14.0;
/// How far a document's headline starts its title from the header's start, and ends its last
/// action from its end.
const TILE_START: Space = Space::S12;
const TILE_END: Space = Space::S8;
const TRACK: f32 = 2.0;

/// Where a subline's first piece starts: under the title, past the state's dot.
fn subline_start() -> f32 {
    AGENT_INSET + DotSize::Small.side() + Space::S8.pt()
}

fn track_height() -> f32 {
    TRACK
}

/// How a turn that settles on its own stands, which sets how strongly its chip is tinted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Settling {
    /// Counting down to its deadline.
    Counting,
    /// Its countdown stands still.
    Paused,
    /// The person kept the turn.
    Kept,
}

impl Settling {
    fn tint(self) -> (f32, f32, DotShape, f32) {
        match self {
            Settling::Counting => (0.16, 0.55, DotShape::Filled, 1.0),
            Settling::Paused => (0.10, 0.35, DotShape::Filled, 0.55),
            Settling::Kept => (0.09, 0.40, DotShape::Square, 0.7),
        }
    }
}

/// The chip in an agent's headline for a turn that settles on its own, keyed `key` and read as
/// `label`: the settling mark, `said`, and the keys that keep it with what they do, or the
/// mark alone where the headline is short of room.
pub struct SettlingChip {
    key: String,
    label: String,
    said: &'static str,
    keys: Option<(String, &'static str)>,
    stands: Settling,
    mark_only: bool,
    disabled: bool,
}

impl SettlingChip {
    pub fn new(
        key: impl Into<String>,
        label: impl Into<String>,
        said: &'static str,
        stands: Settling,
    ) -> SettlingChip {
        SettlingChip {
            key: key.into(),
            label: label.into(),
            said,
            keys: None,
            stands,
            mark_only: false,
            disabled: false,
        }
    }

    pub fn keys(mut self, keys: Option<(String, &'static str)>) -> Self {
        self.keys = keys;
        self
    }

    pub fn mark_only(mut self, mark_only: bool) -> Self {
        self.mark_only = mark_only;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// How wide the chip stands with its words, and as its mark alone.
    pub fn widths(said: &str, keys: Option<(&str, &str)>) -> (f32, f32) {
        let mark = DotSize::Small.side() + 2.0 * Size::Small.inset().pt();
        let words = Space::S6.pt() + crate::system::width_of(said.to_owned(), Type::Tag);
        let keys = keys.map_or(0.0, |(keys, verb)| {
            Space::S6.pt() + crate::system::keys_hint_width([keys], verb)
        });
        (mark + words + keys, mark)
    }

    pub fn build<S: 'static>(self, t: &Tokens, press: impl Fn(&mut S) + 'static) -> El {
        let (fill, edge, shape, strength) = self.stands.tint();
        let ink = match self.stands {
            Settling::Counting => t.settle_ink,
            Settling::Paused | Settling::Kept => t.settle_ink_quiet,
        };
        let mark = dot(t.settle, shape, DotSize::Small).opacity(strength);
        let (said, keys, mark_only, t_face) = (self.said, self.keys, self.mark_only, *t);
        let face = move |_, _| {
            door::gap(row().items_center(), Space::S6)
                .child(mark.clone())
                .children((!mark_only).then(|| words(said, Type::Tag, ink).single_line()))
                .children(
                    keys.clone()
                        .filter(|_| !mark_only)
                        .map(|(keys, verb)| keys_hint([keys], verb, &t_face)),
                )
        };
        let chip = rune_kit::Button::new(self.label)
            .variant(rune_kit::ButtonVariant::Ghost)
            .disabled(self.disabled)
            .on_press(press)
            .label_with(face)
            .build(crate::system::kit(t))
            .key(self.key)
            .h(Size::Small.height())
            .fill(t.settle.alpha(fill))
            .border(1.0, t.settle.alpha(edge))
            .hover(t.settle.alpha(fill + 0.08));
        focus::ring(
            door::corner(
                door::inset(chip, Size::Small.inset(), Space::S0),
                Radius::Control,
            ),
            t,
        )
    }
}

/// What the attention supervisor did about an agent, as its tile's headline says it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Verdict {
    /// The supervisor opened the agent's turn.
    Open,
    /// The supervisor called the agent finished, so settling it closes it.
    Finished,
}

/// The chip in an agent's headline for what the supervisor did, keyed `key`: the verdict's mark
/// and `said`, or the mark alone where the headline is short of room, with `help` in its
/// tooltip.
pub struct VerdictChip {
    key: String,
    verdict: Verdict,
    said: String,
    help: String,
    mark_only: bool,
}

impl VerdictChip {
    pub fn new(
        key: impl Into<String>,
        verdict: Verdict,
        said: impl Into<String>,
        help: impl Into<String>,
    ) -> VerdictChip {
        VerdictChip {
            key: key.into(),
            verdict,
            said: said.into(),
            help: help.into(),
            mark_only: false,
        }
    }

    pub fn mark_only(mut self, mark_only: bool) -> Self {
        self.mark_only = mark_only;
        self
    }

    /// How wide the chip stands with its words, and as its mark alone.
    pub fn widths(said: &str) -> (f32, f32) {
        let mark = IconSize::Small.pt() + 2.0 * Space::S6.pt();
        let words = Space::S4.pt() + crate::system::width_of(said.to_owned(), Type::Tag);
        (mark + words, mark)
    }

    pub fn build(self, t: &Tokens) -> El {
        let ink = t.text_secondary;
        let mark = match self.verdict {
            Verdict::Open => &crate::icon::EYE,
            Verdict::Finished => &crate::icon::CHECK,
        };
        let face = door::gap(row().items_center(), Space::S4)
            .child(icon(mark, IconSize::Small, ink).a11y_hidden())
            .children((!self.mark_only).then(|| {
                words(self.said.clone(), Type::Tag, ink)
                    .single_line()
                    .a11y_hidden()
            }))
            .key(self.key)
            .role("status")
            .label(self.said)
            .help(self.help)
            .h(Size::Small.height())
            .border(1.0, t.border);
        door::corner(door::inset(face, Space::S6, Space::S0), Radius::Tag)
    }
}
