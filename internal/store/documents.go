package store

import (
	"database/sql"
	"encoding/json"
	"fmt"
	"strings"

	"github.com/victorarias/attn/internal/docstore"
)

func (s *Store) DocumentCollection(namespace, collection string) (*docstore.CollectionSchema, bool, error) {
	if s.home.db == nil {
		return nil, false, fmt.Errorf("store: no database")
	}
	schema, table, found, err := readCollectionWithText(s.home.db, namespace, collection)
	if err != nil || !found {
		return nil, false, err
	}
	schema.Table = table
	return &schema, true, nil
}

func createCollectionTable(tx *sql.Tx, table string, fields []docstore.FieldSpec) error {
	if err := docstore.ValidateTableName(table); err != nil {
		return err
	}
	var generatedColumns strings.Builder
	for _, f := range fields {
		generatedColumns.WriteString(", " + generatedColumnDefinition(f))
	}
	if _, err := tx.Exec(fmt.Sprintf(`CREATE TABLE %s (
    id         TEXT NOT NULL PRIMARY KEY,
    body       TEXT NOT NULL,
    rev        INTEGER NOT NULL DEFAULT %d,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
%s) WITHOUT ROWID`, table, docstore.FirstRev, generatedColumns.String())); err != nil {
		return err
	}
	columns := []string{docstore.FieldCreatedAt, docstore.FieldUpdatedAt}
	for _, f := range fields {
		columns = append(columns, docstore.FieldColumn(f.Name))
	}
	for _, col := range columns {
		if err := createFieldIndex(tx, table, col); err != nil {
			return err
		}
	}
	return nil
}

func alterCollectionTable(tx *sql.Tx, table string, before, after []docstore.FieldSpec) error {
	if err := docstore.ValidateTableName(table); err != nil {
		return err
	}
	old := make(map[string]docstore.FieldSpec, len(before))
	for _, f := range before {
		old[f.Name] = f
	}
	want := make(map[string]docstore.FieldSpec, len(after))
	for _, f := range after {
		want[f.Name] = f
	}

	for _, f := range before {
		next, kept := want[f.Name]
		if kept && next.Type == f.Type {
			continue
		}
		if err := dropFieldColumn(tx, table, f); err != nil {
			return err
		}
	}
	for _, f := range after {
		prev, existed := old[f.Name]
		if existed && prev.Type == f.Type {
			continue
		}
		if err := addFieldColumn(tx, table, f); err != nil {
			return err
		}
	}
	return nil
}

func addFieldColumn(tx *sql.Tx, table string, f docstore.FieldSpec) error {
	_, err := tx.Exec(fmt.Sprintf(`ALTER TABLE %s ADD COLUMN %s`, table, generatedColumnDefinition(f)))
	if err != nil {
		return err
	}
	return createFieldIndex(tx, table, docstore.FieldColumn(f.Name))
}

func generatedColumnDefinition(f docstore.FieldSpec) string {
	return fmt.Sprintf(`%s %s GENERATED ALWAYS AS (%s) VIRTUAL`,
		quoteIdent(docstore.FieldColumn(f.Name)), docstore.ColumnAffinity(f.Type), docstore.FieldExpression(f.Name))
}

func dropFieldColumn(tx *sql.Tx, table string, f docstore.FieldSpec) error {
	column := docstore.FieldColumn(f.Name)
	if _, err := tx.Exec(`DROP INDEX IF EXISTS ` + quoteIdent(fieldIndexName(table, column))); err != nil {
		return err
	}
	_, err := tx.Exec(fmt.Sprintf(`ALTER TABLE %s DROP COLUMN %s`, table, quoteIdent(column)))
	return err
}

func createFieldIndex(tx *sql.Tx, table, column string) error {
	_, err := tx.Exec(fmt.Sprintf(`CREATE INDEX %s ON %s (%s, id)`,
		quoteIdent(fieldIndexName(table, column)), table, quoteIdent(column)))
	return err
}

func fieldIndexName(table, column string) string {
	return table + "_" + column
}

func quoteIdent(name string) string {
	return `"` + strings.ReplaceAll(name, `"`, `""`) + `"`
}

type rowQuerier interface {
	QueryRow(query string, args ...any) *sql.Row
}

type rowsQuerier interface {
	Query(query string, args ...any) (*sql.Rows, error)
}

func readCollection(q rowQuerier, namespace, collection string) (docstore.CollectionSchema, string, bool, error) {
	schema := docstore.CollectionSchema{Namespace: namespace, Collection: collection}
	var (
		id     int64
		fields string
	)
	err := q.QueryRow(
		`SELECT id, fields_json FROM document_collections WHERE namespace = ? AND collection = ?`,
		namespace, collection).Scan(&id, &fields)
	switch {
	case err == sql.ErrNoRows:
		return schema, "", false, nil
	case err != nil:
		return schema, "", false, fmt.Errorf("store: reading %s/%s: %w", namespace, collection, err)
	}
	if err := json.Unmarshal([]byte(fields), &schema.Fields); err != nil {
		return schema, "", false, fmt.Errorf("store: decoding fields for %s/%s: %w", namespace, collection, err)
	}
	table := docstore.TableName(id)
	schema.Table = table
	return schema, table, true, nil
}

func readCollectionWithText(q rowQuerier, namespace, collection string) (docstore.CollectionSchema, string, bool, error) {
	schema, table, found, err := readCollection(q, namespace, collection)
	if err != nil || !found {
		return schema, table, found, err
	}
	var text string
	if err := q.QueryRow(`SELECT text_json FROM document_collections WHERE namespace = ? AND collection = ?`, namespace, collection).Scan(&text); err != nil {
		return schema, table, found, err
	}
	if err := json.Unmarshal([]byte(text), &schema.Text); err != nil {
		return schema, table, found, err
	}
	return schema, table, found, nil
}

func readCollectionTx(tx *sql.Tx, namespace, collection string) (docstore.CollectionSchema, string, bool, error) {
	return readCollection(tx, namespace, collection)
}
