//! Go's `rows.Scan` over mattn/go-sqlite3. A column holds any type whatever its schema says, and database/sql converts it
//! or fails. rusqlite refuses every type but the one asked for, so a row that Go reads would end an upgrade here.

use std::borrow::Cow;
use std::fmt::{self, Display, Formatter};

use attn_rt::golang;
use rusqlite::types::{ToSql, ToSqlOutput, ValueRef};
use rusqlite::{Connection, Params, Row};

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
    integer(row, column, "int")
}

/// Scan into `*int64`, whose errors name that type.
pub fn int64(row: &Row<'_>, column: usize) -> Result<i64> {
    integer(row, column, "int64")?
        .ok_or_else(|| failed(row, column, "converting NULL to int64 is unsupported"))
}

fn integer(row: &Row<'_>, column: usize, to: &str) -> Result<Option<i64>> {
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
                "converting driver.Value type {kind} ({}) to a {to}: {why}",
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

/// Go's QueryRow: the first row of a query, or None for its sql.ErrNoRows.
pub fn first_row<T>(
    conn: &Connection,
    sql: &str,
    values: impl Params,
    read: impl FnOnce(&Row<'_>) -> Result<T>,
) -> Result<Option<T>> {
    let mut statement = conn.prepare(sql)?;
    let mut rows = statement.query(values)?;
    rows.next()?.map(read).transpose()
}

/// Go's QueryRow and Scan where no row is a failure: its sql.ErrNoRows.
pub fn one_row<T>(
    conn: &Connection,
    sql: &str,
    values: impl Params,
    read: impl FnOnce(&Row<'_>) -> Result<T>,
) -> Result<T> {
    first_row(conn, sql, values, read)?.ok_or_else(|| rusqlite::Error::QueryReturnedNoRows.into())
}

/// Every row of a query. An error of any step fails it, as where Go asks its rows.Err.
pub fn all_rows<T>(
    conn: &Connection,
    sql: &str,
    values: impl Params,
    mut read: impl FnMut(&Row<'_>) -> Result<T>,
) -> Result<Vec<T>> {
    let mut statement = conn.prepare(sql)?;
    let mut rows = statement.query(values)?;
    let mut all = Vec::new();
    while let Some(row) = rows.next()? {
        all.push(read(row)?);
    }
    Ok(all)
}

/// The rows up to the first that SQLite fails to step to, for where Go does not ask its rows.Err: it goes on with the rows
/// that it has.
pub fn rows_before_an_error<T>(
    conn: &Connection,
    sql: &str,
    mut read: impl FnMut(&Row<'_>) -> Result<T>,
) -> Result<Vec<T>> {
    let mut statement = conn.prepare(sql)?;
    let mut rows = statement.query([])?;
    let mut all = Vec::new();
    while let Ok(Some(row)) = rows.next() {
        all.push(read(row)?);
    }
    Ok(all)
}

/// Go's bytes.TrimSpace, which stops at a byte that is not UTF-8.
pub(crate) fn trim_space(mut text: &[u8]) -> &[u8] {
    let space = |part: &[u8]| std::str::from_utf8(part).is_ok_and(|part| part.trim().is_empty());
    while let Some(length) = (1..=text.len().min(4)).find(|&length| space(&text[..length])) {
        text = &text[length..];
    }
    while let Some(length) =
        (1..=text.len().min(4)).find(|&length| space(&text[text.len() - length..]))
    {
        text = &text[..text.len() - length];
    }
    text
}
