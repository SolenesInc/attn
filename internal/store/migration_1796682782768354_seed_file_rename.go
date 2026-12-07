package store

import (
	"database/sql"
	"encoding/json"
	"fmt"
)

func init() {
	registerMigration(migration{
		version: 1796682782768354,
		desc:    "seed file rename",
		apply:   applyMigration1796682782768354,
	})
}

func applyMigration1796682782768354(tx *sql.Tx) error {
	for _, rename := range []string{
		`UPDATE bus_events SET name = 'garden.seed.file.changed' WHERE name = 'garden.seed.artifact.changed'`,
		`UPDATE garden_seed_event_sources SET event_name = 'garden.seed.file.changed' WHERE event_name = 'garden.seed.artifact.changed'`,
	} {
		if _, err := tx.Exec(rename); err != nil {
			return err
		}
	}
	for collection, rewrite := range map[string]func(map[string]any) bool{
		"notes": renameNoteDocumentKey,
		"seeds": renameEvidenceFileKeys,
	} {
		_, table, found, err := readCollection(tx, "core/garden", collection)
		if err != nil {
			return err
		}
		if !found {
			continue
		}
		if err := rewriteSeedFileKeyDocuments(tx, table, rewrite); err != nil {
			return err
		}
	}
	return nil
}

func renameNoteDocumentKey(body map[string]any) bool {
	document, carried := body["artifact"]
	if !carried {
		return false
	}
	body["document"] = document
	delete(body, "artifact")
	return true
}

func renameEvidenceFileKeys(body map[string]any) bool {
	renamed := false
	results, _ := body["check_results"].(map[string]any)
	for _, value := range results {
		result, _ := value.(map[string]any)
		report, _ := result["report"].(map[string]any)
		evidence, _ := report["evidence"].([]any)
		for _, item := range evidence {
			cited, _ := item.(map[string]any)
			file, named := cited["artifact"]
			if !named {
				continue
			}
			cited["file"] = file
			delete(cited, "artifact")
			renamed = true
		}
	}
	return renamed
}

func rewriteSeedFileKeyDocuments(tx *sql.Tx, table string, rewrite func(map[string]any) bool) error {
	rows, err := tx.Query(`SELECT id, body FROM ` + table + ` WHERE body LIKE '%"artifact"%'`)
	if err != nil {
		return err
	}
	type document struct {
		id   string
		body []byte
	}
	var documents []document
	for rows.Next() {
		var doc document
		if err := rows.Scan(&doc.id, &doc.body); err != nil {
			rows.Close()
			return err
		}
		documents = append(documents, doc)
	}
	if err := rows.Close(); err != nil {
		return err
	}
	for _, doc := range documents {
		var body map[string]any
		if err := json.Unmarshal(doc.body, &body); err != nil {
			return fmt.Errorf("%s %s: %w", table, doc.id, err)
		}
		if !rewrite(body) {
			continue
		}
		encoded, err := json.Marshal(body)
		if err != nil {
			return err
		}
		if _, err := tx.Exec(`UPDATE `+table+` SET body = ?, rev = rev + 1 WHERE id = ?`, encoded, doc.id); err != nil {
			return err
		}
	}
	return nil
}
