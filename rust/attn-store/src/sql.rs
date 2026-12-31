use std::ops::ControlFlow;

use attn_protocol::{ProfileID, SessionID, TerminalID};
use attn_rt::db::scan;
use rusqlite::types::{FromSql, ValueRef};
use rusqlite::{Connection, Params, Result};

pub trait WireScalar: Sized {
    fn from_sql_text(value: String) -> Self;
}

impl WireScalar for TerminalID {
    fn from_sql_text(value: String) -> Self {
        Self::new(value)
    }
}

impl WireScalar for SessionID {
    fn from_sql_text(value: String) -> Self {
        Self::new(value)
    }
}

impl WireScalar for ProfileID {
    fn from_sql_text(value: String) -> Self {
        Self::new(value)
    }
}

/// Statements that a connection keeps prepared, as Go's driver does.
pub const KEPT_STATEMENTS: usize = 64;

/// A row that reads every text that Go reads, through `scan`.
pub struct Row<'a>(&'a rusqlite::Row<'a>);

impl<'a> Row<'a> {
    pub fn of(row: &'a rusqlite::Row<'a>) -> Row<'a> {
        Row(row)
    }

    pub fn get<T: FromSql>(&self, column: usize) -> Result<T> {
        scan(self.0, column)
    }

    pub fn scalar<T: WireScalar>(&self, column: usize) -> Result<T> {
        self.get::<String>(column).map(T::from_sql_text)
    }

    pub fn optional_scalar<T: WireScalar>(&self, column: usize) -> Result<Option<T>> {
        Ok(self.get::<Option<String>>(column)?.map(T::from_sql_text))
    }

    pub fn filled_scalar<T: WireScalar>(&self, column: usize) -> Result<Option<T>> {
        Ok(self.filled(column)?.map(T::from_sql_text))
    }

    /// For a text that is written back whole. One that is not UTF-8 is an error, so no save puts U+FFFD in its place.
    pub fn unaltered<T: FromSql>(&self, column: usize) -> Result<T> {
        self.0.get(column)
    }

    /// None for a column that is null or empty.
    pub fn filled(&self, column: usize) -> Result<Option<String>> {
        let text: Option<String> = self.get(column)?;
        Ok(text.filter(|text| !text.is_empty()))
    }

    /// Each column with its name, as SQLite holds it.
    pub fn columns(&self) -> Result<Vec<(&str, ValueRef<'_>)>> {
        let names = self.0.as_ref().column_names();
        names
            .enumerate()
            .map(|(at, name)| Ok((name, self.0.get_ref(at)?)))
            .collect()
    }

    pub fn column_name(&self, column: usize) -> Result<&str> {
        self.0.as_ref().column_name(column)
    }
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

    /// The rows that can be read, as Go's loop that continues after a Scan that failed.
    fn readable<T>(
        &self,
        sql: &str,
        params: impl Params,
        mut read: impl FnMut(&Row) -> Result<T>,
    ) -> Result<Vec<T>> {
        let mut found = Vec::new();
        self.each(sql, params, |row| {
            found.extend(read(row));
            ControlFlow::Continue(())
        })?;
        Ok(found)
    }

    /// The first column of the one row.
    fn value<T: FromSql>(&self, sql: &str, params: impl Params) -> Result<T> {
        self.one(sql, params, |row| row.get(0))
    }

    fn scalar_value<T: WireScalar>(&self, sql: &str, params: impl Params) -> Result<T> {
        self.one(sql, params, |row| row.scalar(0))
    }

    /// The first column of every row.
    fn column<T: FromSql>(&self, sql: &str, params: impl Params) -> Result<Vec<T>> {
        self.all(sql, params, |row| row.get(0))
    }

    fn scalar_column<T: WireScalar>(&self, sql: &str, params: impl Params) -> Result<Vec<T>> {
        self.all(sql, params, |row| row.scalar(0))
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
        self.prepare_cached(sql)?
            .query_row(params, |row| read(&Row::of(row)))
    }

    fn all<T>(
        &self,
        sql: &str,
        params: impl Params,
        mut read: impl FnMut(&Row) -> Result<T>,
    ) -> Result<Vec<T>> {
        let mut query = self.prepare_cached(sql)?;
        let rows = query.query_map(params, |row| read(&Row::of(row)))?;
        rows.collect()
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
            if read(&Row::of(row)).is_break() {
                break;
            }
        }
        Ok(())
    }
}
