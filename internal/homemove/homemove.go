package homemove

import (
	"database/sql"
	"encoding/json"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"time"

	_ "github.com/mattn/go-sqlite3"

	"github.com/victorarias/attn/internal/attention"
	"github.com/victorarias/attn/internal/chatlog"
	"github.com/victorarias/attn/internal/crashpoint"
	"github.com/victorarias/attn/internal/enrollment"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/setting"
)

const DirName = "home-move"

type Side string

const (
	SideFrom Side = "from"
	SideTo   Side = "to"
)

type Step string

const (
	StepStaged     Step = "staged"
	StepCommitted  Step = "committed"
	StepApplied    Step = "applied"
	StepRolledBack Step = "rolled-back"
	StepAborted    Step = "aborted"
	// StepCommitting is the old home's step from asking the target to commit until it commits itself.
	StepCommitting Step = "committing"
	// StepRollingBack asks this machine to roll the move back at its next start.
	StepRollingBack Step = "rolling-back"
	// StepDone is the old home's step once it has bridged to the new home: the new home has taken over, and the way
	// back is another move.
	StepDone Step = "done"
)

type Machine struct {
	ID       string `json:"id"`
	Name     string `json:"name"`
	DaemonID string `json:"daemon_id"`
}

type File struct {
	Path   string `json:"path"`
	SHA256 string `json:"sha256,omitempty"`
	Size   int64  `json:"size"`
	Mode   uint32 `json:"mode,omitempty"`
	Link   string `json:"link,omitempty"`
}

type Record struct {
	ID                       string              `json:"id"`
	Side                     Side                `json:"side"`
	HomeID                   string              `json:"home_id"`
	From                     Machine             `json:"from"`
	To                       Machine             `json:"to"`
	Step                     Step                `json:"step"`
	Enrollment               enrollment.Record   `json:"enrollment"`
	Roots                    []string            `json:"roots,omitempty"`
	Files                    []File              `json:"files,omitempty"`
	Displaced                []string            `json:"displaced"`
	DisabledPlugins          string              `json:"disabled_plugins,omitempty"`
	DisplacedDisabledPlugins *string             `json:"displaced_disabled_plugins,omitempty"`
	Notebook                 []Remap             `json:"notebook,omitempty"`
	Paths                    []protocol.HomePath `json:"paths,omitempty"`
	TargetReturned           bool                `json:"target_returned,omitempty"`
	StoppedRuns              []StoppedRun        `json:"stopped_runs,omitempty"`
	ClosedChiefs             []string            `json:"closed_chiefs,omitempty"`
	Settled                  bool                `json:"settled,omitempty"`
	Error                    string              `json:"error,omitempty"`
	StartedAt                string              `json:"started_at"`
	UpdatedAt                string              `json:"updated_at"`
}

type Remap struct {
	From string `json:"from"`
	To   string `json:"to"`
}

type StoppedRun struct {
	Automation   string `json:"automation"`
	DefinitionID int    `json:"definition_id"`
	RunID        string `json:"run_id"`
	SessionID    string `json:"session_id,omitempty"`
	ProfileID    string `json:"profile_id"`
}

const (
	homeDBName    = "home.db"
	machineDBName = "machine.db"
	mirrorDBName  = "mirror.db"
)

func Dir(dataRoot, id string) string { return filepath.Join(dataRoot, DirName, id) }

func StagedDatabase(dataRoot, id string) string { return filepath.Join(Dir(dataRoot, id), homeDBName) }

func StagedMirror(dataRoot, id string) string { return filepath.Join(Dir(dataRoot, id), mirrorDBName) }

func Snapshot(dataRoot, id string) string { return filepath.Join(Dir(dataRoot, id), "snapshot.db") }

func StagedChatLog(dataRoot, id string) string {
	return filepath.Join(Dir(dataRoot, id), chatlog.FileName)
}

func ChatLogSnapshot(dataRoot, id string) string {
	return filepath.Join(Dir(dataRoot, id), "chatlog-snapshot.db")
}

func StagedFiles(dataRoot, id string) string { return filepath.Join(Dir(dataRoot, id), "files") }

func preMove(dataRoot, id string) string { return filepath.Join(Dir(dataRoot, id), "pre-move") }

func PreMoveDatabase(dataRoot, id string) string {
	return filepath.Join(preMove(dataRoot, id), homeDBName)
}

func PreMoveMirror(dataRoot, id string) string {
	return filepath.Join(preMove(dataRoot, id), mirrorDBName)
}

func rolledBack(dataRoot, id string) string { return filepath.Join(Dir(dataRoot, id), "rolled-back") }

func recordPath(dataRoot, id string) string { return filepath.Join(Dir(dataRoot, id), "move.json") }

func Write(dataRoot string, record Record) error {
	if record.StartedAt == "" {
		record.StartedAt = now()
	}
	record.UpdatedAt = now()
	data, err := json.MarshalIndent(record, "", "  ")
	if err != nil {
		return err
	}
	if err := os.MkdirAll(Dir(dataRoot, record.ID), 0o700); err != nil {
		return err
	}
	path := recordPath(dataRoot, record.ID)
	tmp := fmt.Sprintf("%s.tmp.%d", path, os.Getpid())
	if err := os.WriteFile(tmp, append(data, '\n'), 0o600); err != nil {
		return err
	}
	return os.Rename(tmp, path)
}

func Read(dataRoot, id string) (Record, error) {
	data, err := os.ReadFile(recordPath(dataRoot, id))
	if err != nil {
		return Record{}, err
	}
	var record Record
	if err := json.Unmarshal(data, &record); err != nil {
		return Record{}, fmt.Errorf("read move %s: %w", id, err)
	}
	return record, nil
}

func Latest(dataRoot string) (Record, bool, error) {
	entries, err := os.ReadDir(filepath.Join(dataRoot, DirName))
	if errors.Is(err, os.ErrNotExist) {
		return Record{}, false, nil
	}
	if err != nil {
		return Record{}, false, err
	}
	var latest Record
	found := false
	for _, entry := range entries {
		if !entry.IsDir() {
			continue
		}
		record, err := Read(dataRoot, entry.Name())
		if errors.Is(err, os.ErrNotExist) {
			continue
		}
		if err != nil {
			return Record{}, false, err
		}
		if !found || record.StartedAt > latest.StartedAt || record.StartedAt == latest.StartedAt && record.ID > latest.ID {
			latest, found = record, true
		}
	}
	return latest, found, nil
}

func Abort(dataRoot, id string) error {
	record, err := Read(dataRoot, id)
	if errors.Is(err, os.ErrNotExist) {
		return nil
	}
	if err != nil {
		return err
	}
	if record.Step != StepStaged && record.Step != StepCommitting && record.Step != StepAborted {
		return fmt.Errorf("move %s is %s; only a staged or committing move aborts", id, record.Step)
	}
	return os.RemoveAll(Dir(dataRoot, id))
}

type ApplyHooks struct {
	PrepareDatabase func(record Record, ownHomeDB, ownMirrorDB string) error
	BeforeApplied   func(record Record) error
}

func Apply(dataRoot, dbPath string, hooks ApplyHooks) (Record, bool, error) {
	record, found, err := Latest(dataRoot)
	if err != nil || !found || record.Step != StepCommitted {
		return record, false, err
	}
	pre := preMove(dataRoot, record.ID)
	if err := os.MkdirAll(filepath.Join(pre, "files"), 0o700); err != nil {
		return record, false, err
	}
	mirrorPath := mirrorBeside(dbPath)
	if record.Side == SideFrom {
		stagedMirror := StagedMirror(dataRoot, record.ID)
		hasStagedMirror := exists(stagedMirror)
		if !hasStagedMirror && (!exists(PreMoveDatabase(dataRoot, record.ID)) || !exists(mirrorPath)) {
			return record, false, fmt.Errorf("move %s has neither a staged mirror nor a completed mirror swap", record.ID)
		}
		if hasStagedMirror {
			if exists(dbPath) {
				if err := checkpoint(dbPath); err != nil {
					return record, false, err
				}
				if err := os.Rename(dbPath, PreMoveDatabase(dataRoot, record.ID)); err != nil {
					return record, false, err
				}
			}
			for _, suffix := range []string{"-wal", "-shm"} {
				if err := removeIfExists(dbPath + suffix); err != nil {
					return record, false, err
				}
			}
			if exists(mirrorPath) {
				if err := checkpoint(mirrorPath); err != nil {
					return record, false, err
				}
				if err := os.Rename(mirrorPath, PreMoveMirror(dataRoot, record.ID)); err != nil {
					return record, false, err
				}
			}
			for _, suffix := range []string{"-wal", "-shm"} {
				if err := removeIfExists(mirrorPath + suffix); err != nil {
					return record, false, err
				}
			}
			crashpoint.At("home-move-apply-database")
			if err := os.Rename(stagedMirror, mirrorPath); err != nil {
				return record, false, err
			}
		}
	} else {
		staged := StagedDatabase(dataRoot, record.ID)
		hasStagedDatabase := exists(staged)
		if !hasStagedDatabase && (!exists(PreMoveDatabase(dataRoot, record.ID)) || !exists(dbPath)) {
			return record, false, fmt.Errorf("move %s has neither a staged database nor a completed database swap", record.ID)
		}
		if hasStagedDatabase {
			if exists(dbPath) {
				if err := checkpoint(dbPath); err != nil {
					return record, false, err
				}
				if err := os.Rename(dbPath, PreMoveDatabase(dataRoot, record.ID)); err != nil {
					return record, false, err
				}
			}
			for _, suffix := range []string{"-wal", "-shm"} {
				if err := removeIfExists(dbPath + suffix); err != nil {
					return record, false, err
				}
			}
			if exists(mirrorPath) {
				if err := checkpoint(mirrorPath); err != nil {
					return record, false, err
				}
				if err := os.Rename(mirrorPath, PreMoveMirror(dataRoot, record.ID)); err != nil {
					return record, false, err
				}
			}
			for _, suffix := range []string{"-wal", "-shm"} {
				if err := removeIfExists(mirrorPath + suffix); err != nil {
					return record, false, err
				}
			}
			if hooks.PrepareDatabase != nil {
				ownHome := PreMoveDatabase(dataRoot, record.ID)
				if !exists(ownHome) {
					ownHome = ""
				}
				ownMirror := PreMoveMirror(dataRoot, record.ID)
				if !exists(ownMirror) {
					ownMirror = ""
				}
				if err := hooks.PrepareDatabase(record, ownHome, ownMirror); err != nil {
					return record, false, err
				}
			}
			crashpoint.At("home-move-apply-database")
			if err := os.Rename(staged, dbPath); err != nil {
				return record, false, err
			}
		}
	}
	if incoming := StagedChatLog(dataRoot, record.ID); exists(incoming) {
		if err := swapDatabase(chatLogBeside(dbPath), incoming, filepath.Join(pre, chatlog.FileName)); err != nil {
			return record, false, err
		}
	}
	for _, name := range RewrittenFiles {
		live, kept := filepath.Join(dataRoot, name), filepath.Join(pre, name)
		if !exists(kept) && exists(live) {
			if err := os.MkdirAll(filepath.Dir(kept), 0o700); err != nil {
				return record, false, err
			}
			if err := copyFile(live, kept); err != nil {
				return record, false, err
			}
		}
	}
	if err := enrollment.WriteRecord(dataRoot, record.Enrollment); err != nil {
		return record, false, err
	}
	crashpoint.At("home-move-apply-enrollment")
	machinePath := machineBeside(dbPath)
	movesPlugins := slices.Contains(record.Roots, "plugins") && exists(machinePath)
	recordChanged := false
	if record.Displaced == nil {
		record.Displaced = []string{}
		for _, root := range record.Roots {
			if exists(filepath.Join(dataRoot, root)) {
				record.Displaced = append(record.Displaced, root)
			}
		}
		recordChanged = true
	}
	if movesPlugins && record.DisplacedDisabledPlugins == nil {
		previous, err := readMachineSetting(machinePath, setting.DisabledPlugins.Key)
		if err != nil {
			return record, false, err
		}
		record.DisplacedDisabledPlugins = &previous
		recordChanged = true
	}
	if recordChanged {
		if err := Write(dataRoot, record); err != nil {
			return record, false, err
		}
	}
	crashpoint.At("home-move-apply-files")
	for _, root := range record.Roots {
		live, kept := filepath.Join(dataRoot, root), filepath.Join(pre, "files", root)
		incoming := filepath.Join(StagedFiles(dataRoot, record.ID), root)
		if slices.Contains(record.Displaced, root) && exists(live) && !exists(kept) {
			if err := moveInto(live, kept); err != nil {
				return record, false, err
			}
		}
		if record.Side == SideTo && exists(incoming) {
			if err := moveInto(incoming, live); err != nil {
				return record, false, err
			}
		}
	}
	if movesPlugins {
		next := ""
		if record.Side == SideTo {
			next = record.DisabledPlugins
		}
		if err := writeMachineSetting(machinePath, setting.DisabledPlugins.Key, next); err != nil {
			return record, false, err
		}
	}
	crashpoint.At("home-move-apply-roots")
	if err := removeSnapshots(dataRoot, record.ID); err != nil {
		return record, false, err
	}
	if hooks.BeforeApplied != nil {
		if err := hooks.BeforeApplied(record); err != nil {
			return record, false, err
		}
	}
	record.Step = StepApplied
	return record, true, Write(dataRoot, record)
}

func Rollback(dataRoot, dbPath, id string) (Record, error) {
	record, err := Read(dataRoot, id)
	if err != nil {
		return record, err
	}
	switch record.Step {
	case StepRolledBack:
		return record, nil
	case StepCommitted, StepApplied, StepRollingBack:
	default:
		return record, fmt.Errorf("move %s is %s; only a committed move rolls back", id, record.Step)
	}
	pre, back := preMove(dataRoot, id), rolledBack(dataRoot, id)
	if err := os.MkdirAll(filepath.Join(back, "files"), 0o700); err != nil {
		return record, err
	}
	if kept := PreMoveDatabase(dataRoot, id); exists(kept) {
		if exists(dbPath) {
			if err := checkpoint(dbPath); err != nil {
				return record, err
			}
			if err := os.Rename(dbPath, filepath.Join(back, homeDBName)); err != nil {
				return record, err
			}
		}
		for _, suffix := range []string{"-wal", "-shm"} {
			if err := removeIfExists(dbPath + suffix); err != nil {
				return record, err
			}
		}
		if err := os.Rename(kept, dbPath); err != nil {
			return record, err
		}
	}
	mirrorPath, setAside := mirrorBeside(dbPath), filepath.Join(back, mirrorDBName)
	if kept := PreMoveMirror(dataRoot, id); exists(kept) {
		if err := swapDatabase(mirrorPath, kept, setAside); err != nil {
			return record, err
		}
	} else if record.Side == SideFrom && !exists(StagedMirror(dataRoot, id)) && !exists(setAside) && exists(mirrorPath) {
		if err := checkpoint(mirrorPath); err != nil {
			return record, err
		}
		if err := moveInto(mirrorPath, setAside); err != nil {
			return record, err
		}
		for _, suffix := range []string{"-wal", "-shm"} {
			if err := removeIfExists(mirrorPath + suffix); err != nil {
				return record, err
			}
		}
	}
	crashpoint.At("home-move-rollback-mirror")
	if kept := filepath.Join(pre, chatlog.FileName); exists(kept) {
		if err := swapDatabase(chatLogBeside(dbPath), kept, filepath.Join(back, chatlog.FileName)); err != nil {
			return record, err
		}
	}
	for _, name := range RewrittenFiles {
		if kept := filepath.Join(pre, name); exists(kept) {
			if err := os.Rename(kept, filepath.Join(dataRoot, name)); err != nil {
				return record, err
			}
		}
	}
	for _, root := range record.Roots {
		live, kept := filepath.Join(dataRoot, root), filepath.Join(pre, "files", root)
		switch {
		case slices.Contains(record.Displaced, root) && exists(kept):
			if exists(live) {
				if err := moveInto(live, filepath.Join(back, "files", root)); err != nil {
					return record, err
				}
			}
			if err := moveInto(kept, live); err != nil {
				return record, err
			}
		case !slices.Contains(record.Displaced, root) && record.Side == SideTo && exists(live):
			if err := moveInto(live, filepath.Join(back, "files", root)); err != nil {
				return record, err
			}
		}
	}
	if record.DisplacedDisabledPlugins != nil {
		if machinePath := machineBeside(dbPath); exists(machinePath) {
			if err := writeMachineSetting(machinePath, setting.DisabledPlugins.Key, *record.DisplacedDisabledPlugins); err != nil {
				return record, err
			}
		}
	}
	if err := removeSnapshots(dataRoot, id); err != nil {
		return record, err
	}
	record.Step = StepRolledBack
	return record, Write(dataRoot, record)
}

var MovingRoots = []string{"crew", "attachments", "conversations", "quick-captures", "plugins", "automation/occurrences", "automation/runs", "asks", "cloud_sign_key", "cloud_noise_key", "cloud_home_id", "analytics-secret", "analytics-token", attention.DecisionLogFile}

var RewrittenFiles = []string{enrollment.RecordFileName, NotebookSyncState}

const NotebookSyncState = "notebook-sync/state.json"

var NeverMoves = []string{"daemon-id", "agent-key", "bridge_host_key", "client-token", enrollment.RecordFileName}

func CheckRoots(roots []string) error {
	for _, root := range roots {
		clean := filepath.Clean(root)
		if clean != root || filepath.IsAbs(root) || strings.HasPrefix(root, "..") || !slices.Contains(MovingRoots, root) {
			return fmt.Errorf("a move does not carry %q", root)
		}
		for _, never := range NeverMoves {
			if root == never || strings.HasPrefix(never, root+"/") {
				return fmt.Errorf("a move never carries %s", never)
			}
		}
	}
	return nil
}

func chatLogBeside(dbPath string) string {
	return filepath.Join(filepath.Dir(dbPath), chatlog.FileName)
}

func mirrorBeside(dbPath string) string {
	return filepath.Join(filepath.Dir(dbPath), mirrorDBName)
}

func machineBeside(dbPath string) string {
	return filepath.Join(filepath.Dir(dbPath), machineDBName)
}

func readMachineSetting(path, key string) (string, error) {
	db, err := sql.Open("sqlite3", "file:"+path+"?_busy_timeout=5000")
	if err != nil {
		return "", err
	}
	defer db.Close()
	var value sql.NullString
	err = db.QueryRow(`SELECT value FROM machine_settings WHERE key = ?`, key).Scan(&value)
	if errors.Is(err, sql.ErrNoRows) {
		return "", nil
	}
	if err != nil {
		return "", fmt.Errorf("read %s from %s: %w", key, path, err)
	}
	return value.String, nil
}

func writeMachineSetting(path, key, value string) error {
	db, err := sql.Open("sqlite3", "file:"+path+"?_busy_timeout=5000")
	if err != nil {
		return err
	}
	defer db.Close()
	if value == "" {
		_, err = db.Exec(`DELETE FROM machine_settings WHERE key = ?`, key)
	} else {
		_, err = db.Exec(`INSERT OR REPLACE INTO machine_settings (key, value) VALUES (?, ?)`, key, value)
	}
	if err != nil {
		return fmt.Errorf("write %s to %s: %w", key, path, err)
	}
	return nil
}

func swapDatabase(live, incoming, keep string) error {
	if exists(live) {
		if err := checkpoint(live); err != nil {
			return err
		}
		if err := moveInto(live, keep); err != nil {
			return err
		}
	}
	for _, suffix := range []string{"-wal", "-shm"} {
		if err := removeIfExists(live + suffix); err != nil {
			return err
		}
	}
	return os.Rename(incoming, live)
}

func removeSnapshots(dataRoot, id string) error {
	return errors.Join(removeIfExists(Snapshot(dataRoot, id)), removeIfExists(ChatLogSnapshot(dataRoot, id)))
}

func moveInto(from, to string) error {
	if err := os.MkdirAll(filepath.Dir(to), 0o700); err != nil {
		return err
	}
	return os.Rename(from, to)
}

func checkpoint(path string) error {
	db, err := sql.Open("sqlite3", "file:"+path+"?_busy_timeout=5000")
	if err != nil {
		return err
	}
	defer db.Close()
	var busy, frames, done int
	if err := db.QueryRow("PRAGMA wal_checkpoint(TRUNCATE)").Scan(&busy, &frames, &done); err != nil {
		return fmt.Errorf("checkpoint %s: %w", path, err)
	}
	if busy != 0 {
		return fmt.Errorf("checkpoint %s: the database is in use", path)
	}
	return nil
}

func copyFile(from, to string) error {
	data, err := os.ReadFile(from)
	if err != nil {
		return err
	}
	whole := to + ".tmp"
	if err := os.WriteFile(whole, data, 0o600); err != nil {
		return err
	}
	return os.Rename(whole, to)
}

func removeIfExists(path string) error {
	if err := os.Remove(path); err != nil && !errors.Is(err, os.ErrNotExist) {
		return err
	}
	return nil
}

func exists(path string) bool {
	_, err := os.Lstat(path)
	return err == nil
}

func now() string { return time.Now().UTC().Format(time.RFC3339Nano) }
