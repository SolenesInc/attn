mod answers;
mod commands;
mod draw;
pub(crate) mod keys;
pub(crate) mod script;
mod sounds;
mod start;
pub(crate) mod values;

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::rc::Rc;

use attn_client::TileKey;
use attn_protocol::{ViewDocument, ViewPart, ViewParts};
use attn_ui::Tokens;
use attn_ui::blocks::{Block, Notice, Reader, Surface};
use rune::{El, Image, ScrollSpec, col, memo};
use rune_kit::ScrollBar;

use crate::State;
use crate::markdown::Document;

pub(crate) use answers::{Answers, keep_paused as keep_writing};
pub(crate) use commands::{Commands, confirmation};
pub(crate) use keys::{is_held, on_key, send_key};
pub use script::FrameCost;
pub(crate) use script::{
    PASTE_LIMIT, data as data_of, follow as follow_scripts, holder as script_holder,
    inside as script_inside, keep_unfocused, key as script_key, leave_tile,
    paste_image as paste_into_script, reconnected as scripts_reconnected,
    type_text as type_into_script, value_of,
};
pub(crate) use sounds::follow as follow_sounds;
pub(crate) use values::{Data, Scope};

pub struct Tiles {
    shared: std::sync::Arc<crate::AppStore>,
    shared_rev: u64,
    window_key: Option<String>,
    pub(crate) revision: u64,
    pub(crate) steps_revision: u64,
    tiles: HashMap<TileKey, TileState>,
    pub(crate) writing: answers::Writing,
    pub(crate) choosing: answers::Choosing,
    refusals: HashMap<TileKey, String>,
    pub(crate) sounds: sounds::Sounds,
    pub(crate) entries: HashMap<TileKey, HashMap<String, rune::TextEdit>>,
    pub(crate) confirming: Option<commands::Confirming>,
    pub(crate) scripts: script::Scripts,
}

impl Default for Tiles {
    fn default() -> Tiles {
        let mut scripts = script::Scripts::default();
        scripts.keep_fields(|state: &mut crate::State| state.views.scripts.fields_mut());
        scripts.keep_pastes(crate::module::pasted);
        Tiles {
            shared: std::sync::Arc::default(),
            shared_rev: 0,
            window_key: None,
            revision: 0,
            steps_revision: 0,
            tiles: HashMap::new(),
            writing: Default::default(),
            choosing: Default::default(),
            refusals: HashMap::new(),
            sounds: Default::default(),
            entries: HashMap::new(),
            confirming: None,
            scripts,
        }
    }
}

impl Tiles {
    pub(crate) fn attach(&mut self, shared: std::sync::Arc<crate::AppStore>) {
        self.shared = shared;
        self.shared_rev = 0;
    }

    pub(crate) fn set_window_key(&mut self, key: Option<String>) {
        self.window_key = key;
    }

    pub(crate) fn reset_shared_rev(&mut self) {
        self.shared_rev = 0;
    }

    pub(crate) fn sync_shared(&mut self) -> bool {
        let (rev, tiles, refusals) = {
            let shared = self.shared.views.lock().unwrap();
            if shared.revision == self.shared_rev {
                return false;
            }
            (
                shared.revision,
                shared.tiles.clone(),
                shared.refusals.clone(),
            )
        };
        self.shared_rev = rev;
        let mut changed = false;
        if self.tiles != tiles {
            self.tiles = tiles;
            changed = true;
        }
        if self.refusals != refusals {
            self.refusals = refusals;
            changed = true;
        }
        if changed {
            self.revision += 1;
        }
        changed
    }

    fn of(&self, place: &TileKey) -> TileState {
        self.tiles.get(place).cloned().unwrap_or_default()
    }

    fn change(&mut self, place: &TileKey, change: impl FnOnce(&mut TileState)) {
        let entry = self.tiles.entry(place.clone()).or_default();
        change(entry);
        let updated = entry.clone();
        self.revision += 1;
        self.shared
            .publish_view_tile(place.clone(), updated, self.window_key.as_deref());
    }

    pub(crate) fn follow_moves(&mut self, moves: &[(TileKey, TileKey)]) {
        if moves.is_empty() {
            return;
        }
        carry(&mut self.tiles, moves);
        carry(&mut self.refusals, moves);
        carry(&mut self.entries, moves);
        if let Some(confirming) = &mut self.confirming
            && let Some((_, to)) = moves.iter().find(|(from, _)| *from == confirming.place)
        {
            confirming.place = to.clone();
        }
        self.writing.follow_moves(moves);
        self.choosing.follow_moves(moves);
        self.scripts.moved(moves);
        self.revision += 1;
        if self.window_key.is_none() {
            self.shared.follow_view_moves(moves);
        }
    }

    pub(crate) fn keep_only(&mut self, places: &std::collections::HashSet<TileKey>) -> bool {
        self.tiles.retain(|place, _| places.contains(place));
        self.refusals.retain(|place, _| places.contains(place));
        self.entries.retain(|place, _| places.contains(place));
        let cleared_confirming = self
            .confirming
            .as_ref()
            .is_some_and(|c| !places.contains(&c.place));
        if cleared_confirming {
            self.confirming = None;
            self.revision += 1;
        }
        self.writing.keep_only(places);
        self.choosing.keep_only(places);
        self.scripts.forget(places);
        if self.window_key.is_none() {
            self.shared.keep_only_views(places);
        }
        cleared_confirming
    }

    fn refused(&mut self, place: &TileKey, why: Option<String>) {
        let changed = match &why {
            Some(why) => self.refusals.insert(place.clone(), why.clone()) != Some(why.clone()),
            None => self.refusals.remove(place).is_some(),
        };
        if changed {
            self.revision += 1;
            self.shared
                .publish_view_refusal(place.clone(), why, self.window_key.as_deref());
        }
    }
}

fn carry<V>(kept: &mut HashMap<TileKey, V>, moves: &[(TileKey, TileKey)]) {
    let moved: Vec<(TileKey, V)> = (moves.iter())
        .filter_map(|(from, to)| kept.remove(from).map(|value| (to.clone(), value)))
        .collect();
    kept.extend(moved);
}

#[derive(Clone, Default, Hash, PartialEq)]
pub(crate) struct TileState {
    highlight: Option<String>,
    folded: BTreeSet<String>,
    steps: BTreeMap<String, Steps>,
}

#[derive(Clone, Default, Hash, PartialEq)]
pub(crate) struct Steps {
    at: Option<usize>,
}

type Draw = fn(&ViewPart, &Doors<'_>) -> Block;

/// The one table from part to draw function. A part the catalog gains has no field here until
/// it has a draw function, so the app does not build without one.
const DRAWN: ViewParts<Draw> = ViewParts {
    markdown: draw::markdown,
    media: draw::media,
    tasks: draw::tasks,
    question: draw::question,
    question_multi: draw::question,
    question_text: draw::question,
    question_file: draw::question,
    compare: draw::compare,
    data: draw::data,
    status: draw::status,
    facts: draw::facts,
    list: draw::list,
    table: draw::table,
    chart: draw::chart,
    each: draw::each,
    one_by_one: draw::one_by_one,
    entry: draw::entry,
    controls: draw::controls,
    commands: draw::commands,
    script: script::draw,
};

pub(crate) struct Doors<'a> {
    pub(crate) values: Scope<'a>,
    pub(crate) commands: Commands<'a>,
    pub(crate) answers: Answers<'a>,
    pub(crate) tile: TileDoor<'a>,
    pub(crate) room: Room<'a>,
}

pub(crate) struct TileDoor<'a> {
    place: &'a TileKey,
    state: &'a TileState,
    scripts: &'a script::Scripts,
    given_version: u64,
    typing: bool,
}

impl TileDoor<'_> {
    pub(crate) fn highlighted(&self, key: &str) -> bool {
        self.state.highlight.as_deref() == Some(key)
    }

    pub(crate) fn reaches(&self, key: &str) -> bool {
        self.state.highlight.as_deref().is_some_and(|h| {
            key == h
                || key
                    .strip_prefix(h)
                    .is_some_and(|rest| rest.starts_with('.'))
        })
    }

    pub(crate) fn folded(&self, key: &str) -> bool {
        self.state.folded.contains(key)
    }

    pub(crate) fn steps(&self, key: &str) -> Steps {
        self.state.steps.get(key).cloned().unwrap_or_default()
    }

    pub(crate) fn fold(&self, key: &str) -> impl Fn(&mut State) + 'static {
        let (place, key) = (self.place.clone(), key.to_owned());
        move |state: &mut State| keys::toggle_fold(state, &place, &key)
    }
}

pub(crate) struct Room<'a> {
    pub(crate) key: String,
    pub(crate) heading: Option<draw::Heading>,
    pub(crate) t: &'a Tokens,
    pub(crate) document: &'a Document,
    pub(crate) pictures: &'a Rc<HashMap<String, Option<Image>>>,
    pub(crate) heard: Heard<'a>,
    pub(crate) reduced_motion: bool,
}

#[derive(Clone, Copy)]
pub(crate) struct Heard<'a> {
    sounds: &'a sounds::Sounds,
    host: Option<&'a str>,
}

impl Heard<'_> {
    pub(crate) fn clip(&self, document: &str, file: &str) -> Option<sounds::Clip> {
        clip(self.host, document, file)
    }

    pub(crate) fn of(&self, clip: &sounds::Clip) -> (attn_ui::blocks::Playing, f64, Option<f64>) {
        self.sounds.of(clip)
    }

    pub(crate) fn toggle(
        &self,
        clip: sounds::Clip,
    ) -> impl Fn(&mut State, &mut rune::Tx) + 'static {
        move |state: &mut State, _: &mut rune::Tx| sounds::toggle(state, &clip)
    }
}

fn clip(host: Option<&str>, document: &str, file: &str) -> Option<sounds::Clip> {
    match crate::markdown::links::resolve(document, file)? {
        crate::markdown::links::Target::Local(path) => Some(sounds::Clip {
            host: host.map(str::to_owned),
            path,
        }),
        _ => None,
    }
}

fn drawn_clips(
    state: &State,
    vis: &crate::visibility::SurfaceVisibility,
) -> Vec<(TileKey, (u64, u64), Vec<sounds::Clip>)> {
    let Some((desktop, leaves)) = vis.screen(&state.facts) else {
        return Vec::new();
    };
    let mut drawn = Vec::new();
    for (place, content) in &state.facts.tile_contents.tiles {
        let message = &content.message;
        let Some(view) = &message.view else { continue };
        if place.desktop != desktop.id || !leaves.contains(&place.tile) {
            continue;
        }
        let host = message.host.as_deref().filter(|h| !h.is_empty());
        let mut found = Vec::new();
        keys::clips(
            &view.parts,
            &Data::of(view).scope(0),
            &format!("tile.{}.view", place.tile),
            (
                &|key, rows| keys::steps_at(state, place, key, rows),
                &state.views.of(place).folded,
            ),
            &mut found,
        );
        let clips = (found.into_iter())
            .filter_map(|(_, file)| clip(host, &message.path, &file))
            .collect();
        let document = sounds::document(&message.path, host, &message.content);
        drawn.push((place.clone(), (content.revision, document), clips));
    }
    drawn
}

impl<'a> Doors<'a> {
    fn inner(
        &self,
        n: impl std::fmt::Display,
        scope: Scope<'a>,
        heading: Option<draw::Heading>,
    ) -> Doors<'a> {
        Doors {
            values: scope,
            commands: self.commands.clone(),
            answers: self.answers.clone(),
            tile: TileDoor { ..self.tile },
            room: Room {
                key: format!("{}.{n}", self.room.key),
                heading,
                ..self.room
            },
        }
    }
}

fn part(part: &ViewPart, doors: &Doors<'_>) -> Block {
    if let Some(problem) = &part.problem {
        return draw::problem(&doors.room.key, problem, doors.room.t);
    }
    match DRAWN.get(&part.name) {
        Some(draw) => draw(part, doors),
        None => undrawn(part, doors),
    }
}

fn undrawn(part: &ViewPart, doors: &Doors<'_>) -> Block {
    draw::notice(
        &doors.room.key,
        &format!("attn cannot draw \"{}\" yet", part.name),
        doors.room.t,
    )
}

fn parts(parts: &[ViewPart], doors: &Doors<'_>) -> Vec<Block> {
    let mut drawn = Vec::new();
    let mut heading = None;
    let mut marked = false;
    for (i, shown) in parts.iter().enumerate() {
        if std::mem::take(&mut marked) {
            continue;
        }
        let next_takes_heading = parts
            .get(i + 1)
            .is_some_and(|p| (p.list.is_some() || p.each.is_some()) && p.problem.is_none());
        let mut inner = doors.inner(i, doors.values.clone(), heading.take());
        inner.commands = inner.commands.at(shown.line);
        if (shown.markdown.as_ref()).is_some_and(|p| p.text.is_empty()) {
            continue;
        }
        if let (true, Some(prose)) = (next_takes_heading, shown.markdown.as_ref()) {
            let text = inner.values.text(&prose.text);
            if let Some((above, last)) = draw::last_heading(&text) {
                heading = Some(last);
                if !above.trim().is_empty() {
                    drawn.push(draw::prose(&above, &inner));
                }
                continue;
            }
        }
        if let Some((label, file, text)) = view_mark(&parts[..i], shown, &parts[i + 1..], &inner) {
            drawn.push(draw::marked(&label, &file, &text, &inner));
            marked = true;
            continue;
        }
        drawn.push(part(shown, &inner));
    }
    drawn
}

/// The parts that draw nothing in the view's body, so a mark can come after them.
const UNSEEN_PARTS: [&str; 3] = ["data", "controls", "commands"];

fn view_mark(
    before: &[ViewPart],
    shown: &ViewPart,
    after: &[ViewPart],
    doors: &Doors<'_>,
) -> Option<(String, String, String)> {
    if !(before.iter()).all(|p| UNSEEN_PARTS.contains(&p.name.as_str())) {
        return None;
    }
    let media = shown.media.as_ref().filter(|_| shown.problem.is_none())?;
    let file = doors.values.text(&media.file);
    let prose = after
        .first()
        .filter(|p| p.problem.is_none())?
        .markdown
        .as_ref()?;
    let text = doors.values.text(&prose.text);
    let heads_next = (after.get(1))
        .is_some_and(|p| (p.list.is_some() || p.each.is_some()) && p.problem.is_none());
    let taken = heads_next && draw::last_heading(&text).is_some();
    (text.trim_start().starts_with("# ") && !taken && !draw::sounds(&file))
        .then(|| (doors.values.text(&media.label), file, text))
}

fn unplaced(view: &ViewDocument) -> Vec<&attn_protocol::ViewProblem> {
    let mut placed = Vec::new();
    keys::each_part(&view.parts, &mut |part| {
        placed.extend(part.problem.as_ref().map(|p| p.line))
    });
    view.problems
        .iter()
        .filter(|p| !placed.contains(&p.line))
        .collect()
}

pub(crate) fn ticks(contents: &attn_client::TileContents, now_ms: i64) -> Option<i64> {
    let ages = contents.tiles.values().any(|c| c.has_ages);
    ages.then_some(now_ms / 60_000)
}

pub(crate) fn next_change(contents: &attn_client::TileContents, now_ms: i64) -> Option<i64> {
    ticks(contents, now_ms).map(|minute| (minute + 1) * 60_000)
}

pub(crate) fn body(
    (tile, held, title): (&str, bool, &str),
    (session, send_key): (Option<&str>, Option<&str>),
    (content, view): (&attn_client::TileContent, &ViewDocument),
    machines: crate::machine::Machines,
    (tiles, pictures, openers): (
        &Tiles,
        &crate::markdown::Pictures,
        &crate::file_openers::Openers,
    ),
    (now_ms, following, reduced_motion, typing): (i64, bool, bool, bool),
    t: &Tokens,
) -> El {
    let scroll_key = crate::markdown::keys::view(tile);
    let host = content.message.host.as_deref().filter(|h| !h.is_empty());
    let away = crate::markdown::Away::of(&machines, host);
    let document = Document {
        path: content.message.path.clone(),
        session: session.map(str::to_owned),
        away: away.clone(),
        view: scroll_key.clone(),
        opens_seed: None,
        seed: None,
        part: None,
        ids: Default::default(),
        openers: openers.clone(),
        placed: Vec::new(),
        notebook_root: None,
        tile: Some(attn_client::TileKey {
            desktop: content.message.desktop_id.clone(),
            tile: tile.to_owned(),
        }),
    };
    let place = TileKey {
        desktop: content.message.desktop_id.clone(),
        tile: tile.to_owned(),
    };
    let mut state = tiles.of(&place);
    if held {
        state.highlight = keys::resting_highlight(view, tile, &state);
    }
    let highlight = state.highlight.clone();
    let ticks = content.has_ages.then_some(now_ms / 60_000);
    let refusal = tiles.refusals.get(&place).cloned();
    let version = (
        (
            content.revision,
            tiles.revision,
            session.is_some(),
            send_key,
        ),
        away,
        state.clone(),
        (pictures.revision, openers.clone()),
        (ticks, following),
        *t,
    );
    let pictures = pictures.of(host);
    let machine = machines.name(host);
    let heard = Heard {
        sounds: &tiles.sounds,
        host,
    };
    let room = || Room {
        key: format!("tile.{tile}.view"),
        heading: None,
        t,
        document: &document,
        pictures: &pictures,
        heard,
        reduced_motion,
    };
    let data = Data::of(view);
    let doors = || Doors {
        values: data.scope(now_ms),
        commands: Commands::of(
            &place,
            view,
            content.message.view_commands.as_deref().unwrap_or_default(),
            &tiles.entries,
            following,
        ),
        answers: Answers::of(&place, content.message.answers.as_ref(), tiles),
        tile: TileDoor {
            place: &place,
            state: &state,
            scripts: &tiles.scripts,
            given_version: script::given_version(
                content.revision,
                tiles.revision,
                t.dark,
                reduced_motion,
            ),
            typing,
        },
        room: room(),
    };
    let problems = || {
        unplaced(view)
            .into_iter()
            .map(|p| draw::problem(&format!("tile.{tile}.view.problem.{}", p.line), p, t))
    };
    let refused = || {
        refusal
            .as_deref()
            .map(|why| draw::notice(&format!("tile.{tile}.view.refused"), why, t))
    };
    let waiting = || start::notice(view, (&content.message.desktop_id, tile), &machine, t);
    if let Some(script) = script::of(view) {
        let doors = doors();
        let placed = (view.parts.iter()).filter_map(|part| {
            let problem = part.problem.as_ref()?;
            Some(draw::problem(
                &format!("tile.{tile}.view.problem.{}", problem.line),
                problem,
                t,
            ))
        });
        let notices: Vec<Block> = (waiting().into_iter())
            .chain(problems())
            .chain(placed)
            .chain(refused())
            .collect();
        let notices = (!notices.is_empty()).then(|| Reader::new().push_all(notices).bare(t));
        let sending =
            (session.is_some() && sends(view, content.message.answers.as_ref())).then(|| {
                Reader::new()
                    .push_all([draw::sending(
                        &format!("tile.{tile}.view.send"),
                        send_key,
                        &doors,
                    )])
                    .bare(t)
            });
        let drawn = col()
            .key(format!("tile.{tile}.view"))
            .fill(t.bg_tile)
            .role("group")
            .label(title.to_owned())
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .children(notices)
            .child(script::tile(script, &doors))
            .children(sending);
        let document = col()
            .key(scroll_key)
            .role("document")
            .label(title)
            .holds_keys(held)
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .child(drawn);
        return Surface::gutter(col().w_full().grow(1.0).min_h(0.0)).child(document);
    }
    let drawn = memo(format!("tile.{tile}.view"), version, || {
        let doors = doors();
        let sending = (sends(view, content.message.answers.as_ref()) && session.is_some())
            .then(|| draw::sending(&format!("tile.{tile}.view.send"), send_key, &doors));
        let stopped = start::stopped(view);
        let drawn = parts(&view.parts, &doors)
            .into_iter()
            .map(|part| if stopped { part.faded() } else { part });
        col()
            .key(format!("tile.{tile}.view"))
            .fill(t.bg_tile)
            .role("group")
            .label(title.to_owned())
            .w_full()
            .child(
                Reader::new()
                    .push_all(waiting())
                    .push_all(problems())
                    .push_all(drawn)
                    .push_all(refused())
                    .push_all(sending)
                    .bare(t),
            )
    });
    let (padding, _) = crate::markdown::card_fit(None, f32::INFINITY);
    let document = col()
        .key(scroll_key)
        .role("document")
        .label(title)
        .holds_keys(held);
    let document = match highlight {
        Some(key) => document.active_descendant(key),
        None => document,
    };
    let document = document
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .items_center()
        .child(crate::markdown::card(padding, drawn, t))
        .scroll_bar_styled(attn_ui::document_scroll_bar(t));
    Surface::gutter(col().w_full().grow(1.0).min_h(0.0)).child(document)
}

pub(crate) fn sends(view: &ViewDocument, answers: Option<&attn_protocol::ViewAnswers>) -> bool {
    match script::of(view) {
        Some(_) => answers.is_some_and(|a| a.drafts.iter().any(|d| d.row.is_none())),
        None => keys::asks(&view.parts),
    }
}

pub(crate) fn shown_markdown(view: &ViewDocument) -> String {
    let data = Data::of(view);
    let mut shown = String::new();
    keys::each_text(&view.parts, &data.scope(0), &mut |text| {
        shown.push_str(&text);
        shown.push_str("\n\n");
    });
    shown
}

pub(crate) fn take_key(
    state: &mut State,
    place: &TileKey,
    ev: &rune::KeyEvent,
    tx: &mut rune::Tx,
) -> bool {
    if ev.mods.cmd || ev.mods.ctrl || ev.mods.alt {
        return false;
    }
    script::enter(state, &place.tile, ev, tx)
        || keys::take(state, place, ev, keys::Hands::Person, tx)
}

pub(crate) fn leave_script(state: &mut State) -> bool {
    script::step_out(state)
}

pub(crate) fn scripted_key(state: &State, place: &TileKey) -> Option<String> {
    script::scripted(state, place).map(|_| script::key(&place.tile))
}

pub(crate) fn not_yet(key: &str, what: &str, t: &Tokens) -> Block {
    Notice::info(key.to_owned(), format!("{what} is not available yet")).build(t)
}
