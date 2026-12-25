use std::ops::Range;
use std::rc::Rc;

use rune::{
    Color, El, LineCap, Phase, PointerEvent, Shape, ShapeGradient, Tx, WheelEvent, el, row,
};

use crate::Tokens;
use crate::system::{DotShape, DotSize, Radius, Space, Type, door, dot, layers, words};

/// Room for the names beside a channel in a river as wide as the first number, and for the curves
/// that lead each stream to its name.
const NAMES: [(f32, f32); 3] = [(560.0, 230.0), (430.0, 188.0), (0.0, 150.0)];
const MOUTH: f32 = 28.0;
const NAME_HIGH: f32 = 22.0;
const TAB: [f32; 2] = [3.0, 15.0];
/// How many straight pieces draw the curve between two readings.
const PIECES: usize = 6;
/// The thinnest a stream draws, and the thinnest that gets a line of its own along its top.
const THINNEST: f32 = 0.3;
const LINED: f32 = 2.0;
/// A press that travels further than this moves the river instead of choosing a stream.
const TRAVEL: f32 = 4.0;
const FADED: f32 = 0.14;

/// One share of a channel over time, such as what an agent used of a machine.
#[derive(Clone, Debug, PartialEq)]
pub struct Stream {
    pub key: String,
    pub name: String,
    pub ink: Color,
    /// How much it measures at the river's cursor, said beside its name. A stream without one is
    /// never named.
    pub value: Option<String>,
    /// Named in quieter words, as the rest of a whole is.
    pub quiet: bool,
    /// Named whatever its size, and its name marked.
    pub picked: bool,
    /// Stepped back while the reader looks at another.
    pub faded: bool,
    /// Its measure at each of the channel's readings.
    pub points: Vec<f32>,
}

/// Streams stacked across one channel that is as high as its whole, over the time that ends at
/// its right edge.
#[derive(Clone, Debug, PartialEq)]
pub struct Channel {
    pub key: String,
    pub label: String,
    /// What the channel's full height measures.
    pub whole: f32,
    /// How many seconds the channel's width covers.
    pub span: f32,
    /// How many seconds before the right edge each reading was taken, oldest first.
    pub ago: Vec<f32>,
    /// Two readings further apart than this many seconds have nothing drawn between them.
    pub gap: f32,
    pub streams: Vec<Stream>,
    /// The ink of the channel's banks.
    pub bank: Color,
    /// Where the reader points, in seconds before the right edge.
    pub cursor: Option<f32>,
    /// Said in place of the names, when nothing flows out of the channel now.
    pub dry: Option<Vec<String>>,
    /// Said on the channel before its first reading, where that is in view.
    pub before: Option<String>,
}

/// A place on a channel: how long before its right edge, and the stream there.
#[derive(Clone, Debug, PartialEq)]
pub struct Spot {
    pub ago: f32,
    pub stream: Option<String>,
}

impl Channel {
    fn runs(&self) -> Vec<Range<usize>> {
        let mut runs = Vec::new();
        let mut from = 0;
        for i in 1..=self.ago.len() {
            if i == self.ago.len() || self.ago[i - 1] - self.ago[i] > self.gap {
                runs.push(from..i);
                from = i;
            }
        }
        runs
    }

    fn stacked(&self, high: f32, measure: impl Fn(&Stream) -> f32) -> Vec<[f32; 2]> {
        let total: f32 = self.streams.iter().map(&measure).sum();
        let scale = high / self.whole.max(total).max(f32::EPSILON);
        let mut at = (high - total * scale) / 2.0;
        self.streams
            .iter()
            .map(|stream| {
                let top = at;
                at += measure(stream) * scale;
                [top, at]
            })
            .collect()
    }

    /// What `stream` measured `ago` seconds before the right edge.
    pub fn measure(&self, stream: &Stream, ago: f32) -> f32 {
        let read = |i: usize| stream.points.get(i).copied().unwrap_or(0.0);
        let after = self.ago.partition_point(|&at| at > ago);
        match (after.checked_sub(1), self.ago.get(after)) {
            (Some(before), Some(&next)) => {
                if next == ago {
                    return read(after);
                }
                let passed = self.ago[before] - next;
                if passed > self.gap {
                    return 0.0;
                }
                let part = (self.ago[before] - ago) / passed.max(f32::EPSILON);
                read(before) + (read(after) - read(before)) * eased(part)
            }
            (None, Some(&first)) if first == ago => read(after),
            _ => 0.0,
        }
    }

    /// The place at `x`, `y` on a channel drawn `width` by `high`.
    pub fn spot(&self, x: f32, y: f32, width: f32, high: f32) -> Spot {
        let ago = (1.0 - x / width.max(1.0)).clamp(0.0, 1.0) * self.span;
        let flowing = self
            .runs()
            .iter()
            .any(|run| self.ago[run.start] >= ago && self.ago[run.end - 1] <= ago);
        let stream = flowing
            .then(|| self.stacked(high, |stream| self.measure(stream, ago)))
            .and_then(|edges| {
                edges
                    .iter()
                    .position(|[top, bottom]| (*top..*bottom).contains(&y))
            })
            .map(|at| self.streams[at].key.clone());
        Spot { ago, stream }
    }

    fn named(&self, high: f32) -> Vec<usize> {
        let room = (((high + 10.0) / NAME_HIGH) as usize).max(2);
        let mut named: Vec<usize> = (0..self.streams.len())
            .filter(|&i| self.streams[i].value.is_some())
            .collect();
        let size = |i: usize| self.streams[i].points.iter().sum::<f32>();
        named.sort_by(|&a, &b| {
            let kept = |i: usize| self.streams[i].picked || self.streams[i].quiet;
            (kept(b), size(b))
                .partial_cmp(&(kept(a), size(a)))
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        named.truncate(room);
        named.sort_unstable();
        named
    }

    fn drawn(&self, [width, high]: [f32; 2], ground: Color) -> Shape {
        let x = |i: usize| width * (1.0 - self.ago[i] / self.span);
        let edges: Vec<Vec<[f32; 2]>> = (0..self.ago.len())
            .map(|i| self.stacked(high, |s| s.points.get(i).copied().unwrap_or(0.0)))
            .collect();
        let mut shape = Shape::new();
        for run in self.runs().into_iter().filter(|run| run.len() > 1) {
            for (at, stream) in self.streams.iter().enumerate() {
                let thick = run
                    .clone()
                    .map(|i| edges[i][at][1] - edges[i][at][0])
                    .fold(0.0, f32::max);
                if thick < THINNEST {
                    continue;
                }
                let band = band(
                    &(run.clone())
                        .map(|i| [x(i), edges[i][at][0], edges[i][at][1]])
                        .collect::<Vec<_>>(),
                );
                let ink = if stream.faded {
                    stream.ink.alpha(FADED)
                } else {
                    stream.ink
                };
                shape = shape.triangles(within(&band), [ink]);
                if thick >= LINED {
                    let top: Vec<[f32; 2]> = band.iter().map(|&[x, top, _]| [x, top]).collect();
                    shape = shape.stroke(top, 0.7, ground);
                }
            }
        }
        shape = shape.rect_gradient(
            [0.0, 0.0, width, high],
            ShapeGradient::linear(
                [0.0, 0.0],
                [width, 0.0],
                [
                    (0.0, ground.alpha(0.7)),
                    (0.7, ground.alpha(0.12)),
                    (1.0, ground.alpha(0.0)),
                ],
            ),
        );
        if let (Some(_), Some(last)) = (&self.dry, self.ago.len().checked_sub(1)) {
            let x = x(last);
            shape = shape.segment([x, 0.0], [x, high], 1.0, LineCap::Butt, self.bank);
        }
        for y in [0.5, high - 0.5] {
            shape = shape.segment([0.0, y], [width, y], 1.0, LineCap::Butt, self.bank);
        }
        shape
    }

    fn mouths(&self, high: f32, named: &[usize]) -> Shape {
        let ago = self.cursor.unwrap_or(0.0);
        let edges = self.stacked(high, |stream| self.measure(stream, ago));
        let mut shape = Shape::new();
        for (line, &at) in named.iter().enumerate() {
            let middle = name_middle(line, named.len(), high);
            let [top, bottom] = edges[at];
            let reach = MOUTH - TAB[0];
            let mouth = band(&[
                [0.0, top, bottom],
                [reach, middle - TAB[1] / 2.0, middle + TAB[1] / 2.0],
            ]);
            let stream = &self.streams[at];
            let shown = if stream.faded { FADED } else { 0.5 };
            shape = shape.triangles(within(&mouth), [stream.ink.alpha(shown)]);
        }
        shape
    }
}

fn name_middle(line: usize, lines: usize, high: f32) -> f32 {
    high / 2.0 + (line as f32 - (lines as f32 - 1.0) / 2.0) * NAME_HIGH
}

fn eased(part: f32) -> f32 {
    let part = part.clamp(0.0, 1.0);
    part * part * (3.0 - 2.0 * part)
}

/// The curves that the top and the bottom of a stream follow through `[x, top, bottom]`.
fn band(through: &[[f32; 3]]) -> Vec<[f32; 3]> {
    let mut points: Vec<[f32; 3]> = through.first().copied().into_iter().collect();
    for pair in through.windows(2) {
        let [from, to] = [pair[0], pair[1]];
        let flat = (1..=2).all(|side| (to[side] - from[side]).abs() < 0.5);
        let pieces = if flat { 1 } else { PIECES };
        points.extend((1..=pieces).map(|i| {
            let part = i as f32 / pieces as f32;
            let side = |side: usize| from[side] + (to[side] - from[side]) * eased(part);
            [from[0] + (to[0] - from[0]) * part, side(1), side(2)]
        }));
    }
    points
}

/// The triangles between the two sides of a [`band`]. The sides may touch, where a stream stops;
/// the outline of a [`Shape::fill`] may not.
fn within(band: &[[f32; 3]]) -> Vec<[f32; 2]> {
    let mut corners = Vec::with_capacity(band.len() * 6);
    for pair in band.windows(2) {
        let [[x0, top0, bottom0], [x1, top1, bottom1]] = [pair[0], pair[1]];
        if bottom0 > top0 {
            corners.extend([[x0, top0], [x1, top1], [x0, bottom0]]);
        }
        if bottom1 > top1 {
            corners.extend([[x1, top1], [x1, bottom1], [x0, bottom0]]);
        }
    }
    corners
}

type Pointed<S> = Rc<dyn Fn(&mut S, Option<Spot>, &mut Tx)>;
type Moved<S> = Rc<dyn Fn(&mut S, f32, bool, &mut Tx)>;
type Chosen<S> = Rc<dyn Fn(&mut S, &str, &mut Tx)>;

/// One [`Channel`] of a river, with the names of its larger streams beside it. The reader points
/// at a moment, drags or scrolls sideways through time, and presses a stream or its name.
pub struct River<S> {
    channel: Channel,
    high: f32,
    names: f32,
    pointed: Pointed<S>,
    moved: Moved<S>,
    chosen: Chosen<S>,
}

impl<S: 'static> River<S> {
    pub fn new(channel: Channel, high: f32) -> River<S> {
        River {
            channel,
            high,
            names: Self::names_room(0.0),
            pointed: Rc::new(|_, _, _| {}),
            moved: Rc::new(|_, _, _, _| {}),
            chosen: Rc::new(|_, _, _| {}),
        }
    }

    /// The room the names take beside the water in a river `width` wide.
    pub fn names_room(width: f32) -> f32 {
        let (_, room) = NAMES
            .iter()
            .find(|(from, _)| width >= *from)
            .unwrap_or(&NAMES[2]);
        *room
    }

    /// Gives the names `room` beside the water.
    pub fn names_in(mut self, room: f32) -> Self {
        self.names = room;
        self
    }

    /// Hears where the pointer stands on the channel, and `None` once it leaves.
    pub fn on_point(mut self, heard: impl Fn(&mut S, Option<Spot>, &mut Tx) + 'static) -> Self {
        self.pointed = Rc::new(heard);
        self
    }

    /// Hears by how many seconds the reader moves the river into the past, and whether that
    /// starts a new drag, which counts from where the river stands.
    pub fn on_move(mut self, heard: impl Fn(&mut S, f32, bool, &mut Tx) + 'static) -> Self {
        self.moved = Rc::new(heard);
        self
    }

    pub fn on_choose(mut self, heard: impl Fn(&mut S, &str, &mut Tx) + 'static) -> Self {
        self.chosen = Rc::new(heard);
        self
    }

    pub fn build(self, t: &Tokens) -> El {
        let high = self.high;
        let channel = Rc::new(self.channel);
        let key = channel.key.clone();
        let names = self.names;
        let water = {
            let (drawn, ground) = (channel.clone(), t.bg_tile);
            let picture = rune::canvas_with(move |size, _| drawn.drawn(size, ground))
                .w_full()
                .h_full()
                .a11y_hidden();
            let (at, pointed) = (channel.clone(), self.pointed.clone());
            let left = self.pointed.clone();
            let (span, scrolled) = (channel.span, self.moved.clone());
            let (pressed, dragged, chosen) =
                (channel.clone(), self.moved.clone(), self.chosen.clone());
            el().key(format!("{key}.water"))
                .role("img")
                .label(channel.label.clone())
                .grow(1.0)
                .min_w(0.0)
                .h(high)
                .fill(t.text_primary.alpha(0.035))
                .clip_soft(0.0)
                .child(picture)
                .children(Self::before(&channel, t))
                .children(channel.cursor.map(|ago| {
                    row()
                        .absolute(0.0, 0.0)
                        .w_full()
                        .h_full()
                        .a11y_hidden()
                        .child(el().grow(span - ago))
                        .child(el().w(1.0).h_full().fill(t.text_primary))
                        .child(el().grow(ago))
                }))
                .on_pointer_move_local(move |state: &mut S, e: PointerEvent, tx: &mut Tx| {
                    if !e.pressing {
                        pointed(state, Some(at.spot(e.x, e.y, e.w, e.h)), tx);
                    }
                })
                .on_hover_change(move |state: &mut S, inside, tx: &mut Tx| {
                    if !inside {
                        left(state, None, tx);
                    }
                })
                .on_wheel(move |state: &mut S, e: WheelEvent, tx: &mut Tx| {
                    if e.dx.abs() <= e.dy.abs() {
                        return false;
                    }
                    scrolled(state, e.dx / WHEEL_POINTS * span, true, tx);
                    true
                })
                .on_drag(move |state: &mut S, d: &mut rune::Drag, tx: &mut Tx| {
                    let far = d.data > 0.0 || d.dx.abs() > TRAVEL;
                    match d.phase {
                        Phase::Down => dragged(state, 0.0, true, tx),
                        Phase::Up if !far => {
                            if let Some(stream) = pressed.spot(d.x, d.y, d.w, d.h).stream {
                                chosen(state, &stream, tx);
                            }
                        }
                        _ if far => {
                            d.data = 1.0;
                            dragged(state, d.dx / d.w.max(1.0) * span, false, tx);
                        }
                        _ => {}
                    }
                })
        };
        let beside = match &channel.dry {
            Some(said) => {
                let lines = said
                    .iter()
                    .map(|line| words(line.clone(), Type::Small, t.text_tertiary));
                door::inset_start(
                    rune::col().justify_center().w(names).h(high),
                    Space::S12.pt(),
                )
                .children(lines)
            }
            None => Self::names(&channel, &self.chosen, names, high, t),
        };
        row().key(key).w_full().h(high).child(water).child(beside)
    }

    fn before(channel: &Channel, t: &Tokens) -> Option<El> {
        let said = channel.before.clone()?;
        let first = channel.ago.first().copied().unwrap_or(0.0);
        (first < channel.span).then(|| {
            row()
                .absolute(0.0, 0.0)
                .w_full()
                .h_full()
                .items_center()
                .child(
                    door::sides(row(), Space::S0, Space::S8)
                        .grow(channel.span - first)
                        .flex_basis(0.0)
                        .min_w(0.0)
                        .justify_end()
                        .child(
                            words(said, Type::Small, t.text_dimmed)
                                .single_line()
                                .truncate(),
                        ),
                )
                .child(el().grow(first).flex_basis(0.0))
        })
    }

    fn names(channel: &Rc<Channel>, heard: &Chosen<S>, room: f32, high: f32, t: &Tokens) -> El {
        let named = channel.named(high);
        let (drawn, lines) = (channel.clone(), named.clone());
        let mouths = rune::canvas_with(move |[_, high], _| drawn.mouths(high, &lines))
            .absolute(0.0, 0.0)
            .w(MOUTH)
            .h(high)
            .a11y_hidden();
        let rows = named.iter().enumerate().map(|(line, &at)| {
            let stream = &channel.streams[at];
            let (name_ink, value_ink) = match (stream.faded, stream.quiet) {
                (true, _) => (t.text_dimmed, t.text_dimmed),
                (false, true) => (t.text_tertiary, t.text_secondary),
                (false, false) => (t.text_primary, t.text_primary),
            };
            let kind = if stream.quiet {
                Type::Small
            } else {
                Type::Control
            };
            let name = door::gap(row(), Space::S8)
                .w_full()
                .h(NAME_HIGH)
                .items_center()
                .child(door::corner(
                    el().w(TAB[0]).h(TAB[1]).fill(if stream.faded {
                        stream.ink.alpha(FADED)
                    } else {
                        stream.ink
                    }),
                    Radius::Tag,
                ))
                .child(
                    words(stream.name.clone(), kind, name_ink)
                        .single_line()
                        .truncate()
                        .grow(1.0)
                        .min_w(0.0),
                )
                .child(words(
                    stream.value.clone().unwrap_or_default(),
                    Type::Control,
                    value_ink,
                ));
            let (chosen, key) = (heard.clone(), stream.key.clone());
            let surface = if stream.picked {
                t.bg_selected
            } else {
                t.bg_tile
            };
            let shown = door::corner(door::sides(name, Space::S0, Space::S4), Radius::Control)
                .key(format!("{}.name.{}", channel.key, stream.key))
                .role("button")
                .label(stream.name.clone())
                .a11y_value(stream.value.clone().unwrap_or_default())
                .fill(surface);
            layers::pressable(shown, surface, t)
                .on_press(move |state: &mut S, tx: &mut Tx| chosen(state, &key, tx))
                .absolute(
                    MOUTH - TAB[0],
                    name_middle(line, named.len(), high) - NAME_HIGH / 2.0,
                )
                .w(room - MOUTH + TAB[0])
        });
        el().w(room).h(high).child(mouths).children(rows)
    }
}

/// What stands over a channel: whose it is, how it is doing, how much of its whole is used, and
/// what is left of something else.
pub struct Heading {
    pub key: String,
    pub name: String,
    /// The ink of the dot before the name.
    pub ink: Color,
    /// Words after the name in the dot's ink, when there is something to say.
    pub state: Option<String>,
    /// How much is used, and of how much.
    pub used: Option<(String, String)>,
    pub left: Option<(String, Color)>,
    pub picked: bool,
}

impl Heading {
    /// How high a heading stands, with the room under it.
    pub const HIGH: f32 = 24.0;

    /// The heading as a button over a channel whose names take `names`.
    pub fn build<S: 'static>(
        self,
        names: f32,
        pressed: impl Fn(&mut S, &mut Tx) + 'static,
        t: &Tokens,
    ) -> El {
        let label = match &self.state {
            Some(state) => format!("{}, {state}", self.name),
            None => self.name.clone(),
        };
        let used = self.used.map(|(used, whole)| {
            door::gap(row().items_center(), Space::S4)
                .child(words(used, Type::Control, t.text_primary))
                .child(words(whole, Type::Small, t.text_tertiary).single_line())
        });
        let line = door::gap(row().items_center(), Space::S6)
            .h(Self::HIGH - Space::S4.pt())
            .child(dot(self.ink, DotShape::Filled, DotSize::Regular))
            .child(
                words(self.name, Type::Control, t.text_primary)
                    .single_line()
                    .truncate()
                    .min_w(0.0),
            )
            .children(
                self.state
                    .map(|state| words(state, Type::Small, self.ink).single_line()),
            )
            .child(el().grow(1.0))
            .children(used)
            .child(
                row().w(names).justify_end().children(
                    self.left
                        .map(|(said, ink)| words(said, Type::Small, ink).single_line().truncate()),
                ),
            );
        let surface = if self.picked {
            t.bg_selected
        } else {
            t.bg_tile
        };
        let line = door::corner(door::sides(line, Space::S6, Space::S6), Radius::Control)
            .key(self.key)
            .role("button")
            .label(label)
            .a11y_selected(self.picked)
            .fill(surface);
        door::hang(
            layers::pressable(line, surface, t).on_press(pressed),
            Space::S6,
        )
    }
}

/// One ink of a river, and what flows in it.
pub struct Tint {
    pub key: String,
    pub name: String,
    pub ink: Color,
    pub faded: bool,
}

/// The widest a tint's name draws, so three stand on a docked tile's line.
const TINT_NAME: f32 = 170.0;

/// What each ink of a river stands for: a press chooses the streams that flow in it.
pub fn tints<S: 'static>(
    key: &str,
    tints: Vec<Tint>,
    rest: Option<Tint>,
    pressed: impl Fn(&mut S, &str, &mut Tx) + 'static,
    t: &Tokens,
) -> El {
    let pressed = Rc::new(pressed);
    let look = |tint: &Tint| {
        let faded = if tint.faded { 0.35 } else { 1.0 };
        door::gap(row().items_center(), Space::S6)
            .key(tint.key.clone())
            .label(tint.name.clone())
            .opacity(faded)
            .child(dot(tint.ink, DotShape::Square, DotSize::Regular))
            .child(
                words(tint.name.clone(), Type::Small, t.text_secondary)
                    .single_line()
                    .truncate()
                    .max_w(TINT_NAME),
            )
    };
    let buttons = tints.iter().map(|tint| {
        let (pressed, key) = (pressed.clone(), tint.key.clone());
        let shown = door::corner(look(tint), Radius::Tag)
            .role("button")
            .fill(t.bg_tile);
        layers::pressable(shown, t.bg_tile, t)
            .on_press(move |state: &mut S, tx: &mut Tx| pressed(state, &key, tx))
    });
    door::gaps(row().w_full().flex_wrap(), Space::S4, Space::S12)
        .key(key.to_owned())
        .children(buttons)
        .children(rest.as_ref().map(look))
}

/// How high the line under a river stands, for a compact button in it.
pub const TIMES_HIGH: f32 = 32.0;

/// The line under a river: when its left edge was, when its right edge or the reader's cursor is,
/// and `beside` under the names.
pub fn times(from: String, to: (String, bool), beside: Option<El>, names: f32, t: &Tokens) -> El {
    let (to, pointed) = to;
    let ink = if pointed {
        t.text_primary
    } else {
        t.text_dimmed
    };
    row()
        .w_full()
        .h(TIMES_HIGH)
        .items_center()
        .child(words(from, Type::Small, t.text_dimmed).single_line())
        .child(el().grow(1.0))
        .child(words(to, Type::Small, ink).single_line())
        .child(row().w(names).justify_end().children(beside))
}

/// How far a sideways scroll goes to pass one whole span of the river.
const WHEEL_POINTS: f32 = 600.0;
