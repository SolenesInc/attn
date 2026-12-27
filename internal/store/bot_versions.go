package store

import (
	"database/sql"
)

func deleteBotVersions(tx *sql.Tx, botColumn, value string) error {
	_, err := tx.Exec(`DELETE FROM bot_versions WHERE bot_id IN (SELECT id FROM bots WHERE `+botColumn+` = ?)`, value)
	return err
}
