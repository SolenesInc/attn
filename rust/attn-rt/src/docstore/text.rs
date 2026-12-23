use std::collections::{BTreeMap, HashMap};
use std::time::SystemTime;

use rusqlite::types::{Value, ValueRef};
use rusqlite::{Connection, Row, Transaction, params_from_iter};
use serde_json::value::RawValue;

use super::rows::{Collection, collection_in};
use super::schema::{column, quote_ident};
use super::{
    DocError, DocStore, FIRST_REV, FieldType, Result, failed, original_spans, stored_time,
};
use crate::bus::log::placeholders;
use crate::golang::{self, quote};

/// A document that carries at least one of the words, with a score for each text field.
#[derive(Debug, Clone, PartialEq)]
pub struct TextMatch {
    pub id: String,
    pub key: String,
    pub created_at: SystemTime,
    pub score: Vec<f64>,
    /// For each field, which of the words it carries.
    pub carries: Vec<Vec<bool>>,
}

/// The text fields of a document, with where the words stand in each.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TextQuote {
    pub text: Vec<String>,
    pub spans: Vec<Vec<(usize, usize)>>,
}

pub(super) type Fields<'a> = HashMap<String, &'a RawValue>;

fn text_of(object: &Fields, field: &str) -> serde_json::Result<String> {
    let raw = object.get(field).map_or("null", |raw| raw.get());
    Ok(serde_json::from_str::<Option<String>>(raw)?.unwrap_or_default())
}

pub(super) fn create_text_index(tx: &Transaction, of: &Collection) -> Result<()> {
    let table = &of.table;
    let columns: String = of
        .schema
        .text
        .iter()
        .map(|field| format!("{}, ", quote_ident(&column(field))))
        .collect();
    tx.execute_batch(&format!("CREATE VIRTUAL TABLE {table}_text USING fts4(id, {columns}created_at, fields_json, notindexed=id, notindexed=created_at, notindexed=fields_json, tokenize=porter)"))?;
    let mut documents = tx.prepare(&format!("SELECT id, body, created_at FROM {table}"))?;
    let mut rows = documents.query([])?;
    while let Some(row) = rows.next()? {
        let (id, body, created_at): (String, String, String) =
            (row.get(0)?, row.get(1)?, row.get(2)?);
        insert_text(tx, of, &id, &body, &created_at)?;
    }
    Ok(())
}

pub(super) fn put_text(
    tx: &Transaction,
    of: &Collection,
    id: &str,
    body: &str,
    created_at: &str,
    rev: i64,
) -> Result<()> {
    if of.schema.text.is_empty() {
        return Ok(());
    }
    if rev != FIRST_REV {
        tx.execute(&format!("DELETE FROM {}_text WHERE id = ?", of.table), [id])?;
    }
    insert_text(tx, of, id, body, created_at)
}

fn insert_text(
    tx: &Transaction,
    of: &Collection,
    id: &str,
    body: &str,
    created_at: &str,
) -> Result<()> {
    let body = golang::tolerant_json(body.as_bytes());
    let object: Fields =
        serde_json::from_str(&body).map_err(|err| DocError::Other(err.to_string()))?;
    let mut row = vec![id.to_string()];
    for field in &of.schema.text {
        let text = text_of(&object, field).map_err(failed(format!(
            "text field {} in {}/{id} must be a string",
            quote(field),
            of.table
        )))?;
        row.push(super::index_text(&text));
    }
    let strings = of
        .schema
        .fields
        .iter()
        .filter(|field| field.r#type == FieldType::String);
    let kept: BTreeMap<&str, &RawValue> = strings
        .filter_map(|field| Some((&field.name[..], *object.get(&field.name)?)))
        .collect();
    let kept: Vec<String> = kept
        .iter()
        .map(|(name, raw)| format!("\"{name}\":{}", golang::compact_json(raw.get())))
        .collect();
    row.extend([created_at.to_string(), format!("{{{}}}", kept.join(","))]);
    tx.prepare_cached(&format!(
        "INSERT INTO {}_text VALUES ({})",
        of.table,
        placeholders(row.len())
    ))?
    .execute(params_from_iter(row))?;
    Ok(())
}

fn with_text(conn: &Connection, namespace: &str, name: &str) -> Result<Collection> {
    let found = collection_in(conn, namespace, name)?.ok_or_else(|| DocError::Undeclared {
        namespace: namespace.into(),
        collection: name.into(),
    })?;
    if found.schema.text.is_empty() {
        return Err(DocError::Other(format!(
            "store: {namespace}/{name} has no text fields"
        )));
    }
    Ok(found)
}

/// A key is declared as text, but a document may carry any other value there. Go reads a number as its text too.
fn key_text(row: &Row) -> rusqlite::Result<String> {
    Ok(match row.get_ref(1)? {
        ValueRef::Integer(number) => number.to_string(),
        ValueRef::Real(number) => golang::float(number),
        ValueRef::Text(text) => String::from_utf8_lossy(text).into_owned(),
        ValueRef::Null | ValueRef::Blob(_) => row.get(1)?,
    })
}

fn any_of(words: &[String]) -> String {
    let terms: Vec<String> = words.iter().map(|word| format!("{word}*")).collect();
    terms.join(" OR ")
}

/// Okapi BM25 for each field, out of what `matchinfo(…, 'pcnalx')` counts.
fn scores(info: &[u8], fields: usize) -> (Vec<f64>, Vec<Vec<bool>>) {
    let counts: Vec<f64> = info
        .as_chunks()
        .0
        .iter()
        .map(|count| f64::from(u32::from_ne_bytes(*count)))
        .collect();
    let (phrases, columns, documents) = (counts[0] as usize, counts[1] as usize, counts[2]);
    let mut score = vec![0.0; fields];
    let mut carries = vec![vec![false; phrases]; fields];
    for field in 0..fields {
        let column = field + 1;
        let (average, length) = (counts[3 + column], counts[3 + columns + column]);
        for (phrase, carried) in carries[field].iter_mut().enumerate() {
            let at = 3 + 2 * columns + 3 * (phrase * columns + column);
            let (here, anywhere) = (counts[at], counts[at + 2]);
            if here == 0.0 {
                continue;
            }
            *carried = true;
            let rarity = (1.0 + (documents - anywhere + 0.5) / (anywhere + 0.5)).ln();
            score[field] +=
                rarity * here * 2.2 / (here + 1.2 * (0.25 + 0.75 * length / average.max(1.0)));
        }
    }
    (score, carries)
}

fn quote_text(fields: &[String], body: &str, offsets: &str) -> Result<TextQuote> {
    let unread = |err: &dyn std::fmt::Display| DocError::Other(err.to_string());
    let mut spans = vec![Vec::new(); fields.len()];
    let numbers: Vec<usize> = offsets
        .split_whitespace()
        .map(str::parse)
        .collect::<std::result::Result<_, _>>()
        .map_err(|err| unread(&err))?;
    for [column, _, start, size] in numbers.as_chunks().0 {
        spans[column - 1].push((*start, start + size));
    }
    let body = golang::tolerant_json(body.as_bytes());
    let object: Fields = serde_json::from_str(&body).map_err(|err| unread(&err))?;
    let mut quote = TextQuote::default();
    for (field, spans) in fields.iter().zip(spans) {
        let text = text_of(&object, field).map_err(|err| unread(&err))?;
        quote.spans.push(original_spans(&text, &spans));
        quote.text.push(text);
    }
    Ok(quote)
}

impl DocStore {
    /// The documents that carry a word starting with one of these. The key is a declared string field to hand back.
    pub async fn match_text(
        &self,
        namespace: &str,
        collection: &str,
        words: Vec<String>,
        key: Option<String>,
    ) -> Result<Vec<TextMatch>> {
        let (namespace, collection) = (namespace.to_string(), collection.to_string());
        self.db
            .snapshot(move |tx| {
                let from = with_text(tx, &namespace, &collection)?;
                let target = from.schema.target();
                if words.is_empty() {
                    return Ok(Vec::new());
                }
                let key = match key {
                    None => "''".to_string(),
                    Some(key) => {
                        let declared = from.schema.field(&key);
                        if declared.is_none_or(|field| field.r#type != FieldType::String) {
                            return Err(DocError::Other(format!(
                                "store: {target} has no string key field {}",
                                quote(&key)
                            )));
                        }
                        format!("json_extract(fields_json, '$.{key}')")
                    }
                };
                let table = format!("{}_text", from.table);
                let mut rows = tx
                    .prepare(&format!("SELECT id, {key}, created_at, matchinfo({table}, 'pcnalx') FROM {table} WHERE {table} MATCH ?"))
                    .map_err(failed(format!("matching {target} text")))?;
                let found = rows.query_map([any_of(&words)], |row| {
                    let info: Vec<u8> = row.get(3)?;
                    let (score, carries) = scores(&info, from.schema.text.len());
                    Ok(TextMatch {
                        id: row.get(0)?,
                        key: key_text(row)?,
                        created_at: stored_time(&row.get::<_, String>(2)?),
                        score,
                        carries,
                    })
                })?;
                Ok(found.collect::<rusqlite::Result<_>>()?)
            })
            .await
    }

    /// Where the words stand in the text of these documents.
    pub async fn text_spans(
        &self,
        namespace: &str,
        collection: &str,
        ids: Vec<String>,
        words: Vec<String>,
    ) -> Result<HashMap<String, TextQuote>> {
        let (namespace, collection) = (namespace.to_string(), collection.to_string());
        self.db
            .snapshot(move |tx| {
                let from = with_text(tx, &namespace, &collection)?;
                let mut quotes = HashMap::new();
                if words.is_empty() || ids.is_empty() {
                    return Ok(quotes);
                }
                let (documents, table) = (&from.table, format!("{}_text", from.table));
                let mut found = tx.prepare(&format!(
                    "SELECT {table}.id, offsets({table}), d.body FROM {table} JOIN {documents} d ON d.id = {table}.id WHERE {table} MATCH ? AND {table}.id IN ({})",
                    placeholders(ids.len())
                ))?;
                let args = [any_of(&words)].into_iter().chain(ids).map(Value::from);
                let mut rows = found.query(params_from_iter(args))?;
                while let Some(row) = rows.next()? {
                    let (id, offsets, body): (String, String, String) =
                        (row.get(0)?, row.get(1)?, row.get(2)?);
                    quotes.insert(id, quote_text(&from.schema.text, &body, &offsets)?);
                }
                Ok(quotes)
            })
            .await
    }
}
