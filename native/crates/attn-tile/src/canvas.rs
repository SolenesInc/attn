use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use rune::{Color, LineCap, Shape};
use rune_luau::mlua::{self, UserData, UserDataMethods, Value};

use crate::fences;

enum Op {
    Rect([f32; 4], f32, u32),
    Line([f32; 2], [f32; 2], f32, u32),
    Stroke(Vec<[f32; 2]>, f32, u32, bool),
    Fill(Vec<[f32; 2]>, u32),
}

/// A display list a script fills and `ui.canvas{ draw = name }` paints.
pub(crate) struct List {
    ops: Vec<Op>,
    pub(crate) size: [f32; 2],
    pub(crate) pointer: (f32, f32, bool, bool),
    pub(crate) dark: bool,
    area: f64,
    weight: usize,
    drawn: Rc<Cell<usize>>,
    pub(crate) redraw: rune::Live<f32>,
    redraws: u32,
    changed: bool,
}

pub(crate) type Shared = Rc<RefCell<List>>;

pub(crate) fn limit(what: &str) -> mlua::Error {
    mlua::Error::runtime(format!("canvas: {what} (draw limit)"))
}

const UNPAINTED_SIDE: f32 = 4096.0;

// An f32 holds every whole number below 2^24, so each redraw publishes a new value.
const REDRAW_WRAP: u32 = 1 << 24;

impl List {
    pub(crate) fn new(drawn: Rc<Cell<usize>>) -> List {
        List {
            ops: Vec::new(),
            size: [0.0, 0.0],
            pointer: (0.0, 0.0, false, false),
            dark: false,
            area: 0.0,
            weight: 0,
            drawn,
            redraw: rune::Live::new(0.0),
            redraws: 0,
            changed: false,
        }
    }

    pub(crate) fn publish(&mut self) {
        if std::mem::take(&mut self.changed) {
            self.redraws = (self.redraws + 1) % REDRAW_WRAP;
            self.redraw.set(self.redraws as f32);
        }
    }

    pub(crate) fn clear(&mut self) {
        self.changed = true;
        self.ops.clear();
        self.area = 0.0;
        self.drawn.set(self.drawn.get() - self.weight);
        self.weight = 0;
    }

    fn room(&mut self, more: usize, area: f64) -> mlua::Result<()> {
        let whole = if self.size[0] > 0.0 {
            f64::from(self.size[0] * self.size[1])
        } else {
            f64::from(UNPAINTED_SIDE * UNPAINTED_SIDE)
        };
        let past = if self.drawn.get() + more > fences::OPS {
            Some(format!("more than {} drawing operations", fences::OPS))
        } else if self.area + area > whole * fences::OVERDRAW {
            Some(format!(
                "the drawing covers the canvas more than {} times over",
                fences::OVERDRAW
            ))
        } else {
            None
        };
        match past {
            Some(what) => {
                self.clear();
                Err(limit(&what))
            }
            None => {
                self.changed = true;
                self.area += area;
                self.weight += more;
                self.drawn.set(self.drawn.get() + more);
                Ok(())
            }
        }
    }

    fn on_canvas(&self, x: f32, y: f32, w: f32, h: f32) -> f64 {
        if self.size[0] <= 0.0 {
            return f64::from(w.abs() * h.abs());
        }
        let cw = (x + w).min(self.size[0]) - x.max(0.0);
        let ch = (y + h).min(self.size[1]) - y.max(0.0);
        if cw <= 0.0 || ch <= 0.0 {
            0.0
        } else {
            f64::from(cw * ch)
        }
    }

    pub(crate) fn shape(&self) -> Shape {
        let mut s = Shape::new();
        for op in &self.ops {
            s = match op {
                Op::Rect(r, 0.0, c) => s.rect(*r, color(*c)),
                Op::Rect(r, radius, c) => s.rounded_rect(*r, *radius, color(*c)),
                Op::Line(a, b, w, c) => s.line(*a, *b, *w, LineCap::Round, color(*c)),
                Op::Stroke(pts, w, c, closed) => {
                    s.stroke_with(pts.clone(), *closed, *w, LineCap::Round, color(*c))
                }
                Op::Fill(pts, c) => s.fill(pts.clone(), color(*c)),
            };
        }
        s
    }
}

fn color(c: u32) -> Color {
    let f = |shift: u32| ((c >> shift) & 0xff) as f32 / 255.0;
    Color {
        r: f(24),
        g: f(16),
        b: f(8),
        a: f(0),
    }
}

fn pack(c: Color) -> u32 {
    let b = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u32;
    b(c.r) << 24 | b(c.g) << 16 | b(c.b) << 8 | b(c.a)
}

const UNKNOWN_INK: u32 = 0xff00_ffff;

thread_local! {
    static NAMED: RefCell<[HashMap<String, u32>; 2]> = RefCell::new([HashMap::new(), HashMap::new()]);
}

fn named(name: &str, dark: bool) -> u32 {
    if let Some(hex) = name.strip_prefix('#') {
        return match (u32::from_str_radix(hex, 16), hex.len()) {
            (Ok(v), 6) => v << 8 | 0xff,
            (Ok(v), 8) => v,
            _ => UNKNOWN_INK,
        };
    }
    NAMED.with_borrow_mut(|named| {
        let cache = &mut named[usize::from(dark)];
        if let Some(c) = cache.get(name) {
            return *c;
        }
        let Some(c) = (crate::nodes::palette())(name, dark).map(pack) else {
            return UNKNOWN_INK;
        };
        cache.insert(name.to_owned(), c);
        c
    })
}

fn ink(v: &Value, dark: bool) -> u32 {
    match v {
        Value::Integer(i) => *i as u32,
        Value::Number(n) => *n as u32,
        Value::String(s) => s.to_str().map_or(UNKNOWN_INK, |s| named(&s, dark)),
        _ => 0xffff_ffff,
    }
}

fn points(flat: Vec<f32>) -> Vec<[f32; 2]> {
    flat.as_chunks::<2>().0.to_vec()
}

fn bounds(pts: &[[f32; 2]]) -> [f32; 4] {
    let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for p in pts {
        x0 = x0.min(p[0]);
        y0 = y0.min(p[1]);
        x1 = x1.max(p[0]);
        y1 = y1.max(p[1]);
    }
    [x0, y0, (x1 - x0).max(0.0), (y1 - y0).max(0.0)]
}

/// What `tile.canvas(name)` gives a script.
#[derive(Clone)]
pub(crate) struct Canvas(pub(crate) Shared);

fn f32_at(b: &[u8], i: usize) -> f32 {
    f32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]])
}

fn u32_at(b: &[u8], i: usize) -> u32 {
    u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]])
}

fn records(buf: &mlua::Buffer, n: usize, stride: usize, what: &str) -> mlua::Result<Vec<u8>> {
    if n > fences::OPS {
        return Err(limit(&format!(
            "more than {} drawing operations",
            fences::OPS
        )));
    }
    if buf.len() < n * stride {
        return Err(mlua::Error::runtime(format!(
            "canvas:{what}: the buffer holds {} bytes, and {n} records need {}",
            buf.len(),
            n * stride
        )));
    }
    let mut bytes = buf.to_vec();
    bytes.truncate(n * stride);
    Ok(bytes)
}

impl UserData for Canvas {
    fn add_methods<M: UserDataMethods<Self>>(m: &mut M) {
        m.add_method("clear", |_, this, ()| {
            this.0.borrow_mut().clear();
            Ok(())
        });
        m.add_method("size", |_, this, ()| {
            let l = this.0.borrow();
            Ok((l.size[0], l.size[1]))
        });
        m.add_method("pointer", |_, this, ()| Ok(this.0.borrow().pointer));
        m.add_method("count", |_, this, ()| Ok(this.0.borrow().ops.len()));
        m.add_method("color", |_, this, (name, alpha): (String, Option<f32>)| {
            let c = named(&name, this.0.borrow().dark);
            let c = match alpha {
                Some(a) => (c & 0xffff_ff00) | (((c & 0xff) as f32 * a.clamp(0.0, 1.0)) as u32),
                None => c,
            };
            Ok(f64::from(c))
        });
        m.add_method(
            "rect",
            |_, this, (x, y, w, h, c, radius): (f32, f32, f32, f32, Value, Option<f32>)| {
                let mut l = this.0.borrow_mut();
                let area = l.on_canvas(x, y, w, h);
                l.room(1, area)?;
                let c = ink(&c, l.dark);
                l.ops.push(Op::Rect([x, y, w, h], radius.unwrap_or(0.0), c));
                Ok(())
            },
        );
        m.add_method("circle", |_, this, (x, y, r, c): (f32, f32, f32, Value)| {
            let mut l = this.0.borrow_mut();
            let area = l.on_canvas(x - r, y - r, 2.0 * r, 2.0 * r);
            l.room(1, area)?;
            let c = ink(&c, l.dark);
            l.ops.push(Op::Rect([x - r, y - r, 2.0 * r, 2.0 * r], r, c));
            Ok(())
        });
        m.add_method(
            "line",
            |_, this, (x1, y1, x2, y2, w, c): (f32, f32, f32, f32, f32, Value)| {
                let mut l = this.0.borrow_mut();
                let length = ((x2 - x1).powi(2) + (y2 - y1).powi(2)).sqrt();
                l.room(1, f64::from(length * w))?;
                let c = ink(&c, l.dark);
                l.ops.push(Op::Line([x1, y1], [x2, y2], w, c));
                Ok(())
            },
        );
        m.add_method(
            "path",
            |_, this, (flat, w, c, closed): (Vec<f32>, f32, Value, Option<bool>)| {
                let pts = points(flat);
                let mut l = this.0.borrow_mut();
                let length: f32 = pts
                    .windows(2)
                    .map(|p| ((p[1][0] - p[0][0]).powi(2) + (p[1][1] - p[0][1]).powi(2)).sqrt())
                    .sum();
                l.room(pts.len().max(1), f64::from(length * w))?;
                let c = ink(&c, l.dark);
                l.ops.push(Op::Stroke(pts, w, c, closed.unwrap_or(false)));
                Ok(())
            },
        );
        m.add_method("fill", |_, this, (flat, c): (Vec<f32>, Value)| {
            let pts = points(flat);
            let mut l = this.0.borrow_mut();
            let [x, y, w, h] = bounds(&pts);
            let area = l.on_canvas(x, y, w, h);
            l.room(pts.len().max(1), area)?;
            let c = ink(&c, l.dark);
            l.ops.push(Op::Fill(pts, c));
            Ok(())
        });
        m.add_method("circles", |_, this, (buf, n): (mlua::Buffer, usize)| {
            let b = records(&buf, n, 16, "circles")?;
            let mut l = this.0.borrow_mut();
            let circle = |i: usize| {
                (
                    f32_at(&b, i * 16),
                    f32_at(&b, i * 16 + 4),
                    f32_at(&b, i * 16 + 8),
                )
            };
            let area = (0..n)
                .map(|i| {
                    let (x, y, r) = circle(i);
                    l.on_canvas(x - r, y - r, 2.0 * r, 2.0 * r)
                })
                .sum();
            l.room(n, area)?;
            l.ops.extend((0..n).map(|i| {
                let (x, y, r) = circle(i);
                Op::Rect([x - r, y - r, 2.0 * r, 2.0 * r], r, u32_at(&b, i * 16 + 12))
            }));
            Ok(())
        });
        m.add_method("rects", |_, this, (buf, n): (mlua::Buffer, usize)| {
            let b = records(&buf, n, 24, "rects")?;
            let mut l = this.0.borrow_mut();
            let rect = |i: usize| {
                [
                    f32_at(&b, i * 24),
                    f32_at(&b, i * 24 + 4),
                    f32_at(&b, i * 24 + 8),
                    f32_at(&b, i * 24 + 12),
                ]
            };
            let area = (0..n)
                .map(|i| {
                    let [x, y, w, h] = rect(i);
                    l.on_canvas(x, y, w, h)
                })
                .sum();
            l.room(n, area)?;
            l.ops.extend(
                (0..n).map(|i| Op::Rect(rect(i), f32_at(&b, i * 24 + 16), u32_at(&b, i * 24 + 20))),
            );
            Ok(())
        });
        m.add_method("lines", |_, this, (buf, n): (mlua::Buffer, usize)| {
            let b = records(&buf, n, 24, "lines")?;
            let mut l = this.0.borrow_mut();
            let line = |i: usize| {
                (
                    [f32_at(&b, i * 24), f32_at(&b, i * 24 + 4)],
                    [f32_at(&b, i * 24 + 8), f32_at(&b, i * 24 + 12)],
                    f32_at(&b, i * 24 + 16),
                )
            };
            let area = (0..n)
                .map(|i| {
                    let (a, z, w) = line(i);
                    f64::from(((z[0] - a[0]).powi(2) + (z[1] - a[1]).powi(2)).sqrt() * w)
                })
                .sum();
            l.room(n, area)?;
            l.ops.extend((0..n).map(|i| {
                let (a, z, w) = line(i);
                Op::Line(a, z, w, u32_at(&b, i * 24 + 20))
            }));
            Ok(())
        });
    }
}
