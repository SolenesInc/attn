use std::collections::{BTreeMap, HashSet};
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use attn_client::TileKey;
use attn_protocol::{
    ModuleScreenReportMessage, ViewAnswer, ViewCommandCall, ViewDocument, ViewPart,
    ViewScriptReportMessage,
};
use attn_tile::{Ask, Asked, Data, Given};
use attn_ui::blocks::Block;
use rune::{ClipboardImage, El, Key, KeyEvent, Tx};
use serde_json::Value;

use super::commands::Phase;
use super::{Commands, Doors, answers, values};
use crate::State;
use crate::machine::Machines;

pub(crate) type Scripts = attn_tile::Scripts<State, TileKey>;

#[derive(Clone, Default)]
pub struct FrameCost(Arc<AtomicU64>);

impl FrameCost {
    pub fn record(&self, update_ms: f64) {
        self.0.store(update_ms.to_bits(), Ordering::Relaxed);
    }

    fn last_ms(&self) -> f64 {
        f64::from_bits(self.0.load(Ordering::Relaxed))
    }
}

pub(super) fn of(view: &ViewDocument) -> Option<&ViewPart> {
    (view.parts.iter()).find(|part| part.script.is_some() && part.problem.is_none())
}

pub(super) fn draw(part: &ViewPart, doors: &Doors<'_>) -> Block {
    Block::custom(doors.room.key.clone(), tile(part, doors))
}

pub(super) fn given_version(content: u64, tiles: u64, dark: bool, reduced_motion: bool) -> u64 {
    let mut hasher = std::hash::DefaultHasher::new();
    (content, tiles, dark, reduced_motion).hash(&mut hasher);
    hasher.finish()
}

pub(super) fn tile(part: &ViewPart, doors: &Doors<'_>) -> El {
    let Some(script) = &part.script else {
        return rune::col();
    };
    let given = || Given {
        values: (doors.values.named().into_iter())
            .map(|(name, value)| (name, data(value)))
            .collect(),
        answers: doors
            .answers
            .top()
            .map(|(name, value)| (name, data(&value)))
            .collect(),
        commands: doors.commands.own_names(),
        dark: doors.room.t.dark,
        reduced_motion: doors.room.reduced_motion,
        subject: Default::default(),
    };
    let version = doors.tile.given_version;
    let drawn = escape_leaves(doors.tile.scripts.draw(
        doors.tile.place,
        &doors.tile.place.tile,
        script,
        version,
        given,
    ));
    let hears_text =
        || (doors.tile.scripts.keys(doors.tile.place).iter()).any(attn_tile::TileKeys::hear_text);
    match doors.tile.typing && hears_text() {
        true => drawn.ime_cursor(),
        false => drawn,
    }
}

fn escape_leaves(drawn: El) -> El {
    drawn.on_key_preview(leave)
}

fn leave(state: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if ev.key != Key::Escape {
        return false;
    }
    leave_tile(state, tx);
    true
}

/// Leaves the tile holding attn's keyboard: attn's keys work again, and Return goes back in.
pub(crate) fn leave_tile(state: &mut State, tx: &mut Tx) {
    state.views.keyboard.inside = false;
    state.views.keyboard.unfocused = false;
    tx.blur();
}

/// Keeps attn's keyboard in its tile with no part of the screen focused, as when a field lets go
/// with nothing around it to take the keys.
pub(crate) fn keep_unfocused(state: &mut State, tx: &mut Tx) {
    tx.blur();
    state.views.keyboard.unfocused = true;
}

/// The tile whose screen has attn's keyboard inside it.
pub(crate) fn inside(state: &State) -> Option<&str> {
    state.views.keyboard.typing_in()
}

pub(super) fn key(tile: &str) -> String {
    format!("tile.{tile}.script")
}

#[derive(Default)]
pub(crate) struct Keyboard {
    holder: Option<String>,
    inside: bool,
    focus_asked: bool,
    unfocused: bool,
}

pub(super) fn holder(state: &State) -> Option<String> {
    (super::keys::held(state).map(|(tile, _)| tile)).or_else(|| crate::module::held(state))
}

fn hand_keyboard(state: &mut State, shown: &HashSet<TileKey>, tx: &mut Tx) {
    let holder = holder(state).filter(|tile| shown.iter().any(|place| &place.tile == tile));
    let keyboard = &mut state.views.keyboard;
    if keyboard.holder != holder {
        if let Some(left) = keyboard.holder.take()
            && tx.focus_within(&key(&left))
        {
            tx.blur();
        }
        keyboard.inside = holder.is_some();
        keyboard.holder = holder;
        keyboard.focus_asked = false;
        keyboard.unfocused = false;
    }
    let Some(tile) =
        (keyboard.holder.as_deref()).filter(|_| keyboard.inside && !keyboard.unfocused)
    else {
        return;
    };
    let layered = (shown.iter())
        .any(|place| place.tile == tile && !state.views.scripts.popovers(place).is_empty());
    if layered {
        state.views.keyboard.focus_asked = false;
        return;
    }
    if tx.focused().is_some() {
        keyboard.focus_asked = false;
    } else if !keyboard.focus_asked {
        tx.focus_when_shown(key(tile), false);
        keyboard.focus_asked = true;
    }
}

impl Keyboard {
    pub(super) fn typing_in(&self) -> Option<&str> {
        self.holder.as_deref().filter(|_| self.inside)
    }
}

pub(super) fn step_out(state: &mut State) -> bool {
    let keyboard = &mut state.views.keyboard;
    if keyboard.holder.is_none() || !keyboard.inside {
        return false;
    }
    keyboard.inside = false;
    keyboard.unfocused = false;
    true
}

pub(super) fn enter(state: &mut State, tile: &str, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if ev.key != Key::Enter || state.views.keyboard.holder.as_deref() != Some(tile) {
        return false;
    }
    state.views.keyboard.inside = true;
    state.views.keyboard.unfocused = false;
    tx.focus(key(tile), true);
    true
}

pub(crate) fn type_text(state: &mut State, text: &str, paste: bool, tx: &mut Tx) -> bool {
    let Some((tile, content)) = super::keys::held(state) else {
        return false;
    };
    if !tx.focus_within(&key(&tile)) {
        return false;
    }
    let place = TileKey {
        desktop: content.message.desktop_id.clone(),
        tile,
    };
    let keys = state.views.scripts.keys(&place);
    keys.iter().any(|keys| keys.text(state, text, paste, tx))
}

/// The largest pasted image a script hears, as PNG bytes.
pub(crate) const PASTE_LIMIT: usize = 20 * 1024 * 1024;

/// How long a pasted image stays in its view's folder of pastes.
const PASTE_KEPT: std::time::Duration = std::time::Duration::from_secs(24 * 60 * 60);

pub(crate) fn paste_image(state: &mut State, image: &ClipboardImage, tx: &mut Tx) -> bool {
    let Some((tile, content)) = super::keys::held(state) else {
        return false;
    };
    if !tx.focus_within(&key(&tile)) {
        return false;
    }
    let place = TileKey {
        desktop: content.message.desktop_id.clone(),
        tile,
    };
    let away = Machines::of(&state.facts).away(content.message.host.as_deref());
    let document = content.message.path.clone();
    let keys = state.views.scripts.keys(&place);
    let Some(keys) = keys.iter().find(|keys| keys.hear_paste()) else {
        return false;
    };
    let kept = away
        .map(|machine| format!("the image stays on this machine, and the view is on {machine}"));
    let event = pasted(kept, &document, image);
    keys.paste(state, event, tx)
}

/// What a script's `onPaste` hears of `image`: its size, and the path of the PNG written for
/// pastes into `document`, or why it was not written. `away` says why the program that would read
/// it cannot, when it runs on another machine.
fn pasted(
    away: Option<String>,
    document: &str,
    image: &ClipboardImage,
) -> Vec<(&'static str, Data)> {
    let (width, height) = image.size();
    let mut pasted = vec![
        ("kind", Data::from("image")),
        ("width", Data::Integer(width.into())),
        ("height", Data::Integer(height.into())),
    ];
    match written_paste(away, document, image.png()) {
        Ok(path) => pasted.push(("path", Data::from(path.to_string_lossy().into_owned()))),
        Err(why) => pasted.push(("error", Data::from(why))),
    }
    pasted
}

fn written_paste(away: Option<String>, document: &str, png: &[u8]) -> Result<PathBuf, String> {
    if let Some(why) = away {
        return Err(why);
    }
    if png.len() > PASTE_LIMIT {
        return Err(format!(
            "the image is {} MB, over the {} MB a view takes",
            png.len().div_ceil(1024 * 1024),
            PASTE_LIMIT / (1024 * 1024)
        ));
    }
    let folder = pastes_folder(document);
    let failed = |e: std::io::Error| format!("the image could not be written: {e}");
    private_folder(&folder).map_err(failed)?;
    forget_old_pastes(&folder);
    let file = folder.join(format!("{}.png", uuid::Uuid::new_v4()));
    private_file(&file, png).map_err(failed)?;
    Ok(file)
}

fn pastes_folder(document: &str) -> PathBuf {
    let mut hasher = std::hash::DefaultHasher::new();
    document.hash(&mut hasher);
    std::env::temp_dir()
        .join("attn-view-pastes")
        .join(format!("{:016x}", hasher.finish()))
}

fn forget_old_pastes(folder: &Path) {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return;
    };
    for entry in entries.flatten() {
        let old = (entry.metadata().and_then(|m| m.modified()))
            .is_ok_and(|at| at.elapsed().is_ok_and(|age| age > PASTE_KEPT));
        if old {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

#[cfg(unix)]
fn private_folder(folder: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt};
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(folder)?;
    let me = unsafe { libc::getuid() };
    for held in [folder.parent(), Some(folder)].into_iter().flatten() {
        let meta = std::fs::symlink_metadata(held)?;
        if !meta.is_dir() || meta.uid() != me || meta.mode() & 0o077 != 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                format!("{} is not a folder only you can open", held.display()),
            ));
        }
    }
    Ok(())
}

#[cfg(not(unix))]
fn private_folder(folder: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(folder)
}

#[cfg(unix)]
fn private_file(file: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(file)?
        .write_all(bytes)
}

#[cfg(not(unix))]
fn private_file(file: &Path, bytes: &[u8]) -> std::io::Result<()> {
    std::fs::write(file, bytes)
}

pub(super) fn scripted<'s>(
    state: &'s State,
    place: &TileKey,
) -> Option<&'s attn_client::TileContent> {
    (state.facts.tile_contents.get(place))
        .filter(|content| content.message.view.as_ref().and_then(of).is_some())
}

fn shown(state: &State, tx: &Tx) -> HashSet<TileKey> {
    let in_asks = crate::asks::panel::shown_view(state)
        .map(|(place, ..)| place)
        .filter(|place| scripted(state, place).is_some());
    let Some((desktop, leaves)) = crate::desktop::bodies_on_screen(state, tx) else {
        return in_asks.into_iter().collect();
    };
    (state.facts.tile_contents.tiles.iter())
        .filter(|(place, content)| {
            place.desktop == desktop.id
                && leaves.contains(&place.tile)
                && content.message.view.as_ref().and_then(of).is_some()
        })
        .map(|(place, _)| place.clone())
        .chain(in_asks)
        .collect()
}

pub(crate) fn follow(state: &mut State, now: f64, tx: &mut Tx) -> bool {
    crate::module::feed(state, tx);
    let mut shown = shown(state, tx);
    let modules = crate::module::shown(state, tx);
    shown.extend(modules.iter().cloned());
    hand_keyboard(state, &shown, tx);
    for place in &shown {
        if let Some(content) = scripted(state, place) {
            let view = content
                .message
                .view
                .as_ref()
                .expect("scripted holds a view");
            (state.views.scripts).hear(place, content.revision, || heard(view));
        }
    }
    let update_ms = state.frame_cost.last_ms();
    let follow = (state.views.scripts).follow(&shown, now, update_ms, tx);
    for asked in follow.asked {
        carry_out(state, asked, tx);
    }
    for called in follow.called {
        crate::module::carry_out(state, called, tx);
    }
    crate::markdown::images::follow_modules(state, &modules, tx);
    for report in state.views.scripts.reports() {
        let line = report.line.map(i64::from);
        let _ = match crate::module::running_at(state, &report.tile) {
            Some((screen, version)) => state.daemon.send(&ModuleScreenReportMessage {
                desktop_id: report.tile.desktop,
                tile_id: report.tile.tile,
                module: screen.module,
                screen: screen.name,
                version,
                runs: report.runs,
                problem: report.problem,
                line,
                ..ModuleScreenReportMessage::new()
            }),
            None if crate::surface::has_tile(state, &report.tile) => Ok(()),
            None => state.daemon.send(&ViewScriptReportMessage {
                desktop_id: report.tile.desktop,
                tile_id: report.tile.tile,
                runs: report.runs,
                problem: report.problem,
                line,
                ..ViewScriptReportMessage::new()
            }),
        };
    }
    follow.changed
}

pub(crate) fn reconnected(state: &mut State) {
    state.views.scripts.report_again();
}

fn carry_out(state: &mut State, Asked { tile: place, ask }: Asked<TileKey>, tx: &mut Tx) {
    let Some(content) = scripted(state, &place) else {
        return;
    };
    match ask {
        Ask::Answer { name, value } if place.desktop == attn_client::ASKS_DESKTOP => {
            if let Some(ask) = crate::asks::panel::ask_at(state, &place) {
                crate::asks::proposed(state, &ask, &name, &value_of(&value));
            }
        }
        Ask::Answer { name, value } => {
            let answer = ViewAnswer {
                part: Some(name),
                text: Some(value_of(&value).to_string()),
                ..ViewAnswer::default()
            };
            answers::give(state, &place, answer, tx);
        }
        Ask::Run { command, args } => {
            let view = content
                .message
                .view
                .as_ref()
                .expect("scripted holds a view");
            let line = of(view).map_or(0, |part| part.line);
            let ran = content.message.view_commands.as_deref().unwrap_or_default();
            let data = values::Data::of(view);
            let scope = data.scope(state.wall_ms());
            let commands = Commands::of(
                &place,
                view,
                ran,
                &state.views.entries,
                state.window.follow_next_turn,
            )
            .at(line);
            let call = ViewCommandCall {
                command,
                args: Vec::new(),
            };
            let run = match commands.phase(&call) {
                Phase::Unavailable(why) => Err(why),
                Phase::Busy => return,
                _ => Ok(commands.press(&call, &scope, None)),
            };
            match run {
                Ok(press) => press(state, said(&args), tx),
                Err(why) => state.views.refused(&place, Some(why)),
            }
        }
    }
}

fn said(args: &Data) -> Option<String> {
    match args {
        Data::Nil => None,
        Data::String(text) => Some(text.clone()),
        other => Some(value_of(other).to_string()),
    }
}

pub(super) fn answered(text: &str) -> Value {
    serde_json::from_str(text).unwrap_or_else(|_| Value::String(text.to_owned()))
}

pub(crate) fn value_of(data: &Data) -> Value {
    match data {
        Data::Nil => Value::Null,
        Data::Bool(b) => Value::Bool(*b),
        Data::Integer(i) => Value::from(*i),
        Data::Number(n) => serde_json::Number::from_f64(*n).map_or(Value::Null, Value::Number),
        Data::String(s) => Value::String(s.clone()),
        Data::List(items) => Value::Array(items.iter().map(value_of).collect()),
        Data::Map(fields) => Value::Object(
            fields
                .iter()
                .map(|(k, v)| (k.clone(), value_of(v)))
                .collect(),
        ),
    }
}

fn heard(view: &ViewDocument) -> BTreeMap<String, Data> {
    (values::Data::of(view).named().into_iter())
        .map(|(name, value)| (name, data(value)))
        .collect()
}

pub(crate) fn data(value: &Value) -> Data {
    match value {
        Value::Null => Data::Nil,
        Value::Bool(b) => Data::Bool(*b),
        Value::Number(n) => match n.as_i64() {
            Some(i) => Data::Integer(i),
            None => Data::Number(n.as_f64().unwrap_or_default()),
        },
        Value::String(s) => Data::String(s.clone()),
        Value::Array(items) => Data::List(items.iter().map(data).collect()),
        Value::Object(fields) => Data::Map(
            fields
                .iter()
                .map(|(k, v)| (k.clone(), data(v)))
                .collect::<BTreeMap<_, _>>(),
        ),
    }
}
