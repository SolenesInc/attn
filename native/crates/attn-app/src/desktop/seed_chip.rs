use std::collections::HashSet;
use std::sync::Arc;

use attn_client::Facts;
use attn_protocol::{Seed, SeedDocument, SeedNote, Session};
use attn_ui::Tokens;
use attn_ui::blocks::{Actions, Block, Card, HeaderPiece, Inline, Menu, Popover, Prose, Stack};
use attn_ui::colors::seed_state;
use attn_ui::system::{
    Button, IconSize, Link, ListRow, Look, Size, Type, glyph, keys_hint, meter_in_line, words,
};
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
use rune::{Color, El, Key, KeyEvent, Tx, row};
use rune_kit::Placement;

use super::fit::{Level, Widths};
use super::header_pop::{self, Pop, What};
use crate::State;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Kind {
    Crown,
    Seed,
    Plot,
    Multi,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Role {
    Plot,
    Tended,
    Crown,
}

#[derive(Clone, Debug, PartialEq, Hash)]
struct Entry {
    id: String,
    role: Role,
    title: String,
    status: String,
    fraction: Option<String>,
}

impl Entry {
    fn of(id: &str, seed: Option<&Seed>, role: Role) -> Entry {
        Entry {
            id: id.to_owned(),
            role,
            title: seed
                .map(|s| s.title.trim())
                .filter(|t| !t.is_empty())
                .unwrap_or(id)
                .to_owned(),
            status: seed.map_or("unknown", |s| s.status.as_str()).to_owned(),
            fraction: seed.and_then(fraction_of),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Hash)]
pub(crate) struct Chip {
    kind: Kind,
    label: String,
    status: String,
    opens: Option<String>,
    fraction: Option<String>,
    counts: Vec<(&'static str, i64)>,
    pub(super) repeats_title: bool,
    entries: Vec<Entry>,
    crown: Option<String>,
}

/// The title's width past which a seed gives its line's room to the facts beside it, from design A
/// on s-1kgw4h.
const LABEL_WANTED: f32 = 150.0;
/// The plot bar beside a seed, from design A on s-1kgw4h, and how many children keep a part of
/// their own in it: 14 parts stand 2 points wide with 2 between them.
const PLOT_BAR: f32 = 56.0;
const PLOT_ROOM: f32 = 58.0;
const PLOT_PARTS: i64 = 14;
const PLOT_ORDER: [&str; 5] = ["harvested", "growing", "parked", "withered", "planted"];
const PLANTED_REST: f32 = 0.35;
const MAX_ANCESTRY: usize = 32;

fn ancestry(seed: &Arc<Seed>, seeds: &[Arc<Seed>]) -> Vec<String> {
    let mut chain = Vec::new();
    let mut seen = HashSet::new();
    let mut current = Some(seed);
    while let Some(seed) = current.filter(|s| chain.len() < MAX_ANCESTRY && seen.insert(&s.id)) {
        chain.push(seed.id.clone());
        current = seed
            .edges
            .iter()
            .find(|e| e.kind == "part-of")
            .and_then(|e| seeds.iter().find(|s| s.id == e.to));
    }
    chain
}

fn common_plot(tended: &[Arc<Seed>], seeds: &[Arc<Seed>]) -> Option<Arc<Seed>> {
    let chains: Vec<Vec<String>> = tended.iter().map(|s| ancestry(s, seeds)).collect();
    let (first, rest) = chains.split_first()?;
    first
        .iter()
        .find(|id| rest.iter().all(|c| c.contains(id)))
        .and_then(|id| seeds.iter().find(|s| s.id == *id))
        .cloned()
}

pub(crate) fn state_label(status: &str) -> &'static str {
    match status {
        "planted" => "Planted",
        "growing" => "Growing",
        "parked" => "Parked",
        "harvested" => "Harvested",
        "withered" => "Withered",
        _ => "Unknown",
    }
}

fn state_meaning(status: &str) -> &'static str {
    match status {
        "planted" => "Open, not currently being tended.",
        "growing" => "Claimed and being worked on.",
        "parked" => "Paused. Tending it again resumes the work.",
        "harvested" => "The work is complete.",
        "withered" => "Closed without a harvest.",
        _ => "Seed details are not available yet.",
    }
}

fn plot_counts(seed: &Seed) -> Vec<(&'static str, i64)> {
    let Some(p) = &seed.plot_progress else {
        return Vec::new();
    };
    let planted = (p.total - p.growing - p.parked - p.done - p.withered).max(0);
    [
        ("growing", p.growing),
        ("parked", p.parked),
        ("harvested", p.done),
        ("withered", p.withered),
        ("planted", planted),
    ]
    .into_iter()
    .filter(|(_, n)| *n > 0)
    .collect()
}

fn fraction_of(seed: &Seed) -> Option<String> {
    seed.plot_progress
        .as_ref()
        .filter(|p| p.total > 0)
        .map(|p| format!("{}/{}", p.done, p.total))
}

fn normalized(title: &str) -> String {
    let kept: String = title
        .to_lowercase()
        .chars()
        .filter(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == ' ')
        .collect();
    kept.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub(crate) fn titles_repeat(a: &str, b: &str) -> bool {
    let (x, y) = (normalized(a), normalized(b));
    !x.is_empty() && !y.is_empty() && (x.starts_with(&y) || y.starts_with(&x))
}

pub(crate) fn of(session: &Session, seeds: &[Arc<Seed>], title: &str) -> Option<Chip> {
    let tended: Vec<Arc<Seed>> = seeds
        .iter()
        .filter(|s| {
            s.tender.as_ref().and_then(|t| t.session_id.as_deref()) == Some(session.id.as_str())
        })
        .cloned()
        .collect();
    let crown = session.seed_id.clone().filter(|id| !id.is_empty());
    let crown_entry = |id: &str| {
        Entry::of(
            id,
            seeds.iter().find(|s| s.id == id).map(|s| &**s),
            Role::Crown,
        )
    };
    let entry = |seed: &Arc<Seed>, role| Entry::of(&seed.id, Some(seed), role);
    let mut plot_seed = None;
    let (kind, mut entries) = match tended.as_slice() {
        [] => (Kind::Crown, vec![crown_entry(crown.as_deref()?)]),
        [one] => (Kind::Seed, vec![entry(one, Role::Tended)]),
        many => match common_plot(many, seeds) {
            Some(plot) => {
                plot_seed = Some(plot.clone());
                let mut entries = vec![entry(&plot, Role::Plot)];
                entries.extend(
                    many.iter()
                        .filter(|s| s.id != plot.id)
                        .map(|s| entry(s, Role::Tended)),
                );
                (Kind::Plot, entries)
            }
            None => (
                Kind::Multi,
                many.iter().map(|s| entry(s, Role::Tended)).collect(),
            ),
        },
    };
    if let Some(id) = &crown
        && kind != Kind::Crown
        && !entries.iter().any(|e| e.id == *id)
    {
        entries.push(crown_entry(id));
    }
    let first = &entries[0];
    let (label, status, opens, fraction, counts) = match kind {
        Kind::Crown | Kind::Seed => (
            first.title.clone(),
            first.status.clone(),
            Some(first.id.clone()),
            None,
            Vec::new(),
        ),
        Kind::Plot => (
            first.title.clone(),
            "plot".to_owned(),
            None,
            first.fraction.clone(),
            plot_seed.as_deref().map(plot_counts).unwrap_or_default(),
        ),
        Kind::Multi => (
            format!("tending {}", tended.len()),
            "multi".to_owned(),
            None,
            None,
            Vec::new(),
        ),
    };
    Some(Chip {
        kind,
        repeats_title: titles_repeat(title, &label),
        label,
        status,
        opens,
        fraction,
        counts,
        entries,
        crown,
    })
}

fn of_facts(session: &str, facts: &Facts) -> Option<Chip> {
    let session = facts.sessions.iter().find(|s| s.id == session)?;
    let title = crate::sidebar::display_name(session, &facts.harnesses);
    of(session, facts.garden.of(&facts.profiles.selected), &title)
}

impl Chip {
    fn aggregate(&self) -> bool {
        matches!(self.kind, Kind::Plot | Kind::Multi)
    }

    fn single(&self) -> bool {
        match self.entries.as_slice() {
            [_] => true,
            [first, second] => first.role == Role::Tended && second.role == Role::Crown,
            _ => false,
        }
    }

    fn name(&self) -> String {
        let state = match (self.kind, &self.fraction) {
            (Kind::Plot, Some(fraction)) => format!("{fraction} harvested"),
            (Kind::Plot | Kind::Multi, _) => "Growing".to_owned(),
            _ => state_label(&self.status).to_owned(),
        };
        let does = if self.opens.is_some() {
            "Open seed"
        } else {
            "Show seeds"
        };
        format!("{}, {state}. {does}", self.label)
    }
}

pub(crate) fn shown(session: &Session, facts: &Facts) -> bool {
    of(session, facts.garden.of(&facts.profiles.selected), "").is_some()
}

pub(crate) fn first_pick(session: &str, facts: &Facts) -> usize {
    of_facts(session, facts)
        .and_then(|c| c.entries.iter().position(|e| e.role != Role::Crown))
        .unwrap_or(0)
}

pub(crate) fn told(state: &State) -> Option<String> {
    let pop = state
        .window
        .desk
        .header_pop
        .open
        .as_ref()
        .filter(|p| p.what == What::Seed)?;
    let chip = of_facts(&pop.session, &state.facts)?;
    chip.single().then(|| chip.entries[0].id.clone())
}

/// The seed's button at the start of its line: its mark, its title where the header has not said
/// it, and its state when that is anything but growing. As its mark alone unless `titled`.
pub(super) fn piece(leaf: &str, session: &str, chip: &Chip, titled: bool, t: &Tokens) -> El {
    let anchor = header_pop::anchor(leaf, What::Seed);
    let pressed = (leaf.to_owned(), session.to_owned(), chip.opens.clone());
    let state = seed_state(&chip.status, t);
    let mut face = HeaderPiece::new().mark(attn_ui::icon::seed(&chip.status), state);
    if titled {
        face = face.words_keyed(
            format!("{anchor}.label"),
            chip.label.clone(),
            t.text_secondary,
            None,
        );
        if !chip.aggregate() && chip.status != "growing" {
            face = face.words(state_label(&chip.status), state);
        }
    }
    let button = face
        .button(anchor, chip.name(), t)
        .shrink()
        .min_w(0.0)
        .on_press(move |state: &mut State, tx: &mut Tx| {
            press(state, &pressed.0, &pressed.1, pressed.2.as_deref(), tx)
        });
    HeaderPiece::flush(header_pop::hovers(button, leaf, session, What::Seed))
}

pub(super) fn mark_width(chip: &Chip) -> f32 {
    HeaderPiece::new()
        .mark(attn_ui::icon::seed(&chip.status), Color::TRANSPARENT)
        .width()
}

/// How wide a seed's mark and title want to stand, up to where the title may be cut.
pub(super) fn wanted_width(chip: &Chip) -> f32 {
    HeaderPiece::new()
        .mark(attn_ui::icon::seed(&chip.status), Color::TRANSPARENT)
        .words_keyed(
            "",
            chip.label.clone(),
            Color::TRANSPARENT,
            Some(LABEL_WANTED),
        )
        .width()
}

/// A plot's bar, one part for each child up to `PLOT_PARTS` of them and one for each state past
/// that, and how many of its children are harvested. The count alone at `Level::Short`.
fn plot_face(chip: &Chip, level: Level, ink: impl Fn(&str) -> Color, count: Color) -> HeaderPiece {
    let face = HeaderPiece::new();
    let face = if level == Level::Full {
        let children: i64 = chip.counts.iter().map(|(_, n)| n).sum();
        let parts = PLOT_ORDER.iter().flat_map(|state| {
            let n = (chip.counts.iter())
                .find(|(s, _)| s == state)
                .map_or(0, |(_, n)| *n);
            let (parts, each) = if children > PLOT_PARTS {
                (1, n)
            } else {
                (n, 1)
            };
            std::iter::repeat_n((each as f32, ink(state)), parts as usize)
        });
        let bar = row().w(PLOT_ROOM).child(meter_in_line(PLOT_BAR, parts));
        face.drawn(bar, PLOT_ROOM)
    } else {
        face
    };
    face.words(chip.fraction.clone().unwrap_or_default(), count)
}

pub(super) fn plot(leaf: &str, chip: &Chip, level: Level, t: &Tokens) -> El {
    let ink = |state: &str| match state {
        "planted" => t.text_tertiary.alpha(PLANTED_REST),
        state => seed_state(state, t),
    };
    let said: Vec<String> = (chip.counts.iter())
        .map(|(state, n)| format!("{n} {state}"))
        .collect();
    let said = said.join(", ");
    plot_face(chip, level, ink, t.text_secondary)
        .build(t)
        .key(format!("tile.{leaf}.plot"))
        .role("img")
        .label(said.clone())
        .help(said)
}

impl Chip {
    pub(super) fn title(&self) -> &str {
        &self.label
    }
}

pub(super) fn plot_widths(chip: &Chip) -> Option<Widths> {
    chip.fraction.as_ref()?;
    let at = |level| plot_face(chip, level, |_| Color::TRANSPARENT, Color::TRANSPARENT).width();
    Some(Widths {
        full: at(Level::Full),
        short: Some(at(Level::Short)),
        icon: None,
    })
}

fn press(state: &mut State, leaf: &str, session: &str, opens: Option<&str>, tx: &mut Tx) {
    let pinned_here =
        header_pop::pinned_on(state, &header_pop::Host::Tile(leaf.to_owned()), What::Seed);
    match opens {
        Some(seed) if !pinned_here => open(state, seed, session, tx),
        _ => header_pop::press(state, leaf, session, What::Seed, tx),
    }
}

fn open(state: &mut State, seed: &str, session: &str, tx: &mut Tx) {
    header_pop::close(state);
    crate::garden::open_tile_beside(state, seed, Some(session.to_owned()), tx);
}

pub(crate) fn excerpt(body: &str, max: usize) -> String {
    let mut prose = String::new();
    let mut hidden = 0usize;
    for event in Parser::new_ext(body, Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH) {
        match event {
            Event::Start(Tag::CodeBlock(_) | Tag::Image { .. }) => hidden += 1,
            Event::End(TagEnd::CodeBlock | TagEnd::Image) => hidden -= 1,
            Event::Text(words) | Event::Code(words) if hidden == 0 => prose.push_str(&words),
            Event::SoftBreak
            | Event::HardBreak
            | Event::End(
                TagEnd::Paragraph | TagEnd::Heading(_) | TagEnd::Item | TagEnd::TableCell,
            ) => prose.push(' '),
            _ => {}
        }
    }
    let plain = prose.split_whitespace().collect::<Vec<_>>().join(" ");
    if plain.chars().count() <= max {
        return plain;
    }
    let clipped: String = plain.chars().take(max + 1).collect();
    let cut = clipped
        .rfind(' ')
        .filter(|&i| i * 100 > max * 65)
        .unwrap_or_else(|| {
            clipped
                .char_indices()
                .nth(max)
                .map_or(clipped.len(), |(i, _)| i)
        });
    format!("{}…", clipped[..cut].trim_end())
}

fn latest_note(document: Option<&SeedDocument>) -> Option<&SeedNote> {
    document?
        .notes
        .iter()
        .filter(|n| !matches!(n.kind.as_str(), "attach" | "detach" | "move" | "link"))
        .filter(|n| !n.body.trim().is_empty())
        .reduce(|latest, n| {
            if written(n) > written(latest) {
                n
            } else {
                latest
            }
        })
}

fn written(note: &SeedNote) -> i64 {
    crate::sidebar::queue::epoch_ms(&note.created_at).unwrap_or(i64::MIN)
}

fn seed_key(pop: &Pop, i: usize) -> String {
    format!("{}.seed.{i}", pop.surface())
}

/// How wide the seed popover stands: a seed's title of 50 characters keeps two lines in `Name`.
const POPOVER_W: f32 = 360.0;

pub(crate) fn popover(state: &State, pop: &Pop, t: &Tokens) -> Option<El> {
    let chip = of_facts(&pop.session, &state.facts)?;
    let single = chip.single();
    let surface = if single {
        context(state, pop, &chip, t)
    } else {
        list(state, pop, &chip, t)
    };
    let surface = surface
        .w(POPOVER_W)
        .on_hover_change(|state: &mut State, inside, tx: &mut Tx| {
            header_pop::hover_popover(state, inside, tx)
        });
    let surface = if pop.pinned {
        let ids: Vec<String> = chip.entries.iter().map(|e| e.id.clone()).collect();
        let session = pop.session.clone();
        surface
            .on_key(move |state: &mut State, ev: &KeyEvent, tx: &mut Tx| {
                list_key(state, &session, &ids, single, ev, tx)
            })
            .modal_tx(true, |state: &mut State, _: &mut Tx| {
                header_pop::close(state)
            })
            .modal_press_through(true)
    } else {
        surface
    };
    Some(rune_kit::popover::anchored(
        attn_ui::kit(t),
        surface,
        &pop.anchor(),
        Placement::BottomEnd,
        4.0,
    ))
}

fn context(state: &State, pop: &Pop, chip: &Chip, t: &Tokens) -> El {
    let surface_key = pop.surface();
    let primary = &chip.entries[0];
    let (document, error) = crate::garden::reading(&state.window.garden, &primary.id);
    let seed = document
        .map(|d| &d.seed)
        .or_else(|| garden_seed(state, &primary.id));
    let status = seed.map_or("unknown", |s| s.status.as_str());
    let now = state.window.now_ms;
    let elapsed = seed
        .map(|s| {
            let ago = crate::garden::model::ago(&s.state_changed_at, now);
            match (ago.is_empty(), s.state_changed_at_exact) {
                (true, _) => String::new(),
                (false, true) => ago,
                (false, false) => format!("~{ago}"),
            }
        })
        .unwrap_or_default();
    let ink = seed_state(status, t);
    let standing = Inline::top()
        .key(format!("{surface_key}.state"))
        .child(glyph(attn_ui::icon::seed(status), IconSize::Large, ink))
        .child(
            Stack::tight()
                .grow(1.0)
                .min_w(0.0)
                .child(words(state_label(status), Type::Name, ink))
                .child(words(state_meaning(status), Type::Small, t.text_tertiary).wrap()),
        )
        .children((!elapsed.is_empty()).then(|| words(elapsed, Type::Small, t.text_tertiary)));
    let latest = latest_note(document);
    let note_words = match (latest, error, document) {
        (Some(note), _, _) => excerpt(&note.body, 360),
        (None, Some(_), _) => "Latest note unavailable.".into(),
        (None, None, None) => "Loading latest note…".into(),
        (None, None, Some(_)) => "No notes yet.".into(),
    };
    let note_head = row()
        .w_full()
        .justify_between()
        .child(words(
            if latest.is_some_and(|n| n.kind == "handoff") {
                "Latest handoff"
            } else {
                "Latest note"
            },
            Type::Label,
            t.text_tertiary,
        ))
        .children(latest.map(|n| {
            words(
                crate::garden::model::ago(&n.created_at, now),
                Type::Small,
                t.text_tertiary,
            )
        }));
    let note = Card::new(format!("{surface_key}.note"))
        .push(note_head)
        .push(words(note_words, Type::Body, t.text_primary).wrap())
        .build(t)
        .label("Latest note");
    let reason = seed
        .and_then(|s| s.reason.as_deref())
        .map(str::trim)
        .filter(|r| !r.is_empty());
    let summary = seed.map(|s| excerpt(&s.body, 240)).unwrap_or_default();
    let outcome = match reason {
        Some(reason) => Some((
            if status == "harvested" {
                "Outcome"
            } else {
                "Reason"
            },
            excerpt(reason, 360),
        )),
        None if latest.is_none() && !summary.is_empty() => Some(("About this seed", summary)),
        None => None,
    };
    let reports_here = primary.role == Role::Crown || chip.crown.as_deref() == Some(&primary.id);
    let session = pop.session.clone();
    let reports_to = chip.entries.get(1).map(|crown| {
        let (id, session) = (crown.id.clone(), session.clone());
        let key = format!("{surface_key}.reports-to");
        let link: El = Link::new(key.clone(), format!("Reports to {} ↗", crown.title))
            .build(t)
            .into();
        Block::control(
            format!("{key}.line"),
            link.on_press(move |state: &mut State, tx: &mut Tx| open(state, &id, &session, tx)),
        )
    });
    let id = primary.id.clone();
    let open_seed: El = Button::new("Open seed ↗")
        .look(Look::Plain)
        .size(Size::Compact)
        .on_press(move |state: &mut State, tx: &mut Tx| open(state, &id, &session, tx))
        .build(t)
        .key(format!("{surface_key}.open"))
        .label(format!("Open seed {}", primary.id))
        .into();
    let mut blocks = vec![
        Block::custom(format!("{surface_key}.standing"), standing),
        Block::custom(format!("{surface_key}.latest"), note),
    ];
    blocks.extend(outcome.map(|(head, said)| {
        Block::custom(
            format!("{surface_key}.outcome"),
            Stack::tight()
                .w_full()
                .child(words(head, Type::Label, t.text_tertiary))
                .child(words(said, Type::Body, t.text_primary).wrap()),
        )
    }));
    if reports_here {
        blocks.push(
            Prose::hint(
                format!("{surface_key}.reports-here"),
                "This agent reports to this seed.",
            )
            .build(t),
        );
    }
    blocks.extend(reports_to);
    Popover::new(surface_key, primary.title.clone())
        .aside(words(primary.id.clone(), Type::Mono, t.text_tertiary))
        .push_all(blocks)
        .actions(Actions::new("open").push(open_seed))
        .build(t)
        .label("Seed context")
}

fn garden_seed<'a>(state: &'a State, id: &str) -> Option<&'a Seed> {
    crate::garden::seeds(state)
        .iter()
        .find(|s| s.id == id)
        .map(|s| &**s)
}

fn list(state: &State, pop: &Pop, chip: &Chip, t: &Tokens) -> El {
    let picked = state.window.desk.header_pop.picked;
    let rows = chip.entries.iter().enumerate().map(|(i, entry)| {
        let about = garden_seed(state, &entry.id)
            .map(|s| excerpt(s.reason.as_deref().unwrap_or(&s.body), 100))
            .unwrap_or_default();
        option(pop, chip, i, entry, about, pop.pinned && i == picked, t)
    });
    let menu = Menu::new(pop.surface(), "Seeds this agent is tending")
        .listbox()
        .rows(rows);
    let menu = if pop.pinned {
        menu.active(Some(seed_key(pop, picked)))
            .form([Block::custom(
                format!("{}.keys", pop.surface()),
                Inline::loose()
                    .child(keys_hint(
                        crate::vim::hint_caps(&state.facts.settings, &["↑", "↓"]),
                        "move",
                        t,
                    ))
                    .child(keys_hint(["↵"], "open", t))
                    .child(keys_hint(["esc"], "close", t)),
            )])
    } else {
        menu
    };
    menu.build(t)
}

fn option(
    pop: &Pop,
    chip: &Chip,
    i: usize,
    entry: &Entry,
    about: String,
    picked: bool,
    t: &Tokens,
) -> El {
    let fraction = entry.fraction.clone().filter(|_| entry.role == Role::Plot);
    let side = fraction.unwrap_or_else(|| state_label(&entry.status).to_owned());
    let reports = entry.role == Role::Crown || chip.crown.as_deref() == Some(&entry.id);
    let note = format!("{}{about}", if reports { "Reports here. " } else { "" });
    let status = if entry.role == Role::Plot {
        "plot"
    } else {
        entry.status.as_str()
    };
    let (id, session) = (entry.id.clone(), pop.session.clone());
    let row = ListRow::new(seed_key(pop, i), format!("{} · {side}", entry.title))
        .role("option")
        .unfocusable()
        .cursor(picked)
        .selected(picked)
        .lead(glyph(
            attn_ui::icon::seed(status),
            IconSize::Regular,
            seed_state(status, t),
        ))
        .title(entry.title.clone())
        .aside(words(side, Type::Small, t.text_tertiary))
        .on_press(move |state: &mut State, tx: &mut Tx| open(state, &id, &session, tx));
    let row = if note.is_empty() {
        row
    } else {
        row.subtitle(note, t)
    };
    row.build(t).focus_selected(picked).on_pointer_move_local(
        move |state: &mut State, _, tx: &mut Tx| {
            let pop = &mut state.window.desk.header_pop;
            if pop.picked == i {
                tx.live_only();
            } else {
                pop.picked = i;
            }
        },
    )
}

fn list_key(
    state: &mut State,
    session: &str,
    ids: &[String],
    single: bool,
    ev: &KeyEvent,
    tx: &mut Tx,
) -> bool {
    if single {
        if ev.key == Key::Enter
            && let Some(id) = ids.first()
        {
            open(state, id, session, tx);
            return true;
        }
        return false;
    }
    let key = crate::vim::list_key(&state.facts.settings, ev);
    let pop = &mut state.window.desk.header_pop;
    let last = ids.len().saturating_sub(1);
    let ctrl = |c: &str| ev.mods.ctrl && ev.key == Key::Text(c.into());
    if key == Key::Down || ctrl("n") {
        pop.picked = if pop.picked >= last {
            0
        } else {
            pop.picked + 1
        };
    } else if key == Key::Up || ctrl("p") {
        pop.picked = if pop.picked == 0 {
            last
        } else {
            pop.picked - 1
        };
    } else if ev.key == Key::Enter {
        if let Some(id) = ids.get(pop.picked.min(last)).cloned() {
            open(state, &id, session, tx);
        }
    } else {
        return false;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_title_repeats_another_that_starts_it_ignoring_case_punctuation_and_spacing() {
        for (a, b, repeats) in [
            (
                "Prototype options for the session pane header",
                "Prototype options for the session pane header strip",
                true,
            ),
            (
                "Fix the  Queue-Sidebar fit!",
                "fix the queuesidebar fit",
                true,
            ),
            ("Review the release", "Coordinate the release", false),
            ("", "Anything", false),
        ] {
            assert_eq!(titles_repeat(a, b), repeats, "{a} / {b}");
        }
    }
}
