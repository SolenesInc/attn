use std::rc::Rc;

use rune::{Color, El, IconSource, Key, KeyEvent, Tx};

use super::{AgentLead, AgentState, Arming, agent_title, asks_button};
use crate::system::{self, DotShape, DotSize, IconButton, IconSize, PillLook, Size, Type, words};
use crate::{Glyph, Tokens};

type Pressed<S> = Rc<dyn Fn(&mut S, &mut Tx)>;
/// Answers whether a pill was armed and is no longer.
type LetGo<S> = Rc<dyn Fn(&mut S, &mut Tx) -> bool>;

/// How far the setup of a Chief who never ran is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ChiefSetup {
    Unconfigured,
    Configuring,
    Starting,
}

impl ChiefSetup {
    pub fn wire(self) -> &'static str {
        match self {
            ChiefSetup::Unconfigured => "unconfigured",
            ChiefSetup::Configuring => "configuring",
            ChiefSetup::Starting => "starting",
        }
    }

    pub fn named(wire: &str) -> Option<ChiefSetup> {
        [
            ChiefSetup::Unconfigured,
            ChiefSetup::Configuring,
            ChiefSetup::Starting,
        ]
        .into_iter()
        .find(|setup| setup.wire() == wire)
    }
}

/// The pill of a Chief who is not set up yet, or is starting for the first time.
pub struct SetupPill<'a> {
    pub key: &'a str,
    pub name: &'a str,
    pub setup: ChiefSetup,
    /// Whether attn is at work on it, which takes no press.
    pub busy: bool,
    /// The logo of the harness it runs on, or none while harness logos are off.
    pub logo: Option<IconSource>,
}

impl SetupPill<'_> {
    pub fn build<S: 'static>(self, press: impl Fn(&mut S, &mut Tx) + 'static, t: &Tokens) -> El {
        let look = PillLook::Elevated;
        let cue = match self.setup {
            ChiefSetup::Unconfigured => "Set up",
            ChiefSetup::Configuring | ChiefSetup::Starting => "starting…",
        };
        let lead = match self.logo {
            Some(logo) => system::icon(logo, IconSize::Regular, t.state_idle).icon_one_color(),
            None => system::dot(t.state_idle, DotShape::Filled, DotSize::Regular),
        };
        let pill = system::pill_surface(self.key, format!("Set up {}", self.name), look, t)
            .role("button")
            .focusable(!self.busy)
            .a11y_value(self.setup.wire())
            .child(lead)
            .child(name(self.key, self.name, Type::Control, t.text_primary))
            .child(
                words(cue, Type::Control, reads(t.brand, look, t))
                    .key(format!("{}.pill", self.key))
                    .single_line(),
            );
        if self.busy {
            return pill;
        }
        let press: Pressed<S> = Rc::new(press);
        let entered = press.clone();
        pill.on_press(move |s: &mut S, tx: &mut Tx| press(s, tx))
            .on_key(move |s: &mut S, ev: &KeyEvent, tx: &mut Tx| {
                let enter = ev.key == Key::Enter;
                if enter {
                    entered(s, tx);
                }
                enter
            })
    }
}

/// The pill of a crew member with a session, whose press is the caller's.
pub struct ActivePill<'a> {
    key: &'a str,
    name: &'a str,
    lead: AgentLead<'a>,
    current: bool,
    closing: bool,
    asks: usize,
    help: Option<String>,
    ask: Option<Box<dyn FnOnce(El) -> El>>,
    actions: Option<IconButton>,
}

impl<'a> ActivePill<'a> {
    pub fn new(key: &'a str, name: &'a str, lead: AgentLead<'a>) -> Self {
        ActivePill {
            key,
            name,
            lead,
            current: false,
            closing: false,
            asks: 0,
            help: None,
            ask: None,
            actions: None,
        }
    }

    /// Its session is the one on screen.
    pub fn current(mut self, current: bool) -> Self {
        self.current = current;
        self
    }

    /// Its session is closing.
    pub fn closing(mut self, closing: bool) -> Self {
        self.closing = closing;
        self
    }

    /// How many asks it has open.
    pub fn asks(mut self, asks: usize) -> Self {
        self.asks = asks;
        self
    }

    pub fn help(mut self, help: impl Into<String>) -> Self {
        self.help = Some(help.into());
        self
    }

    pub fn on_ask<S: 'static>(mut self, press: impl Fn(&mut S, &mut Tx) + 'static) -> Self {
        self.ask = Some(Box::new(move |mark: El| mark.on_press(press)));
        self
    }

    pub fn on_actions<S: 'static>(mut self, press: impl Fn(&mut S, &mut Tx) + 'static) -> Self {
        self.actions = Some(more(self.key, self.name).on_press(press));
        self
    }

    pub fn build(self, t: &Tokens) -> El {
        let key = self.key;
        let look = match self.current {
            true => PillLook::Current,
            false => PillLook::Elevated,
        };
        let state = self.lead.state.unwrap_or(AgentState::Unknown);
        let (kind, ink) = agent_title(
            state,
            self.asks > 0,
            self.current,
            false,
            t.text_secondary,
            t,
        );
        let kind = match kind {
            Type::Name => Type::Control,
            _ => Type::Small,
        };
        let asks = (self.asks > 0).then(|| {
            let mark = asks_button(format!("{key}.ask"), self.asks, t);
            match self.ask {
                Some(press) => press(mark),
                None => mark,
            }
        });
        let pill = system::pill_surface(key, format!("Open {}", self.name), look, t)
            .role("button")
            .focusable(true)
            .a11y_value(state.wire())
            .child(self.lead.build(look.ground(t), t))
            .child(name(key, self.name, kind, ink))
            .children(asks)
            .children(self.closing.then(|| {
                words("closing…", Type::Mono, t.text_tertiary)
                    .key(format!("{key}.closing"))
                    .single_line()
            }))
            .children((self.actions).map(|more| El::from(more.ink(t.text_tertiary).build(t))));
        match self.help {
            Some(help) => pill.help(help),
            None => pill,
        }
    }
}

/// The pill of a crew member between sessions, whose press starts one: at once for the Chief, and
/// after a second press for the others, as [`super::Armed`] keeps it.
pub struct RestingPill<'a> {
    pub key: &'a str,
    pub name: &'a str,
    pub chief: bool,
    pub arming: Option<Arming>,
    pub mark: Glyph,
}

/// What a [`RestingPill`] does.
pub struct RestingDoes<S: 'static> {
    /// A press on the pill or on its mark.
    pub press: Pressed<S>,
    /// Escape in the armed pill, or a press outside it.
    pub disarm: LetGo<S>,
    /// A press on `•••`, which the pill leaves out without one.
    pub actions: Option<Pressed<S>>,
}

impl RestingPill<'_> {
    pub fn build<S: 'static>(self, does: RestingDoes<S>, t: &Tokens) -> El {
        let key = self.key;
        let armed = self.arming == Some(Arming::Armed);
        let label = match armed {
            true => format!("Start {} — click again to confirm", self.name),
            false => format!("Start {}", self.name),
        };
        let look = match armed {
            true => PillLook::Armed,
            false => PillLook::Quiet,
        };
        let ink = match (armed, self.chief) {
            (true, _) => t.text_primary,
            (false, true) => t.text_secondary,
            (false, false) => t.text_tertiary,
        };
        let armed_ink = reads(t.warning, look, t);
        let mark = system::icon_button(
            format!("{key}.start"),
            label.clone(),
            self.mark,
            IconSize::Small,
        )
        .size(Size::Small);
        let mark = match self.arming {
            None => mark.ink(t.text_dimmed),
            Some(_) => mark.ink(armed_ink).selected(true),
        };
        let (on_mark, on_pill) = (does.press.clone(), does.press);
        let pill = system::pill_surface(key, label, look, t)
            .role("listitem")
            .a11y_value(if armed { "armed" } else { "between sessions" })
            .child(name(key, self.name, Type::Small, ink))
            .children(armed.then(|| {
                words("confirm", Type::Tag, armed_ink)
                    .key(format!("{key}.confirm"))
                    .single_line()
            }))
            .child(El::from(
                mark.on_press(move |s: &mut S, tx: &mut Tx| on_mark(s, tx))
                    .build(t),
            ))
            .children((does.actions).map(|press| {
                let more = more(key, self.name).ink(t.text_dimmed);
                El::from(
                    more.on_press(move |s: &mut S, tx: &mut Tx| press(s, tx))
                        .build(t),
                )
            }))
            .on_press(move |s: &mut S, tx: &mut Tx| on_pill(s, tx));
        if !armed {
            return pill;
        }
        let (escaped, outside) = (does.disarm.clone(), does.disarm);
        let pill = pill.on_key(move |s: &mut S, ev: &KeyEvent, tx: &mut Tx| {
            ev.key == Key::Escape && escaped(s, tx)
        });
        crate::system::hears_press_outside(pill, move |s: &mut S, tx: &mut Tx| {
            outside(s, tx);
        })
    }
}

fn name(key: &str, name: &str, kind: Type, ink: Color) -> El {
    words(name.to_owned(), kind, ink)
        .key(format!("{key}.name"))
        .single_line()
        .truncate()
        .shrink()
        .min_w(0.0)
}

fn more(key: &str, name: &str) -> IconButton {
    system::icon_button(
        format!("{key}.actions"),
        format!("Actions for {name}"),
        "•••",
        IconSize::Small,
    )
    .size(Size::Small)
}

fn reads(ink: Color, look: PillLook, t: &Tokens) -> Color {
    crate::colors::moved_until_it_reads(ink, t.text_primary, look.ground(t), crate::colors::READS)
}
