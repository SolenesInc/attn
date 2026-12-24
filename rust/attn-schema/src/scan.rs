//! Go's `rows.Scan` over mattn/go-sqlite3. A column holds any type whatever its schema says, and database/sql converts it
//! or fails. rusqlite refuses every type but the one asked for, so a row that Go reads would end an upgrade here.

use std::borrow::Cow;
use std::fmt::{self, Display, Formatter};

use attn_rt::golang;
use rusqlite::Row;
use rusqlite::types::{ToSql, ToSqlOutput, ValueRef};

use crate::error::{Error, Result};

/// A Go string read from a database: bytes, which need not be UTF-8. It is written back as it was read.
#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Text(pub Vec<u8>);

impl Text {
    pub fn lossy(&self) -> Cow<'_, str> {
        String::from_utf8_lossy(&self.0)
    }

    pub fn into_string(self) -> String {
        String::from_utf8(self.0)
            .unwrap_or_else(|err| String::from_utf8_lossy(err.as_bytes()).into_owned())
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl From<&str> for Text {
    fn from(text: &str) -> Text {
        Text(text.as_bytes().to_vec())
    }
}

impl From<String> for Text {
    fn from(text: String) -> Text {
        Text(text.into_bytes())
    }
}

impl PartialEq<str> for Text {
    fn eq(&self, other: &str) -> bool {
        self.0 == other.as_bytes()
    }
}

impl PartialEq<&str> for Text {
    fn eq(&self, other: &&str) -> bool {
        self.0 == other.as_bytes()
    }
}

impl Display for Text {
    fn fmt(&self, to: &mut Formatter<'_>) -> fmt::Result {
        to.write_str(&self.lossy())
    }
}

impl ToSql for Text {
    fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
        Ok(ToSqlOutput::Borrowed(ValueRef::Text(&self.0)))
    }
}

fn failed(row: &Row<'_>, column: usize, why: impl Display) -> Error {
    let name = row.as_ref().column_name(column).unwrap_or_default();
    Error::new(format!(
        "sql: Scan error on column index {column}, name {}: {why}",
        golang::quote(name)
    ))
}

fn text_of(value: ValueRef<'_>) -> Option<Vec<u8>> {
    match value {
        ValueRef::Null => None,
        ValueRef::Integer(number) => Some(number.to_string().into_bytes()),
        ValueRef::Real(number) => Some(golang::float(number).into_bytes()),
        ValueRef::Text(bytes) | ValueRef::Blob(bytes) => Some(bytes.to_vec()),
    }
}

/// Scan into `*string`.
pub fn text(row: &Row<'_>, column: usize) -> Result<Text> {
    text_of(row.get_ref(column)?)
        .map(Text)
        .ok_or_else(|| failed(row, column, "converting NULL to string is unsupported"))
}

/// Scan into `*sql.NullString`.
pub fn optional_text(row: &Row<'_>, column: usize) -> Result<Option<Text>> {
    Ok(text_of(row.get_ref(column)?).map(Text))
}

/// Scan into `*int` and `*int64`.
pub fn int(row: &Row<'_>, column: usize) -> Result<i64> {
    optional_int(row, column)?
        .ok_or_else(|| failed(row, column, "converting NULL to int is unsupported"))
}

/// Scan into `*sql.NullInt64`.
pub fn optional_int(row: &Row<'_>, column: usize) -> Result<Option<i64>> {
    let value = row.get_ref(column)?;
    if let ValueRef::Integer(number) = value {
        return Ok(Some(number));
    }
    let Some(bytes) = text_of(value) else {
        return Ok(None);
    };
    let kind = match value {
        ValueRef::Real(_) => "float64",
        ValueRef::Blob(_) => "[]uint8",
        _ => "string",
    };
    let written = String::from_utf8_lossy(&bytes);
    written.parse::<i64>().map(Some).map_err(|err| {
        use std::num::IntErrorKind::{NegOverflow, PosOverflow};
        let why = match err.kind() {
            PosOverflow | NegOverflow => "value out of range",
            _ => "invalid syntax",
        };
        failed(
            row,
            column,
            format_args!(
                "converting driver.Value type {kind} ({}) to a int: {why}",
                golang::quote(&written)
            ),
        )
    })
}

/// Scan into `*bool`.
pub fn boolean(row: &Row<'_>, column: usize) -> Result<bool> {
    let refuse = |why: String| failed(row, column, why);
    let value = row.get_ref(column)?;
    match value {
        ValueRef::Integer(0) => Ok(false),
        ValueRef::Integer(1) => Ok(true),
        ValueRef::Integer(other) => Err(refuse(format!(
            "sql/driver: couldn't convert {other} into type bool"
        ))),
        ValueRef::Text(bytes) | ValueRef::Blob(bytes) => match bytes {
            b"1" | b"t" | b"T" | b"TRUE" | b"true" | b"True" => Ok(true),
            b"0" | b"f" | b"F" | b"FALSE" | b"false" | b"False" => Ok(false),
            other => Err(refuse(format!(
                "sql/driver: couldn't convert {} into type bool",
                golang::quote(&String::from_utf8_lossy(other))
            ))),
        },
        ValueRef::Real(number) => Err(refuse(format!(
            "sql/driver: couldn't convert {} (float64) into type bool",
            golang::float(number)
        ))),
        ValueRef::Null => Err(refuse(
            "sql/driver: couldn't convert <nil> (<nil>) into type bool".to_string(),
        )),
    }
}
