package store

import (
	"database/sql"
	"testing"

	"github.com/victorarias/attn/internal/profiles"
)

// Migration fixtures run serially; restore the production migration list before returning.
func withMigrationsThrough(version int, run func() error) error {
	all := migrations
	timestamps := timestampedMigrations
	defer func() { migrations = all; timestampedMigrations = timestamps }()
	var through []migration
	for _, m := range timestamps() {
		if m.version <= version {
			through = append(through, m)
		}
	}
	timestampedMigrations = func() []migration { return through }
	for i, m := range all {
		if m.version > version {
			migrations = all[:i]
			break
		}
	}
	return run()
}

func registerOnlyTestMigrations(t *testing.T) func(migration) {
	original := timestampedMigrations
	t.Cleanup(func() { timestampedMigrations = original })
	var registered []migration
	timestampedMigrations = func() []migration { return registered }
	return func(m migration) { registered = appendMigration(registered, m) }
}

func creatingDBThrough(version int, create func() error) error {
	return withMigrationsThrough(version, create)
}

func newStoreAtVersion(path string, version int) (s *Store, err error) {
	err = creatingDBThrough(version, func() error {
		var e error
		s, e = NewWithDB(path)
		return e
	})
	return
}

func migrateDBThrough(db *sql.DB, path string, version int) error {
	return withMigrationsThrough(version, func() error { return migrateDB(db, path) })
}

func mustCreateProfile(t *testing.T, s *Store, name string) (profiles.Profile, profiles.Desktop) {
	t.Helper()
	profile, desktop, err := s.CreateProfile(name)
	if err != nil {
		t.Fatalf("CreateProfile(%q): %v", name, err)
	}
	return profile, desktop
}
