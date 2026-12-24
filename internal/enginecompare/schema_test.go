package enginecompare_test

import (
	"database/sql"
	"fmt"
	"os"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/store"
	"github.com/victorarias/attn/internal/testworld"
)

type migrationFile struct {
	version int
	inGo    bool
}

// migrationFiles lists the migrations after the frozen legacy ladder, from the files both daemons read.
func migrationFiles(t *testing.T) []migrationFile {
	t.Helper()
	var found []migrationFile
	add := func(pattern string, inGo bool, name func(string) string) {
		paths, err := filepath.Glob(pattern)
		if err != nil {
			t.Fatal(err)
		}
		for _, path := range paths {
			stem := name(filepath.Base(path))
			if strings.HasSuffix(stem, "_test") {
				continue
			}
			version, _, _ := strings.Cut(stem, "_")
			n, err := strconv.Atoi(version)
			if err != nil {
				t.Fatalf("%s: %v", path, err)
			}
			found = append(found, migrationFile{version: n, inGo: inGo})
		}
	}
	add("../store/migrations/*.sql", false, func(name string) string { return strings.TrimSuffix(name, ".sql") })
	add("../store/migration_*.go", true, func(name string) string {
		return strings.TrimSuffix(strings.TrimPrefix(name, "migration_"), ".go")
	})
	slices.SortFunc(found, func(a, b migrationFile) int { return a.version - b.version })
	return found
}

// atVersion makes the home database of a folder as a build whose newest migration was version left it.
func atVersion(t *testing.T, home string, version int) {
	t.Helper()
	db, err := store.OpenDBAtSchemaVersion(home, version)
	if err != nil {
		t.Fatal(err)
	}
	if err := db.Close(); err != nil {
		t.Fatal(err)
	}
}

// schemaOf is what a daemon's migrations leave: every table, index, trigger and view, and the migrations recorded. The
// tables of document collections are left out, because the features that define them make them at every start.
func schemaOf(t *testing.T, path string) string {
	t.Helper()
	db := open(t, "file:"+path+"?mode=ro")
	defer db.Close()
	var out strings.Builder
	for _, query := range []string{
		"SELECT type || ' ' || name || ': ' || sql FROM sqlite_master WHERE sql IS NOT NULL AND tbl_name NOT GLOB 'doc_[0-9]*' ORDER BY type, name",
		"SELECT 'migration ' || version FROM schema_migrations ORDER BY version",
	} {
		for _, line := range rows(t, db, func(r *sql.Rows, line *string) error { return r.Scan(line) }, query) {
			out.WriteString(line)
			out.WriteString("\n")
		}
	}
	return out.String()
}

// migratedByGo is the schema that Go's own store leaves on a copy of the home database.
func migratedByGo(t *testing.T, home string) string {
	t.Helper()
	copied := filepath.Join(t.TempDir(), "home.db")
	raw, err := os.ReadFile(home)
	if err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(copied, raw, 0o600); err != nil {
		t.Fatal(err)
	}
	opened, _, err := store.Open(copied)
	if err != nil {
		t.Fatal(err)
	}
	if err := opened.Close(); err != nil {
		t.Fatal(err)
	}
	return schemaOf(t, copied)
}

func before(files []migrationFile, version int) int {
	at := slices.IndexFunc(files, func(m migrationFile) bool { return m.version == version })
	if at <= 0 {
		return 171
	}
	return files[at-1].version
}

func TestAHomeBehindByMigrationsIsBroughtUpAsGoBringsItAndGoOpensIt(t *testing.T) {
	files := migrationFiles(t)
	behind := 0
	for behind < 3 && !files[len(files)-1-behind].inGo {
		behind++
	}
	var newestInGo int
	for _, m := range files {
		if m.inGo {
			newestInGo = m.version
		}
	}
	for _, c := range []struct {
		name string
		from int
	}{
		{"in SQL", files[len(files)-1-behind].version},
		{"written in Go", before(files, newestInGo)},
	} {
		t.Run(c.name, func(t *testing.T) {
			if c.from == files[len(files)-1].version {
				t.Skip("the newest migration is written in Go, so no home is behind by SQL alone")
			}
			successors(t, func(t *testing.T, binary string) {
				s := testworld.NewStack(t)
				home := filepath.Join(s.Dir, "home.db")
				atVersion(t, home, c.from)
				want := migratedByGo(t, home)
				s.StartBinary(binary)
				s.Stop()
				if got := schemaOf(t, home); got != want {
					t.Errorf("from version %d the database became\n%s\nwant it as Go's store leaves it\n%s", c.from, got, want)
				}
				if backups, _ := filepath.Glob(filepath.Join(s.Dir, "backups", fmt.Sprintf("attn-premigration-%d-*.db", c.from))); len(backups) != 1 {
					t.Errorf("backups before the upgrade from %d: %v, want one", c.from, backups)
				}
				s.StartBinary(testworld.AttnBinary(t))
				s.Stop()
			})
		})
	}
}

func TestAHomeFromBeforeTheSplitHasItsMachineDataMovedOut(t *testing.T) {
	split := 1797838018224678
	from := before(migrationFiles(t), split)
	successors(t, func(t *testing.T, binary string) {
		s := testworld.NewStack(t)
		home := filepath.Join(s.Dir, "home.db")
		db, err := store.OpenDBAtSchemaVersion(home, from)
		if err != nil {
			t.Fatal(err)
		}
		execute(t, db, "INSERT INTO repo_integration_branches (main_repo, branch, source, resolved_at) VALUES ('/repo', 'main', 'origin', '2026-12-24T00:00:00Z')")
		execute(t, db, "INSERT INTO settings (key, value) VALUES ('capture.shortcut', 'Cmd+Shift+K')")
		if err := db.Close(); err != nil {
			t.Fatal(err)
		}
		s.StartBinary(binary)
		s.Stop()
		machine := open(t, "file:"+filepath.Join(s.Dir, "machine.db")+"?mode=ro")
		defer machine.Close()
		branches := rows(t, machine, func(r *sql.Rows, line *string) error { return r.Scan(line) }, "SELECT main_repo || ' ' || branch FROM repo_integration_branches")
		shortcut := rows(t, machine, func(r *sql.Rows, line *string) error { return r.Scan(line) }, "SELECT value FROM machine_settings WHERE key = 'capture.shortcut'")
		if !slices.Equal(branches, []string{"/repo main"}) || !slices.Equal(shortcut, []string{"Cmd+Shift+K"}) {
			t.Errorf("machine.db after the split holds branches %v and shortcut %v, want the home's [/repo main] and [Cmd+Shift+K]", branches, shortcut)
		}
	})
}

func TestADatabaseWithAMigrationThisBuildDoesNotKnowIsRefusedInGosWords(t *testing.T) {
	latest := store.LatestSchemaVersion()
	for _, c := range []struct{ name, file, want string }{
		{"home", "home.db", "contains migration %d, which this attn build does not support (newest database schema version: %[1]d; newest build schema version: %d); install an attn build supporting this database's migrations, or restore a backup taken before the upgrade"},
		{"machine", "machine.db", "unsupported schema version: the machine.db database at %[3]s contains migration %[1]d, which this attn build does not support (newest database schema version: %[1]d; newest build schema version: 1)"},
	} {
		t.Run(c.name, func(t *testing.T) {
			successors(t, func(t *testing.T, binary string) {
				s := testworld.NewStack(t)
				s.Start()
				s.Stop()
				path := filepath.Join(s.Dir, c.file)
				unknown := latest + 1
				if c.name == "machine" {
					unknown = 2
				}
				db := open(t, path)
				execute(t, db, fmt.Sprintf("INSERT INTO schema_migrations (version, applied_at) VALUES (%d, datetime('now'))", unknown))
				if err := db.Close(); err != nil {
					t.Fatal(err)
				}
				left := schemaOf(t, path)
				reason := s.StartBinaryRefused(binary)
				if want := fmt.Sprintf(c.want, unknown, latest, path); !strings.Contains(reason, want) {
					t.Errorf("the refusal says\n%s\nwant it to say\n%s", reason, want)
				}
				if got := schemaOf(t, path); got != left {
					t.Errorf("the refused database changed to\n%s\nwant it left\n%s", got, left)
				}
			})
		})
	}
}
