use std::ops::Range;

use rune::{Color, El, IntoPressHandler, Tx, col, el, row};

use super::{IconButton, IconSize, Radius, Said, Size, Space, Type, door, focus, layers, words};
use crate::Tokens;

/// The column a row's lead stands in: a regular icon, the size beside `Body` text.
const LINE_GAP: Space = Space::S8;
/// The gap between the controls a row keeps in view.
const CONTROL_GAP: Space = Space::S4;
/// Between a row's title and its body.
const BODY_GAP: Space = Space::S4;
const LEAD: f32 = 16.0;
/// Between a row's picture and its lines, with room for what reaches past the picture.
const PICTURE_GAP: f32 = 14.0;
/// The brand bar down the start of the row in view, as long as a regular icon.
const BAR: (f32, f32) = (2.0, 16.0);
/// How faint quiet controls stand on a row that is not selected.
const QUIET: f32 = 0.5;
/// How long the fade is that ends a row's words before its hover controls, and the room left
/// between the fade's end and them.
/// The narrowest a title gets before what follows it on its line gives way: "Nightly" in `Name`,
/// 46 points as the review of landing 1 measured it, so a name keeps its first word in the
/// sidebar at its narrowest.
const TITLE_FLOOR: f32 = 46.0;

/// How a row's always-shown controls show.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Reveal {
    /// Whole, after its asides. A row may have these as well as controls on hover.
    #[default]
    Always,
    /// Always, after its asides, faint until the row is selected or the pointer is over it.
    Quiet,
}

/// How a row stands apart from the others in its list.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Mark {
    #[default]
    None,
    /// The selected surface.
    Selected,
    /// The selected surface and the brand bar at its start: the row on screen.
    InView,
    /// The chosen colour, whatever surface the row lies on, and the brand bar at its start: the
    /// value a picker's list holds.
    Chosen,
}

type Press = Box<dyn FnOnce(El) -> El>;

/// One line of a list, such as an agent, a tile, a place or a record, with an optional line
/// under it. Every row of one line is one height, every row of two lines another; its lead
/// stands in one column and its title at one inset, whatever list it is in. A row of two lines
/// sets its title in `Name` over a line in `Small`, its lead, asides and controls centred on the
/// title's line.
///
/// Its width: the inset each side, its lead, the title's floor of 46 points, its always-shown
/// controls and, while they show, its hover controls. A list narrower than their sum cuts the
/// title under its floor. The sidebar, 188 points inside at its narrowest, holds a lead and three
/// hover controls; the Automations drawer, 388 inside at its narrowest, holds a select row with
/// Run now and three. No sidebar row shows more than three: a queue row's band gives it Settle
/// and Snooze, or Ask to close, beside its actions, never all.
pub struct ListRow {
    key: String,
    label: String,
    lead: Option<El>,
    title: Option<Title>,
    title_found: Vec<Range<usize>>,
    cut_middle: bool,
    value: Option<String>,
    subtitle: Option<El>,
    body: Option<El>,
    subtitle_key: Option<String>,
    subtitle_asides: Vec<El>,
    picture: Option<El>,
    detail: Option<Said>,
    tags: Vec<El>,
    asides: Vec<El>,
    badges: Vec<El>,
    hover: Vec<IconButton>,
    mark_control: Option<El>,
    kept_asides: Vec<El>,
    inline: Vec<El>,
    quiet: bool,
    grows: bool,
    mark: Mark,
    current: bool,
    dimmed: bool,
    compact: bool,
    thin: bool,
    strong: bool,
    disabled: bool,
    cursor: bool,
    depth: u8,
    role: &'static str,
    focusable: bool,
    still: bool,
    wrap: bool,
    expanded: Option<bool>,
    checked: Option<bool>,
    description: Option<String>,
    select: Option<(String, String, Press)>,
    press: Option<Press>,
    item_value: Option<String>,
    select_role: &'static str,
    surface: Option<Color>,
    opaque: bool,
    tint: Option<Color>,
    help: Option<String>,
    asides_give_way: bool,
    tree_lines: Option<TreeLines>,
}

/// The lines a row in a tree draws: its parent's line, which turns to the row's mark, the lines of
/// rows further up that run past it to later rows, and its own line down from its mark to the rows
/// under it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct TreeLines {
    /// Whether the line of each level above the row's parent runs past the row, outermost first.
    pub through: Vec<bool>,
    /// Whether the row's parent has a later child, so its line goes on below the row.
    pub more: bool,
    /// Whether the row's own line starts below its mark, toward a row under it or the next of its
    /// run.
    pub below: bool,
    /// Whether the row goes on a run at its own depth: the line of the row above runs down to its
    /// mark, in place of the parent's line turning to it.
    pub joined: bool,
    pub lead: TreeLead,
}

/// What leads a row in a tree, which the lines stop short of.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum TreeLead {
    #[default]
    Dot,
    /// An icon or a logo, which fills the lead's column.
    Full,
    /// The open circle of a [`ListRow::thin`] row.
    Circle,
}

impl TreeLead {
    /// From the middle of the lead to where a line stops.
    fn reach(self) -> f32 {
        match self {
            TreeLead::Dot => super::DotSize::Regular.side() / 2.0 + Space::S2.pt(),
            TreeLead::Full => LEAD / 2.0,
            TreeLead::Circle => CIRCLE / 2.0,
        }
    }
}

impl TreeLines {
    /// The lines of the row at `i` among rows that stand at `depths`, in order.
    pub fn among(depths: &[usize], i: usize) -> TreeLines {
        let depth = depths[i];
        let goes_on = |level: usize| {
            (depths[i + 1..].iter())
                .take_while(|later| **later >= level)
                .any(|later| *later == level)
        };
        TreeLines {
            through: (1..depth).map(goes_on).collect(),
            more: depth > 0 && goes_on(depth),
            below: depths.get(i + 1).is_some_and(|next| *next > depth),
            ..TreeLines::default()
        }
    }

    /// As [`Self::among`] for a run of `rows` rows, drawn at one depth, of the one at `at`.
    pub fn in_run(mut self, at: usize, rows: usize) -> TreeLines {
        self.joined = at > 0;
        self.below |= at + 1 < rows;
        self
    }

    /// As [`Self::among`], for rows led by icons or logos.
    pub fn full_lead(mut self) -> TreeLines {
        self.lead = TreeLead::Full;
        self
    }

    /// The indent of a row at `depth`, `height` tall, with its lines, for a row that is not a
    /// [`ListRow`]. The row's lead stands right after it, as wide as a list row's.
    pub fn indent(&self, depth: u8, height: f32, t: &Tokens) -> El {
        let width = Space::S12.pt() * f32::from(depth);
        el().size(width, height)
            .h(height)
            .a11y_hidden()
            .children(tree_rules(
                self,
                depth,
                0.0,
                height,
                height / 2.0,
                t.border_hover,
            ))
    }
}

/// How wide a tree's line draws.
const TREE_LINE: f32 = 1.0;
/// How round a tree's line turns toward a row.
const TREE_TURN: f32 = 5.0;
/// How tall a thin row stands, and how wide the open circle that leads it is.
const THIN: f32 = 24.0;
const CIRCLE: f32 = 5.0;

/// How strongly a tinted row takes its tint, at rest and selected.
const TINT: (f32, f32) = (0.07, 0.12);

impl ListRow {
    /// A row keyed `key` that is one button, read as `label`.
    pub fn new(key: impl Into<String>, label: impl Into<String>) -> ListRow {
        ListRow {
            key: key.into(),
            label: label.into(),
            lead: None,
            title: None,
            title_found: Vec::new(),
            cut_middle: false,
            value: None,
            subtitle: None,
            body: None,
            subtitle_key: None,
            subtitle_asides: Vec::new(),
            picture: None,
            detail: None,
            tags: Vec::new(),
            asides: Vec::new(),
            badges: Vec::new(),
            hover: Vec::new(),
            mark_control: None,
            kept_asides: Vec::new(),
            inline: Vec::new(),
            quiet: false,
            mark: Mark::None,
            current: false,
            dimmed: false,
            compact: false,
            thin: false,
            strong: false,
            disabled: false,
            cursor: false,
            depth: 0,
            role: "button",
            focusable: true,
            still: false,
            grows: false,
            wrap: false,
            expanded: None,
            checked: None,
            description: None,
            select: None,
            press: None,
            item_value: None,
            select_role: "button",
            surface: None,
            opaque: false,
            tint: None,
            help: None,
            asides_give_way: false,
            tree_lines: None,
        }
    }

    /// A column of list rows, inset from the panel it lies in so their corners and rings stand
    /// clear of its edges.
    pub fn column() -> El {
        door::rows(
            door::sides(col(), Space::S6, Space::S6),
            Space::S2,
            Space::S2,
        )
        .w_full()
    }

    /// A line of a list that is not a row, such as what an empty list says, its words on the line
    /// group headings start theirs on and as tall as they are, the keys that reach it, if any,
    /// at its end.
    pub fn note(
        key: impl Into<String>,
        said: impl Into<Said>,
        kind: Type,
        ink: Color,
        keys: Option<String>,
        t: &Tokens,
    ) -> El {
        Self::note_of(key, said, kind, ink, keys, false, t)
    }

    /// [`Self::note`] whose words wrap onto more lines rather than end in an ellipsis.
    pub fn wrapped_note(
        key: impl Into<String>,
        said: impl Into<Said>,
        kind: Type,
        ink: Color,
        t: &Tokens,
    ) -> El {
        Self::note_of(key, said, kind, ink, None, true, t)
    }

    fn note_of(
        key: impl Into<String>,
        said: impl Into<Said>,
        kind: Type,
        ink: Color,
        keys: Option<String>,
        wraps: bool,
        t: &Tokens,
    ) -> El {
        let (key, said) = (key.into(), said.into());
        let said_words = words(said.clone(), kind, ink).a11y_hidden();
        let said_words = if wraps {
            said_words.wrap().min_w(0.0)
        } else {
            said_words.single_line().truncate()
        };
        let keys_key = format!("{key}.keys");
        door::gap(
            door::sides(
                row()
                    .key(key)
                    .role("label")
                    .label(said.text())
                    .items_center(),
                super::group_head::INSET,
                super::group_head::INSET,
            ),
            Space::S6,
        )
        .child(said_words.shrink().grow(1.0))
        .children(keys.map(|keys| {
            words(keys, Type::Mono, t.text_dimmed)
                .key(keys_key)
                .single_line()
                .truncate()
                .shrink()
        }))
    }

    /// How tall a note without keys stands: one line of `kind`.
    pub fn note_height(kind: Type) -> f32 {
        door::line_height(kind)
    }

    /// The room between the sections of one list.
    pub fn section_gap() -> f32 {
        Space::S16.pt()
    }

    /// The room between groups of rows in one section, such as desktops in the sidebar.
    pub fn group_gap() -> f32 {
        Space::S8.pt()
    }

    /// The room above and below a group's rows inside [`Self::well`].
    pub fn well_pad_y() -> f32 {
        Space::S4.pt()
    }

    /// One group of rows in a list, set off from the group above it when not `first`.
    pub fn group(key: impl Into<String>, first: bool) -> El {
        let group = col().key(key.into()).w_full();
        if first {
            group
        } else {
            door::above(group, Space::S8)
        }
    }

    /// A group of rows under their holder: `mark` stands where a led row's lead does, beside
    /// `byline` on a heading's line (an empty lead room when `None`), and the rows stand in by
    /// that room, so their words start under the byline's. Give it [`Self::compact`]
    /// rows. Unless `first`, as the first group of a list or under a [`Self::section_note`], the
    /// group leaves the room above it that sets it apart from the group above in a
    /// [`crate::blocks::List::unruled`] list.
    pub fn attributed(
        key: impl Into<String>,
        first: bool,
        mark: Option<El>,
        byline: El,
        rows: impl IntoIterator<Item = El>,
    ) -> El {
        let head = door::sides(
            row()
                .w_full()
                .min_w(0.0)
                .h(super::GroupHead::height())
                .items_center(),
            Size::Compact.inset(),
            Size::Compact.inset(),
        )
        .child(Self::lead_slot(mark.unwrap_or_else(el)))
        .child(byline.grow(1.0).min_w(0.0));
        let rows = door::inset_start(col().w_full(), Self::lead_room()).children(rows);
        let group = col().key(key.into()).w_full().child(head).child(rows);
        if first {
            group
        } else {
            door::above(group, Self::attributed_gap())
        }
    }

    /// The room above an [`Self::attributed`] group that is not first, well past what stands
    /// between the words of its compact rows, so the rows read as one group and the groups apart.
    fn attributed_gap() -> Space {
        Space::S24
    }

    /// How far down the list each [`Self::attributed`] group of one compact one-line row reaches:
    /// the room above it, its byline's line and the row.
    pub fn attributed_stride() -> f32 {
        Self::attributed_gap().pt() + super::GroupHead::height() + Self::compact_height()
    }

    /// A section's name in a [`crate::blocks::List::unruled`] list of [`Self::attributed`]
    /// groups: quiet words where the groups' bylines start, then a rule to the end of the rows.
    /// Unless `first`, it stands [`Self::section_gap`] below what is above it.
    pub fn section_note(
        key: impl Into<String>,
        first: bool,
        said: impl Into<Said>,
        t: &Tokens,
    ) -> El {
        let said = said.into();
        let rule = el().grow(1.0).h(1.0).fill(t.border_subtle);
        let line = door::gap(
            row()
                .key(key.into())
                .role("label")
                .label(said.text())
                .w_full()
                .min_w(0.0)
                .h(super::GroupHead::height())
                .items_center(),
            Space::S8,
        )
        .child(
            words(said, Type::Small, t.text_tertiary)
                .a11y_hidden()
                .single_line()
                .truncate()
                .shrink(),
        )
        .child(rule);
        let held = door::sides(row().w_full().min_w(0.0), Space::S0, Size::Compact.inset());
        let line = door::inset_start(held, Size::Compact.inset().pt() + Self::lead_room())
            .child(line.grow(1.0));
        if first {
            line
        } else {
            door::above(line, Space::S16)
        }
    }

    /// The surface behind a current group's [`Self::well`]: one calm tonal step above the panel.
    pub fn well_surface(t: &Tokens) -> Color {
        crate::colors::mix_srgb(t.bg_panel, t.bg_elevated, 0.55)
    }

    /// The hairline round [`Self::well`], which island tiles share.
    pub fn well_edge(t: &Tokens) -> Color {
        crate::colors::mix_srgb(t.border_subtle, t.border, 0.5)
    }

    /// The current group of rows in a list, held in a quiet tonal well matching the shelf's
    /// frame: elevated surface, hairline border, and room around its rows without shifting their
    /// horizontal alignment.
    pub fn well(key: impl Into<String>, first: bool, t: &Tokens) -> El {
        let edge = Self::well_edge(t);
        let well = door::corner(
            door::inset(
                door::hang(col().key(key.into()), Space::S4),
                Space::S4,
                Space::S4,
            ),
            Radius::Panel,
        )
        .fill(Self::well_surface(t))
        .border(1.0, edge);
        if first {
            well
        } else {
            door::above(well, Space::S8)
        }
    }

    /// A wrapping row of compact pills inside a list column, aligned to its row edges.
    pub fn pill_strip(key: impl Into<String>) -> El {
        door::inset(
            door::gaps(
                row().key(key.into()).flex_wrap().items_center().w_full(),
                Space::S4,
                Space::S4,
            ),
            Space::S0,
            Space::S4,
        )
    }

    /// How tall every list row of one line stands.
    pub fn height() -> f32 {
        Size::Regular.height()
    }

    /// How far a row's words stand in from its line when it leads with a mark.
    pub(crate) fn lead_room() -> f32 {
        LEAD + Space::S8.pt()
    }

    /// `mark` in a row's lead room, so the words after it start where a led row's do, as a
    /// panel's header over a tree of rows.
    pub fn lead_slot(mark: El) -> El {
        row().w(Self::lead_room()).items_center().child(mark)
    }

    /// How tall every list row of two lines stands: its title and the line under it, as far
    /// from its edges as a regular control's words.
    pub fn two_line_height() -> f32 {
        2.0 * Space::S6.pt() + Self::title_band() + Space::S2.pt() + door::line_height(Type::Small)
    }

    /// How tall a row with a [`Self::body`] of `body` stands.
    pub fn height_with_body(body: f32) -> f32 {
        2.0 * Space::S6.pt() + Self::title_band() + BODY_GAP.pt() + body
    }

    /// How tall a row with a [`Self::picture`] stands: its two lines, as far from its edges as a
    /// sign on the picture's corner reaches below it.
    pub fn pictured_height() -> f32 {
        Self::two_line_height() + Space::S8.pt()
    }

    /// How tall a [`Self::compact`] row of one line stands.
    pub fn compact_height() -> f32 {
        Size::Compact.height()
    }

    /// How tall a [`Self::compact`] row of two lines stands: its title and the line under it,
    /// as far from its edges as a compact control's words.
    pub fn compact_two_line_height() -> f32 {
        2.0 * Space::S4.pt() + Self::title_band() + Space::S2.pt() + door::line_height(Type::Small)
    }

    /// The line a row of two lines sets its title on: a line of `Name`, or a tag beside it when
    /// that is taller.
    fn title_band() -> f32 {
        door::line_height(Type::Name).max(super::tag::tag_height())
    }

    /// The icon that leads a row for a place, such as Home: in primary ink while the window is
    /// there.
    pub fn place_icon(icon: impl Into<crate::Glyph>, current: bool, t: &Tokens) -> El {
        let ink = if current {
            t.text_primary
        } else {
            t.text_secondary
        };
        super::glyph(icon, IconSize::Regular, ink)
    }

    /// The caret that leads a row whose press opens and closes what is under it.
    pub fn caret(open: bool, t: &Tokens) -> El {
        let caret = if open {
            crate::glyph::CARET_DOWN
        } else {
            crate::glyph::CARET_RIGHT
        };
        super::glyph(caret, IconSize::Small, t.text_tertiary)
    }

    /// A quiet line that opens and closes the rest of a list under it, such as its finished runs.
    pub fn fold(key: impl Into<String>, label: impl Into<String>, open: bool, t: &Tokens) -> El {
        let label = label.into();
        ListRow::new(key, label.clone())
            .lead(Self::caret(open, t))
            .title_el(
                words(label, Type::Small, t.text_tertiary)
                    .single_line()
                    .truncate()
                    .shrink(),
            )
            .build(t)
            .expanded(open)
    }

    /// `row` ringed in the accent, such as the row of the agent whose menu is open.
    pub fn ringed(row: El, t: &Tokens) -> El {
        row.border(1.0, t.accent)
    }

    /// What leads the row, such as its kind's icon or its state's mark.
    pub fn lead(mut self, lead: El) -> Self {
        self.lead = Some(lead);
        self
    }

    /// The row's name.
    pub fn title(mut self, title: impl Into<Said>) -> Self {
        self.title = Some(Title::Words(title.into(), false));
        self
    }

    /// The parts of the row's name that a search found, by their bytes.
    pub fn title_found(mut self, found: Vec<Range<usize>>) -> Self {
        self.title_found = found;
        self
    }

    /// The row's name, secondary until the row is current: a place rather than a thing.
    pub fn quiet_title(mut self, title: impl Into<Said>) -> Self {
        self.title = Some(Title::Words(title.into(), true));
        self
    }

    /// The title and subtitle, cut short, keep their start and their end, so names that differ
    /// only at the end, such as two checkouts of one repository, stay apart.
    pub fn cut_middle(mut self) -> Self {
        self.cut_middle = true;
        self
    }

    /// The row's name built by its feature, such as a name led by a flag.
    pub fn title_el(mut self, title: El) -> Self {
        self.title = Some(Title::Built(title));
        self
    }

    /// A line under the title, such as where the thing is or what it last did. Copy written in
    /// the source sets what stands between backticks in `Mono`; a [`Said`] of parts sets its
    /// values in `Mono`.
    pub fn subtitle(mut self, subtitle: impl Into<Said>, t: &Tokens) -> Self {
        self.subtitle = Some(words(subtitle, Type::Small, t.text_tertiary));
        self
    }

    /// A line under the title built by its feature, such as facts with a part marked.
    pub fn subtitle_el(mut self, line: El) -> Self {
        self.subtitle = Some(line);
        self
    }

    /// What stands under the title in lines of its own, such as the part of a message a search
    /// found. The row grows to hold it, and the title stays on its one line.
    pub fn body(mut self, body: El) -> Self {
        self.body = Some(body);
        self
    }

    /// Something the row says about itself at the end of the line under its title.
    pub fn subtitle_aside(mut self, aside: impl Into<El>) -> Self {
        self.subtitle_asides.push(aside.into());
        self
    }

    /// A picture before both lines of a row of two, in place of a lead. The row stands
    /// [`Self::pictured_height`].
    pub fn picture(mut self, picture: El) -> Self {
        self.picture = Some(picture);
        self
    }

    /// [`Self::subtitle`] keyed `key` rather than the row's own key and `.subtitle`.
    pub fn subtitle_keyed(
        mut self,
        key: impl Into<String>,
        subtitle: impl Into<Said>,
        t: &Tokens,
    ) -> Self {
        self.subtitle_key = Some(key.into());
        self.subtitle(subtitle, t)
    }

    /// What the row is, in quiet ink after the title on its line, such as a repository's
    /// `owner/name` or a folder's path: cut short, it gives way before the title.
    pub fn detail(mut self, detail: impl Into<Said>) -> Self {
        self.detail = Some(detail.into());
        self
    }

    /// A tag or a badge right after the title, on its line.
    pub fn tag(mut self, tag: impl Into<El>) -> Self {
        self.tags.push(tag.into());
        self
    }

    /// Something the row says about itself at its end: a count, a mark, a time.
    pub fn aside(mut self, aside: impl Into<El>) -> Self {
        self.asides.push(aside.into());
        self
    }

    /// Asides that do not all fit leave whole, the last first, rather than squeezing, so a
    /// narrow row ends on the marks that fit: for asides that are marks and tags, not words
    /// that cut short.
    pub fn asides_give_way(mut self) -> Self {
        self.asides_give_way = true;
        self
    }

    /// A mark the row keeps in view while its controls show, such as its role in a delegation,
    /// after its asides.
    pub fn badge(mut self, badge: impl Into<El>) -> Self {
        self.badges.push(badge.into());
        self
    }

    /// The keys that do what pressing the row does, at its end.
    pub fn keys(self, keys: Option<String>, t: &Tokens) -> Self {
        match keys {
            Some(keys) => {
                let key = format!("{}.keys", self.key);
                self.aside(words(keys, Type::Mono, t.text_dimmed).key(key))
            }
            None => self,
        }
    }

    /// Controls that show at the row's end, on its own ground, while the pointer or the keyboard
    /// is on it. Its asides and badges give way to them, its tags sit under its title, and a
    /// one-line title ends in a fade before them, and a wrapping row keeps their room for all its
    /// lines at rest too. Always-shown controls stay in view. They stand small and adjoin, so the
    /// words keep their room.
    pub fn hover_controls(mut self, controls: impl IntoIterator<Item = IconButton>) -> Self {
        self.hover
            .extend(controls.into_iter().map(|c| c.size(Size::Small)));
        self
    }

    /// Controls always at the row's end, after its asides, shown as `reveal` says.
    pub fn controls(mut self, controls: impl IntoIterator<Item = El>, reveal: Reveal) -> Self {
        match reveal {
            Reveal::Always => self.inline.extend(controls),
            Reveal::Quiet => {
                self.inline.extend(controls);
                self.quiet = true;
            }
        }
        self
    }

    /// A bare `mark` before the row's [`Self::controls`], always in view, which may take a press.
    /// It has no room of its own at its sides, so the hover controls stop short of it by the gap
    /// between controls.
    pub fn mark_control(mut self, mark: Option<El>) -> Self {
        self.mark_control = mark;
        self
    }

    /// An aside always in view, such as a time that belongs with [`Self::mark_control`]: after
    /// the mark and before the row's [`Self::controls`], as far from them as the row's other
    /// asides stand. The hover controls stop short of it as they do of the mark.
    pub fn kept_aside(mut self, aside: impl Into<El>) -> Self {
        self.kept_asides.push(aside.into());
        self
    }

    /// The row is the one on screen: the selected surface and the brand bar at its start.
    pub fn in_view(mut self, in_view: bool) -> Self {
        if in_view {
            self.mark = Mark::InView;
        }
        self
    }

    /// The row is the value its list holds, such as a picker's current model: the chosen colour
    /// and the brand bar at its start, which stand above the pointer's layer and apart from the
    /// keyboard's ring.
    pub fn chosen(mut self, chosen: bool) -> Self {
        if chosen {
            self.mark = Mark::Chosen;
        }
        self
    }

    /// The row is the chosen one of its list: the selected surface.
    pub fn selected(mut self, selected: bool) -> Self {
        if selected && self.mark == Mark::None {
            self.mark = Mark::Selected;
        }
        self
    }

    /// The row is where the window is: the selected surface, and its title in full.
    pub fn current(mut self, current: bool) -> Self {
        self.current = current;
        if current {
            self = self.selected(true);
        }
        self
    }

    /// The thing the row stands for is put away, such as a closed session: its title reads
    /// quieter, in tertiary ink, or secondary while the row is lit or current, so it keeps its
    /// contrast on the fill; and it still takes a press.
    pub fn dimmed(mut self, dimmed: bool) -> Self {
        self.dimmed = dimmed;
        self
    }

    /// The row stands one size tighter, [`Self::compact_height`] on one line and
    /// [`Self::compact_two_line_height`] on two, as the rows of an [`Self::attributed`] group,
    /// which the room between the groups sets apart.
    pub fn compact(mut self) -> Self {
        self.compact = true;
        self
    }

    /// The row is one quiet line between rows that matter more, such as the agents above one that
    /// waits: [`Self::thin_height`] tall, led by an open circle, its title in `Small`.
    pub fn thin(mut self, t: &Tokens) -> Self {
        self.thin = true;
        self.lead = Some(Self::circle(t));
        self
    }

    /// How tall a [`Self::thin`] row stands.
    pub fn thin_height() -> f32 {
        THIN
    }

    /// The open circle that leads a [`Self::thin`] row.
    pub fn circle(t: &Tokens) -> El {
        door::corner(el().size(CIRCLE, CIRCLE), Radius::Round)
            .border(1.0, t.text_tertiary)
            .a11y_hidden()
    }

    /// The row's title stands in `Name` on a row of one line too, as of what waits for the person.
    pub fn strong(mut self, strong: bool) -> Self {
        self.strong = strong;
        self
    }

    /// The keyboard's cursor of a list that holds the keyboard itself is on the row: it draws
    /// the focus ring while the list has the focus, and while selected it carries the brand bar at
    /// its start, which no hovered row draws, so the row Enter opens stays marked under the
    /// pointer elsewhere. A row in view keeps its own look whether the cursor is on it or not.
    pub fn cursor(mut self, cursor: bool) -> Self {
        self.cursor = cursor;
        self
    }

    /// The row takes no press for now, such as while what it starts is starting.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// The lines that join the row, at its depth, to its parent and its parent's later rows.
    pub fn tree_lines(mut self, lines: TreeLines) -> Self {
        self.tree_lines = Some(lines);
        self
    }

    /// How deep in a tree the row is: each level moves its lead one step in.
    pub fn depth(mut self, depth: u8) -> Self {
        self.depth = depth;
        self
    }

    /// Controls that can grow under the title's line, such as a recorder that says under it why
    /// it refused a chord: they start on the title's line, and the row grows to hold them.
    pub fn controls_grow(mut self) -> Self {
        self.grows = true;
        self
    }

    /// The row only shows its thing and takes no press: an item of a list, not a button.
    pub fn still(mut self) -> Self {
        self.still = true;
        self.role = "listitem";
        self.focusable = false;
        self
    }

    /// The role of the button [`Self::select`] makes, when it is not a button, such as an item
    /// of a menu.
    pub fn select_role(mut self, role: &'static str) -> Self {
        self.select_role = role;
        self
    }

    /// The row's title and the line under it wrap rather than end in an ellipsis, and the row
    /// grows to hold them; its lead, asides and controls stay on the title's first line.
    pub fn wrap(mut self) -> Self {
        self.wrap = true;
        self
    }

    /// What pressing the row opens is open, or closed: said on the row, or on its words'
    /// button when it has [`Self::select`].
    pub fn expanded(mut self, open: bool) -> Self {
        self.expanded = Some(open);
        self
    }

    /// What the row's press turns on is on, or off, such as the automation whose runs show:
    /// said on the row, or on its words' button when it has [`Self::select`].
    pub fn checked(mut self, on: bool) -> Self {
        self.checked = Some(on);
        self
    }

    /// What the row is beyond its name, such as what starts an automation: read after the name
    /// on the row, or on its words' button when it has [`Self::select`].
    pub fn description(mut self, description: impl Into<String>) -> Self {
        self.description = Some(description.into());
        self
    }

    /// The row's role, when it is not a button: an option of a list box, an item of a list.
    pub fn role(mut self, role: &'static str) -> Self {
        self.role = role;
        self
    }

    /// The row takes no focus of its own, as an option of a list box whose list holds the
    /// keyboard.
    pub fn unfocusable(mut self) -> Self {
        self.focusable = false;
        self
    }

    /// What pressing the row does, for a row that is one button or option.
    pub fn on_press<M>(mut self, press: impl IntoPressHandler<M>) -> Self {
        let press = press.into_tx_handler();
        self.press = Some(Box::new(move |e: El| e.on_press(press)));
        self
    }

    /// The row is an item of a list, and its lead and words are its own button, keyed `key`
    /// and read as `label`, beside its controls rather than holding them.
    pub fn select<S: 'static>(
        mut self,
        key: impl Into<String>,
        label: impl Into<String>,
        press: impl Fn(&mut S, &mut Tx) + 'static,
    ) -> Self {
        self.role = "listitem";
        self.focusable = false;
        let attach: Press = Box::new(move |e: El| e.on_press(press));
        self.select = Some((key.into(), label.into(), attach));
        self
    }

    /// What the row's list item says it is, beside its name, such as its severity and whether it
    /// is unread, on the item that holds the row and what lies under it.
    pub fn item_value(mut self, value: impl Into<String>) -> Self {
        self.item_value = Some(value.into());
        self
    }

    /// What the row's button reads as its value, such as "current" on the profile in use.
    pub fn value(mut self, value: impl Into<String>) -> Self {
        self.value = Some(value.into());
        self
    }

    /// The row's ground takes `tint`, such as the error colour while its machine is unreachable.
    pub fn tint(mut self, tint: Option<Color>) -> Self {
        self.tint = tint;
        self
    }

    /// What the row's press does, said in a tooltip over the row, or over its words' button
    /// when it has [`Self::select`].
    pub fn help(mut self, help: impl Into<String>) -> Self {
        self.help = Some(help.into());
        self
    }

    /// The surface the row lies on, when it is not the panel.
    pub fn on(mut self, surface: Color) -> Self {
        self.surface = Some(surface);
        self
    }

    /// The row covers what lies under it with its surface at rest, so a row that slides past
    /// another in a reorder hides the words it passes.
    pub fn opaque(mut self) -> Self {
        self.opaque = true;
        self
    }

    /// The colour the row's lead and words stand on, for a mark that is drawn to read on it.
    pub fn ground(&self, t: &Tokens) -> Color {
        self.paint(t).0
    }

    /// The row's ground, the fill it draws over the surface it lies on, and its edge.
    fn paint(&self, t: &Tokens) -> (Color, Color, Option<Color>) {
        let below = self.surface.unwrap_or(t.bg_panel);
        let lit = self.mark != Mark::None;
        let on_raised = below == t.bg_elevated || below == Self::well_surface(t);
        match (self.tint, lit) {
            (Some(tint), lit) => {
                let fill = tint.alpha(if lit { TINT.1 } else { TINT.0 });
                (crate::colors::mix_srgb(below, tint, fill.a), fill, None)
            }
            (None, true) if self.mark == Mark::Chosen => (t.bg_selected, t.bg_selected, None),
            (None, true) if self.mark == Mark::InView => {
                if on_raised {
                    (t.bg_selected, t.bg_selected, Some(t.border_hover))
                } else {
                    (t.bg_elevated, t.bg_elevated, Some(t.border))
                }
            }
            (None, true) => {
                let lit = if on_raised {
                    t.bg_selected
                } else {
                    t.bg_elevated
                };
                (lit, lit, None)
            }
            (None, false) => (below, Color::TRANSPARENT, None),
        }
    }

    /// How many levels of a tree a list `width` wide can indent and still show a name of
    /// `name` points after the row's lead.
    pub fn levels_within(width: f32, name: f32) -> usize {
        let insets = 2.0 * Size::Compact.inset().pt();
        let room = width - insets - LEAD - LINE_GAP.pt() - name;
        (room / Space::S12.pt()).max(0.0) as usize
    }

    pub fn build(self, t: &Tokens) -> El {
        self.build_with(None, t)
    }

    /// The row as a list item that also holds `under`, what belongs to the row below it: the
    /// item keeps the row's key, role and name, and the row's own line gives them up.
    pub(crate) fn build_holding(self, under: El, t: &Tokens) -> El {
        self.build_with(Some(under), t)
    }

    fn build_with(mut self, holding: Option<El>, t: &Tokens) -> El {
        let size = Size::Compact;
        let (one_line, two_line, two_line_room, band_size) = if self.thin {
            (
                Self::thin_height(),
                Self::compact_two_line_height(),
                Space::S4,
                Size::Compact,
            )
        } else if self.compact {
            (
                Self::compact_height(),
                Self::compact_two_line_height(),
                Space::S4,
                Size::Compact,
            )
        } else if self.picture.is_some() {
            (
                Self::height(),
                Self::pictured_height(),
                Space::S8,
                Size::Regular,
            )
        } else {
            (
                Self::height(),
                Self::two_line_height(),
                Space::S6,
                Size::Regular,
            )
        };
        let thin = self.thin;
        let tree_lines = self.tree_lines.take().map(|lines| match thin {
            true => TreeLines {
                lead: TreeLead::Circle,
                ..lines
            },
            false => lines,
        });
        let grows_down = self.body.is_some();
        let two_lines = self.subtitle.is_some() || grows_down;
        let wraps = self.wrap;
        let on_its_line = wraps || (!two_lines && !self.tags.is_empty());
        let (height, band, kind) = match (two_lines, on_its_line) {
            (true, true) if wraps => (two_line, door::line_height(Type::Name), Type::Name),
            (true, _) => (two_line, Self::title_band(), Type::Name),
            (false, true) if wraps => (one_line, door::line_height(Type::Body), Type::Body),
            (false, true) => (
                one_line,
                door::line_height(Type::Body).max(super::tag::tag_height()),
                Type::Body,
            ),
            (false, false) => (one_line, one_line, Type::Body),
        };
        let kind = match (self.thin, self.strong) {
            (true, _) => Type::Small,
            (false, true) => Type::Name,
            (false, false) => kind,
        };
        let below = self.surface.unwrap_or(t.bg_panel);
        let lit = self.mark != Mark::None;
        let (rest, fill, edge) = self.paint(t);
        let fill = if self.opaque {
            crate::colors::mix_srgb(below, fill.alpha(1.0), fill.a)
        } else {
            fill
        };
        let row_key = self.key.clone();
        let part = move |e: El, name: &str| e.key(format!("{row_key}.{name}")).role("none");
        let on_band = |e: El| row().h(band).items_center().child(e);
        let at_least_band = |e: El| row().min_h(band).items_center().child(e);
        let cut_middle = self.cut_middle;
        let one_line = |e: El| {
            if wraps {
                e.wrap().w_full()
            } else if cut_middle {
                e.single_line().truncate_middle().shrink()
            } else {
                e.single_line().truncate().shrink()
            }
        };
        let title_key = format!("{}.title", self.key);
        let title = self.title.map(|title| match title {
            Title::Built(el) => el,
            Title::Words(said, quiet) => {
                let ink = match (self.dimmed || self.thin, lit || self.current) {
                    (true, false) => t.text_tertiary,
                    (true, true) => t.text_secondary,
                    (false, _) if quiet && !self.current => t.text_secondary,
                    (false, _) => t.text_primary,
                };
                let title = match self.title_found.is_empty() {
                    true => words(said, kind, ink),
                    false => crate::blocks::found_in(&said.text(), self.title_found, kind, ink, t),
                };
                one_line(title.key(title_key))
            }
        });
        let title = match self.detail {
            Some(_) => title,
            None => title.map(|title| title.min_w(TITLE_FLOOR)),
        };
        let detail_key = format!("{}.detail", self.key);
        let detail_ink = if self.dimmed {
            t.text_tertiary
        } else {
            t.text_muted
        };
        let detail = self.detail.map(|said| {
            one_line(words(said, Type::Small, detail_ink).key(detail_key))
                .shrink_by(crate::system::FIRST_TO_SHRINK)
                .min_w(0.0)
        });
        let titled = title.is_some();
        let subtitle_key = self
            .subtitle_key
            .unwrap_or_else(|| format!("{}.subtitle", self.key));
        let subtitle = self
            .subtitle
            .map(|line| one_line(line.key(subtitle_key)).min_w(0.0));
        let subtitle_asides = self.subtitle_asides;
        let subtitle = subtitle.map(|line| match subtitle_asides.is_empty() {
            true => line,
            false => door::gap(row().w_full().min_w(0.0).items_center(), Space::S6)
                .h(door::line_height(Type::Small))
                .child(line.grow(1.0))
                .children(subtitle_asides),
        });
        let subtitle = subtitle.or(self.body);
        let has_lead = self.lead.is_some();
        let lead = self.lead.map(|lead| {
            part(
                on_band(row().w(LEAD).justify_center().items_center().child(lead)),
                "lead",
            )
        });
        let hovering = !self.hover.is_empty();
        let controls_width = self.hover.iter().map(IconButton::width).sum::<f32>();
        let bare = self.mark_control.is_some() || !self.kept_asides.is_empty();
        let keeps = bare || !self.inline.is_empty();
        let apart = if bare { CONTROL_GAP.pt() } else { 0.0 };
        let over_words = if keeps {
            (controls_width + apart - LINE_GAP.pt()).max(0.0)
        } else {
            controls_width
        };
        let tagged = !self.tags.is_empty();
        let under_title = tagged && (hovering || (wraps && keeps));
        let title_line = door::gap(row(), Space::S6).w_full().min_w(0.0);
        let (title_line, under) = match (wraps, tagged, under_title) {
            (true, _, true) => (
                title_line.items_start().children(title),
                Some(part(
                    door::gap(row().items_center(), Space::S6).children(self.tags),
                    "tags",
                )),
            ),
            (true, _, false) => (
                title_line.items_start().children(title).children(self.tags),
                None,
            ),
            (false, true, true) => (
                title_line
                    .h(band)
                    .items_center()
                    .children(title)
                    .children(detail),
                Some(part(
                    door::gap(row().items_center(), Space::S6).children(self.tags),
                    "tags",
                )),
            ),
            (false, true, false) => (
                title_line
                    .flex_wrap()
                    .items_center()
                    .children(
                        title.map(|title| part(on_band(title).shrink().min_w(0.0), "title-band")),
                    )
                    .children(detail)
                    .children(self.tags),
                None,
            ),
            (false, false, _) => (
                title_line
                    .h(band)
                    .items_center()
                    .children(title)
                    .children(detail),
                None,
            ),
        };
        let gives_way = |e: El| {
            if hovering {
                e.group_opacity(1.0, 0.0)
            } else {
                e
            }
        };
        let asides = (!self.asides.is_empty()).then(|| {
            let marks = door::gap(row().items_center(), Space::S6)
                .shrink()
                .min_w(0.0);
            let marks = if self.asides_give_way {
                let line_start = door::behind_start(el().w(0.0).h(band), Space::S6.pt());
                door::clip(
                    marks
                        .flex_wrap()
                        .justify_end()
                        .h(band)
                        .child(line_start)
                        .children(self.asides),
                )
            } else {
                marks.children(self.asides)
            };
            let marks = at_least_band(marks).shrink().min_w(0.0);
            gives_way(part(marks.max_w_frac(0.5), "asides"))
        });
        let badges = (!self.badges.is_empty()).then(|| {
            gives_way(part(
                on_band(
                    door::gap(row().items_center(), Space::S6)
                        .key(format!("{}.badges", self.key))
                        .shrink()
                        .min_w(0.0)
                        .children(self.badges),
                )
                .shrink()
                .min_w(0.0),
                "badges-band",
            ))
        });
        let lines = |head: El, under: Option<El>, subtitle: Option<El>| {
            door::gap(
                col(),
                if under.is_some() {
                    Space::S6
                } else {
                    Space::S2
                },
            )
            .grow(1.0)
            .min_w(0.0)
            .child(part(head, "title-line"))
            .children(under)
            .children(subtitle)
        };
        let (words, under, subtitle) = if wraps {
            (lines(title_line, under, subtitle), None, None)
        } else {
            let floor = if titled { TITLE_FLOOR } else { 0.0 };
            (title_line.grow(1.0).min_w(floor), under, subtitle)
        };
        let words = part(words, "words");
        let fading = door::gap(row(), Space::S8)
            .grow(1.0)
            .min_w(0.0)
            .items_start()
            .children(lead)
            .child(words)
            .children(asides)
            .children(badges);
        let fading = match (hovering, wraps) {
            (true, false) => door::fade_before_hover(fading, over_words, rest, t),
            (true, true) => door::room_before_hover(fading, over_words),
            (false, _) => fading,
        };
        let controls_key = format!("{}.controls", self.key);
        let grows = self.grows;
        let (mark, kept_asides) = if self.kept_asides.is_empty() {
            (self.mark_control, None)
        } else {
            let asides = door::gap(row().items_center(), Space::S6)
                .children(self.mark_control)
                .children(self.kept_asides);
            (None, Some(part(on_band(asides), "kept-asides")))
        };
        let always: Vec<El> = mark.into_iter().chain(self.inline).collect();
        let controls = (!always.is_empty()).then(|| {
            let controls = door::gap(row(), CONTROL_GAP).key(controls_key.clone());
            let controls = if grows {
                row().min_h(band).items_start().child(
                    controls
                        .items_start()
                        .children(always.into_iter().map(at_least_band)),
                )
            } else {
                on_band(controls.items_center().children(always))
            };
            let controls = if self.quiet && !lit {
                controls.group_opacity(QUIET, 1.0)
            } else {
                controls
            };
            part(controls, "kept-band")
        });
        let inline = match kept_asides {
            Some(asides) => Some(
                door::gap(row(), LINE_GAP)
                    .items_start()
                    .child(asides)
                    .children(controls),
            ),
            None => controls,
        };
        let over = hovering.then(|| {
            let key = if inline.is_some() {
                format!("{controls_key}.hover")
            } else {
                controls_key.clone()
            };
            row()
                .key(key)
                .group_opacity(0.0, 1.0)
                .pin(None, Some(0.0), Some(apart), Some(0.0))
                .items_center()
                .children(self.hover.into_iter().map(|b| El::from(b.build(t))))
        });
        let (inline, anchor) = match (inline, over) {
            (Some(inline), over) => (
                Some(
                    if grows {
                        row().min_h(band).items_start()
                    } else {
                        row().h(band).items_center()
                    }
                    .child(inline)
                    .children(over.map(|over| {
                        part(
                            row()
                                .pin(Some(0.0), Some(0.0), None, Some(0.0))
                                .w(0.0)
                                .child(over),
                            "hover-pin",
                        )
                    })),
                )
                .map(|kept| part(kept, "kept")),
                None,
            ),
            (None, over) => (
                None,
                over.map(|over| {
                    part(
                        row()
                            .h(band)
                            .pin(None, Some(0.0), Some(0.0), None)
                            .child(over),
                        "hover-pin",
                    )
                }),
            ),
        };
        let band_line = door::gap(row(), LINE_GAP)
            .w_full()
            .min_w(0.0)
            .items_start()
            .child(part(fading, "fading"))
            .children(anchor)
            .children(inline);
        let lower = (under.is_some() || subtitle.is_some()).then(|| {
            part(
                row()
                    .w_full()
                    .min_w(0.0)
                    .children(has_lead.then(|| row().w(LEAD + Space::S8.pt())))
                    .child(
                        door::gap(col(), Space::S2)
                            .grow(1.0)
                            .min_w(0.0)
                            .children(under)
                            .children(subtitle),
                    ),
                "lower",
            )
        });
        let rows = door::gap(
            col(),
            if under_title && !wraps {
                Space::S6
            } else if grows_down {
                BODY_GAP
            } else {
                Space::S2
            },
        )
        .grow(1.0)
        .min_w(0.0)
        .child(part(band_line, "band"))
        .children(lower);
        let rows = match self.picture {
            Some(picture) => row()
                .grow(1.0)
                .min_w(0.0)
                .items_center()
                .child(door::room_after(picture, PICTURE_GAP))
                .child(rows),
            None => rows,
        };
        let keyboards = self.cursor && self.mark == Mark::Selected;
        let bar = (self.mark == Mark::Chosen || keyboards).then(|| {
            let top = (height - BAR.1) / 2.0;
            door::corner(
                el().key(format!("{}.in-view", self.key))
                    .absolute(0.0, top)
                    .size(BAR.0, BAR.1)
                    .fill(t.brand)
                    .inert(),
                Radius::Round,
            )
        });
        let item = self
            .select
            .is_some()
            .then(|| (self.key.clone(), self.role, self.label.clone()));
        let lifted = holding.is_some() && item.is_none() && self.role == "listitem";
        let (key, role, label, focusable, attach) = match self.select {
            Some((key, label, attach)) => (key, self.select_role, label, true, Some(attach)),
            None => (self.key, self.role, self.label, self.focusable, self.press),
        };
        let item_role = if role == "option" {
            "group"
        } else {
            "listitem"
        };
        let named = label.clone();
        let (line, held) = if lifted {
            (row(), Some((key, role, label)))
        } else {
            (row().key(key).role(role).label(label), None)
        };
        let line = line
            .focusable(focusable)
            .w_full()
            .min_w(0.0)
            .items_start()
            .fill(fill)
            .hover_group()
            .child(rows)
            .children(bar);
        let line = match edge {
            Some(edge) => line.border(1.0, edge),
            None => line,
        };
        let line = match self.expanded {
            Some(open) => line.expanded(open),
            None => line,
        };
        let line = match self.value {
            Some(value) => line.a11y_value(value),
            None => line,
        };
        let (line, value) = match (item.is_none() && held.is_none(), self.item_value) {
            (true, Some(value)) => (line.a11y_value(value), None),
            (_, value) => (line, value),
        };
        let line = match self.description {
            Some(description) => line.description(description),
            None => line,
        };
        let line = match self.checked {
            Some(on) => line.checked(on),
            None => line,
        };
        let line = match (wraps || tagged, two_lines) {
            (false, _) if grows_down => line,
            (false, _) => line.h(height),
            (true, true) => line.min_h(height),
            (true, false) if wraps => door::on_band(line.min_h(height), Type::Body, band_size),
            (true, false) => door::around_band(line, band, band_size),
        };
        let line = door::sides(line, Space::S0, size.inset());
        let line = door::indented(line, size.inset(), Space::S12, self.depth).children(
            tree_lines.map(|lines| {
                let rules = tree_rules(
                    &lines,
                    self.depth,
                    size.inset().pt(),
                    height,
                    match two_lines && !wraps {
                        true => two_line_room.pt() + band / 2.0,
                        false => height / 2.0,
                    },
                    t.border_hover,
                );
                el().key("tree-lines")
                    .absolute(0.0, 0.0)
                    .size(0.0, height)
                    .inert()
                    .children(rules)
            }),
        );
        let line = if two_lines {
            door::rows(line, two_line_room, two_line_room)
        } else {
            line
        };
        let line = door::corner(door::gap(line, Space::S8), Radius::Control);
        let line = match attach {
            Some(attach) => attach(line),
            None => line,
        };
        let line = match self.help {
            Some(help) => line.help(help),
            None => line,
        };
        let line = match (self.disabled, self.still, focusable, self.cursor) {
            (true, ..) => super::disabled::dim(line),
            (false, true, ..) => line,
            (false, false, _, true) => {
                focus::ring_on_edge(layers::pressable(line, rest, t).focus_selected(true), t)
            }
            (false, false, true, false) => focus::ring_on_edge(layers::pressable(line, rest, t), t),
            (false, false, false, false) => layers::pressable(line, rest, t),
        };
        let valued = |e: El| match &value {
            Some(value) => e.a11y_value(value.clone()),
            None => e,
        };
        match (item.or(held), holding) {
            (Some((key, role, label)), None) => valued(row())
                .key(key)
                .role(role)
                .label(label)
                .w_full()
                .min_w(0.0)
                .child(line),
            (Some((key, role, label)), Some(held_under)) => valued(col())
                .key(key)
                .role(role)
                .label(label)
                .child(line)
                .child(held_under),
            (None, Some(held_under)) => valued(col())
                .role(item_role)
                .label(named)
                .child(line)
                .child(held_under),
            (None, None) => line,
        }
    }
}

enum Title {
    Words(Said, bool),
    Built(El),
}

/// The rules that draw `lines` on a row at `depth`, `height` tall, whose indent starts `inset` in:
/// each level's line runs under the middle of that level's lead, and the parent's line turns at
/// `middle`, the middle of the row's own lead, toward it.
fn tree_rules(
    lines: &TreeLines,
    depth: u8,
    inset: f32,
    height: f32,
    middle: f32,
    ink: Color,
) -> Vec<El> {
    let under_lead =
        |level: u8| inset + Space::S12.pt() * f32::from(level) + (LEAD - TREE_LINE) / 2.0;
    let line = |level: u8, from: f32, to: f32| {
        el().absolute(under_lead(level), from)
            .size(TREE_LINE, to - from)
            .fill(ink)
            .inert()
    };
    let middle = middle.round();
    let reach = lines.lead.reach();
    let parent = depth.checked_sub(1);
    let past = (0..parent.unwrap_or(0))
        .filter(|level| lines.through.get(usize::from(*level)) == Some(&true))
        .chain(parent.filter(|_| lines.more));
    let turn = parent.filter(|_| !lines.joined).map(|parent| {
        let turn = under_lead(parent);
        let wide = under_lead(depth) + TREE_LINE / 2.0 - reach - turn;
        let bend = el().absolute(turn, 0.0).size(wide, middle + TREE_LINE);
        door::corner_below_start(bend, TREE_TURN.min(wide))
            .border_sides([0.0, 0.0, TREE_LINE, TREE_LINE], ink)
            .inert()
    });
    past.map(|level| line(level, 0.0, height))
        .chain(turn)
        .chain(lines.joined.then(|| line(depth, 0.0, middle - reach)))
        .chain(lines.below.then(|| line(depth, middle + reach, height)))
        .collect()
}
