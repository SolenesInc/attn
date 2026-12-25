//! `ui.video`, a video that the host plays, and `attn.video(key)`, what a script asks of it. The
//! host owns the player: a screen says which files its last drawing plays and hands on what its
//! script asks, and the host gives back how each one stands.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::{Rc, Weak};

use attn_ui::blocks::PlayerFrame;
use rune::{El, Player, SurfaceFit, Tx};
use rune_luau::mlua::{self, UserData, UserDataMethods};
use rune_luau::{Data, HostNode};

use crate::doors::SharedDoors;
use crate::drawn_by::HostDrawn;
use crate::fences;
use crate::nodes::attn_part;
use crate::screen::Screen;
use crate::slider::Slid;

/// The file a `ui.video` plays: a full path on `machine`, or on the home without one.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct VideoFile {
    pub machine: Option<String>,
    pub path: String,
}

/// A `ui.video` that a screen's last drawing has.
#[derive(Clone, Debug, PartialEq)]
pub struct DrawnVideo {
    pub key: String,
    pub file: VideoFile,
    /// How wide the widest line is that shows its position, in points.
    pub points: f32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum VideoStage {
    #[default]
    Loading,
    Failed(String),
    Ready,
}

/// How the host's playback of a `ui.video` stands.
#[derive(Clone)]
pub struct VideoNow {
    pub stage: VideoStage,
    pub player: Option<Player>,
    pub size: Option<(u32, u32)>,
    pub playing: bool,
    pub waiting: bool,
    pub stepped: bool,
    pub at: f64,
    pub length: Option<f64>,
    pub speed: f64,
    /// A count that moves with each jump and step.
    pub moves: u64,
}

impl Default for VideoNow {
    fn default() -> VideoNow {
        VideoNow {
            stage: VideoStage::Loading,
            player: None,
            size: None,
            playing: false,
            waiting: false,
            stepped: false,
            at: 0.0,
            length: None,
            speed: 1.0,
            moves: 0,
        }
    }
}

impl VideoNow {
    fn share(&self) -> Option<f32> {
        let length = self.length.filter(|length| *length > 0.0)?;
        (self.stage == VideoStage::Ready).then_some((self.at / length) as f32)
    }

    fn same_status(&self, other: &VideoNow) -> bool {
        let of = |now: &VideoNow| (now.playing, now.waiting, now.stepped, now.length, now.speed);
        self.stage == other.stage && of(self) == of(other)
    }

    fn same_second(&self, other: &VideoNow) -> bool {
        let of = |now: &VideoNow| (now.at.floor(), now.moves);
        of(self) == of(other) && (!self.stepped || self.at == other.at)
    }

    fn same_picture(&self, other: &VideoNow) -> bool {
        self.stage == other.stage
            && self.size == other.size
            && self.player.is_some() == other.player.is_some()
    }
}

/// What the person, or the script for them, asks of a `ui.video`.
#[derive(Clone, Debug, PartialEq)]
pub enum VideoAct {
    Play,
    Pause,
    Seek(f64),
    /// Moves by so many of the host's own jumps, back when below 0.
    Leap(i32),
    Step(i32),
    Speed(f64),
    /// The person has the position line at `share`, from 0 to 1.
    Drag {
        share: f32,
        lets_go: bool,
    },
    TryAgain,
    OpenElsewhere,
}

/// Why a host plays no videos, and whether it can open one in another player.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NoVideos {
    pub said: &'static str,
    pub opens_elsewhere: bool,
}

#[derive(Clone, Copy, Default)]
struct Reads {
    status: bool,
    at: bool,
}

/// The videos of one screen, by the key its script gave each.
#[derive(Default)]
pub(crate) struct Videos {
    drawing: BTreeMap<String, VideoFile>,
    /// What the last render drew: none until the script has rendered.
    drawn: Option<BTreeMap<String, VideoFile>>,
    now: BTreeMap<String, VideoNow>,
    reads: BTreeMap<String, Reads>,
    sliders: Vec<(String, Weak<RefCell<Slid>>)>,
    asked: Vec<(String, VideoAct)>,
    /// What the script called on a handle since the last render. The next one may draw another file
    /// under the key, which is the one the script means.
    called: Vec<(String, VideoAct)>,
    /// The last render drew other videos than the one before, which the host has yet to hear.
    differs: bool,
    /// The last render read how a video stood that it then did not draw, so what it said is old.
    said_old: bool,
}

impl Videos {
    pub(crate) fn restart(&mut self) {
        self.drawn = None;
        self.reads.clear();
        self.asked.clear();
        self.called.clear();
    }

    pub(crate) fn rendering(&mut self) {
        self.drawing.clear();
        self.reads.clear();
    }

    pub(crate) fn rendered(&mut self) {
        let drawn = std::mem::take(&mut self.drawing);
        self.differs |= self
            .drawn
            .as_ref()
            .map_or(!drawn.is_empty(), |was| *was != drawn);
        self.said_old =
            (self.now.keys()).any(|key| !drawn.contains_key(key) && self.reads.contains_key(key));
        self.now.retain(|key, _| drawn.contains_key(key));
        self.sliders.retain(|(_, slid)| slid.strong_count() > 0);
        self.drawn = Some(drawn);
        for (key, act) in std::mem::take(&mut self.called) {
            self.ask(&key, act);
        }
    }

    pub(crate) fn take_differs(&mut self) -> bool {
        std::mem::take(&mut self.differs)
    }

    pub(crate) fn take_said_old(&mut self) -> bool {
        std::mem::take(&mut self.said_old)
    }

    /// Whether the last render drew a video or read how one stands, so what a script keeps with
    /// `view:Memo` has to be built again to say so again.
    pub(crate) fn in_render(&self) -> bool {
        !self.reads.is_empty() || self.drawn.as_ref().is_some_and(|drawn| !drawn.is_empty())
    }

    fn draws(&self, key: &str) -> bool {
        (self.drawn.as_ref()).is_some_and(|drawn| drawn.contains_key(key))
    }

    pub(crate) fn drawn(&self) -> Option<Vec<DrawnVideo>> {
        let drawn = self.drawn.as_ref()?;
        let points = |key: &str| {
            (self.sliders.iter())
                .filter(|(of, _)| of == key)
                .filter_map(|(_, slid)| Some(slid.upgrade()?.borrow().width()))
                .fold(0.0, f32::max)
        };
        let drawn = (drawn.iter()).map(|(key, file)| DrawnVideo {
            key: key.clone(),
            file: file.clone(),
            points: points(key),
        });
        Some(drawn.collect())
    }

    /// Takes how the video `key` stands now, moves the sliders of its position, and says whether
    /// the screen has to draw again.
    pub(crate) fn give(&mut self, key: &str, now: VideoNow) -> bool {
        if !self.draws(key) {
            return false;
        }
        for slid in self.sliders_of(key) {
            slid.borrow_mut().stand_at(now.share());
        }
        let before = self.now.insert(key.to_owned(), now.clone());
        let before = before.unwrap_or_default();
        let reads = self.reads.get(key).copied().unwrap_or_default();
        !before.same_picture(&now)
            || (reads.status && !before.same_status(&now))
            || (reads.at && !before.same_second(&now))
    }

    fn sliders_of(&self, key: &str) -> impl Iterator<Item = Rc<RefCell<Slid>>> {
        (self.sliders.iter())
            .filter(move |(of, _)| of == key)
            .filter_map(|(_, slid)| slid.upgrade())
    }

    pub(crate) fn slides(&mut self, key: &str, slid: &Rc<RefCell<Slid>>) {
        let share = self.now.get(key).and_then(VideoNow::share);
        slid.borrow_mut().stand_at(share);
        let is_kept = |(of, kept): &(String, Weak<RefCell<Slid>>)| {
            of == key && kept.as_ptr() == Rc::as_ptr(slid)
        };
        if !self.sliders.iter().any(is_kept) {
            self.sliders
                .retain(|(_, kept)| kept.as_ptr() != Rc::as_ptr(slid));
            self.sliders.push((key.to_owned(), Rc::downgrade(slid)));
        }
    }

    pub(crate) fn ask(&mut self, key: &str, act: VideoAct) {
        if self.draws(key) {
            self.asked.push((key.to_owned(), act));
        }
    }

    pub(crate) fn is_ready(&self, key: &str) -> bool {
        self.now.get(key).and_then(VideoNow::share).is_some()
    }

    pub(crate) fn awaits_render(&self) -> bool {
        !self.called.is_empty()
    }

    pub(crate) fn asks(&self) -> bool {
        !self.asked.is_empty()
    }

    pub(crate) fn take_asked(&mut self) -> Vec<(String, VideoAct)> {
        std::mem::take(&mut self.asked)
    }

    fn read(&mut self, key: &str, reads: impl FnOnce(&mut Reads)) -> VideoNow {
        reads(self.reads.entry(key.to_owned()).or_default());
        self.now.get(key).cloned().unwrap_or_default()
    }
}

/// What `attn.video(key)` gives a script.
struct Handle {
    key: String,
    doors: SharedDoors,
    at_press: mlua::Table,
}

impl Handle {
    fn now(&self, reads: impl FnOnce(&mut Reads)) -> VideoNow {
        let mut doors = self.doors.borrow_mut();
        match doors.drawing {
            true => doors.videos.read(&self.key, reads),
            false => doors.videos.now.get(&self.key).cloned().unwrap_or_default(),
        }
    }

    fn ask(&self, called: &str, act: VideoAct) -> mlua::Result<()> {
        let mut doors = self.doors.borrow_mut();
        if doors.drawing {
            return Err(self.refusal(
                called,
                "call from a handler, timer, or frame, not while drawing",
            ));
        }
        if doors.no_videos.is_none() {
            doors.videos.called.push((self.key.clone(), act));
        }
        Ok(())
    }

    fn refusal(&self, called: &str, why: &str) -> mlua::Error {
        mlua::Error::runtime(format!("attn.video(\"{}\"):{called}: {why}", self.key))
    }

    fn number(&self, called: &str, number: f64) -> mlua::Result<f64> {
        (number.is_finite().then_some(number)).ok_or_else(|| {
            self.refusal(
                called,
                &format!("seconds must be a finite number, got {number}"),
            )
        })
    }
}

impl UserData for Handle {
    fn add_methods<M: UserDataMethods<Self>>(m: &mut M) {
        m.add_method("status", |lua, this, ()| {
            let now = this.now(|reads| reads.status = true);
            let state = match (&now.stage, &this.doors.borrow().no_videos) {
                (_, Some(_)) | (VideoStage::Failed(_), _) => "failed",
                (VideoStage::Loading, _) => "loading",
                (VideoStage::Ready, _) => "ready",
            };
            let status = lua.create_table()?;
            status.set("state", state)?;
            status.set("playing", now.playing)?;
            status.set("waiting", now.waiting)?;
            status.set("stepped", now.stepped)?;
            status.set("length", now.length)?;
            status.set("speed", now.speed)?;
            Ok(status)
        });
        m.add_method("at", |_, this, ()| Ok(this.now(|reads| reads.at = true).at));
        m.add_method("play", |lua, this, ()| {
            if !crate::doors::person_acts(lua, &this.at_press, &this.doors.borrow())? {
                return Err(this.refusal("play", "allowed only from the person's own press or key"));
            }
            this.ask("play", VideoAct::Play)
        });
        m.add_method("pause", |_, this, ()| this.ask("pause", VideoAct::Pause));
        m.add_method("seek", |_, this, seconds: f64| {
            this.ask("seek", VideoAct::Seek(this.number("seek", seconds)?))
        });
        m.add_method("step", |_, this, frames: i32| {
            this.ask("step", VideoAct::Step(frames))
        });
        m.add_method("setSpeed", |_, this, speed: f64| {
            if !(0.25..=2.0).contains(&speed) {
                return Err(this.refusal("setSpeed", "speed must be from 0.25 to 2"));
            }
            this.ask("setSpeed", VideoAct::Speed(speed))
        });
    }
}

pub(crate) fn bind(
    lua: &mlua::Lua,
    attn: &mlua::Table,
    doors: SharedDoors,
    at_press: mlua::Table,
) -> mlua::Result<()> {
    attn.raw_set(
        "video",
        lua.create_function(move |_, key: String| {
            Ok(Handle {
                key,
                doors: doors.clone(),
                at_press: at_press.clone(),
            })
        })?,
    )
}

fn file_of(file: Option<Data>) -> Result<VideoFile, String> {
    let Some(Data::Map(file)) = file else {
        return Err(
            "needs file, such as attn.subject() or { path = \"/tmp/demo.mp4\" }".to_owned(),
        );
    };
    let named = |name: &str| file.get(name).and_then(Data::as_str).map(str::to_owned);
    let path = (named("path").filter(|path| path.starts_with('/')))
        .ok_or("needs file.path as a full path, such as \"/tmp/demo.mp4\"")?;
    Ok(VideoFile {
        machine: named("machine"),
        path,
    })
}

fn ask<S: 'static>(
    doors: &SharedDoors,
    key: &str,
    act: VideoAct,
) -> impl Fn(&mut S, &mut Tx) + 'static {
    let (doors, key) = (doors.clone(), key.to_owned());
    move |_, tx| {
        doors.borrow_mut().videos.ask(&key, act.clone());
        tx.request_poll();
    }
}

/// A script's `ui.video({ key, file })`: the picture of the video, and in its place that it loads,
/// or why it cannot play and what the person can do about it.
pub(crate) fn node<S: 'static>(screen: Rc<Screen>, doors: SharedDoors) -> HostNode {
    attn_part("video", &[], move |args| {
        let key = args.string("key").ok_or("needs a key")?.to_owned();
        let file = file_of(args.data("file"))?;
        if screen.builds_a_list() {
            return Err("cannot be used in a list".to_owned());
        }
        let (at, now, no_videos) = {
            let mut doors = doors.borrow_mut();
            let (at, no_videos) = (doors.part(&key), doors.no_videos.clone());
            let videos = &mut doors.videos;
            if videos.drawing.insert(key.clone(), file).is_some() {
                return Err(format!("duplicate key \"{key}\""));
            }
            if videos.drawing.len() > fences::VIDEOS {
                return Err(format!("at most {} videos per screen", fences::VIDEOS));
            }
            (
                at,
                videos.now.get(&key).cloned().unwrap_or_default(),
                no_videos,
            )
        };
        let t = doors.borrow().tokens(args.dark());
        let part = |name: &str| format!("{at}.{name}");
        let button = |name: &str, label, act| {
            PlayerFrame::button(part(name), label, ask::<S>(&doors, &key, act), &t)
        };
        let picture = PlayerFrame::picture(at.clone(), now.size);
        if let Some(NoVideos {
            said,
            opens_elsewhere,
        }) = no_videos
        {
            let open = opens_elsewhere
                .then(|| button("elsewhere", "Open in your player", VideoAct::OpenElsewhere));
            return Ok(hosted(
                picture.child(PlayerFrame::elsewhere(said, open, &t)),
            ));
        }
        let shown = |picture: El| match &now.player {
            Some(player) => picture.video(player, SurfaceFit::Fit),
            None => picture,
        };
        Ok(match &now.stage {
            VideoStage::Ready => shown(picture).role("image").label("Video"),
            VideoStage::Loading => shown(picture).child(PlayerFrame::loading(part("spinner"), &t)),
            VideoStage::Failed(why) => {
                let again = button("retry", "Try again", VideoAct::TryAgain);
                hosted(picture.child(PlayerFrame::failed(part("failed"), why, again, &t)))
            }
        })
    })
    .props(|name| name == "file")
}

fn hosted(part: El) -> El {
    HostDrawn::from(part).into_el()
}
