package store

import (
	"database/sql"
	"encoding/json"
	"fmt"
	"strings"
)

func init() {
	registerMigration(migration{
		version: 1796389275955653,
		desc:    "backfill join queue",
		apply:   applyMigration1796389275955653,
	})
}

func applyMigration1796389275955653(tx *sql.Tx) error {
	rows, err := tx.Query(`SELECT id, spec_json FROM automation_definitions
		WHERE COALESCE(json_extract(spec_json, '$.member'), '') = '' AND json_type(spec_json, '$.join_queue') IS NULL`)
	if err != nil {
		return err
	}
	specs := map[int]string{}
	for rows.Next() {
		var id int
		var spec string
		if err := rows.Scan(&id, &spec); err != nil {
			rows.Close()
			return err
		}
		specs[id] = spec
	}
	if err := rows.Close(); err != nil {
		return err
	}
	for id, spec := range specs {
		joined, err := specJoiningQueueAfterName(spec)
		if err != nil {
			return fmt.Errorf("automation definition %d: %w", id, err)
		}
		if _, err := tx.Exec(`UPDATE automation_definitions SET spec_json = ? WHERE id = ?`, joined, id); err != nil {
			return err
		}
	}
	return nil
}

func specJoiningQueueAfterName(spec string) (string, error) {
	dec := json.NewDecoder(strings.NewReader(spec))
	if open, err := dec.Token(); err != nil || open != json.Delim('{') {
		return "", fmt.Errorf("spec_json is not an object: %q", spec)
	}
	var out strings.Builder
	out.WriteByte('{')
	add := func(key string, value []byte) {
		if out.Len() > 1 {
			out.WriteByte(',')
		}
		quoted, _ := json.Marshal(key)
		out.Write(quoted)
		out.WriteByte(':')
		out.Write(value)
	}
	joined := false
	for dec.More() {
		token, err := dec.Token()
		if err != nil {
			return "", err
		}
		key, _ := token.(string)
		var value json.RawMessage
		if err := dec.Decode(&value); err != nil {
			return "", err
		}
		add(key, value)
		if key == "name" {
			add("join_queue", []byte("true"))
			joined = true
		}
	}
	if !joined {
		add("join_queue", []byte("true"))
	}
	out.WriteByte('}')
	return out.String(), nil
}
