package store

import (
	"database/sql"
	"encoding/json"
	"fmt"
	"time"

	"github.com/victorarias/attn/internal/docstore"
)

func init() {
	registerMigration(migration{
		version: 1795955813372625,
		desc:    "seed waits",
		apply:   applyMigration1795955813372625,
	})
}

const seedWaitsMigrationNoDeadline = "\n\nattn turned this standby into a wait when it replaced standby. The standby had no time, and every wait now has a deadline, so this wait's deadline was the upgrade. When you wait again, give it a deadline: attn seed wait <seed> -m \"…\" --in <duration>."

func applyMigration1795955813372625(tx *sql.Tx) error {
	if _, err := tx.Exec(`CREATE TABLE seed_waits (
		seed_id TEXT PRIMARY KEY,
		profile_id TEXT NOT NULL,
		tender TEXT NOT NULL,
		note TEXT NOT NULL,
		deadline INTEGER NOT NULL,
		conditions TEXT NOT NULL DEFAULT '[]',
		set_at TEXT NOT NULL,
		set_by TEXT NOT NULL,
		ended TEXT NOT NULL DEFAULT ''
	)`); err != nil {
		return err
	}
	if _, err := tx.Exec(`INSERT INTO seed_waits (seed_id, profile_id, tender, note, deadline, set_at, set_by)
		SELECT s.seed_id, s.profile_id, s.tender, s.note, r.remind_at, s.set_at, s.set_by
		FROM seed_standby s JOIN seed_reminders r ON r.seed_id = s.seed_id`); err != nil {
		return err
	}
	now := time.Now().UTC()
	if _, err := tx.Exec(`INSERT INTO seed_waits (seed_id, profile_id, tender, note, deadline, set_at, set_by)
		SELECT s.seed_id, s.profile_id, s.tender, s.note || ?, ?, s.set_at, s.set_by
		FROM seed_standby s WHERE s.seed_id NOT IN (SELECT seed_id FROM seed_reminders)`, seedWaitsMigrationNoDeadline, now.Unix()); err != nil {
		return err
	}
	if err := moveRemindersAloneToWaits(tx); err != nil {
		return err
	}
	_, err := tx.Exec(`DROP TABLE seed_standby; DROP TABLE seed_reminders;
		UPDATE profile_settings SET value = 'on' WHERE key = 'garden.tender_resume' AND lower(trim(value)) IN ('any', 'watches')`)
	return err
}

func moveRemindersAloneToWaits(tx *sql.Tx) error {
	var collection int64
	err := tx.QueryRow(`SELECT id FROM document_collections WHERE namespace = 'core/garden' AND collection = 'seeds'`).Scan(&collection)
	if err == sql.ErrNoRows {
		return nil
	}
	if err != nil {
		return err
	}
	rows, err := tx.Query(`SELECT r.seed_id, r.remind_at, r.reminder,
			COALESCE(json_extract(d.body, '$.profile_id'), ''), COALESCE(json_extract(d.body, '$.tender'), '')
		FROM seed_reminders r JOIN ` + docstore.TableName(collection) + ` d ON d.id = r.seed_id
		WHERE r.seed_id NOT IN (SELECT seed_id FROM seed_standby)`)
	if err != nil {
		return err
	}
	type reminderAlone struct {
		seedID, profileID, tender, message, setAt, setBy string
		at                                               int64
	}
	var moved []reminderAlone
	for rows.Next() {
		var r reminderAlone
		var stored string
		if err := rows.Scan(&r.seedID, &r.at, &stored, &r.profileID, &r.tender); err != nil {
			rows.Close()
			return err
		}
		var reminder struct {
			Message string    `json:"message"`
			SetAt   time.Time `json:"set_at"`
			SetBy   string    `json:"set_by"`
		}
		if err := json.Unmarshal([]byte(stored), &reminder); err != nil {
			rows.Close()
			return fmt.Errorf("the reminder of %s is not readable: %w", r.seedID, err)
		}
		r.message, r.setAt, r.setBy = reminder.Message, reminder.SetAt.UTC().Format(time.RFC3339Nano), reminder.SetBy
		if r.tender != "" {
			moved = append(moved, r)
		}
	}
	if err := rows.Close(); err != nil {
		return err
	}
	for _, r := range moved {
		if _, err := tx.Exec(`INSERT INTO seed_waits (seed_id, profile_id, tender, note, deadline, set_at, set_by) VALUES (?, ?, ?, ?, ?, ?, ?)`,
			r.seedID, r.profileID, r.tender, r.message, r.at, r.setAt, r.setBy); err != nil {
			return err
		}
	}
	return nil
}
