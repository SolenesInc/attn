package homemove_test

import (
	"database/sql"
	"errors"
	"os"
	"path/filepath"
	"testing"

	_ "github.com/mattn/go-sqlite3"

	"github.com/victorarias/attn/internal/attention"
	"github.com/victorarias/attn/internal/enrollment"
	"github.com/victorarias/attn/internal/homemove"
)

func TestApplyCheckpointsWALBeforePrepareDatabaseAndRunsHooksBeforeStepApplied(t *testing.T) {
	dataRoot := t.TempDir()
	dbPath := filepath.Join(dataRoot, "attn.db")

	// Create a WAL-mode database and simulate an unclean shutdown with un-checkpointed WAL frames.
	srcDir := t.TempDir()
	srcDB := filepath.Join(srcDir, "attn.db")
	db, err := sql.Open("sqlite3", "file:"+srcDB+"?_journal_mode=WAL")
	if err != nil {
		t.Fatal(err)
	}
	if _, err := db.Exec(`PRAGMA wal_autocheckpoint = 0; CREATE TABLE notes (v TEXT); INSERT INTO notes (v) VALUES ('uncheckpointed-wal-row');`); err != nil {
		db.Close()
		t.Fatal(err)
	}
	// Copy db + wal while still open so the target dbPath has an un-checkpointed WAL on disk without an active writer.
	for _, suffix := range []string{"", "-wal"} {
		data, err := os.ReadFile(srcDB + suffix)
		if err != nil {
			db.Close()
			t.Fatalf("read %s: %v", srcDB+suffix, err)
		}
		if err := os.WriteFile(dbPath+suffix, data, 0o600); err != nil {
			db.Close()
			t.Fatalf("write %s: %v", dbPath+suffix, err)
		}
	}
	db.Close()

	moveID := "m-waltest"
	record := homemove.Record{
		ID:     moveID,
		Side:   homemove.SideTo,
		HomeID: "home-1",
		Step:   homemove.StepCommitted,
		Roots:  []string{attention.DecisionLogFile},
		Enrollment: enrollment.Record{
			Role:         enrollment.RoleHome,
			HomeID:       "home-1",
			HomeDaemonID: "daemon-to",
			MachineID:    "machine-to",
		},
	}
	if err := homemove.Write(dataRoot, record); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(homemove.StagedDatabase(dataRoot, moveID), []byte("staged-db"), 0o600); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(homemove.Snapshot(dataRoot, moveID), []byte("plaintext-secret-snapshot"), 0o600); err != nil {
		t.Fatal(err)
	}
	stagedLog := filepath.Join(homemove.StagedFiles(dataRoot, moveID), attention.DecisionLogFile)
	if err := os.MkdirAll(filepath.Dir(stagedLog), 0o700); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(stagedLog, []byte("{\"kind\":\"verdict\"}\n"), 0o600); err != nil {
		t.Fatal(err)
	}

	var readFromOwn string
	beforeAppliedCalls := 0
	failHook := errors.New("notebook copy failed")

	// First attempt: PrepareDatabase opens ownDB with mode=ro and must see the WAL row;
	// BeforeApplied fails, so StepApplied must NOT be persisted yet.
	_, applied, err := homemove.Apply(dataRoot, dbPath, homemove.ApplyHooks{
		PrepareDatabase: func(_ homemove.Record, ownDB string) error {
			ro, err := sql.Open("sqlite3", "file:"+ownDB+"?mode=ro")
			if err != nil {
				return err
			}
			defer ro.Close()
			return ro.QueryRow(`SELECT v FROM notes`).Scan(&readFromOwn)
		},
		BeforeApplied: func(_ homemove.Record) error {
			beforeAppliedCalls++
			if beforeAppliedCalls == 1 {
				return failHook
			}
			return nil
		},
	})
	if !errors.Is(err, failHook) || applied {
		t.Fatalf("first Apply = applied:%v err:%v, want %v", applied, err, failHook)
	}
	if readFromOwn != "uncheckpointed-wal-row" {
		t.Fatalf("PrepareDatabase read %q from mode=ro ownDB, want %q", readFromOwn, "uncheckpointed-wal-row")
	}
	mid, err := homemove.Read(dataRoot, moveID)
	if err != nil {
		t.Fatal(err)
	}
	if mid.Step != homemove.StepCommitted {
		t.Fatalf("step after failed BeforeApplied = %s, want %s", mid.Step, homemove.StepCommitted)
	}

	// Second attempt succeeds, removes snapshot.db, moves attention-decisions.jsonl, and persists StepApplied.
	got, applied, err := homemove.Apply(dataRoot, dbPath, homemove.ApplyHooks{
		BeforeApplied: func(_ homemove.Record) error {
			beforeAppliedCalls++
			return nil
		},
	})
	if err != nil || !applied || got.Step != homemove.StepApplied {
		t.Fatalf("second Apply = %+v applied:%v err:%v, want StepApplied", got, applied, err)
	}
	if beforeAppliedCalls != 2 {
		t.Fatalf("BeforeApplied called %d times, want 2", beforeAppliedCalls)
	}
	if _, err := os.Stat(homemove.Snapshot(dataRoot, moveID)); !errors.Is(err, os.ErrNotExist) {
		t.Fatalf("snapshot.db still present after Apply: %v", err)
	}
	if content, err := os.ReadFile(filepath.Join(dataRoot, attention.DecisionLogFile)); err != nil || string(content) != "{\"kind\":\"verdict\"}\n" {
		t.Fatalf("attention-decisions.jsonl after Apply = %q, %v", string(content), err)
	}
}

func TestAbortAllowsCommittingAndRollbackRemovesSnapshot(t *testing.T) {
	dataRoot := t.TempDir()
	dbPath := filepath.Join(dataRoot, "attn.db")

	for _, step := range []homemove.Step{homemove.StepStaged, homemove.StepCommitting, homemove.StepAborted} {
		id := "m-abort-" + string(step)
		if err := homemove.Write(dataRoot, homemove.Record{ID: id, Side: homemove.SideFrom, Step: step}); err != nil {
			t.Fatal(err)
		}
		if err := homemove.Abort(dataRoot, id); err != nil {
			t.Fatalf("Abort(%s): %v", step, err)
		}
		if _, err := os.Stat(homemove.Dir(dataRoot, id)); !errors.Is(err, os.ErrNotExist) {
			t.Fatalf("move dir for %s still exists after Abort: %v", step, err)
		}
	}

	committedID := "m-committed"
	if err := homemove.Write(dataRoot, homemove.Record{ID: committedID, Side: homemove.SideTo, Step: homemove.StepCommitted}); err != nil {
		t.Fatal(err)
	}
	if err := homemove.Abort(dataRoot, committedID); err == nil {
		t.Fatalf("Abort(StepCommitted) succeeded, want refusal")
	}

	if err := os.WriteFile(homemove.Snapshot(dataRoot, committedID), []byte("secret-snapshot"), 0o600); err != nil {
		t.Fatal(err)
	}
	got, err := homemove.Rollback(dataRoot, dbPath, committedID)
	if err != nil || got.Step != homemove.StepRolledBack {
		t.Fatalf("Rollback = %+v, %v", got, err)
	}
	if _, err := os.Stat(homemove.Snapshot(dataRoot, committedID)); !errors.Is(err, os.ErrNotExist) {
		t.Fatalf("snapshot.db still exists after Rollback: %v", err)
	}
}
