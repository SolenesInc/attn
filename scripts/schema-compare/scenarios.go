package main

import (
	"context"
	"database/sql"
	"fmt"
	"os"
	"path/filepath"
	"slices"

	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/store"
)

func scenarios() []scenario {
	return slices.Concat(openingScenarios(), sqlScenarios(), backupScenarios(), legacyEarlyScenarios(), writtenEarlyScenarios(), legacyLateScenarios(), writtenLateScenarios())
}

func home(dir string) string { return filepath.Join(dir, store.HomeDBFileName) }

// statements runs SQL on one database of a folder, without what attn's own connections add.
func statements(path string, run ...string) error {
	db, err := sql.Open("sqlite3", path)
	if err != nil {
		return err
	}
	defer db.Close()
	for _, statement := range run {
		if _, err := db.Exec(statement); err != nil {
			return fmt.Errorf("%s: %w", statement, err)
		}
	}
	return nil
}

func current(dir string) error {
	opened, err := store.NewWithDB(home(dir))
	if err != nil {
		return err
	}
	return opened.Close()
}

func then(steps ...func(string) error) func(string) error {
	return func(dir string) error {
		for _, step := range steps {
			if err := step(dir); err != nil {
				return err
			}
		}
		return nil
	}
}

func on(file string, run ...string) func(string) error {
	return func(dir string) error { return statements(filepath.Join(dir, file), run...) }
}

const lastWrittenInGo = 1798072600544583

func at(file string, version int) func(string) error {
	return func(dir string) error {
		db, err := store.OpenDBAtSchemaVersion(filepath.Join(dir, file), version)
		if err != nil {
			return err
		}
		return db.Close()
	}
}

// sqlScenarios upgrade with migrations written in SQL alone.
func sqlScenarios() []scenario {
	return []scenario{
		{name: "home.db before the newest SQL migrations", setup: at(store.HomeDBFileName, lastWrittenInGo)},
		{name: "home.db before the newest SQL migrations, opened current", setup: at(store.HomeDBFileName, lastWrittenInGo), mode: "current"},
		{name: "attn.db to split, current", setup: at("attn.db", store.LatestSchemaVersion())},
		{name: "attn.db to split, before the newest SQL migrations", setup: at("attn.db", lastWrittenInGo)},
		{name: "attn.db to split beside a machine.db", setup: then(current, func(dir string) error { return os.Remove(home(dir)) }, at("attn.db", lastWrittenInGo))},
		{name: "attn.db to split, checked", setup: at("attn.db", lastWrittenInGo), mode: "check"},
	}
}

func backups(names ...string) func(string) error {
	return func(dir string) error {
		folder := filepath.Join(dir, "backups")
		if err := os.MkdirAll(filepath.Join(folder, "attn-20200101-999999.db"), 0o700); err != nil {
			return err
		}
		for _, name := range names {
			if err := os.WriteFile(filepath.Join(folder, name), []byte(name), 0o600); err != nil {
				return err
			}
		}
		return nil
	}
}

func backupScenarios() []scenario {
	many := backups(
		"attn-20200101-000000.db", "chatlog-20200101-000000.db", "attn-20200101-000001.db", "attn-20200101-000002.db",
		"attn-20200101-000002-2.db", "attn-20200101-000002-10.db", "attn-20200101-000002-1.db", "attn-20200101-000002-02.db",
		"attn-20200101-000002-+3.db", "attn-20200101-000002x.db", "attn-20200101-000003.db", "attn-20200229-000000.db",
		"attn-20210229-000000.db", "attn-20201301-000000.db", "attn-20200100-000000.db", "attn-20200101-240000.db",
		"attn-20200101-006000.db", "attn-2020011-000000.db", "attn-.db", "attn.db", "unfinished-backup", "notes.txt",
		"attn-premigration-171-20200101-000000.db", "attn-premigration-171.2-20200101-000000.db",
		"attn-premigration-9-20200102-000000.db", "attn-premigration-1798072600544583-20200103-000000.db",
		"attn-premigration-20200104-000000.db", "attn-premigration-x-20201301-000000.db", "attn-premigration-.db",
		"attn-premigration-171-20200105-000000.db-journal",
	)
	found := []scenario{{name: "copy of a database", setup: current, mode: "copy"}}
	for _, mode := range []string{"prune:0", "prune:2", "prune:5", "prune:100", "prune-premigration:0", "prune-premigration:2", "prune-premigration:100"} {
		found = append(found, scenario{name: "backups " + mode, setup: many, mode: mode})
	}
	return append(found,
		scenario{name: "no folder of backups", setup: func(string) error { return nil }, mode: "prune:1"},
		scenario{name: "no folder of migration backups", setup: func(string) error { return nil }, mode: "prune-premigration:1"},
	)
}

func garbage(file string) func(string) error {
	return func(dir string) error {
		return os.WriteFile(filepath.Join(dir, file), []byte("this is not a database, not even nearly one"), 0o600)
	}
}

func openingScenarios() []scenario {
	newer := "INSERT INTO schema_migrations (version, applied_at) VALUES (9999999999999999, '2020-01-02 03:04:05')"
	empty := func(string) error { return nil }
	return []scenario{
		{name: "new folder", setup: empty},
		{name: "new folder, opened current", setup: empty, mode: "current"},
		{name: "new folder, checked", setup: empty, mode: "check"},
		{name: "current folder", setup: current},
		{name: "current folder, opened current", setup: current, mode: "current"},
		{name: "current home.db without machine.db", setup: then(current, func(dir string) error {
			return os.Remove(filepath.Join(dir, store.MachineDBFileName))
		})},
		{name: "new home.db beside a machine.db", setup: then(current, func(dir string) error {
			return os.Remove(home(dir))
		})},
		{name: "newer home.db", setup: then(current, on(store.HomeDBFileName, newer))},
		{name: "newer home.db, opened current", setup: then(current, on(store.HomeDBFileName, newer)), mode: "current"},
		{name: "newer home.db, checked", setup: then(current, on(store.HomeDBFileName, newer)), mode: "check"},
		{name: "newer machine.db", setup: then(current, on(store.MachineDBFileName, newer))},
		{name: "newer machine.db, checked", setup: then(current, on(store.MachineDBFileName, newer)), mode: "check"},
		{name: "newer attn.db, checked", setup: then(
			func(dir string) error {
				return statements(filepath.Join(dir, "attn.db"), "CREATE TABLE schema_migrations (version INTEGER PRIMARY KEY, applied_at TEXT NOT NULL)", newer)
			},
		), mode: "check"},
		{name: "mirror.db of this schema", setup: then(current, mirror)},
		{name: "mirror.db with another column, rows carried", setup: then(current, mirror, on(store.MirrorDBFileName,
			"ALTER TABLE approval_rules ADD COLUMN extra TEXT",
			"INSERT OR REPLACE INTO mirror_meta (singleton, home_id) VALUES (1, 'another-home')",
			"INSERT INTO settings (key, value) VALUES ('uiScale', '1.5')",
		))},
		{name: "mirror.db without its view", setup: then(current, mirror, on(store.MirrorDBFileName, "DROP VIEW sessions_with_runtime"))},
		{name: "mirror.db that is unversioned", setup: then(current, on(store.MirrorDBFileName, "CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT)", "INSERT INTO settings VALUES ('theme', 'dark')"))},
		{name: "mirror.db of a newer attn", setup: then(current, mirror, on(store.MirrorDBFileName, newer))},
		{name: "mirror.db, opened current", setup: then(current, mirror), mode: "current"},
		{name: "attn.db to split with a full log", setup: at("attn.db", lastWrittenInGo), fullLog: true},
		{name: "mirror.db to rebuild with a full log", setup: then(current, mirror, on(store.MirrorDBFileName, "DROP VIEW sessions_with_runtime")), fullLog: true},
		{name: "mirror.db that is no database", setup: then(current, garbage(store.MirrorDBFileName))},
		{name: "machine.db that is no database", setup: then(current, garbage(store.MachineDBFileName))},
		{name: "a file where the backups go", setup: then(at(store.HomeDBFileName, lastWrittenInGo), garbage("backups"))},
		{name: "not a database", setup: func(dir string) error {
			return os.WriteFile(home(dir), []byte("this is not a database, not even nearly one"), 0o600)
		}},
	}
}

// mirror leaves a mirror.db as Go creates one, for the first rows that a home sends.
func mirror(dir string) error {
	opened, err := store.NewWithDB(home(dir))
	if err != nil {
		return err
	}
	copied := []protocol.CopyRow{{Table: protocol.CopyTableSettings, Key: "theme", Seq: 1, Columns: protocol.RecordUnknown{"key": "theme", "value": "light"}}}
	if err := opened.ApplyCopy(context.Background(), "a-home", copied); err != nil {
		return err
	}
	return opened.Close()
}
