//! A view drawn in its markdown tile: the parts the daemon checked, each by its draw function,
//! from the values of the view's sources.

pub(crate) mod agent;
mod answers;
mod commands;
mod draw;
mod keys;
mod script;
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
pub(crate) use keys::{on_key, send_key};
pub use script::FrameCost;
pub(crate) use script::{
    follow as follow_scripts, paste_image as paste_into_script, reconnected as scripts_reconnected,
    type_text as type_into_script,
};
pub(crate) use sounds::follow as follow_sounds;
pub(crate) use values::{Data, Scope};

/// What the window keeps for the views it shows, for as long as it lives: each view tile's tile
/// state, by tile, what is written and refused there, and the clips the views play.
#[derive(Default)]
pub struct Tiles {
    /// Rises with every change, so the tiles a view draws in build again.
    pub(crate) revision: u64,
    /// Rises only when a `one-by-one` changes which item it shows, so `sounds::follow` does not
    /// re-walk every view on unrelated tile state edits or playback ticks.
    pub(crate) steps_revision: u64,
    tiles: HashMap<TileKey, TileState>,
    /// The text being written into each tile's questions.
    pub(crate) writing: answers::Writing,
    /// The files being uploaded into each tile's file questions.
    pub(crate) choosing: answers::Choosing,
    /// Why the home last refused an answer, a send or a command, by tile, until it takes one.
    refusals: HashMap<TileKey, String>,
    pub(crate) sounds: sounds::Sounds,
    /// The text being typed into each entry, by tile, then by the entry's key.
    pub(crate) entries: HashMap<TileKey, HashMap<String, rune::TextEdit>>,
    /// The command waiting for the user's yes before it runs.
    pub(crate) confirming: Option<commands::Confirming>,
    /// Each scripted tile's script, with what it keeps.
    pub(crate) scripts: script::Scripts,
    /// Where the keyboard stands in the scripted tile that holds it.
    keyboard: script::Keyboard,
}

impl Tiles {
    /// The scripted tile the keyboard is inside.
    pub(crate) fn typing_in(&self) -> Option<&str> {
        self.keyboard.typing_in()
    }

    fn of(&self, place: &TileKey) -> TileState {
        self.tiles.get(place).cloned().unwrap_or_default()
    }

    fn change(&mut self, place: &TileKey, change: impl FnOnce(&mut TileState)) {
        change(self.tiles.entry(place.clone()).or_default());
        self.revision += 1;
    }

    /// Carries what the window keeps for each tile the daemon moved to the tile's new place.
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
    }

    /// Forgets the tile state of tiles no longer at their place.
    pub(crate) fn keep_only(&mut self, places: &std::collections::HashSet<TileKey>) {
        self.tiles.retain(|place, _| places.contains(place));
        self.refusals.retain(|place, _| places.contains(place));
        self.entries.retain(|place, _| places.contains(place));
        if self
            .confirming
            .as_ref()
            .is_some_and(|c| !places.contains(&c.place))
        {
            self.confirming = None;
            self.revision += 1;
        }
        self.writing.keep_only(places);
        self.choosing.keep_only(places);
        self.scripts.forget(places);
    }

    /// Keeps why the home refused the tile's last answer or send, or forgets it once one is taken.
    fn refused(&mut self, place: &TileKey, why: Option<String>) {
        let changed = match why {
            Some(why) => self.refusals.insert(place.clone(), why.clone()) != Some(why),
            None => self.refusals.remove(place).is_some(),
        };
        if changed {
            self.revision += 1;
        }
    }
}

/// Moves each value kept at a place in `moves` to the place it moved to.
fn carry<V>(kept: &mut HashMap<TileKey, V>, moves: &[(TileKey, TileKey)]) {
    let moved: Vec<(TileKey, V)> = (moves.iter())
        .filter_map(|(from, to)| kept.remove(from).map(|value| (to.clone(), value)))
        .collect();
    kept.extend(moved);
}

/// What a tile remembers about the view it shows: the highlight, the folded lists and the place
/// in each `one-by-one`, each by the key of what it is on.
#[derive(Clone, Default, Hash, PartialEq)]
pub(crate) struct TileState {
    highlight: Option<String>,
    folded: BTreeSet<String>,
    steps: BTreeMap<String, Steps>,
}

/// Where the user moved a `one-by-one` to, once they move it. Until then it rests on the first
/// item they have not kept or skipped. What they did with each item is an answer.
#[derive(Clone, Default, Hash, PartialEq)]
pub(crate) struct Steps {
    at: Option<usize>,
}

/// A part's way to draw itself: from its five doors and nothing else.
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

/// Everything a part reaches the rest of attn through.
pub(crate) struct Doors<'a> {
    /// Values in: the view's data around the part, and how each source stands.
    pub(crate) values: Scope<'a>,
    /// View commands: which run, how their runs stand, and the calls out.
    pub(crate) commands: Commands<'a>,
    /// Answers: what the user answered, and the drafts out.
    pub(crate) answers: Answers<'a>,
    /// Tile state: what the tile remembers about the part, and its changes.
    pub(crate) tile: TileDoor<'a>,
    /// Its box: where it stands, the theme, and what it draws pictures and links with.
    pub(crate) room: Room<'a>,
}

/// A part's tile state, and the handlers that change it.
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

    /// Whether the keys reach the part keyed `key`: the highlight is on it or on a part it is in.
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

    /// Folds the list, or the item of a `foldable` each, keyed `key`, or unfolds it, and puts
    /// the highlight on its heading.
    pub(crate) fn fold(&self, key: &str) -> impl Fn(&mut State) + 'static {
        let (place, key) = (self.place.clone(), key.to_owned());
        move |state: &mut State| keys::toggle_fold(state, &place, &key)
    }
}

/// Where a part stands and how it draws.
pub(crate) struct Room<'a> {
    /// The part's key: unique in the window, and the same each time the view draws.
    pub(crate) key: String,
    /// The heading the view wrote just above a list or an `each`, which it draws as its own.
    pub(crate) heading: Option<draw::Heading>,
    pub(crate) t: &'a Tokens,
    pub(crate) document: &'a Document,
    pub(crate) pictures: &'a Rc<HashMap<String, Option<Image>>>,
    pub(crate) heard: Heard<'a>,
    pub(crate) reduced_motion: bool,
}

/// The clips a view plays, on the machine its file is on.
#[derive(Clone, Copy)]
pub(crate) struct Heard<'a> {
    sounds: &'a sounds::Sounds,
    host: Option<&'a str>,
}

impl Heard<'_> {
    /// The clip `file` names in the view at `document`, when it names a file.
    pub(crate) fn clip(&self, document: &str, file: &str) -> Option<sounds::Clip> {
        clip(self.host, document, file)
    }

    /// How `clip` stands: whether it plays, how far it has played, and its length once known.
    pub(crate) fn of(&self, clip: &sounds::Clip) -> (attn_ui::blocks::Playing, f64, Option<f64>) {
        self.sounds.of(clip)
    }

    /// Plays `clip`, or pauses it while it plays.
    pub(crate) fn toggle(
        &self,
        clip: sounds::Clip,
    ) -> impl Fn(&mut State, &mut rune::Tx) + 'static {
        move |state: &mut State, _: &mut rune::Tx| sounds::toggle(state, &clip)
    }
}

/// The clip `file` names in the view at `document` on `host`, when it names a file.
fn clip(host: Option<&str>, document: &str, file: &str) -> Option<sounds::Clip> {
    match crate::markdown::links::resolve(document, file)? {
        crate::markdown::links::Target::Local(path) => Some(sounds::Clip {
            host: host.map(str::to_owned),
            path,
        }),
        _ => None,
    }
}

/// Each view tile this window draws, by the revision of its content and a hash of its
/// document, with the clips it draws now: the current item's alone in a `one-by-one`.
fn drawn_clips(state: &State) -> Vec<(TileKey, (u64, u64), Vec<sounds::Clip>)> {
    let Some((desktop, leaves)) = crate::desktop::drawn_leaves(state) else {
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
    /// The doors of the part `n` inside this one, reading inside `scope`.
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

/// `part`, drawn by its draw function, or its problem in its place.
fn part(part: &ViewPart, doors: &Doors<'_>) -> Block {
    if let Some(problem) = &part.problem {
        return draw::problem(&doors.room.key, problem, doors.room.t);
    }
    match DRAWN.get(&part.name) {
        Some(draw) => draw(part, doors),
        None => undrawn(part, doors),
    }
}

/// What a part this app has no drawing for draws: a notice naming it.
fn undrawn(part: &ViewPart, doors: &Doors<'_>) -> Block {
    draw::notice(
        &doors.room.key,
        &format!("attn cannot draw \"{}\" yet", part.name),
        doors.room.t,
    )
}

/// `parts`, one under another, each keyed by its place. A heading written just above a list
/// or an `each` moves into it, and a list folds and counts under it and hides with it. Prose
/// with nothing written in it, as an item's opening once its heading heads the item, draws
/// nothing.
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

/// The label, file and title text of a picture the view shows first, just above its title,
/// which draws as the view's mark, unless a list or an `each` under the title takes it.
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

/// The problems of the view that no part shows, such as a language line attn cannot read.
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

/// The minute the views shown draw their ages at: none when no view draws an age.
pub(crate) fn ticks(contents: &attn_client::TileContents, now_ms: i64) -> Option<i64> {
    let ages = contents.tiles.values().any(|c| c.has_ages);
    ages.then_some(now_ms / 60_000)
}

/// When the ages the shown views draw next read differently: at the next minute.
pub(crate) fn next_change(contents: &attn_client::TileContents, now_ms: i64) -> Option<i64> {
    ticks(contents, now_ms).map(|minute| (minute + 1) * 60_000)
}

/// The body of the markdown tile `tile` showing the view `view`, which `content` carries.
pub(crate) fn body(
    (tile, held, title): (&str, bool, &str),
    (session, send_key): (Option<&str>, Option<&str>),
    (content, view): (&attn_client::TileContent, &ViewDocument),
    machines: crate::machine::Machines,
    (tiles, pictures): (&Tiles, &crate::markdown::Pictures),
    (now_ms, following, reduced_motion): (i64, bool, bool),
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
        placed: Vec::new(),
        notebook_root: None,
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
        pictures.revision,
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
            typing: tiles.typing_in() == Some(tile),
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

/// Whether the view has answers for the user to send: questions to answer, or a script that
/// answered something.
pub(crate) fn sends(view: &ViewDocument, answers: Option<&attn_protocol::ViewAnswers>) -> bool {
    match script::of(view) {
        Some(_) => answers.is_some_and(|a| a.drafts.iter().any(|d| d.row.is_none())),
        None => keys::asks(&view.parts),
    }
}

/// The markdown a view shows, its prose and pictures with their values in place, so the
/// pictures it names load as a document's do.
pub(crate) fn shown_markdown(view: &ViewDocument) -> String {
    let data = Data::of(view);
    let mut shown = String::new();
    keys::each_text(&view.parts, &data.scope(0), &mut |text| {
        shown.push_str(&text);
        shown.push_str("\n\n");
    });
    shown
}

/// A key the person typed into the view at `place` while it holds the keyboard outside a
/// desktop, as the Asks panel's view does. Whether the view took it.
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

/// Takes the keyboard out of the script that holds it; whether one did.
pub(crate) fn leave_script(state: &mut State) -> bool {
    script::step_out(state)
}

/// The element that takes the keyboard of the view at `place`: its script's, when a script draws
/// it.
pub(crate) fn scripted_key(state: &State, place: &TileKey) -> Option<String> {
    script::scripted(state, place).map(|_| script::key(&place.tile))
}

/// A notice that says `what` is not available yet.
pub(crate) fn not_yet(key: &str, what: &str, t: &Tokens) -> Block {
    Notice::info(key.to_owned(), format!("{what} is not available yet")).build(t)
}
