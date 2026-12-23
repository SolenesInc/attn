package store

import (
	"database/sql"
	"fmt"
	"log"
	"os"
	"path/filepath"

	"github.com/victorarias/attn/internal/config"
	"github.com/victorarias/attn/internal/docstore"
)

func init() {
	registerMigration(migration{
		version: 1797985168201440,
		desc:    "drop stored views",
		apply:   applyMigration1797985168201440,
	})
}

func applyMigration1797985168201440(tx *sql.Tx) error {
	for _, table := range []string{"view_files", "view_versions", "views", "view_started", "view_drafts", "view_sends"} {
		if _, err := tx.Exec(`DROP TABLE IF EXISTS ` + table); err != nil {
			return fmt.Errorf("drop %s: %w", table, err)
		}
	}
	if err := dropViewDocuments1797985168201440(tx); err != nil {
		return err
	}
	if _, err := tx.Exec(`UPDATE attachments SET state = 'discarded' WHERE owner_kind = 'view'`); err != nil {
		return fmt.Errorf("discard the files of views: %w", err)
	}
	var database string
	if err := tx.QueryRow(`SELECT file FROM pragma_database_list WHERE name = 'main'`).Scan(&database); err != nil {
		return fmt.Errorf("find the database file: %w", err)
	}
	if !inDataDir1797985168201440(database) {
		return nil
	}
	for _, name := range []string{"views", "view-values"} {
		folder := filepath.Join(config.DataDir(), name)
		if err := os.RemoveAll(folder); err != nil {
			log.Printf("[store] the folder %s stays, remove it by hand: %v", folder, err)
		}
	}
	return nil
}

func dropViewDocuments1797985168201440(tx *sql.Tx) error {
	rows, err := tx.Query(`SELECT id FROM document_collections WHERE namespace GLOB 'views/*'`)
	if err != nil {
		return fmt.Errorf("find the documents of views: %w", err)
	}
	defer rows.Close()
	var ids []int64
	for rows.Next() {
		var id int64
		if err := rows.Scan(&id); err != nil {
			return err
		}
		ids = append(ids, id)
	}
	if err := rows.Err(); err != nil {
		return err
	}
	for _, id := range ids {
		for _, statement := range []string{
			`DROP TABLE IF EXISTS ` + docstore.TableName(id) + `_text`,
			`DROP TABLE IF EXISTS ` + docstore.TableName(id),
			fmt.Sprintf(`DELETE FROM document_collections WHERE id = %d`, id),
		} {
			if _, err := tx.Exec(statement); err != nil {
				return fmt.Errorf("drop the documents of views: %w", err)
			}
		}
	}
	return nil
}

func inDataDir1797985168201440(database string) bool {
	if database == "" {
		return false
	}
	folder, err := os.Stat(filepath.Dir(database))
	if err != nil {
		return false
	}
	dataDir, err := os.Stat(config.DataDir())
	return err == nil && os.SameFile(folder, dataDir)
}
