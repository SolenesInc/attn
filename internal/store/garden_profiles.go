package store

import (
	"database/sql"
	"encoding/json"
	"fmt"

	"github.com/victorarias/attn/internal/docstore"
	"github.com/victorarias/attn/internal/garden"
)

func migrateGardenProfiles(tx *sql.Tx) error {
	view, err := loadProfileMigration(tx)
	if err != nil {
		return err
	}
	for _, collection := range []string{garden.CollectionSeeds, garden.CollectionReviewRuns} {
		schema, table, found, err := readCollectionTx(tx, garden.Namespace, collection)
		if err != nil {
			return err
		}
		if !found {
			continue
		}
		fields := schema.Fields
		hasProfile := false
		for _, field := range fields {
			hasProfile = hasProfile || field.Name == "profile_id"
		}
		if !hasProfile {
			fields = append(fields, docstore.FieldSpec{Name: "profile_id", Type: docstore.FieldString})
		}
		if err := alterCollectionTable(tx, table, schema.Fields, fields); err != nil {
			return err
		}
		encoded, err := json.Marshal(fields)
		if err != nil {
			return err
		}
		if _, err := tx.Exec(`UPDATE document_collections SET fields_json = ? WHERE namespace = ? AND collection = ?`, string(encoded), garden.Namespace, collection); err != nil {
			return err
		}
		if _, err := tx.Exec(fmt.Sprintf(`UPDATE %s SET body = json_set(body, '$.profile_id', ?), rev = rev + 1`, table), view.Manifest.ProfileID); err != nil {
			return err
		}
	}
	_, err = tx.Exec(`UPDATE delegation_operations SET request_json = json_set(request_json, '$.profile_id', coalesce(nullif(profile_id, ''), ?))
		WHERE coalesce(json_extract(request_json, '$.profile_id'), '') = ''`, view.Manifest.ProfileID)
	if err != nil {
		return err
	}
	return nil
}
