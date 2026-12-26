package switchpractice

import (
	"bytes"
	"context"
	"database/sql"
	"encoding/json"
	"errors"
	"fmt"
	"io/fs"
	"os"
	"path/filepath"
	"regexp"
	"slices"
	"strings"

	"github.com/mattn/go-sqlite3"

	"github.com/victorarias/attn/internal/enrollment"
	"github.com/victorarias/attn/internal/modules"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/store"
)

// Databases, Files and ModuleFiles are all that a copy takes from a data folder.
var (
	Databases = []string{"home.db", "machine.db", "mirror.db", "chatlog.db"}
	Files     = []string{enrollment.DaemonIDFileName, enrollment.RecordFileName}
	// ModuleFiles are what attn reads of a module to load it. A copy holds every other file of a module empty, because a
	// module loads only when the files that it names are there, and leaves its data out.
	ModuleFiles = []string{modules.ManifestName, "versions.json", "*.luau"}
)

// Secret names what holds a key or a token in every database that has the table. Without columns the rows are left out,
// and with them the columns are emptied.
type Secret struct {
	Table, Rows string
	Columns     []string
	Empty       string
}

var Secrets = []Secret{
	{Table: "secrets"},
	{Table: "settings", Rows: secretSettings()},
	{Table: "profile_settings", Rows: secretSettings()},
	{Table: "machine_settings", Rows: secretSettings()},
	{Table: "phone_pairings"},
	{Table: "paired_senders"},
	{Table: "machines", Columns: []string{"host_key"}, Empty: "NULL"},
	{Table: "delegation_operations", Columns: []string{"worktree_token"}, Empty: "''"},
}

func secretSettings() string {
	named := []string{setting.BroutTypeSafeKey.Key, setting.BroutConfig.Key, setting.AnalyticsSubjectSecret.Key}
	for _, s := range setting.All() {
		if s.Kind == setting.Secret {
			named = append(named, s.Key)
		}
	}
	where := "key IN ('" + strings.Join(named, "','") + "')"
	for _, part := range []string{"secret", "token", "password", "credential", "api_key", "code_navigation_", "plugin"} {
		where += " OR key LIKE '%" + part + "%'"
	}
	return where
}

// keyLike matches the names of columns that could hold a key. Each match is in Secrets or in notSecret, so a column that a
// migration adds stops the copy until somebody has looked at it.
var keyLike = regexp.MustCompile(`(?i)token|secret|key|passw|credential|auth|sign|noise|hash|pub|cookie|cert`)

var notSecret = map[string]bool{
	"sessions.member_key": true, "prs.author": true, "review_comments.author": true, "authors.author": true,
	"jobs.unique_key": true, "session_exit_screens.exit_signal": true, "desktops.order_key": true,
	"automation_occurrences.occurrence_key": true, "automation_occurrences.subject_key": true,
	"automation_review_request_edges.subject_key": true, "automation_continuity_bindings.continuity_key": true,
	"crew_members.member_key": true, "inbox_items.coalesce_key": true, "terminal_bindings.chat_sign_in_agent": true,
	"terminal_bindings.chat_sign_in_provider": true, "outpost_outbox.key": true, "model_calls.tokens_in": true,
	"model_calls.tokens_out": true, "notebook_folders.folder_key": true, "notice_runs.tokens_in": true,
	"notice_runs.tokens_out": true, "artifact_versions.published_by": true, "artifact_versions.published_at_ms": true,
	"attndoc_sidecar.doc_key": true, "attndoc_sidecar_ops.doc_key": true, "attndoc_sidecar_ops.author": true,
	"worktrees.merged_signal": true, "supervised_parks.exit_signal": true, "input.author_id": true, "input.author_name": true,
}

// keyShapes are the forms of keys that a person or an agent can have pasted into any text. The first group is what stands
// before a key and stays: the end of a line as JSON writes it, or of a terminal's colour, ends in a letter.
var keyShapes = regexp.MustCompile(`(\b|\\[nrtbf]|\\u[0-9a-fA-F]{4}|\[[0-9;]*m)` +
	`(?:sk-[\w-]{20,}|gh[pousr]_\w{20,}|github_pat_\w{20,}|glpat-[\w-]{16,}|npm_\w{30,}` +
	`|xox[a-z]-[\w-]{10,}|A(?:KIA|SIA)[0-9A-Z]{16}|AIza[\w-]{30,}|ya29\.[\w-]{20,}|tskey-[\w-]{10,}|hvs\.[\w-]{20,}` +
	`|eyJ[\w-]{10,}\.[\w-]{10,}\.[\w-]{10,}|AGE-SECRET-KEY-1\w{20,}|(?i:bearer(?:\s|\\+[nrt])+)[\w.~+/=-]{20,}` +
	`)|-----BEGIN [A-Z ]*PRIVATE KEY-----(?s:.*?)(?:-----END [A-Z ]*PRIVATE KEY-----|$)`)

func withoutKeys(text []byte) []byte {
	return keyShapes.ReplaceAllFunc(text, func(key []byte) []byte {
		stays := len(keyShapes.FindSubmatch(key)[1])
		return append(bytes.Clone(key[:stays]), bytes.Repeat([]byte("x"), len(key)-stays)...)
	})
}

func init() {
	sql.Register("switchpractice", &sqlite3.SQLiteDriver{ConnectHook: func(conn *sqlite3.SQLiteConn) error {
		return errors.Join(
			conn.RegisterFunc("has_key", func(value []byte) bool { return keyShapes.Match(value) }, true),
			conn.RegisterFunc("text_without_keys", func(value []byte) string { return string(withoutKeys(value)) }, true),
			conn.RegisterFunc("blob_without_keys", withoutKeys, true),
		)
	}})
}

// Copied counts what a copy left out.
type Copied struct {
	Tables, Rows, SecretRows, SecretValues, PastedKeys, ModuleFiles int
	pieces                                                          map[string]bool
}

// Copy writes the databases of the data folder `from` into the new folder `to` without keys and tokens. It opens the
// originals to read only, and edits each copy in memory, so that no key reaches the disk.
func Copy(ctx context.Context, from, to string) (Copied, error) {
	out := Copied{pieces: map[string]bool{}}
	if err := os.Mkdir(to, 0o700); err != nil {
		return out, err
	}
	for _, name := range Databases {
		if _, err := os.Stat(filepath.Join(from, name)); errors.Is(err, fs.ErrNotExist) {
			continue
		}
		if err := out.database(ctx, filepath.Join(from, name), filepath.Join(to, name)); err != nil {
			return out, fmt.Errorf("copy %s: %w", name, err)
		}
	}
	for _, name := range Files {
		raw, err := os.ReadFile(filepath.Join(from, name))
		if errors.Is(err, fs.ErrNotExist) {
			continue
		}
		if err != nil {
			return out, err
		}
		if err := os.WriteFile(filepath.Join(to, name), raw, 0o600); err != nil {
			return out, err
		}
	}
	return out, withoutPath(out.modules(filepath.Join(from, "modules"), filepath.Join(to, "modules")))
}

func isModuleFile(name string) bool {
	return slices.ContainsFunc(ModuleFiles, func(form string) bool {
		matches, _ := filepath.Match(form, filepath.Base(name))
		return matches
	})
}

// keptModuleFiles finds the module files among those that attn keeps of a module's versions, which it names by their hash.
func keptModuleFiles(from string) (map[string]bool, error) {
	histories, err := filepath.Glob(filepath.Join(from, "*", ".versions", "*", "versions.json"))
	if err != nil {
		return nil, err
	}
	out := map[string]bool{}
	for _, path := range histories {
		var history struct {
			Versions []modules.Version `json:"versions"`
		}
		raw, err := os.ReadFile(path)
		if err != nil {
			return nil, err
		}
		if err := json.Unmarshal(raw, &history); err != nil {
			return nil, errors.New("a versions.json of a module does not parse")
		}
		for _, version := range history.Versions {
			for name, stored := range version.Files {
				if isModuleFile(name) {
					out[filepath.Join(filepath.Dir(path), "files", stored.Hash)] = true
				}
			}
		}
	}
	return out, nil
}

// withoutPath leaves out of an error the path of a file, which can hold a name that somebody gave.
func withoutPath(err error) error {
	if failed := (*fs.PathError)(nil); errors.As(err, &failed) {
		return fmt.Errorf("%s a file: %w", failed.Op, failed.Err)
	}
	return err
}

func (c *Copied) modules(from, to string) error {
	kept, err := keptModuleFiles(from)
	if err != nil {
		return err
	}
	return filepath.WalkDir(from, func(path string, entry fs.DirEntry, err error) error {
		if path == from && errors.Is(err, fs.ErrNotExist) {
			return nil
		}
		if err != nil {
			return err
		}
		if entry.IsDir() && strings.HasPrefix(entry.Name(), ".") && entry.Name() != ".versions" {
			return filepath.SkipDir
		}
		if !entry.Type().IsRegular() {
			return nil
		}
		var raw []byte
		if isModuleFile(entry.Name()) || kept[path] {
			if raw, err = os.ReadFile(path); err != nil {
				return err
			}
			c.ModuleFiles++
		}
		below, err := filepath.Rel(from, path)
		if err != nil {
			return err
		}
		if err := os.MkdirAll(filepath.Join(to, filepath.Dir(below)), 0o700); err != nil {
			return err
		}
		if keyShapes.Match(raw) {
			c.PastedKeys++
		}
		return os.WriteFile(filepath.Join(to, below), withoutKeys(raw), 0o600)
	})
}

func (c *Copied) database(ctx context.Context, from, to string) error {
	source, err := sql.Open("switchpractice", "file:"+from+"?mode=ro&_query_only=true")
	if err != nil {
		return err
	}
	defer source.Close()
	memory, err := sql.Open("switchpractice", ":memory:")
	if err != nil {
		return err
	}
	defer memory.Close()
	memory.SetMaxOpenConns(1)
	if err := backup(ctx, source, memory); err != nil {
		return err
	}
	if err := c.empty(memory); err != nil {
		return err
	}
	if _, err := memory.Exec("VACUUM INTO ?", to); err != nil {
		return err
	}
	return os.Chmod(to, 0o600)
}

func backup(ctx context.Context, from, to *sql.DB) error {
	source, err := from.Conn(ctx)
	if err != nil {
		return err
	}
	defer source.Close()
	target, err := to.Conn(ctx)
	if err != nil {
		return err
	}
	defer target.Close()
	return target.Raw(func(target any) error {
		return source.Raw(func(source any) error {
			run, err := target.(*sqlite3.SQLiteConn).Backup("main", source.(*sqlite3.SQLiteConn), "main")
			if err != nil {
				return err
			}
			_, err = run.Step(-1)
			return errors.Join(err, run.Finish())
		})
	})
}

func (c *Copied) empty(db *sql.DB) error {
	tables, err := columnOf(db, ownTables)
	if err != nil {
		return err
	}
	if err := checkColumns(db, tables); err != nil {
		return err
	}
	names, err := columnOf(db, "SELECT name FROM sqlite_master WHERE type = 'trigger'")
	if err != nil {
		return err
	}
	triggers, err := columnOf(db, "SELECT sql FROM sqlite_master WHERE type = 'trigger'")
	if err != nil {
		return err
	}
	for _, name := range names {
		if _, err := db.Exec(fmt.Sprintf("DROP TRIGGER %q", name)); err != nil {
			return err
		}
	}
	for _, secret := range Secrets {
		if slices.Contains(tables, secret.Table) {
			if err := c.leaveOut(db, secret); err != nil {
				return fmt.Errorf("table %s: %w", secret.Table, err)
			}
		}
	}
	if err := c.overwriteAllPasted(db); err != nil {
		return err
	}
	for _, trigger := range triggers {
		if _, err := db.Exec(trigger); err != nil {
			return err
		}
	}
	return nil
}

// overwriteAllPasted makes the text indexes again from the documents, because an index holds a key in another form: without
// its underscores, in small letters and cut into words.
func (c *Copied) overwriteAllPasted(db *sql.DB) error {
	indexes, err := columnOf(db, textIndexes)
	if err != nil {
		return err
	}
	for _, index := range indexes {
		if _, err := db.Exec(fmt.Sprintf("DROP TABLE %q", index)); err != nil {
			return err
		}
	}
	tables, err := columnOf(db, ownTables)
	if err != nil {
		return err
	}
	for _, table := range tables {
		c.Tables++
		if err := c.overwritePasted(db, table); err != nil {
			return fmt.Errorf("table %s: %w", table, err)
		}
	}
	if len(indexes) > 0 {
		if err := store.CreateTextIndexes(db); err != nil {
			return errors.New("the text indexes cannot be made again")
		}
	}
	made, err := columnOf(db, textIndexes)
	if err != nil {
		return err
	}
	if !slices.Equal(made, indexes) {
		return fmt.Errorf("the copy has %d text indexes and the original %d", len(made), len(indexes))
	}
	return requireNoPiece(db, c.pieces)
}

const (
	ownTables   = "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%'"
	textIndexes = "SELECT name FROM sqlite_master WHERE sql LIKE 'CREATE VIRTUAL TABLE%' ORDER BY name"
)

// keyPiece is long enough that a word of a language does not match it.
var keyPiece = regexp.MustCompile("[A-Za-z0-9]{16,}")

// requireNoPiece looks in every table for what a changed form of an overwritten key still has: its unbroken pieces.
func requireNoPiece(db *sql.DB, pieces map[string]bool) error {
	tables, err := columnOf(db, ownTables)
	if err != nil {
		return err
	}
	for _, table := range tables {
		columns, err := columnOf(db, "SELECT name FROM pragma_table_info(?)", table)
		if err != nil {
			return err
		}
		for _, column := range columns {
			for piece := range pieces {
				var left int
				if err := db.QueryRow(fmt.Sprintf("SELECT count(*) FROM %q WHERE instr(lower(%q), ?)", table, column), piece).Scan(&left); err != nil {
					return fmt.Errorf("table %s, column %s: %w", table, column, err)
				}
				if left > 0 {
					return fmt.Errorf("%d values of %s.%s still hold a piece of a pasted key", left, table, column)
				}
			}
		}
	}
	return nil
}

func checkColumns(db *sql.DB, tables []string) error {
	for _, table := range tables {
		columns, err := columnOf(db, "SELECT name FROM pragma_table_info(?)", table)
		if err != nil {
			return err
		}
		for _, column := range columns {
			listed := slices.ContainsFunc(Secrets, func(s Secret) bool {
				return s.Table == table && (s.Columns == nil || slices.Contains(s.Columns, column))
			})
			if keyLike.MatchString(column) && !listed && !notSecret[table+"."+column] {
				return fmt.Errorf("the column %s.%s may hold a key: name it in Secrets or in notSecret", table, column)
			}
		}
	}
	return nil
}

func (c *Copied) leaveOut(db *sql.DB, secret Secret) error {
	where := "1"
	if secret.Rows != "" {
		where = secret.Rows
	}
	if secret.Columns == nil {
		return count(&c.SecretRows, db, fmt.Sprintf("DELETE FROM %q WHERE %s", secret.Table, where))
	}
	for _, column := range secret.Columns {
		update := fmt.Sprintf("UPDATE %q SET %q = %s WHERE %[2]q != ''", secret.Table, column, secret.Empty)
		if err := count(&c.SecretValues, db, update); err != nil {
			return err
		}
	}
	return nil
}

func (c *Copied) overwritePasted(db *sql.DB, table string) error {
	var rows int
	if err := db.QueryRow(fmt.Sprintf("SELECT count(*) FROM %q", table)).Scan(&rows); err != nil {
		return err
	}
	c.Rows += rows
	columns, err := columnOf(db, "SELECT name FROM pragma_table_info(?)", table)
	if err != nil {
		return err
	}
	for _, column := range columns {
		for _, kind := range []string{"text", "blob"} {
			where := fmt.Sprintf("CASE typeof(%q) WHEN '%s' THEN has_key(%[1]q) ELSE 0 END", column, kind)
			pasted, err := columnOf(db, fmt.Sprintf("SELECT %q FROM %q WHERE %s", column, table, where))
			if err != nil {
				return fmt.Errorf("column %s: %w", column, err)
			}
			if len(pasted) == 0 {
				continue
			}
			for _, value := range pasted {
				for _, key := range keyShapes.FindAllString(value, -1) {
					for _, piece := range keyPiece.FindAllString(key, -1) {
						if piece = strings.ToLower(piece); strings.Trim(piece, "x") != "" {
							c.pieces[piece] = true
						}
					}
				}
			}
			update := fmt.Sprintf("UPDATE %q SET %q = %s_without_keys(%[2]q) WHERE %[4]s", table, column, kind, where)
			if err := count(&c.PastedKeys, db, update); err != nil {
				return fmt.Errorf("column %s: %w", column, err)
			}
		}
	}
	return nil
}

func count(total *int, db *sql.DB, statement string) error {
	result, err := db.Exec(statement)
	if err != nil {
		return err
	}
	changed, err := result.RowsAffected()
	*total += int(changed)
	return err
}
