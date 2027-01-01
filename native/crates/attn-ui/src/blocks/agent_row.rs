use rune::{Color, El, Tx};

use super::{AgentLead, AgentState, HeaderPiece, Inline, SettlingLine, agent_title, settling_line};
use crate::system::{
    self, IconButton, IconSize, ListRow, Reveal, TreeLines, Type, focus, layers, words,
};
use crate::{Glyph, Tokens};

type Press = Box<dyn FnOnce(El) -> El>;

/// One agent on a line of a list, as attn's sidebar shows it: its lead, its name, what it asks
/// and how long it has waited, with what can be done to it on hover.
pub struct AgentRow<'a> {
    key: String,
    name: String,
    lead: AgentLead<'a>,
    in_list: bool,
    still: bool,
    in_well: bool,
    in_view: bool,
    at_cursor: bool,
    ringed: bool,
    priority: bool,
    strong: bool,
    asks: usize,
    ask: Option<Press>,
    trailing: Option<String>,
    help: Option<String>,
    tint: Option<Color>,
    run: Option<El>,
    chain: Option<El>,
    settling: Option<SettlingLine<'a>>,
    settle: Option<IconButton>,
    snooze: Option<IconButton>,
    unsnooze: Option<IconButton>,
    actions: Option<IconButton>,
    subtitle: Option<String>,
    tree: Option<(u8, TreeLines)>,
}

impl<'a> AgentRow<'a> {
    /// The row `key` of the agent `name`, led by `lead`.
    pub fn new(key: impl Into<String>, name: impl Into<String>, lead: AgentLead<'a>) -> Self {
        AgentRow {
            key: key.into(),
            name: name.into(),
            lead,
            in_list: true,
            still: false,
            in_well: false,
            in_view: false,
            at_cursor: false,
            ringed: false,
            priority: false,
            strong: false,
            asks: 0,
            ask: None,
            trailing: None,
            help: None,
            tint: None,
            run: None,
            chain: None,
            settling: None,
            settle: None,
            snooze: None,
            unsnooze: None,
            actions: None,
            subtitle: None,
            tree: None,
        }
    }

    /// Whether the list around it holds the keyboard, or the row takes it as a button of its own.
    pub fn in_list(mut self, in_list: bool) -> Self {
        self.in_list = in_list;
        self
    }

    /// The row takes no press.
    pub fn still(mut self, still: bool) -> Self {
        self.still = still;
        self
    }

    /// The agent owes the person a turn, so its row lies in the list's well.
    pub fn in_well(mut self, in_well: bool) -> Self {
        self.in_well = in_well;
        self
    }

    /// The agent is the one on screen.
    pub fn in_view(mut self, in_view: bool) -> Self {
        self.in_view = in_view;
        self
    }

    /// The list's keyboard cursor is on the row.
    pub fn at_cursor(mut self, at_cursor: bool) -> Self {
        self.at_cursor = at_cursor;
        self
    }

    /// The row stands in the ring that ties it to what is open about it.
    pub fn ringed(mut self, ringed: bool) -> Self {
        self.ringed = ringed;
        self
    }

    pub fn priority(mut self, priority: bool) -> Self {
        self.priority = priority;
        self
    }

    /// The name stands out whatever the agent's state is, as of one that waits for the person.
    pub fn strong(mut self, strong: bool) -> Self {
        self.strong = strong;
        self
    }

    /// How many asks the agent has open.
    pub fn asks(mut self, asks: usize) -> Self {
        self.asks = asks;
        self
    }

    /// A press on the mark of its open asks.
    pub fn on_ask<S: 'static>(mut self, press: impl Fn(&mut S, &mut Tx) + 'static) -> Self {
        self.ask = Some(Box::new(move |mark: El| mark.on_press(press)));
        self
    }

    /// How long it has waited, or when it wakes: after the mark of its open asks, and in view with
    /// it under the pointer, or giving way to the hover controls where it has none.
    pub fn trailing(mut self, trailing: Option<String>) -> Self {
        self.trailing = trailing.filter(|said| !said.is_empty());
        self
    }

    pub fn help(mut self, help: impl Into<String>) -> Self {
        self.help = Some(help.into());
        self
    }

    /// The wash over the row, such as [`agent_tint`].
    pub fn tint(mut self, tint: Option<Color>) -> Self {
        self.tint = tint;
        self
    }

    /// The automation run it works on, as [`run_mark`].
    pub fn run(mut self, run: Option<El>) -> Self {
        self.run = run;
        self
    }

    /// The button that opens its agent chain, as [`chain_mark`].
    pub fn chain(mut self, chain: Option<El>) -> Self {
        self.chain = chain;
        self
    }

    /// A line under its name, such as who started it.
    pub fn subtitle(mut self, subtitle: Option<String>) -> Self {
        self.subtitle = subtitle.filter(|said| !said.is_empty());
        self
    }

    /// Where it stands in a tree: how deep, and the lines its indent draws.
    pub fn tree(mut self, tree: Option<(u8, TreeLines)>) -> Self {
        self.tree = tree;
        self
    }

    pub fn settling(mut self, settling: Option<SettlingLine<'a>>) -> Self {
        self.settling = settling;
        self
    }

    fn control<S: 'static>(
        &self,
        what: &str,
        said: &str,
        glyph: impl Into<Glyph>,
        press: impl Fn(&mut S, &mut Tx) + 'static,
    ) -> Option<IconButton> {
        let label = format!("{said} {}", self.name);
        Some(row_control(&self.key, what, label, glyph).on_press(press))
    }

    pub fn on_settle<S: 'static>(mut self, press: impl Fn(&mut S, &mut Tx) + 'static) -> Self {
        self.settle = self.control("settle", "Settle", "✓", press);
        self
    }

    pub fn on_snooze<S: 'static>(mut self, press: impl Fn(&mut S, &mut Tx) + 'static) -> Self {
        self.snooze = self.control("snooze", "Snooze", crate::glyph::MOON, press);
        self
    }

    pub fn on_unsnooze<S: 'static>(mut self, press: impl Fn(&mut S, &mut Tx) + 'static) -> Self {
        self.unsnooze = self.control("unsnooze", "Unsnooze", "↩", press);
        self
    }

    pub fn on_actions<S: 'static>(mut self, press: impl Fn(&mut S, &mut Tx) + 'static) -> Self {
        self.actions = self.control("actions", "Actions for", "•••", press);
        self
    }

    /// The row, whose press is the caller's.
    pub fn build(self, t: &Tokens) -> El {
        let key = self.key;
        let surface = if self.in_well {
            ListRow::well_surface(t)
        } else {
            t.bg_panel
        };
        let state = self.lead.state.unwrap_or(AgentState::Unknown);
        let (kind, ink) = match self.strong {
            true => (Type::Name, t.text_primary),
            false => agent_title(
                state,
                self.asks > 0,
                self.in_view,
                self.in_well,
                t.text_tertiary,
                t,
            ),
        };
        let title = agent_identity(&key, self.priority, t).shrink().child(
            words(self.name.clone(), kind, ink)
                .single_line()
                .truncate()
                .shrink(),
        );
        let mut line = ListRow::new(key.clone(), format!("Open {}", self.name))
            .on(surface)
            .cursor(self.at_cursor)
            .title_el(title)
            .in_view(self.in_view);
        if let Some(subtitle) = self.subtitle {
            line = line.subtitle(subtitle, t);
        }
        if let Some((depth, lines)) = self.tree {
            line = line.depth(depth).tree_lines(lines.full_lead());
        }
        if self.in_list {
            line = line.role("listitem").unfocusable();
        }
        if self.still {
            line = line.still();
        }
        let ground = line.ground(t);
        line = line
            .lead(self.lead.build(ground, t))
            .tint(self.tint)
            .hover_controls(
                [self.unsnooze, self.snooze, self.actions, self.settle]
                    .into_iter()
                    .flatten(),
            );
        let asks_key = format!("{key}.ask");
        let asks = match (self.asks, self.ask) {
            (0, _) => None,
            (count, Some(press)) => Some(press(asks_button(asks_key, count, t))),
            (count, None) => Some(asks_marker(asks_key, count, t)),
        };
        let asking = asks.is_some();
        line = line.mark_control(asks).controls(self.chain, Reveal::Always);
        if let Some(run) = self.run {
            line = line.badge(run);
        }
        if let Some(trailing) = self.trailing {
            let age = words(trailing, Type::Mono, t.text_dimmed).key(format!("{key}.age"));
            line = if asking {
                line.kept_aside(age)
            } else {
                line.aside(age)
            };
        }
        let row = line.build(t).a11y_value(state.wire());
        let row = match self.help {
            Some(help) => row.help(help),
            None => row,
        };
        let row = if self.ringed {
            ListRow::ringed(row, t)
        } else {
            row
        };
        row.children(self.settling.map(|line| settling_line(&key, line, t)))
    }
}

/// A hover control of the row `row_key`, keyed under it as `what`.
pub fn row_control(
    row_key: &str,
    what: &str,
    label: impl Into<String>,
    glyph: impl Into<Glyph>,
) -> IconButton {
    system::icon_button(format!("{row_key}.{what}"), label, glyph, IconSize::Small)
}

/// The wash over an agent's row: chosen while a peek at it is `picked`, and failed while its
/// machine is `offline`.
pub fn agent_tint(picked: bool, offline: bool, t: &Tokens) -> Option<Color> {
    if picked {
        Some(t.accent)
    } else {
        offline.then_some(t.error)
    }
}

/// The start of an agent's name in the row `row_key`: its flag, when it has `priority`.
fn agent_identity(row_key: &str, priority: bool, t: &Tokens) -> El {
    Inline::joined()
        .key(format!("{row_key}.identity"))
        .children(priority.then(|| priority_flag(row_key, t)))
}

pub fn priority_flag(row_key: &str, t: &Tokens) -> El {
    system::icon(&crate::icon::FLAG, IconSize::Regular, t.brand)
        .key(format!("{row_key}.priority"))
        .role("img")
        .label("Priority")
}

fn said_mark(key: impl Into<String>, count: usize, mark: El) -> El {
    let said = format!("{count} open {}", if count == 1 { "ask" } else { "asks" });
    mark.key(key.into()).role("img").label(said)
}

/// How many asks an agent has open, `count` of them, keyed `key`.
pub fn asks_marker(key: impl Into<String>, count: usize, t: &Tokens) -> El {
    said_mark(key, count, system::ask_mark(count, t))
}

/// [`asks_marker`] for the questions of a bot, its workers or its routines.
pub fn bot_asks_marker(key: impl Into<String>, count: usize, t: &Tokens) -> El {
    said_mark(key, count, system::bot_ask_mark(count, t))
}

/// [`asks_marker`] as a button, for a line that opens the asks from it.
pub fn asks_button(key: impl Into<String>, count: usize, t: &Tokens) -> El {
    pressed(asks_marker(key, count, t), t.accent, t)
}

/// [`bot_asks_marker`] as a button.
pub fn bot_asks_button(key: impl Into<String>, count: usize, t: &Tokens) -> El {
    pressed(bot_asks_marker(key, count, t), t.state_waiting, t)
}

fn pressed(mark: El, ink: Color, t: &Tokens) -> El {
    let mark = mark.role("button").focusable(true);
    focus::ring(layers::pressable(mark, ink, t), t)
}

/// The automation run the agent of `row_key` works on: `said` in full, with `definition` and the
/// pull request's `number` as its value.
pub fn run_mark(
    row_key: &str,
    said: impl Into<String>,
    definition: &str,
    number: Option<i64>,
    t: &Tokens,
) -> El {
    let value = match number {
        Some(n) => format!("{definition} #{n}"),
        None => definition.to_owned(),
    };
    Inline::joined()
        .key(format!("{row_key}.run"))
        .role("img")
        .label(said)
        .a11y_value(value)
        .child(words(crate::glyph::BOLT, Type::Mono, t.text_tertiary))
        .children(number.map(|n| {
            words(format!("#{n}"), Type::Mono, t.text_tertiary)
                .key(format!("{row_key}.run.number"))
                .single_line()
        }))
}

/// The button `key` that opens an agent's chain, drawn as its role's `mark`.
pub fn chain_mark(key: impl Into<String>, label: impl Into<String>, mark: Glyph, t: &Tokens) -> El {
    HeaderPiece::new()
        .mark(mark, t.text_tertiary)
        .button(key.into(), label.into(), t)
}
