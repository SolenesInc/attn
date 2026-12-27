package homemove

import (
	"encoding/json"
	"fmt"
	"os"
	"path/filepath"
	"time"

	_ "github.com/mattn/go-sqlite3"

	"github.com/victorarias/attn/internal/enrollment"
	"github.com/victorarias/attn/internal/protocol"
)

const DirName = "home-move"

type Side string

const (
	SideFrom Side = "from"
)

type Step string

const (
	StepRolledBack Step = "rolled-back"
	// StepCommitting is the old home's step from asking the target to commit until it commits itself.
	StepCommitting Step = "committing"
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
	homeDBName = "home.db"
)

func Dir(dataRoot, id string) string { return filepath.Join(dataRoot, DirName, id) }

func preMove(dataRoot, id string) string { return filepath.Join(Dir(dataRoot, id), "pre-move") }

func PreMoveDatabase(dataRoot, id string) string {
	return filepath.Join(preMove(dataRoot, id), homeDBName)
}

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

func now() string { return time.Now().UTC().Format(time.RFC3339Nano) }
