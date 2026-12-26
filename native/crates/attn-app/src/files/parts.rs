//! The `ui.video` parts of module screens, on the engine of [`super::videos`]: which ones a window
//! draws, what their scripts ask, and how each stands.

use attn_client::TileKey;
use attn_protocol::go_values::PLAYER_FILE_TYPES;
use attn_tile::{NoVideos, VideoAct, VideoFile, VideoNow, VideoStage};
use rune::Tx;

use super::player::{self, LEAP};
use super::videos::{self, Place, Recording, Shown, Stage, Video, videos};
use crate::State;
use crate::asks::panel::ScreenFile;
use crate::visibility::SurfaceVisibility;

fn recording_of(file: &VideoFile) -> Recording {
    Recording {
        host: file.machine.clone(),
        path: file.path.clone(),
    }
}

pub(super) fn shown(state: &State, vis: &SurfaceVisibility) -> Vec<Shown> {
    if !state.scripts.draws_videos() {
        return Vec::new();
    }
    let screens = crate::module::shown(state, vis);
    let unseen = crate::module::unseen(state, vis, &screens);
    let mut shown = Vec::new();
    for screen in screens {
        for drawn in state.scripts.videos(&screen).unwrap_or_default() {
            shown.push(Shown {
                recording: recording_of(&drawn.file),
                seen: !unseen.contains(&screen),
                points: drawn.points,
                place: Place::Part {
                    screen: screen.clone(),
                    key: drawn.key,
                },
            });
        }
    }
    shown
}

/// Whether the last drawing of the part's screen in this window has it no more. A screen that has
/// yet to draw, as after its script restarts, still counts as having it.
pub(super) fn is_undrawn(state: &State, place: &Place) -> bool {
    let Place::Part { screen, key } = place else {
        return false;
    };
    (state.scripts.videos(screen)).is_some_and(|drawn| !drawn.iter().any(|part| part.key == *key))
}

pub(super) fn carry_out(state: &mut State, tx: &mut Tx) {
    for (screen, key, act) in state.scripts.take_video_acts() {
        if act == VideoAct::OpenElsewhere {
            let drawn = state.scripts.videos(&screen).unwrap_or_default();
            if let Some(part) = drawn.iter().find(|part| part.key == key) {
                let address = recording_of(&part.file).address();
                super::open(state, super::Link::in_system_app(address), tx);
            }
            continue;
        }
        videos::control(state, &Place::Part { screen, key }, |video| match act {
            VideoAct::Play => video.set_playing(true),
            VideoAct::Pause => video.set_playing(false),
            VideoAct::Seek(seconds) => video.leap_to(seconds),
            VideoAct::Leap(jumps) => video.leap(f64::from(jumps) * LEAP),
            VideoAct::Step(frames) => video.step(frames),
            VideoAct::Speed(speed) => video.set_speed(speed),
            VideoAct::Drag { share, lets_go } => video.drag_to(share.into(), lets_go),
            VideoAct::TryAgain => video.again(),
            VideoAct::OpenElsewhere => {}
        });
    }
}

fn now_of(video: &Video) -> VideoNow {
    let playback = video.playback();
    let playback = playback.as_ref();
    VideoNow {
        stage: match video.stage() {
            Stage::Loading => VideoStage::Loading,
            Stage::Failed(why) => VideoStage::Failed(why),
            Stage::Ready => VideoStage::Ready,
        },
        player: video.player().cloned(),
        size: video.size(),
        playing: playback.is_some_and(|now| now.playing),
        waiting: playback.is_some_and(|now| now.waiting),
        stepped: playback.is_some_and(|now| now.stepped),
        at: playback.map_or(0.0, |now| now.at),
        length: playback.map(|now| now.length),
        speed: video.speed(),
        moves: playback.map_or(0, |now| now.moves),
    }
}

/// Gives each screen how its videos stand, and says whether one has to draw again.
pub(super) fn give(state: &mut State, shown: &[Shown]) -> bool {
    let given: Vec<(TileKey, String, VideoNow)> = {
        let videos = videos(state);
        (shown.iter())
            .filter_map(|shown| {
                let Place::Part { screen, key } = &shown.place else {
                    return None;
                };
                let now = videos.get(&shown.place).map(now_of).unwrap_or_default();
                Some((screen.clone(), key.clone(), now))
            })
            .collect()
    };
    let mut changed = false;
    for (screen, key, now) in given {
        changed |= state.scripts.give_video(&screen, &key, now);
    }
    changed
}

/// Tells the screens why attn plays no videos, while it plays none.
pub(super) fn say_why_not(state: &mut State) {
    let why = player::why_not(state).map(|said| NoVideos {
        said,
        opens_elsewhere: true,
    });
    state.scripts.play_no_videos(why);
}

/// Whether the screen at `screen` draws a video that is still on its way.
pub(crate) fn loading(state: &State, screen: &TileKey) -> bool {
    let drawn = state.scripts.videos(screen).unwrap_or_default();
    let videos = videos(state);
    player::enabled(state)
        && drawn.into_iter().any(|part| {
            let place = Place::Part {
                screen: screen.clone(),
                key: part.key,
            };
            (videos.get(&place)).is_none_or(|video| video.stage() == Stage::Loading)
        })
}

fn recording_in(file: &ScreenFile) -> Recording {
    Recording {
        host: file.host.clone(),
        path: file.path.clone(),
    }
}

/// Has the video `file`, which the person opened in the module's screen at `screen`, play there
/// from `at`.
pub(crate) fn open(
    state: &State,
    screen: TileKey,
    file: &ScreenFile,
    at: Option<f64>,
    tx: &mut Tx,
) {
    if player::enabled(state) && crate::markdown::links::is_one_of(&file.path, PLAYER_FILE_TYPES) {
        videos::open_in_screen(state, screen, recording_in(file), at, tx);
    }
}

/// Where the video `file` is in the module's screen at `screen`.
pub(crate) fn position(state: &State, screen: &TileKey, file: &ScreenFile) -> Option<f64> {
    let opened = recording_in(file);
    let drawn = state.scripts.videos(screen)?;
    let part = (drawn.into_iter()).find(|part| recording_of(&part.file) == opened)?;
    let place = Place::Part {
        screen: screen.clone(),
        key: part.key,
    };
    let videos = videos(state);
    Some(videos.get(&place)?.playback()?.at)
}
