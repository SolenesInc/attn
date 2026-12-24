package store

import (
	"database/sql"
	"encoding/json"
	"fmt"
	"log"
)

func init() {
	registerMigration(migration{
		version: 1798072600544583,
		desc:    "drafts hold ask answers and annotations",
		apply:   applyMigration1798072600544583,
	})
}

func applyMigration1798072600544583(tx *sql.Tx) error {
	answers, err := askDrafts1798072600544583(tx)
	if err != nil {
		return fmt.Errorf("read the drafts of asks: %w", err)
	}
	annotations, err := annotationDrafts1798072600544583(tx)
	if err != nil {
		return fmt.Errorf("read the drafts of annotations: %w", err)
	}
	for _, draft := range append(answers, annotations...) {
		if err := draft.keep(tx); err != nil {
			return fmt.Errorf("keep the %s draft of %s: %w", draft.kind, draft.id, err)
		}
	}
	for _, statement := range []string{
		`DROP TRIGGER ask_drafts_die_with_their_ask`,
		`DROP TABLE ask_drafts`,
		`DROP TABLE session_annotation_drafts`,
		`DROP TRIGGER chat_drafts_die_with_their_chat`,
		`CREATE TRIGGER drafts_die_with_their_session AFTER DELETE ON sessions
BEGIN
  DELETE FROM drafts WHERE kind IN ('chat', 'annotations') AND id = OLD.id;
END`,
		`CREATE TRIGGER ask_drafts_end_with_the_answer AFTER UPDATE OF answered_at ON asks WHEN NEW.answered_at != ''
BEGIN
  DELETE FROM drafts WHERE kind = 'ask' AND id = NEW.id;
END`,
		`CREATE TRIGGER ask_drafts_die_with_their_ask AFTER DELETE ON asks
BEGIN
  DELETE FROM drafts WHERE kind = 'ask' AND id = OLD.id;
END`,
	} {
		if _, err := tx.Exec(statement); err != nil {
			return err
		}
	}
	return nil
}

type draft1798072600544583 struct {
	kind, id, profileID, updatedAt string
	generation                     int
	content                        any
}

func (d draft1798072600544583) keep(tx *sql.Tx) error {
	if d.profileID == "" {
		log.Printf("[store] the %s draft of %s belongs to no profile, so it is left behind", d.kind, d.id)
		return nil
	}
	content, err := json.Marshal(map[string]any{
		"owner":      map[string]string{"kind": d.kind, "id": d.id},
		"generation": d.generation,
		d.kind:       d.content,
	})
	if err != nil {
		return err
	}
	_, err = tx.Exec(`INSERT INTO drafts (profile_id, kind, id, generation, content, updated_at) VALUES (?, ?, ?, ?, ?, ?)`,
		d.profileID, d.kind, d.id, d.generation, string(content), d.updatedAt)
	return err
}

func askDrafts1798072600544583(tx *sql.Tx) ([]draft1798072600544583, error) {
	seedProfile := `''`
	_, seeds, found, err := readCollection(tx, "core/garden", "seeds")
	if err != nil {
		return nil, err
	}
	if found {
		seedProfile = `(SELECT json_extract(body, '$.profile_id') FROM ` + seeds + ` WHERE id = substr(a.address, 6))`
	}
	rows, err := tx.Query(`SELECT d.ask_id, d.generation, d.draft, d.updated_at, COALESCE(CASE
			WHEN a.address LIKE 'seed:%' THEN ` + seedProfile + `
			WHEN a.address LIKE 'member:%' THEN (SELECT profile_id FROM crew_members WHERE member_key = substr(a.address, 8))
			ELSE (SELECT profile_id FROM sessions WHERE id = a.session_id)
		END, '')
		FROM ask_drafts d JOIN asks a ON a.id = d.ask_id WHERE a.answered_at = ''`)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var drafts []draft1798072600544583
	for rows.Next() {
		draft := draft1798072600544583{kind: "ask"}
		var written string
		if err := rows.Scan(&draft.id, &draft.generation, &written, &draft.updatedAt, &draft.profileID); err != nil {
			return nil, err
		}
		var answer map[string]json.RawMessage
		if err := json.Unmarshal([]byte(written), &answer); err != nil {
			log.Printf("[store] the draft of ask %s does not read, so it is left behind: %v", draft.id, err)
			continue
		}
		delete(answer, "generation")
		draft.content = answer
		drafts = append(drafts, draft)
	}
	return drafts, rows.Err()
}

func annotationDrafts1798072600544583(tx *sql.Tx) ([]draft1798072600544583, error) {
	rows, err := tx.Query(`SELECT d.session_id, max(d.generation, d.tombstone_generation), d.annotations_json, d.note, d.updated_at, s.profile_id
		FROM session_annotation_drafts d JOIN sessions s ON s.id = d.session_id
		WHERE d.annotations_json != '[]' OR d.note != ''`)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var drafts []draft1798072600544583
	for rows.Next() {
		draft := draft1798072600544583{kind: "annotations"}
		var marks, note string
		if err := rows.Scan(&draft.id, &draft.generation, &marks, &note, &draft.updatedAt, &draft.profileID); err != nil {
			return nil, err
		}
		if !json.Valid([]byte(marks)) {
			log.Printf("[store] the annotations of session %s do not read, so they are left behind", draft.id)
			continue
		}
		content := map[string]any{"marks": json.RawMessage(marks)}
		if note != "" {
			content["note"] = note
		}
		draft.content = content
		drafts = append(drafts, draft)
	}
	return drafts, rows.Err()
}
