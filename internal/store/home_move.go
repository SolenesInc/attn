package store

import (
	"context"
	"database/sql"
	"errors"
	"fmt"
	"io"
	"os"
	"time"

	"github.com/victorarias/attn/internal/setting"
)

var ErrFenced = errors.New("the home is moving; this database takes no writes until the move ends")

var writesAFenceAllows = []string{"bus_events", "bus_consumers", "outpost_outbox", "machines"}

func (s *Store) Fence() (lift func()) {
	s.writes.documents.fenced.Store(true)
	return func() { s.writes.documents.fenced.Store(false) }
}

func (s *Store) Snapshot(path string) error {
	if err := os.Remove(path); err != nil && !errors.Is(err, os.ErrNotExist) {
		return err
	}
	if _, err := s.db.Exec("VACUUM INTO ?", path); err != nil {
		return err
	}
	if err := os.Chmod(path, 0o600); err != nil {
		_ = os.Remove(path)
		return err
	}
	return s.carryKeychainSecrets(path)
}

type PathRemap struct {
	From     string   `json:"from"`
	To       string   `json:"to"`
	Profiles []string `json:"profiles,omitempty"`
}

type MovedHome struct {
	Home, Target  string
	HomeTransport string
	HomeDial      string
	HomeHostKey   string
	HomeDaemonID  string
	Remaps        []PathRemap
	TargetStream  string
	HomeDir       string
	Logf          func(string, ...any) `json:"-"`
}

type attachedDB struct {
	alias string
	path  string
}

func BuildMovedHome(ctx context.Context, m MovedHome, snapshot, targetOwnHomeDB, targetMirrorDB, out, keychainOf string) error {
	if m.HomeTransport != "ssh" && m.HomeTransport != TransportReverse {
		return fmt.Errorf("the old home cannot be reached as %q", m.HomeTransport)
	}
	if err := schemaOfThisBuild(snapshot); err != nil {
		return err
	}
	if err := copySnapshot(snapshot, out); err != nil {
		return err
	}
	var attachments []attachedDB
	hasOwnHome := targetOwnHomeDB != "" && fileExists(targetOwnHomeDB)
	hasMirror := targetMirrorDB != "" && fileExists(targetMirrorDB)
	if hasOwnHome {
		attachments = append(attachments, attachedDB{alias: "target_home", path: targetOwnHomeDB})
	}
	if hasMirror {
		attachments = append(attachments, attachedDB{alias: "target_mirror", path: targetMirrorDB})
	}
	return rewriteWithAttachments(ctx, out, attachments, func(tx *sql.Tx) error {
		var self string
		if err := tx.QueryRow(`SELECT id FROM main.machines WHERE transport = 'self'`).Scan(&self); err != nil {
			return fmt.Errorf("the snapshot names no home machine: %w", err)
		}
		if self != m.Home {
			return fmt.Errorf("the snapshot is of machine %s, not the home %s", self, m.Home)
		}
		var hostKey, daemonID, pairedAt any
		if m.HomeHostKey != "" {
			hostKey, daemonID, pairedAt = m.HomeHostKey, m.HomeDaemonID, time.Now().UTC().Format(time.RFC3339Nano)
		}
		if _, err := tx.Exec(`UPDATE main.machines SET transport = ?, destination = ?, host_key = ?, daemon_id = ?, paired_at = ? WHERE id = ?`, m.HomeTransport, m.HomeDial, hostKey, daemonID, pairedAt, m.Home); err != nil {
			return err
		}
		result, err := tx.Exec(`UPDATE main.machines SET transport = 'self', destination = '', host_key = NULL, daemon_id = NULL, paired_at = NULL WHERE id = ?`, m.Target)
		if err := outpostWriteResult(m.Target, result, err); err != nil {
			return fmt.Errorf("the home has no row for the target: %w", err)
		}
		if hasMirror {
			for _, statement := range []string{
				`DELETE FROM main.session_runtime WHERE session_id IN (SELECT session_id FROM target_mirror.session_runtime WHERE session_id IN (SELECT id FROM main.sessions WHERE host = ?1))`,
				`INSERT INTO main.session_runtime SELECT * FROM target_mirror.session_runtime WHERE session_id IN (SELECT id FROM main.sessions WHERE host = ?1)`,
			} {
				if _, err := tx.Exec(statement, m.Target); err != nil {
					return fmt.Errorf("%s: %w", statement, err)
				}
			}
		}
		if _, err := tx.Exec(`DELETE FROM main.outpost_outbox`); err != nil {
			return fmt.Errorf("clear outpost_outbox: %w", err)
		}
		if err := moveHomeHeldViews(tx, m.Home, m.Target); err != nil {
			return err
		}
		if m.TargetStream != "" && hasOwnHome {
			for _, statement := range []string{
				`INSERT INTO main.analytics_builds (build) SELECT build FROM target_home.analytics_builds WHERE id IN (SELECT build_id FROM target_home.analytics_outbox WHERE sent_at IS NULL) ON CONFLICT(build) DO NOTHING`,
				`INSERT INTO main.analytics_outbox (stream, seq, at, record, build_id)
					SELECT o.stream || ?1, o.seq, o.at, json_set(o.record, '$.stream', o.stream || ?1), (SELECT id FROM main.analytics_builds WHERE build = b.build)
					FROM target_home.analytics_outbox o LEFT JOIN target_home.analytics_builds b ON b.id = o.build_id
					WHERE o.sent_at IS NULL ORDER BY o.id
					ON CONFLICT(stream, seq) DO NOTHING`,
			} {
				if _, err := tx.Exec(statement, m.TargetStream); err != nil {
					return fmt.Errorf("forward this machine's unsent analytics: %w", err)
				}
			}
		}
		for _, remap := range m.Remaps {
			if _, err := tx.Exec(`UPDATE main.notebook_folders SET root_path = ? WHERE root_path = ?`, remap.To, remap.From); err != nil {
				return err
			}
			for _, profile := range remap.Profiles {
				if _, err := tx.Exec(`INSERT INTO main.profile_settings (profile_id, key, value) VALUES (?, ?, ?) ON CONFLICT(profile_id, key) DO UPDATE SET value = excluded.value`, profile, setting.NotebookRoot.Key, remap.To); err != nil {
					return err
				}
			}
		}
		if err := rewriteHomeBoundPaths(tx, m.Remaps, m.HomeDir); err != nil {
			return fmt.Errorf("move home-bound paths into the Notebook copies: %w", err)
		}
		if err := keepMovedSecrets(ctx, tx, keychainOf, m.Logf); err != nil {
			return fmt.Errorf("keep the home's secrets on this machine: %w", err)
		}
		return nil
	})
}

func BuildMovedOutpost(ctx context.Context, snapshot, outMirror, homeID, machineID string) error {
	removeSQLiteFiles(outMirror)
	fresh, err := openMirrorDB(outMirror, nil)
	if err != nil {
		return err
	}
	if err := fresh.Close(); err != nil {
		return err
	}
	return rewriteWithAttachments(ctx, outMirror, []attachedDB{{alias: "home", path: snapshot}}, func(tx *sql.Tx) error {
		for _, statement := range []string{
			`INSERT OR REPLACE INTO main.mirror_meta (singleton, home_id) VALUES (1, ?2)`,
			`INSERT INTO main.sessions SELECT * FROM home.sessions WHERE host = ?1 AND closed_at = ''`,
			`INSERT INTO main.terminal_bindings SELECT * FROM home.terminal_bindings WHERE session_id IN (SELECT id FROM main.sessions)`,
			`INSERT INTO main.session_runtime SELECT * FROM home.session_runtime WHERE session_id IN (SELECT id FROM main.sessions)`,
			`INSERT INTO main.settings SELECT key, value FROM home.settings WHERE attn_home_setting(key)`,
			`INSERT INTO main.approval_rules SELECT * FROM home.approval_rules`,
		} {
			if _, err := tx.Exec(statement, machineID, homeID); err != nil {
				return fmt.Errorf("%s: %w", statement, err)
			}
		}
		return nil
	})
}

func copySnapshot(from, to string) error {
	src, err := os.Open(from)
	if err != nil {
		return err
	}
	defer src.Close()
	dst, err := os.OpenFile(to, os.O_CREATE|os.O_WRONLY|os.O_TRUNC, 0o600)
	if err != nil {
		return err
	}
	_, err = io.Copy(dst, src)
	if closeErr := dst.Close(); err == nil {
		err = closeErr
	}
	if err != nil {
		_ = os.Remove(to)
	}
	return err
}

func rewriteWithAttachments(ctx context.Context, path string, attachments []attachedDB, rewrite func(*sql.Tx) error) error {
	db, _ := connectSQLite(path)
	defer db.Close()
	conn, err := db.Conn(ctx)
	if err != nil {
		return err
	}
	defer conn.Close()
	for _, a := range attachments {
		if _, err := conn.ExecContext(ctx, `ATTACH DATABASE ? AS `+a.alias, "file:"+a.path+"?mode=ro"); err != nil {
			return fmt.Errorf("attach %s: %w", a.path, err)
		}
		alias := a.alias
		defer conn.ExecContext(context.Background(), `DETACH DATABASE `+alias)
	}
	if _, err := conn.ExecContext(ctx, `PRAGMA main.secure_delete = ON`); err != nil {
		return err
	}
	tx, err := conn.BeginTx(ctx, nil)
	if err != nil {
		return err
	}
	defer tx.Rollback()
	if err := rewrite(tx); err != nil {
		return err
	}
	return tx.Commit()
}

func schemaOfThisBuild(path string) error {
	db, err := sql.Open("sqlite3", "file:"+path+"?mode=ro")
	if err != nil {
		return err
	}
	defer db.Close()
	version, err := GetSchemaVersion(db)
	if err != nil {
		return err
	}
	if latest := LatestSchemaVersion(); version != latest {
		return fmt.Errorf("the home's database is at schema %d and this machine's build at %d; both machines must run one build", version, latest)
	}
	return nil
}

func moveHomeHeldViews(tx *sql.Tx, from, to string) error {
	for _, statement := range []string{
		`UPDATE main.view_drafts SET host = ?2 WHERE host = ?1 AND EXISTS (SELECT 1 FROM main.views v WHERE v.machine_id = '' AND v.folder != '' AND v.profile_id = main.view_drafts.profile_id AND v.folder || '/' || '` + viewFileName + `' = main.view_drafts.path)`,
		`UPDATE main.view_sends SET host = ?2 WHERE host = ?1 AND EXISTS (SELECT 1 FROM main.views v WHERE v.machine_id = '' AND v.folder != '' AND v.profile_id = main.view_sends.profile_id AND v.folder || '/' || '` + viewFileName + `' = main.view_sends.path)`,
		`UPDATE main.attachments SET owner_id = profile_id || ':' || ?2 || ':' || substr(owner_id, length(profile_id) + length(?1) + 3) WHERE owner_kind = 'view' AND substr(owner_id, 1, length(profile_id) + length(?1) + 2) = profile_id || ':' || ?1 || ':' AND EXISTS (SELECT 1 FROM main.views v WHERE v.machine_id = '' AND v.folder != '' AND v.profile_id = main.attachments.profile_id AND v.folder || '/' || '` + viewFileName + `' = substr(main.attachments.owner_id, length(main.attachments.profile_id) + length(?1) + 3))`,
	} {
		if _, err := tx.Exec(statement, from, to); err != nil {
			return fmt.Errorf("%s: %w", statement, err)
		}
	}
	_, err := tx.Exec(`UPDATE main.views SET folder_version = 0 WHERE machine_id = ''`)
	return err
}
