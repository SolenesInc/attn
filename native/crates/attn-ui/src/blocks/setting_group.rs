use rune::{Color, El, col, row};

use super::block::{Block, Kind, inner_gap, spaced};
use super::measure::{FACT_LABEL, READING, ROW_LABEL_FLOOR};
use crate::Tokens;
use crate::system::{Radius, Said, Size, Space, Tone, Type, door, words};

/// A named group of settings on one card: its heading and group-level actions above, and its rows
/// stacked inside a rounded card separated by subtle hairlines. Groups on a page stand apart by
/// space, with no rule between them.
pub struct SettingGroup {
    key: String,
    title: Option<Said>,
    label: String,
    region: Option<String>,
    aside: Option<Said>,
    description: Said,
    controls: Vec<El>,
    list: Option<(Option<String>, String)>,
    rows: Vec<SettingItem>,
}

impl SettingGroup {
    /// A titled group keyed `key`, whose heading is keyed `{key}.heading` at level 2.
    pub fn new(key: impl Into<String>, title: impl Into<Said>) -> SettingGroup {
        let title = title.into();
        let label = title.text();
        SettingGroup {
            key: key.into(),
            title: Some(title),
            label,
            region: None,
            aside: None,
            description: Said::default(),
            controls: Vec::new(),
            list: None,
            rows: Vec::new(),
        }
    }

    /// A card of settings without a heading above it, read by assistive tools as `label`, such as
    /// a page's master feature switch under the page title.
    pub fn untitled(key: impl Into<String>, label: impl Into<String>) -> SettingGroup {
        SettingGroup {
            key: key.into(),
            title: None,
            label: label.into(),
            region: None,
            aside: None,
            description: Said::default(),
            controls: Vec::new(),
            list: None,
            rows: Vec::new(),
        }
    }

    /// Marks the group as a landmark region named `label` instead of a generic group.
    pub fn region(mut self, label: impl Into<String>) -> Self {
        self.region = Some(label.into());
        self
    }

    /// A quiet word beside the heading, such as how many switches in the group are on.
    pub fn aside(mut self, said: impl Into<Said>) -> Self {
        self.aside = Some(said.into());
        self
    }

    /// A short line under the heading, kept only where structure and row labels are not enough.
    pub fn description(mut self, said: impl Into<Said>) -> Self {
        self.description = said.into();
        self
    }

    /// A compact action at the end of the heading's line, such as Test all or Add provider.
    pub fn control(mut self, control: impl Into<El>) -> Self {
        self.controls.push(control.into());
        self
    }

    /// Assistive tools find the card's rows as a list named `name`, keyed `{key}.list`.
    pub fn list(mut self, name: impl Into<String>) -> Self {
        self.list = Some((None, name.into()));
        self
    }

    /// Assistive tools find the card's rows as a list named `name`, keyed `key`.
    pub fn list_keyed(mut self, key: impl Into<String>, name: impl Into<String>) -> Self {
        self.list = Some((Some(key.into()), name.into()));
        self
    }

    pub fn row(mut self, item: SettingItem) -> Self {
        self.rows.push(item);
        self
    }

    pub fn rows(mut self, items: impl IntoIterator<Item = SettingItem>) -> Self {
        self.rows.extend(items);
        self
    }

    pub fn build(self, t: &Tokens) -> Block {
        Block::new(Kind::SettingGroup, self.el(t))
    }

    /// The group as an element, for placement inside a page head above a dimmed body.
    pub fn el(self, t: &Tokens) -> El {
        let group_label = match &self.aside {
            Some(aside) => format!("{}, {}", self.label, aside.text()),
            None => self.label.clone(),
        };
        let heading_key = format!("{}.heading", self.key);
        let head = self.title.map(|title| {
            let heading = words(title.clone(), Type::Heading, t.text_primary)
                .key(heading_key)
                .role("heading")
                .level(2)
                .label(title.text())
                .wrap()
                .shrink();
            let title_line = door::gaps(row().flex_wrap().items_end(), Space::S2, Space::S8)
                .child(heading)
                .children(
                    self.aside
                        .map(|aside| words(aside, Type::Small, t.text_tertiary)),
                );
            let title_line = if self.controls.is_empty() {
                title_line
            } else {
                door::gaps(
                    row().w_full().flex_wrap().items_center(),
                    Space::S8,
                    Space::S8,
                )
                .child(
                    title_line
                        .grow(1.0)
                        .shrink()
                        .flex_basis(FACT_LABEL)
                        .min_w(0.0),
                )
                .children(self.controls)
            };
            door::gap(col().w_full(), Space::S4)
                .child(title_line)
                .children((!self.description.is_empty()).then(|| {
                    words(self.description, Type::Small, t.text_tertiary)
                        .wrap()
                        .max_w(READING)
                }))
        });

        let as_list = self.list.is_some();
        let mut card = col().w_full().fill(t.bg_elevated).border(1.0, t.border);
        if let Some((explicit_key, list_name)) = self.list {
            card = card
                .key(explicit_key.unwrap_or_else(|| format!("{}.list", self.key)))
                .role("list")
                .label(list_name);
        }
        for (i, item) in self.rows.into_iter().enumerate() {
            let row = item.build(as_list, t);
            let row = if i > 0 {
                row.border_sides([1.0, 0.0, 0.0, 0.0], t.border)
            } else {
                row
            };
            card = card.child(row);
        }
        let card = door::corner(card, Radius::Card);
        let (role, label) = match self.region {
            Some(region) => ("region", region),
            None => ("group", group_label),
        };
        let group = col()
            .key(self.key)
            .role(role)
            .label(label)
            .w_full()
            .children(head)
            .child(card);
        door::gap(group, Space::S8)
    }
}

struct ItemRow {
    lead: Option<El>,
    title_el: Option<El>,
    subtitle: Option<(Option<String>, El)>,
    actions: Vec<El>,
    keep_actions_beside: bool,
}

enum RowKind {
    Setting {
        control: El,
    },
    Fact {
        value: Said,
        kind: Type,
        tone: Option<Tone>,
    },
    Item(Box<ItemRow>),
    Empty {
        control: Option<El>,
    },
    Block {
        block: Block,
    },
    Stacked {
        block: Block,
    },
}

/// One row inside a [`SettingGroup`] card: a setting with its control (switch, choice, number,
/// text), a read-only fact, a list item with actions, an empty-state note, or a full-width block.
pub struct SettingItem {
    key: String,
    title: Said,
    copy: Said,
    note: Option<El>,
    dimmed: bool,
    kind: RowKind,
    under: Vec<Block>,
    panel: Vec<Block>,
}

impl SettingItem {
    /// A setting row: its name on the left, its control on the right.
    pub fn new(
        key: impl Into<String>,
        title: impl Into<Said>,
        control: impl Into<El>,
    ) -> SettingItem {
        SettingItem {
            key: key.into(),
            title: title.into(),
            copy: Said::default(),
            note: None,
            dimmed: false,
            kind: RowKind::Setting {
                control: control.into(),
            },
            under: Vec::new(),
            panel: Vec::new(),
        }
    }

    /// A read-only fact in body type, keyed `key` and announced as its label and value.
    pub fn fact(
        key: impl Into<String>,
        label: impl Into<Said>,
        value: impl Into<Said>,
    ) -> SettingItem {
        SettingItem {
            key: key.into(),
            title: label.into(),
            copy: Said::default(),
            note: None,
            dimmed: false,
            kind: RowKind::Fact {
                value: value.into(),
                kind: Type::Body,
                tone: None,
            },
            under: Vec::new(),
            panel: Vec::new(),
        }
    }

    /// A read-only fact in monospace type, such as a model id, address or build.
    pub fn code(
        key: impl Into<String>,
        label: impl Into<Said>,
        value: impl Into<Said>,
    ) -> SettingItem {
        SettingItem {
            key: key.into(),
            title: label.into(),
            copy: Said::default(),
            note: None,
            dimmed: false,
            kind: RowKind::Fact {
                value: value.into(),
                kind: Type::Mono,
                tone: None,
            },
            under: Vec::new(),
            panel: Vec::new(),
        }
    }

    /// A list item inside the group card, with optional lead, subtitle, actions and details.
    pub fn item(key: impl Into<String>, title: impl Into<Said>) -> SettingItem {
        SettingItem {
            key: key.into(),
            title: title.into(),
            copy: Said::default(),
            note: None,
            dimmed: false,
            kind: RowKind::Item(Box::new(ItemRow {
                lead: None,
                title_el: None,
                subtitle: None,
                actions: Vec::new(),
                keep_actions_beside: false,
            })),
            under: Vec::new(),
            panel: Vec::new(),
        }
    }

    /// What a list group shows while it holds no items, with optional action buttons beside it.
    pub fn empty(key: impl Into<String>, said: impl Into<Said>) -> SettingItem {
        SettingItem {
            key: key.into(),
            title: said.into(),
            copy: Said::default(),
            note: None,
            dimmed: false,
            kind: RowKind::Empty { control: None },
            under: Vec::new(),
            panel: Vec::new(),
        }
    }

    /// A full-width block inside the group card, such as a notice, table, or disclosure.
    pub fn block(key: impl Into<String>, block: Block) -> SettingItem {
        SettingItem {
            key: key.into(),
            title: Said::default(),
            copy: Said::default(),
            note: None,
            dimmed: false,
            kind: RowKind::Block { block },
            under: Vec::new(),
            panel: Vec::new(),
        }
    }

    /// A titled full-width block inside the group card, such as color scheme swatches under a label.
    pub fn stacked(key: impl Into<String>, title: impl Into<Said>, block: Block) -> SettingItem {
        SettingItem {
            key: key.into(),
            title: title.into(),
            copy: Said::default(),
            note: None,
            dimmed: false,
            kind: RowKind::Stacked { block },
            under: Vec::new(),
            panel: Vec::new(),
        }
    }

    /// Draws the row dimmed and inert, for controls governed by a switch that is off.
    pub fn dimmed(mut self, dimmed: bool) -> Self {
        self.dimmed = dimmed;
        self
    }

    /// Replaces a list item's title element while keeping the item's accessible name.
    pub fn title_el(mut self, el: El) -> Self {
        if let RowKind::Item(item) = &mut self.kind {
            item.title_el = Some(el);
        }
        self
    }

    /// A short line under the row's title explaining a consequence or constraint.
    pub fn copy(mut self, copy: impl Into<Said>) -> Self {
        self.copy = copy.into();
        self
    }

    /// Small print under the copy, such as a shortcut or timing note.
    pub fn note(mut self, note: Option<El>) -> Self {
        self.note = note;
        self
    }

    /// Inks a read-only fact's value in `tone`.
    pub fn tone(mut self, tone: Option<Tone>) -> Self {
        if let RowKind::Fact { tone: slot, .. } = &mut self.kind {
            *slot = tone;
        }
        self
    }

    /// A small mark before a list item's title, such as its 1-based position.
    pub fn lead(mut self, lead: impl Into<El>) -> Self {
        if let RowKind::Item(item) = &mut self.kind {
            item.lead = Some(lead.into());
        }
        self
    }

    /// A subtitle under a list item's title, keyed `key` (or `{row_key}.subtitle` when `None`).
    pub fn subtitle_keyed(
        mut self,
        key: impl Into<String>,
        said: impl Into<Said>,
        t: &Tokens,
    ) -> Self {
        if let RowKind::Item(item) = &mut self.kind {
            let said = said.into();
            let el = words(said.clone(), Type::Small, t.text_tertiary)
                .label(said.text())
                .wrap_anywhere();
            item.subtitle = Some((Some(key.into()), el));
        }
        self
    }

    /// A custom subtitle element under a list item's title, such as a coloured test status,
    /// keyed `{row_key}.subtitle`.
    pub fn subtitle_el(mut self, el: El) -> Self {
        if let RowKind::Item(item) = &mut self.kind {
            item.subtitle = Some((None, el));
        }
        self
    }

    /// Action controls at the end of a list item or empty row.
    pub fn actions(mut self, controls: impl IntoIterator<Item = El>) -> Self {
        match &mut self.kind {
            RowKind::Item(item) => item.actions.extend(controls),
            RowKind::Empty { control } => {
                *control = Some(super::Inline::loose().children(controls));
            }
            _ => {}
        }
        self
    }

    /// Lets a compact action stay beside a list item's title at narrow widths before wrapping.
    pub fn keep_actions_beside(mut self, keep: bool) -> Self {
        if let RowKind::Item(item) = &mut self.kind {
            item.keep_actions_beside = keep;
        }
        self
    }

    /// A block under the row's main line, inside the same row, such as a refusal or confirmation.
    pub fn under(mut self, block: Option<El>) -> Self {
        if let Some(el) = block {
            self.under.push(Block::custom(
                format!("{}.under.{}", self.key, self.under.len()),
                el,
            ));
        }
        self
    }

    /// Blocks under the row's main line, inside the same row.
    pub fn under_blocks(mut self, blocks: impl IntoIterator<Item = Block>) -> Self {
        self.under.extend(blocks);
        self
    }

    /// Blocks inside a recessed panel under the row's main line, such as an inline editor.
    pub fn under_panel(mut self, blocks: impl IntoIterator<Item = Block>) -> Self {
        self.panel.extend(blocks);
        self
    }

    fn build(self, as_list: bool, t: &Tokens) -> El {
        let part = |name: &str| format!("{}.{name}", self.key);
        let (under_key, panel_key) = (part("below"), part("panel"));
        let under = self.under;
        let panel = self.panel;
        let mut container = match self.kind {
            RowKind::Setting { control } => {
                let name = self.title.text();
                let said = door::gap(
                    col()
                        .grow(1.0)
                        .shrink()
                        .flex_basis(ROW_LABEL_FLOOR)
                        .min_w(0.0),
                    Space::S4,
                )
                .child(words(self.title, Type::Name, t.text_primary).wrap())
                .children(
                    (!self.copy.is_empty())
                        .then(|| words(self.copy, Type::Small, t.text_secondary).wrap()),
                )
                .children(self.note);
                let line = door::gaps(
                    row()
                        .flex_wrap()
                        .w_full()
                        .min_h(Size::Regular.height())
                        .items_center()
                        .child(said)
                        .child(control.max_w_frac(1.0)),
                    Space::S8,
                    Space::S16,
                );
                let role = if as_list { "listitem" } else { "group" };
                col()
                    .key(self.key)
                    .role(role)
                    .label(name)
                    .w_full()
                    .child(line)
            }
            RowKind::Fact { value, kind, tone } => {
                let said = format!("{} {}", self.title.text(), value.text());
                let ink = tone_ink(tone, t);
                let label = words(self.title, Type::Body, t.text_secondary)
                    .wrap()
                    .a11y_hidden();
                let value = words(value, kind, ink).wrap_anywhere().a11y_hidden();
                let line = door::gaps(
                    row()
                        .flex_wrap()
                        .w_full()
                        .items_center()
                        .child(
                            col()
                                .grow(1.0)
                                .shrink()
                                .flex_basis(FACT_LABEL)
                                .min_w(0.0)
                                .child(label),
                        )
                        .child(value.shrink().min_w(0.0).max_w_frac(1.0)),
                    Space::S4,
                    Space::S16,
                );
                let role = if as_list { "listitem" } else { "group" };
                col()
                    .key(self.key)
                    .role(role)
                    .label(said)
                    .w_full()
                    .child(line)
            }
            RowKind::Item(item) => {
                let ItemRow {
                    lead,
                    title_el,
                    subtitle,
                    actions,
                    keep_actions_beside,
                } = *item;
                let name = self.title.text();
                let sub_key = format!("{}.subtitle", self.key);
                let sub_el = subtitle.map(|(explicit, el)| match explicit {
                    Some(k) => el.key(k),
                    None => el.key(sub_key),
                });
                let title = title_el.unwrap_or_else(|| {
                    words(self.title, Type::Name, t.text_primary).wrap_anywhere()
                });
                let words_col = door::gap(col().grow(1.0).min_w(0.0), Space::S2)
                    .child(title)
                    .children(sub_el);
                let floor = if keep_actions_beside {
                    FACT_LABEL
                } else {
                    ROW_LABEL_FLOOR
                };
                let left = match lead {
                    Some(lead) => door::gap(
                        row()
                            .grow(1.0)
                            .shrink()
                            .flex_basis(floor)
                            .min_w(0.0)
                            .items_start(),
                        Space::S8,
                    )
                    .child(door::first_line_in(
                        lead,
                        Type::Small,
                        door::line_height(Type::Name),
                    ))
                    .child(words_col),
                    None => words_col.shrink().flex_basis(floor),
                };
                let controls = (!actions.is_empty()).then(|| {
                    door::gaps(row().flex_wrap().items_center(), Space::S4, Space::S4)
                        .max_w_frac(1.0)
                        .children(actions)
                });
                let line = door::gaps(
                    row()
                        .flex_wrap()
                        .w_full()
                        .min_h(Size::Regular.height())
                        .items_center()
                        .child(left)
                        .children(controls),
                    Space::S8,
                    Space::S12,
                );
                let role = if as_list { "listitem" } else { "group" };
                col()
                    .key(self.key)
                    .role(role)
                    .label(name)
                    .w_full()
                    .child(line)
            }
            RowKind::Empty { control } => {
                let text = self.title.text();
                let note = words(self.title, Type::Body, t.text_tertiary)
                    .key(self.key)
                    .role("note")
                    .label(text)
                    .wrap()
                    .grow(1.0)
                    .shrink()
                    .flex_basis(FACT_LABEL)
                    .min_w(0.0);
                let line = door::gaps(
                    row()
                        .flex_wrap()
                        .w_full()
                        .min_h(Size::Regular.height())
                        .items_center()
                        .child(note)
                        .children(control),
                    Space::S8,
                    Space::S12,
                );
                col().w_full().child(line)
            }
            RowKind::Block { block } => {
                let mut row = col().key(self.key).w_full().child(block.el);
                if as_list {
                    row = row.role("listitem");
                }
                row
            }
            RowKind::Stacked { block } => {
                let name = self.title.text();
                let head = door::gap(col().w_full(), Space::S4)
                    .child(words(self.title, Type::Name, t.text_primary).wrap())
                    .children(
                        (!self.copy.is_empty())
                            .then(|| words(self.copy, Type::Small, t.text_secondary).wrap()),
                    )
                    .children(self.note);
                let role = if as_list { "listitem" } else { "group" };
                door::gap(
                    col().key(self.key).role(role).label(name).w_full(),
                    Space::S8,
                )
                .child(head)
                .child(block.el)
            }
        };
        if !under.is_empty() {
            container = container
                .child(door::above(spaced(under, inner_gap, None), Space::S8).key(under_key));
        }
        if !panel.is_empty() {
            let box_el = door::corner(
                door::inset(
                    spaced(panel, inner_gap, None)
                        .fill(t.bg_panel)
                        .border(1.0, t.border),
                    Space::S16,
                    Space::S16,
                ),
                Radius::Control,
            );
            container = container.child(door::above(box_el, Space::S12).key(panel_key));
        }
        let inset = door::inset(container, Space::S16, Space::S12);
        if self.dimmed {
            crate::system::dim(inset)
        } else {
            inset
        }
    }
}

fn tone_ink(tone: Option<Tone>, t: &Tokens) -> Color {
    match tone {
        Some(Tone::Bad) => t.error,
        Some(Tone::Warn) => t.warning,
        Some(Tone::Good) => t.success,
        Some(Tone::Accent) => t.accent,
        Some(Tone::Neutral) => t.text_secondary,
        None => t.text_primary,
    }
}
