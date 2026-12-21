package store

import (
	"path/filepath"
	"testing"
)

func TestTheDoorbellMigrationMovesRingsToTheirSessionsAndKeepsWakes(t *testing.T) {
	path := filepath.Join(t.TempDir(), "doorbells.db")
	db, err := OpenDBAtSchemaVersion(path, 1795895438708668)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := db.Exec(`INSERT INTO inbox_delivery(address,outstanding_at,pending_input) VALUES
		('session:reader','2026-11-28T10:00:00Z',''),
		('member:profile-1/trellis','2026-11-28T10:01:00Z','{"message":{"session_id":"crew-day","delivery_id":"first"}}'),
		('seed:s-work','','{"message":{"session_id":"crew-day","delivery_id":"second"}}'),
		('seed:s-wake','2026-11-28T10:02:00Z','')`); err != nil {
		t.Fatal(err)
	}
	if err := db.Close(); err != nil {
		t.Fatal(err)
	}
	s, err := NewWithDB(path)
	if err != nil {
		t.Fatal(err)
	}
	defer s.Close()
	var rung, pending string
	if err := s.home.db.QueryRow(`SELECT rung_at,pending_input FROM inbox_doorbells WHERE session_id='reader'`).Scan(&rung, &pending); err != nil || rung != "2026-11-28T10:00:00Z" || pending != "" {
		t.Fatalf("reader's doorbell rung=%q pending=%q err=%v", rung, pending, err)
	}
	if err := s.home.db.QueryRow(`SELECT pending_input FROM inbox_doorbells WHERE session_id='crew-day'`).Scan(&pending); err != nil || pending != `{"message":{"session_id":"crew-day","delivery_id":"first"}}` {
		t.Fatalf("crew day's pending ring=%q err=%v, want the first of its two", pending, err)
	}
	wakes := map[string]string{}
	rows, err := s.home.db.Query(`SELECT address,outstanding_at FROM inbox_delivery`)
	if err != nil {
		t.Fatal(err)
	}
	defer rows.Close()
	for rows.Next() {
		var address, at string
		if err := rows.Scan(&address, &at); err != nil {
			t.Fatal(err)
		}
		wakes[address] = at
	}
	if len(wakes) != 2 || wakes["member:profile-1/trellis"] != "2026-11-28T10:01:00Z" || wakes["seed:s-wake"] != "2026-11-28T10:02:00Z" {
		t.Fatalf("wake stamps after the migration = %v, want the member's and s-wake's", wakes)
	}
}
