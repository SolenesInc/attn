package enginecompare_test

import (
	"database/sql"
	"fmt"
	"os"
	"path/filepath"
	"regexp"
	"slices"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/testworld"
)

// writtenByWhatIsNotConverted names, for each table or column that Go's start writes on a fresh folder through a
// feature the Rust daemon does not convert, that feature. Remove a line when its feature is converted.
var writtenByWhatIsNotConverted = map[string]string{
	"home.db bus_events":                               "the facts of the features below, of phones and of settings",
	"home.db jobs":                                     "the job queue's cron jobs",
	"home.db crew_members":                             "the crew's Chief",
	"home.db doc_7":                                    "the crew's Chief, as a document",
	"home.db document_collections":                     "the collections of the garden and the crew",
	"home.db launch_desktops":                          "the crew's launch desktop",
	"home.db notebook_folders":                         "the notebook's folder",
	"home.db profiles.chief_member":                    "the crew's Chief",
	"home.db profile_migration.revision":               "the crew's start finishing the profile migration (internal/daemon/crew.go)",
	"home.db profile_migration.draft":                  "the crew's start finishing the profile migration (internal/daemon/crew.go)",
	"home.db profile_migration.launch_review_complete": "the crew's start finishing the profile migration (internal/daemon/crew.go)",
	"machine.db schema_migrations":                     "machine.db's migrations: the Rust daemon claims no version there, so Go's migrations bring the file up (rust/attnd/src/store.rs machine_identity)",
}

var (
	momentInRow = regexp.MustCompile(`\d{4}-\d\d-\d\d[T ]\d\d:\d\d:\d\d(\.\d+)?(Z|[+-]\d\d:\d\d)?`)
	idInRow     = regexp.MustCompile(`[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}`)
)

// freshRows starts the daemon once on a fresh folder, stops it, and lists every row of every table of its databases,
// with what differs between two starts, the ids, the moments and the host name, replaced. The image's own moment,
// 1970-01-01, is kept, so a moment the start never stamped still shows.
func freshRows(t *testing.T, binary string) []string {
	s := testworld.NewStack(t)
	s.StartBinary(binary)
	s.Stop()
	host, _ := os.Hostname()
	host, _, _ = strings.Cut(host, ".")
	var out []string
	for _, name := range []string{"home.db", "machine.db"} {
		db := open(t, "file:"+filepath.Join(s.Dir, name)+"?mode=ro")
		tables := rows(t, db, func(r *sql.Rows, table *string) error { return r.Scan(table) }, "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' ORDER BY name")
		for _, table := range tables {
			if _, left := writtenByWhatIsNotConverted[name+" "+table]; left {
				continue
			}
			found, err := db.Query(fmt.Sprintf("SELECT * FROM %q", table))
			if err != nil {
				t.Fatal(err)
			}
			columns, _ := found.Columns()
			for found.Next() {
				values := make([]any, len(columns))
				pointers := make([]any, len(columns))
				for i := range values {
					pointers[i] = &values[i]
				}
				if err := found.Scan(pointers...); err != nil {
					t.Fatal(err)
				}
				var fields []string
				for i, value := range values {
					if _, left := writtenByWhatIsNotConverted[name+" "+table+"."+columns[i]]; left {
						continue
					}
					text := fmt.Sprint(value)
					if bytes, ok := value.([]byte); ok {
						text = string(bytes)
					}
					text = momentInRow.ReplaceAllStringFunc(text, func(moment string) string {
						if strings.HasPrefix(moment, "1970-01-01") {
							return moment
						}
						return "<moment>"
					})
					text = idInRow.ReplaceAllStringFunc(text, func(id string) string {
						if strings.Trim(id, "0-") == "" {
							return id
						}
						return "<id>"
					})
					if host != "" {
						text = strings.ReplaceAll(text, host, "<host>")
					}
					fields = append(fields, columns[i]+"="+text)
				}
				out = append(out, name+" "+table+": "+strings.Join(fields, " "))
			}
			if err := found.Err(); err != nil {
				t.Fatal(err)
			}
			found.Close()
		}
		db.Close()
	}
	slices.Sort(out)
	return out
}

func TestARustDaemonMakesTheDatabasesOfAFreshFolderRowForRowAsGoDoes(t *testing.T) {
	rust := setting(t, "ATTN_COMPARE_ATTN")
	var made []string
	t.Run("go", func(t *testing.T) { made = freshRows(t, testworld.AttnBinary(t)) })
	t.Run("rust", func(t *testing.T) {
		got := freshRows(t, rust)
		for _, row := range made {
			if !slices.Contains(got, row) {
				t.Errorf("Go made, Rust did not: %s", row)
			}
		}
		for _, row := range got {
			if !slices.Contains(made, row) {
				t.Errorf("Rust made, Go did not: %s", row)
			}
		}
	})
}
