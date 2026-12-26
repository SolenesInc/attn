//! What the title bar's parts give up, step by step, while they would overlap: attn's own steps,
//! and those a screen lists with `attn.giveWay`.

use std::collections::BTreeMap;

use rune_luau::mlua;
use rune_luau::{Data, Row};

/// attn's own steps. The bar takes the lowest first, and those with one number together.
pub const NAMES: u32 = 10;
pub const CRITICAL: u32 = 20;
pub const RUNS: u32 = 30;
pub const PROFILE_NAME: u32 = 40;
pub const DESKTOPS: u32 = 50;
pub const SHELF: u32 = 60;
pub const PILL_WORD: u32 = 70;

/// attn's own steps by the names a screen reads in `attn.barSteps`.
pub(crate) const BAR_STEPS: [(&str, u32); 7] = [
    ("names", NAMES),
    ("critical", CRITICAL),
    ("runs", RUNS),
    ("profileName", PROFILE_NAME),
    ("desktops", DESKTOPS),
    ("shelf", SHELF),
    ("pillWord", PILL_WORD),
];

/// What a step takes from a drawing. Each part is named by its element's key.
#[derive(Clone, Debug, PartialEq)]
pub enum Frees {
    /// The part goes, with the gap before it.
    Part(String),
    /// The part is cut to this width.
    Past(String, f32),
    /// The part `of` loses its `trail` but for the `caret` in it.
    Trail {
        of: String,
        trail: String,
        caret: String,
    },
    /// Only a layout of the step shows it.
    Unknown,
}

/// How a drawing in the title bar gives way.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GivesWay {
    /// What changes the room it needs, as its script says.
    pub holds: Vec<Data>,
    pub steps: BTreeMap<u32, Vec<Frees>>,
    pub rows: Vec<Row>,
    /// The parts of which the furthest right ends the drawing.
    pub ends: Vec<String>,
}

impl GivesWay {
    pub fn step(&mut self, at: u32, frees: Frees) {
        self.steps.entry(at).or_default().push(frees);
    }

    /// Whether it says what room it needs, though it may list no step.
    pub fn says_its_room(&self) -> bool {
        !self.holds.is_empty() || !self.steps.is_empty()
    }

    /// The keys of every part whose place says how much room a step frees.
    pub fn parts(&self) -> impl Iterator<Item = &str> {
        let rows = self.rows.iter().flat_map(|row| &row.parts);
        let named = self.steps.values().flatten().flat_map(|frees| match frees {
            Frees::Part(key) | Frees::Past(key, _) => vec![key],
            Frees::Trail { of, trail, caret } => vec![of, trail, caret],
            Frees::Unknown => Vec::new(),
        });
        (rows.chain(&self.ends).chain(named)).map(String::as_str)
    }

    /// The width that taking `step` frees, when the layout of the drawing before it tells. `at`
    /// gives where a part starts and how wide it is.
    pub fn freed(&self, step: u32, at: &impl Fn(&str) -> Option<[f32; 2]>) -> Option<f32> {
        let Some(frees) = self.steps.get(&step) else {
            return Some(0.0);
        };
        let gone: Vec<&str> = (frees.iter())
            .filter_map(|frees| match frees {
                Frees::Part(key) => Some(key.as_str()),
                _ => None,
            })
            .collect();
        let width = |key: &str| at(key).map(|[_, w]| w);
        let mut freed = 0.0;
        for frees in frees {
            freed += match frees {
                Frees::Part(key) if self.row_of(key).is_some() => 0.0,
                Frees::Part(_) | Frees::Unknown => return None,
                Frees::Past(key, _) | Frees::Trail { of: key, .. } if self.goes(key, &gone) => 0.0,
                Frees::Past(key, to) => (width(key)? - to).max(0.0),
                Frees::Trail { trail, caret, .. } => {
                    (width(trail)? - width(caret).unwrap_or(0.0)).max(0.0)
                }
            };
        }
        for row in &self.rows {
            if row.parts.iter().any(|key| gone.contains(&key.as_str()))
                && !self.goes(&row.key, &gone)
            {
                freed += freed_in(row, &gone, at)?;
            }
        }
        Some(freed)
    }

    fn row_of(&self, key: &str) -> Option<&Row> {
        self.rows
            .iter()
            .find(|row| row.parts.iter().any(|k| k == key))
    }

    /// Whether the part `key` is one of `gone` or stands in one.
    fn goes(&self, key: &str, gone: &[&str]) -> bool {
        let mut at = Some(key);
        while let Some(key) = at {
            if gone.contains(&key) {
                return true;
            }
            at = self.row_of(key).map(|row| row.key.as_str());
        }
        false
    }
}

/// The width that `row` loses with the parts `gone` and the gap before each, or none when its
/// parts do not follow each other across.
fn freed_in(row: &Row, gone: &[&str], at: &impl Fn(&str) -> Option<[f32; 2]>) -> Option<f32> {
    let mut end: Option<f32> = None;
    let mut kept: Option<f32> = None;
    let mut all = 0.0;
    for key in &row.parts {
        let goes = gone.contains(&key.as_str());
        let Some([x, w]) = at(key) else {
            if goes {
                return None;
            }
            continue;
        };
        let gap = end.map_or(0.0, |end| x - end);
        if gap < -LAID_OVER {
            if w <= 0.0 {
                continue;
            }
            return None;
        }
        end = Some(x + w);
        all += gap + w;
        if !goes {
            kept = Some(kept.map_or(w, |kept| kept + gap + w));
        }
    }
    Some(all - kept.unwrap_or(0.0))
}

/// Rects are rounded to the device's pixels, so parts in a row can overlap by less than one.
const LAID_OVER: f32 = 1.0;

/// A call of `attn.giveWay`: what the screen holds, and what each of its steps hides.
pub(crate) struct Asked {
    pub(crate) holds: Data,
    pub(crate) steps: Vec<(u32, Option<Vec<String>>)>,
}

impl Asked {
    pub(crate) fn of(args: &Data) -> mlua::Result<Asked> {
        let wrong = |what: &str| Err(mlua::Error::runtime(format!("attn.giveWay: {what}")));
        let Data::Map(args) = args else {
            return wrong("needs a table with holds and at");
        };
        let holds = match args.get("holds") {
            None | Some(Data::Nil) => {
                return wrong("needs holds, what changes the room the screen needs, or {}");
            }
            Some(holds) => holds.clone(),
        };
        let steps = match args.get("at") {
            Some(Data::List(steps)) => steps.iter().map(step).collect::<Option<Vec<_>>>(),
            Some(Data::Map(none)) if none.is_empty() => Some(Vec::new()),
            _ => None,
        };
        match steps {
            Some(steps) => Ok(Asked { holds, steps }),
            None => wrong(
                "at is a list of steps, each a whole number above 0 or { at = number, hides = { key } }",
            ),
        }
    }
}

fn step(step: &Data) -> Option<(u32, Option<Vec<String>>)> {
    let number = |at: &Data| match at {
        Data::Integer(at) => u32::try_from(*at).ok().filter(|at| *at > 0),
        _ => None,
    };
    let Data::Map(fields) = step else {
        return Some((number(step)?, None));
    };
    let hides = match fields.get("hides") {
        None | Some(Data::Nil) => None,
        Some(Data::Map(none)) if none.is_empty() => Some(Vec::new()),
        Some(Data::List(keys)) => Some(
            (keys.iter())
                .map(|key| key.as_str().map(str::to_owned))
                .collect::<Option<Vec<_>>>()?,
        ),
        Some(_) => return None,
    };
    Some((number(fields.get("at")?)?, hides))
}
