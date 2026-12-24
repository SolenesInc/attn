#!/usr/bin/env bash
# Takes the documents and the event log, and nothing else, out of a copy of a home database:
#   extract.sh <copy of home.db> <new file>
set -euo pipefail

copy="$1"
out="$2"
umask 077
documents="$(sqlite3 -readonly "$copy" "SELECT 'INSERT INTO out.documents SELECT ' || id || ', id, body, rev, created_at, updated_at FROM main.doc_' || id || ';' FROM document_collections")"
{
  echo "ATTACH '$out' AS out;"
  echo "CREATE TABLE out.bus_events AS SELECT seq, name, subject, payload, source, created_at FROM main.bus_events;"
  echo "CREATE TABLE out.document_collections AS SELECT id, namespace, collection, fields_json, text_json FROM main.document_collections;"
  echo "CREATE TABLE out.documents (collection_id INTEGER NOT NULL, id TEXT NOT NULL, body TEXT NOT NULL, rev INTEGER NOT NULL, created_at TEXT NOT NULL, updated_at TEXT NOT NULL);"
  echo "$documents"
} | sqlite3 "$copy"
