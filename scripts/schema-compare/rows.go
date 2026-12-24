package main

import (
	"context"
	"database/sql"
	"encoding/hex"
	"fmt"
	"strings"

	"github.com/victorarias/attn/internal/store"
)

const (
	createdAt = "2020-03-04T05:06:07.000000008Z"
	updatedAt = "2020-03-05T06:07:08.000000009Z"
	stored    = "2020-01-02T03:04:05Z"
)

// upgrading makes home.db at the version ahead of a migration, runs statements on it, with the rows of other homes allowed, and upgrades to that version.
func upgrading(version int, name string, run ...string) scenario {
	return scenario{name: fmt.Sprintf("%d %s", version, name), setup: before(version, run...), mode: fmt.Sprintf("to:%d", version)}
}

func before(version int, run ...string) func(string) error {
	return func(dir string) error {
		db, err := store.OpenDBAtSchemaVersion(home(dir), version-1)
		if err != nil {
			return err
		}
		defer db.Close()
		ctx := context.Background()
		conn, err := db.Conn(ctx)
		if err != nil {
			return err
		}
		defer conn.Close()
		guards, err := copyGuards(ctx, conn)
		if err != nil {
			return err
		}
		statements := []string{"PRAGMA foreign_keys = OFF"}
		for name := range guards {
			statements = append(statements, "DROP TRIGGER "+name)
		}
		for _, statement := range append(statements, run...) {
			if _, err := conn.ExecContext(ctx, statement); err != nil {
				return fmt.Errorf("%s: %w", statement, err)
			}
		}
		for _, created := range guards {
			if _, err := conn.ExecContext(ctx, created); err != nil && !strings.Contains(err.Error(), "no such table") {
				return fmt.Errorf("%s: %w", created, err)
			}
		}
		return nil
	}
}

func copyGuards(ctx context.Context, conn *sql.Conn) (map[string]string, error) {
	rows, err := conn.QueryContext(ctx, "SELECT name, sql FROM sqlite_master WHERE type = 'trigger' AND name GLOB 'refuse_copied*'")
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	guards := map[string]string{}
	for rows.Next() {
		var name, created string
		if err := rows.Scan(&name, &created); err != nil {
			return nil, err
		}
		guards[name] = created
	}
	return guards, rows.Err()
}

type expression string

// literal writes a value as SQL: a string as text, bytes as a blob, nil as NULL, an expression as it is.
func literal(value any) string {
	switch v := value.(type) {
	case nil:
		return "NULL"
	case expression:
		return string(v)
	case string:
		if strings.ContainsRune(v, 0) || strings.ToValidUTF8(v, "") != v {
			return bytesText(v)
		}
		return "'" + strings.ReplaceAll(v, "'", "''") + "'"
	case []byte:
		return "x'" + hex.EncodeToString(v) + "'"
	default:
		return fmt.Sprint(v)
	}
}

// bytesText is a SQL text that holds the bytes as they are, UTF-8 or not.
func bytesText(text string) string { return fmt.Sprintf("CAST(X'%x' AS TEXT)", text) }

func row(table, columns string, values ...any) string {
	written := make([]string, len(values))
	for i, value := range values {
		written[i] = literal(value)
	}
	return "INSERT INTO " + table + " (" + columns + ") VALUES (" + strings.Join(written, ", ") + ")"
}

// declared is a collection and its table, as Go declares one. An empty text is a database from before text fields.
func declared(id int, namespace, collection, fields, text string, generated ...string) []string {
	columns, values := "id, namespace, collection, fields_json, updated_at", []any{id, namespace, collection, fields, updatedAt}
	if text != "" {
		columns, values = columns+", text_json", append(values, text)
	}
	virtual := ""
	for _, field := range generated {
		virtual += fmt.Sprintf(", \"f_%s\" TEXT GENERATED ALWAYS AS (json_extract(body, '$.%s')) VIRTUAL", field, field)
	}
	made := []string{
		row("document_collections", columns, values...),
		fmt.Sprintf("CREATE TABLE doc_%d (id TEXT NOT NULL PRIMARY KEY, body TEXT NOT NULL, rev INTEGER NOT NULL DEFAULT 1, created_at TEXT NOT NULL, updated_at TEXT NOT NULL%s) WITHOUT ROWID", id, virtual),
	}
	for _, field := range generated {
		made = append(made, fmt.Sprintf("CREATE INDEX \"doc_%d_f_%s\" ON doc_%d (\"f_%s\", id)", id, field, id, field))
	}
	return made
}

func document(collection int, id any, bodySQL string) string {
	return row(fmt.Sprintf("doc_%d", collection), "id, body, rev, created_at, updated_at", id, expression(bodySQL), 3, createdAt, updatedAt)
}

// documents takes ids and bodies in turn.
func documents(collection int, pairs ...any) []string {
	var found []string
	for i := 0; i < len(pairs); i += 2 {
		found = append(found, document(collection, pairs[i], literal(pairs[i+1])))
	}
	return found
}

func revision(number int, configSQL string) string {
	return row("delegation_preference_revisions", "revision, config, created_at", number, expression(configSQL), createdAt)
}

func operation(id any, request, preferencesSQL string) string {
	return row("delegation_operations", "request_id, operation_id, request_json, state, progress, session_id, created_at, updated_at, resolved_preferences",
		id, fmt.Sprint(id), request, "completed", "", "s", createdAt, updatedAt, expression(preferencesSQL))
}

func pane(id string) string { return `{"type":"pane","pane_id":"` + id + `"}` }

func split(id, direction, ratio, first, second string) string {
	return `{"type":"split","split_id":"` + id + `","direction":"` + direction + `","ratio":` + ratio + `,"children":[` + first + "," + second + "]}"
}
