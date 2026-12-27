package store

import (
	"database/sql"
	"encoding/json"
	"fmt"
	"strings"

	"github.com/victorarias/attn/internal/docstore"
)

func createTextIndex(tx *sql.Tx, table string, schema docstore.CollectionSchema) error {
	columns := []string{"id"}
	for _, field := range schema.Text {
		columns = append(columns, quoteIdent(docstore.FieldColumn(field)))
	}
	if _, err := tx.Exec(`CREATE VIRTUAL TABLE ` + table + `_text USING fts4(` + strings.Join(columns, ", ") + `, created_at, fields_json, notindexed=id, notindexed=created_at, notindexed=fields_json, tokenize=porter)`); err != nil {
		return err
	}
	rows, err := tx.Query(`SELECT id, body, created_at FROM ` + table)
	if err != nil {
		return err
	}
	defer rows.Close()
	for rows.Next() {
		var id, createdAt string
		var body []byte
		if err := rows.Scan(&id, &body, &createdAt); err != nil {
			return err
		}
		if err := insertTextIndex(tx, table, schema, id, body, createdAt); err != nil {
			return err
		}
	}
	return rows.Err()
}

func insertTextIndex(q execer, table string, schema docstore.CollectionSchema, id string, body []byte, createdAt string) error {
	var object map[string]json.RawMessage
	if err := json.Unmarshal(body, &object); err != nil {
		return err
	}
	args := []any{id}
	for _, field := range schema.Text {
		var value string
		if raw := object[field]; raw != nil {
			if err := json.Unmarshal(raw, &value); err != nil {
				return fmt.Errorf("store: text field %q in %s/%s must be a string: %w", field, table, id, err)
			}
		}
		args = append(args, docstore.IndexText(value))
	}
	metadata := map[string]json.RawMessage{}
	for _, field := range schema.Fields {
		if field.Type == docstore.FieldString {
			if raw := object[field.Name]; raw != nil {
				metadata[field.Name] = raw
			}
		}
	}
	encoded, err := json.Marshal(metadata)
	if err != nil {
		return err
	}
	args = append(args, createdAt, string(encoded))

	_, err = q.Exec(`INSERT INTO `+table+`_text VALUES (`+strings.TrimSuffix(strings.Repeat("?,", len(args)), ",")+`)`, args...)
	return err
}
