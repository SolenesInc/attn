//! Reads what a person types where a value of a certain type is wanted, and says why it does not fit. Says the same of
//! what an asker gives a node of a surface.

mod number;
mod size;
pub mod surface;

pub use number::{format_number, is_whole, parse_number, positional, scientific};
pub use size::{parse_size, said, said_at_least};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Type {
    #[default]
    Text,
    Integer,
    Number,
    /// An amount of memory with a unit, such as 60GB, read as bytes.
    Size,
}

pub const TYPES: [(&str, Type); 4] = [
    ("text", Type::Text),
    ("integer", Type::Integer),
    ("number", Type::Number),
    ("size", Type::Size),
];

impl Type {
    pub fn named(name: &str) -> Option<Type> {
        TYPES.iter().find(|(of, _)| *of == name).map(|(_, of)| *of)
    }

    fn read(self, typed: &str) -> Option<f64> {
        match self {
            Type::Text => None,
            Type::Integer | Type::Number => parse_number(typed),
            Type::Size => parse_size(typed),
        }
    }
}

/// What a field takes. The bounds of a [`Type::Size`] are bytes.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Wanted {
    pub of: Type,
    pub required: bool,
    pub min: Option<f64>,
    pub max: Option<f64>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    /// Nothing was typed, where nothing has to be.
    Empty,
    Text(String),
    Number(f64),
}

/// Why a typed value does not fit.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Misfit {
    Missing,
    Unreadable,
    NotWhole(f64),
    OutOfRange(f64),
}

/// A bound as an asker writes it: a number, or a text of the field's type such as 300MB.
#[derive(Clone, Copy, Debug)]
pub enum Bound<'a> {
    Number(f64),
    Text(&'a str),
}

/// What an asker says of a field.
#[derive(Clone, Copy, Debug, Default)]
pub struct Options<'a> {
    pub of: Option<&'a str>,
    pub required: bool,
    pub min: Option<Bound<'a>>,
    pub max: Option<Bound<'a>>,
    /// The text the field starts with.
    pub value: Option<&'a str>,
}

impl Options<'_> {
    /// What the field takes, or the option that is wrong and why.
    pub fn wanted(&self) -> Result<Wanted, String> {
        let of = match self.of {
            None => Type::Text,
            Some(name) => Type::named(name).ok_or_else(|| {
                let names = TYPES.map(|(name, _)| name).join(", ");
                format!("type: is one of {names}, not {name:?}")
            })?,
        };
        let bound = |name: &str, bound: Option<Bound>| {
            let Some(bound) = bound else {
                return Ok(None);
            };
            if of == Type::Text {
                return Err(format!("{name}: needs type to be integer, number or size"));
            }
            let read = match bound {
                Bound::Number(number) => Some(number).filter(|number| number.is_finite()),
                Bound::Text(text) => of.read(text),
            };
            match (read, of) {
                (Some(read), Type::Integer) if !is_whole(read) => Err(format!(
                    "{name}: is a whole number, because type is integer"
                )),
                (Some(read), _) => Ok(Some(read)),
                (None, Type::Size) => Err(format!(
                    "{name}: is a size such as 300MB, or a number of bytes"
                )),
                (None, _) => Err(format!("{name}: is a number")),
            }
        };
        let wanted = Wanted {
            of,
            required: self.required,
            min: bound("min", self.min)?,
            max: bound("max", self.max)?,
        };
        if let (Some(min), Some(max)) = (wanted.min, wanted.max)
            && min > max
        {
            return Err("min: is above max".to_owned());
        }
        let first = self.value.filter(|value| !value.trim().is_empty());
        if let Some(Err(misfit)) = first.map(|value| wanted.read(value)) {
            return Err(format!(
                "value: {:?} does not fit: {}",
                self.value.unwrap_or_default(),
                wanted.why(misfit)
            ));
        }
        Ok(wanted)
    }
}

impl Wanted {
    pub fn read(&self, typed: &str) -> Result<Value, Misfit> {
        if typed.trim().is_empty() {
            return match (self.required, self.of) {
                (true, _) => Err(Misfit::Missing),
                (false, Type::Text) => Ok(Value::Text(typed.to_owned())),
                (false, _) => Ok(Value::Empty),
            };
        }
        if self.of == Type::Text {
            return Ok(Value::Text(typed.to_owned()));
        }
        let number = self.of.read(typed).ok_or(Misfit::Unreadable)?;
        if self.of == Type::Integer && !is_whole(number) {
            return Err(Misfit::NotWhole(number));
        }
        let fits =
            self.min.is_none_or(|min| number >= min) && self.max.is_none_or(|max| number <= max);
        match fits {
            true => Ok(Value::Number(number)),
            false => Err(Misfit::OutOfRange(number)),
        }
    }

    /// What the person who typed it reads.
    pub fn why(&self, misfit: Misfit) -> String {
        match (misfit, self.of) {
            (Misfit::OutOfRange(_), _) => self.range(),
            (_, Type::Text) => "Enter a value".to_owned(),
            (_, Type::Integer) => "Enter a whole number".to_owned(),
            (_, Type::Number) => "Enter a number".to_owned(),
            (_, Type::Size) => "Enter a size, such as 60GB".to_owned(),
        }
    }

    fn range(&self) -> String {
        let (at_least, at_most): (fn(f64) -> String, fn(f64) -> String) = match self.of {
            Type::Size => (
                |bytes| said_at_least(bytes as u64),
                |bytes| said(bytes as u64),
            ),
            _ => (format_number, format_number),
        };
        match (self.min, self.max) {
            (Some(min), Some(max)) => {
                format!("Must be between {} and {}", at_least(min), at_most(max))
            }
            (Some(min), None) => format!("Must be at least {}", at_least(min)),
            (None, Some(max)) => format!("Must be at most {}", at_most(max)),
            (None, None) => String::new(),
        }
    }
}
