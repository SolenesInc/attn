use attn_protocol::go_values::{DOC_DEFAULT_LIMIT, DOC_MAX_LIMIT};
use rusqlite::types::Value;

use super::rows::Collection;
use super::schema::{
    FieldType, UPDATED_AT, bind, column, is_reserved, quote_ident, validate_collection,
    validate_document_id, validate_namespace,
};
use super::text::Fields;
use super::{DocError, Document, Result, Schema};
use crate::golang::{self, quote};

#[derive(Debug, Clone)]
pub struct Filter {
    pub field: String,
    pub op: String,
    pub value: serde_json::Value,
}

#[derive(Debug, Clone)]
pub struct Sort {
    pub field: String,
    pub desc: bool,
}

#[derive(Debug, Clone, Default)]
pub struct Query {
    pub namespace: String,
    pub collection: String,
    pub filters: Vec<Filter>,
    pub sort: Option<Sort>,
    /// 0 for the default.
    pub limit: i64,
    /// The id of the last document of the page before.
    pub after: String,
}

pub(super) struct Compiled {
    pub conditions: String,
    pub args: Vec<Value>,
    pub order: String,
    pub limit: i64,
}

/// What a sort or a filter reads, and its type. The two time columns have none.
type Expression = (String, Option<FieldType>);

impl Query {
    pub fn target(&self) -> String {
        format!("{}/{}", self.namespace, self.collection)
    }

    pub(super) fn validate_target(&self) -> Result<()> {
        validate_namespace(&self.namespace)
            .and_then(|()| validate_collection(&self.collection))
            .map_err(|err| DocError::InvalidQuery(err.to_string()))
    }

    pub(super) fn refused(&self, what: String) -> DocError {
        DocError::InvalidQuery(format!("docstore: {} {what}", self.target()))
    }

    /// The anchor is the document the query pages after, when it is still stored.
    pub(super) fn compile(
        &self,
        collection: &Collection,
        anchor: Option<&Document>,
    ) -> Result<Compiled> {
        let mut conditions = Vec::new();
        let mut args = Vec::new();
        for filter in &self.filters {
            let op = match &filter.op[..] {
                "eq" => "=",
                "lt" => "<",
                "lte" => "<=",
                "gt" => ">",
                "gte" => ">=",
                other => {
                    return Err(self.refused(format!(
                        "filter on {} uses operator {}; use eq, lt, lte, gt or gte",
                        quote(&filter.field),
                        quote(other)
                    )));
                }
            };
            let (expression, kind) =
                self.expression(&collection.schema, &filter.field, "filter")?;
            let value =
                bind(&filter.field, kind, &filter.value).map_err(|what| self.refused(what))?;
            args.push(value);
            conditions.push(format!("{expression} {op} ?"));
        }
        let mut sort = None;
        let mut order = "id ASC".to_string();
        if let Some(by) = &self.sort {
            let (expression, _) = self.expression(&collection.schema, &by.field, "sort")?;
            let way = if by.desc { "DESC" } else { "ASC" };
            order = format!("{expression} {way}, id {way}");
            sort = Some((expression, by));
        }
        if !self.after.is_empty() {
            conditions.push(self.after_anchor(&collection.table, sort, anchor, &mut args)?);
        }
        let limit = match self.limit {
            0 => DOC_DEFAULT_LIMIT,
            limit @ ..0 => {
                return Err(self.refused(format!("limit is {limit}; a limit must be positive")));
            }
            limit if limit > DOC_MAX_LIMIT => {
                return Err(self.refused(format!(
                    "limit is {limit}, above the maximum of {DOC_MAX_LIMIT}; page instead, passing the last document's id as the query's after cursor"
                )));
            }
            limit => limit,
        };
        Ok(Compiled {
            conditions: conditions.join(" AND "),
            args,
            order,
            limit,
        })
    }

    fn after_anchor(
        &self,
        table: &str,
        sort: Option<(String, &Sort)>,
        anchor: Option<&Document>,
        args: &mut Vec<Value>,
    ) -> Result<String> {
        validate_document_id(&self.after).map_err(|err| DocError::InvalidQuery(err.to_string()))?;
        let after = || Value::from(self.after.clone());
        let Some(anchor) = anchor else {
            return Err(self.refused(format!(
                "cannot page after {}, which no longer exists; page again from the start, or use the id of a document that is still stored",
                quote(&self.after)
            )));
        };
        let Some((sort, by)) = sort else {
            args.push(after());
            return Ok("id > ?".into());
        };
        let past = if by.desc { "<" } else { ">" };
        if is_reserved(&by.field) {
            let at = if by.field == UPDATED_AT {
                anchor.updated_at
            } else {
                anchor.created_at
            };
            args.extend([golang::sortable(at).into(), after()]);
            return Ok(format!("({sort}, id) {past} (?, ?)"));
        }
        if sorts_by_null(anchor, &by.field) {
            args.push(after());
            return Ok(if by.desc {
                format!("({sort} IS NULL AND id < ?)")
            } else {
                format!("({sort} IS NOT NULL OR id > ?)")
            });
        }
        args.extend([after(), after(), after()]);
        let value = format!("(SELECT {sort} FROM {table} WHERE id = ?)");
        let nulls = if by.desc {
            format!("{sort} IS NULL OR ")
        } else {
            String::new()
        };
        Ok(format!(
            "({nulls}{sort} {past} {value} OR ({sort} = {value} AND id {past} ?))"
        ))
    }

    fn expression(&self, schema: &Schema, field: &str, using: &str) -> Result<Expression> {
        if field.is_empty() {
            return Err(self.refused(format!("has a {using} with no field name")));
        }
        if is_reserved(field) {
            return Ok((field.into(), None));
        }
        let declared = schema.field(field).ok_or_else(|| {
            self.refused(format!(
                "cannot {using} on {}, which the collection does not declare (queryable: {})",
                quote(field),
                schema.queryable()
            ))
        })?;
        Ok((quote_ident(&column(field)), Some(declared.r#type)))
    }
}

fn sorts_by_null(anchor: &Document, field: &str) -> bool {
    let body = golang::tolerant_json(anchor.body.as_bytes());
    serde_json::from_str::<Fields>(&body)
        .unwrap_or_default()
        .get(field)
        .is_none_or(|value| value.get() == "null")
}
