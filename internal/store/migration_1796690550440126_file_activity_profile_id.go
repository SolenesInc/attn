package store

import (
	"database/sql"
	"fmt"
	"os"
	"path/filepath"
	"strings"

	"github.com/victorarias/attn/internal/config"
	"github.com/victorarias/attn/internal/notebook"
)

func init() {
	registerMigration(migration{
		version: 1796690550440126,
		desc:    "file activity profile id",
		apply:   applyMigration1796690550440126,
	})
}

func applyMigration1796690550440126(tx *sql.Tx) error {
	cols, err := fileActivityColumns1796690550440126(tx)
	if err != nil {
		return err
	}
	if _, err := tx.Exec(`
		CREATE TABLE file_activity_new (
			path TEXT NOT NULL,
			source TEXT NOT NULL,
			session_id TEXT,
			last_at TEXT NOT NULL,
			count INTEGER NOT NULL DEFAULT 1,
			host TEXT NOT NULL DEFAULT '',
			use_score REAL NOT NULL DEFAULT 0,
			profile_id TEXT NOT NULL DEFAULT '',
			PRIMARY KEY (profile_id, host, path, source)
		)
	`); err != nil {
		return err
	}
	quoted := make([]string, len(cols))
	for i, c := range cols {
		quoted[i] = `"` + strings.ReplaceAll(c, `"`, `""`) + `"`
	}
	colList := strings.Join(quoted, ", ")
	if _, err := tx.Exec(fmt.Sprintf(`INSERT INTO file_activity_new (%s) SELECT %s FROM file_activity`, colList, colList)); err != nil {
		return err
	}
	if _, err := tx.Exec(`DROP TABLE file_activity`); err != nil {
		return err
	}
	if _, err := tx.Exec(`ALTER TABLE file_activity_new RENAME TO file_activity`); err != nil {
		return err
	}
	if _, err := tx.Exec(`CREATE INDEX idx_file_activity_last_at ON file_activity(last_at DESC)`); err != nil {
		return err
	}
	if _, err := tx.Exec(`CREATE TRIGGER machine_required_file_activity_insert BEFORE INSERT ON file_activity WHEN NEW.host = '' BEGIN SELECT RAISE(ABORT, 'file_activity.host must name a machine'); END`); err != nil {
		return err
	}
	if _, err := tx.Exec(`CREATE TRIGGER machine_required_file_activity_update BEFORE UPDATE ON file_activity WHEN NEW.host = '' BEGIN SELECT RAISE(ABORT, 'file_activity.host must name a machine'); END`); err != nil {
		return err
	}

	if _, err := tx.Exec(`
		UPDATE file_activity
		SET profile_id = (
			SELECT s.profile_id FROM sessions s
			WHERE s.id = file_activity.session_id AND s.profile_id != ''
		)
		WHERE profile_id = ''
		  AND session_id IS NOT NULL
		  AND EXISTS (
			SELECT 1 FROM sessions s
			WHERE s.id = file_activity.session_id AND s.profile_id != ''
		  )
	`); err != nil {
		return err
	}

	if err := backfillFileActivityByNotebookRoot(tx); err != nil {
		return err
	}

	if _, err := tx.Exec(`
		UPDATE file_activity
		SET profile_id = (SELECT id FROM profiles LIMIT 1)
		WHERE profile_id = ''
		  AND (SELECT COUNT(*) FROM profiles) = 1
	`); err != nil {
		return err
	}
	return nil
}

func fileActivityColumns1796690550440126(tx *sql.Tx) ([]string, error) {
	rows, err := tx.Query(`PRAGMA table_info("file_activity")`)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var cols []string
	for rows.Next() {
		var (
			cid        int
			name       string
			colType    string
			notNull    int
			defaultVal any
			pk         int
		)
		if err := rows.Scan(&cid, &name, &colType, &notNull, &defaultVal, &pk); err != nil {
			return nil, err
		}
		cols = append(cols, name)
	}
	return cols, rows.Err()
}

func defaultNotebookRoot1796690550440126() string {
	if root := config.HarnessNotebookRoot(); root != "" {
		return root
	}
	if foreign, err := config.DataDirIsForeign(); err == nil && foreign {
		return filepath.Join(config.DataDir(), "notebook")
	}
	home, err := os.UserHomeDir()
	if err != nil || home == "" {
		return ""
	}
	return notebook.DefaultRoot(home, config.Instance())
}

func canonicalPath1796690550440126(raw string) string {
	clean := filepath.Clean(raw)
	if resolved, err := filepath.EvalSymlinks(clean); err == nil {
		return filepath.Clean(resolved)
	}
	cur := clean
	var tail []string
	for {
		parent := filepath.Dir(cur)
		if parent == cur {
			return clean
		}
		tail = append(tail, filepath.Base(cur))
		cur = parent
		if resolved, err := filepath.EvalSymlinks(cur); err == nil {
			parts := make([]string, 0, len(tail)+1)
			parts = append(parts, resolved)
			for i := len(tail) - 1; i >= 0; i-- {
				parts = append(parts, tail[i])
			}
			return filepath.Clean(filepath.Join(parts...))
		}
	}
}

func backfillFileActivityByNotebookRoot(tx *sql.Tx) error {
	var selfID string
	err := tx.QueryRow(`SELECT id FROM machines WHERE transport = 'self' LIMIT 1`).Scan(&selfID)
	if err == sql.ErrNoRows || selfID == "" {
		return nil
	}
	if err != nil {
		return err
	}

	rootOwners := map[string]string{}
	profileRows, err := tx.Query(`
		SELECT p.id, COALESCE(ps.value, '')
		FROM profiles p
		LEFT JOIN profile_settings ps
		  ON ps.profile_id = p.id AND ps.key = 'notebook.root'
	`)
	if err != nil {
		return err
	}
	home, _ := os.UserHomeDir()
	defaultRoot := defaultNotebookRoot1796690550440126()
	for profileRows.Next() {
		var profileID, rawRoot string
		if err := profileRows.Scan(&profileID, &rawRoot); err != nil {
			_ = profileRows.Close()
			return err
		}
		trimmed := strings.TrimSpace(rawRoot)
		if trimmed == "" {
			trimmed = defaultRoot
		} else if home != "" {
			if trimmed == "~" {
				trimmed = home
			} else if strings.HasPrefix(trimmed, "~/") {
				trimmed = filepath.Join(home, trimmed[2:])
			}
		}
		if trimmed == "" {
			continue
		}
		canon := canonicalPath1796690550440126(trimmed)
		if existing, seen := rootOwners[canon]; !seen {
			rootOwners[canon] = profileID
		} else if existing != profileID {
			rootOwners[canon] = ""
		}
	}
	if err := profileRows.Err(); err != nil {
		_ = profileRows.Close()
		return err
	}
	_ = profileRows.Close()
	if len(rootOwners) == 0 {
		return nil
	}

	type activityRow struct {
		path   string
		source string
	}
	var unowned []activityRow
	rows, err := tx.Query(`SELECT path, source FROM file_activity WHERE profile_id = '' AND host = ?`, selfID)
	if err != nil {
		return err
	}
	for rows.Next() {
		var r activityRow
		if err := rows.Scan(&r.path, &r.source); err != nil {
			_ = rows.Close()
			return err
		}
		unowned = append(unowned, r)
	}
	if err := rows.Err(); err != nil {
		_ = rows.Close()
		return err
	}
	_ = rows.Close()

	for _, r := range unowned {
		canonPath := canonicalPath1796690550440126(r.path)
		bestRoot := ""
		bestOwner := ""
		matched := false
		for root, owner := range rootOwners {
			rel, relErr := filepath.Rel(root, canonPath)
			if relErr != nil || rel == ".." || strings.HasPrefix(rel, ".."+string(filepath.Separator)) {
				continue
			}
			if !matched || len(root) > len(bestRoot) {
				matched = true
				bestRoot = root
				bestOwner = owner
			}
		}
		if !matched || bestOwner == "" {
			continue
		}
		if _, err := tx.Exec(
			`UPDATE file_activity SET profile_id = ? WHERE profile_id = '' AND host = ? AND path = ? AND source = ?`,
			bestOwner, selfID, r.path, r.source,
		); err != nil {
			return err
		}
	}
	return nil
}
