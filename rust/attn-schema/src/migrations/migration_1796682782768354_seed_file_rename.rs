//! Go's internal/store/migration_1796682782768354_seed_file_rename.go.

use rusqlite::{Connection, params};

use crate::documents::read_collection;
use crate::error::{Error, Result};
use crate::go_json::{self, Id, Json, Numbers};
use crate::scan;

type Rewrite = fn(&mut Json<'_>, Id) -> bool;

pub(super) fn apply(tx: &Connection) -> Result<()> {
    for rename in [
        r#"UPDATE bus_events SET name = 'garden.seed.file.changed' WHERE name = 'garden.seed.artifact.changed'"#,
        r#"UPDATE garden_seed_event_sources SET event_name = 'garden.seed.file.changed' WHERE event_name = 'garden.seed.artifact.changed'"#,
    ] {
        tx.execute_batch(rename)?;
    }
    let collections: [(&str, Rewrite); 2] = [
        ("notes", rename_note_document_key),
        ("seeds", rename_evidence_file_keys),
    ];
    for (collection, rewrite) in collections {
        if let Some(table) =
            read_collection(tx, "core/garden", collection)?.map(|found| found.table)
        {
            rewrite_seed_file_key_documents(tx, &table, rewrite)?;
        }
    }
    Ok(())
}

fn rename_key(body: &mut Json<'_>, object: Id, from: &str, to: &str) -> bool {
    let Some(value) = body.get(object, from) else {
        return false;
    };
    body.insert(object, to, value);
    body.remove(object, from);
    true
}

fn rename_note_document_key(body: &mut Json<'_>, root: Id) -> bool {
    rename_key(body, root, "artifact", "document")
}

fn rename_evidence_file_keys(body: &mut Json<'_>, root: Id) -> bool {
    let mut renamed = false;
    let results = body.get(root, "check_results");
    let results: Vec<Id> = results
        .map(|results| body.entries(results).into_values().collect())
        .unwrap_or_default();
    for result in results {
        let report = body.get(result, "report");
        let evidence = report.and_then(|report| body.get(report, "evidence"));
        let items = evidence.map(|evidence| body.items(evidence).to_vec());
        for cited in items.unwrap_or_default() {
            renamed |= rename_key(body, cited, "artifact", "file");
        }
    }
    renamed
}

fn rewrite_seed_file_key_documents(tx: &Connection, table: &str, rewrite: Rewrite) -> Result<()> {
    let documents = scan::rows_before_an_error(
        tx,
        &[
            r#"SELECT id, body FROM "#,
            table,
            r#" WHERE body LIKE '%"artifact"%'"#,
        ]
        .concat(),
        |row| Ok((scan::text(row, 0)?, scan::optional_text(row, 1)?)),
    )?;
    for (id, body) in documents {
        let body = body.unwrap_or_default();
        let read = go_json::unmarshal_map(&body.0)
            .map_err(|err| Error::new(format!("{table} {id}: {err}")))?;
        let Some(mut read) = read else {
            continue;
        };
        let root = read.root();
        if !rewrite(&mut read, root) {
            continue;
        }
        let mut encoded = String::new();
        read.write(root, Numbers::Float, true, &mut encoded);
        tx.execute(
            &[
                r#"UPDATE "#,
                table,
                r#" SET body = ?, rev = rev + 1 WHERE id = ?"#,
            ]
            .concat(),
            params![encoded.into_bytes(), id],
        )?;
    }
    Ok(())
}
