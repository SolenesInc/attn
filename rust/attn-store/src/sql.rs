use std::ops::ControlFlow;

use attn_rt::golang;
use rusqlite::types::{FromSql, FromSqlResult, ValueRef};
use rusqlite::{Connection, Params, Result, Row};

/// Statements that a connection keeps prepared, as Go's driver does.
pub const KEPT_STATEMENTS: usize = 64;

/// A text in which a byte that is not UTF-8 reads as U+FFFD, as it does in Go once the text is sent. A `String` refuses it.
pub struct Text(pub String);

impl FromSql for Text {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Text> {
        let raw = value.as_bytes()?;
        Ok(Text(golang::tolerant_text(raw).into_owned()))
    }
}

pub fn text(row: &Row, column: usize) -> Result<String> {
    Ok(row.get::<_, Text>(column)?.0)
}

/// None for a column that is null or empty.
pub fn filled(row: &Row, column: usize) -> Result<Option<String>> {
    let text: Option<Text> = row.get(column)?;
    Ok(text.map(|text| text.0).filter(|text| !text.is_empty()))
}

pub trait Sql {
    /// How many rows it changed.
    fn exec(&self, sql: &str, params: impl Params) -> Result<usize>;
    fn one<T>(
        &self,
        sql: &str,
        params: impl Params,
        read: impl FnOnce(&Row) -> Result<T>,
    ) -> Result<T>;
    fn all<T>(
        &self,
        sql: &str,
        params: impl Params,
        read: impl FnMut(&Row) -> Result<T>,
    ) -> Result<Vec<T>>;

    /// Go's loop over rows.Next that never asks for rows.Err: when no more can be read, it ends without a word.
    fn each(
        &self,
        sql: &str,
        params: impl Params,
        read: impl FnMut(&Row) -> ControlFlow<()>,
    ) -> Result<()>;

    /// The first column of the one row.
    fn value<T: FromSql>(&self, sql: &str, params: impl Params) -> Result<T> {
        self.one(sql, params, |row| row.get(0))
    }

    /// The first column of every row.
    fn column<T: FromSql>(&self, sql: &str, params: impl Params) -> Result<Vec<T>> {
        self.all(sql, params, |row| row.get(0))
    }
}

impl Sql for Connection {
    fn exec(&self, sql: &str, params: impl Params) -> Result<usize> {
        self.prepare_cached(sql)?.execute(params)
    }

    fn one<T>(
        &self,
        sql: &str,
        params: impl Params,
        read: impl FnOnce(&Row) -> Result<T>,
    ) -> Result<T> {
        self.prepare_cached(sql)?.query_row(params, read)
    }

    fn all<T>(
        &self,
        sql: &str,
        params: impl Params,
        read: impl FnMut(&Row) -> Result<T>,
    ) -> Result<Vec<T>> {
        self.prepare_cached(sql)?.query_map(params, read)?.collect()
    }

    fn each(
        &self,
        sql: &str,
        params: impl Params,
        mut read: impl FnMut(&Row) -> ControlFlow<()>,
    ) -> Result<()> {
        let mut query = self.prepare_cached(sql)?;
        let mut rows = query.query(params)?;
        while let Ok(Some(row)) = rows.next() {
            if read(row).is_break() {
                break;
            }
        }
        Ok(())
    }
}
