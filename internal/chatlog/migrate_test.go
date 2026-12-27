package chatlog_test

import (
	"context"
	"database/sql"
	"os"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/chatlog"
)

func TestOpenRefusesALogANewerBuildMigrated(t *testing.T) {
	path := filepath.Join(t.TempDir(), "chatlog.db")
	log, err := chatlog.Open(path)
	if err != nil {
		t.Fatal(err)
	}
	if err := log.Close(); err != nil {
		t.Fatal(err)
	}
	if log, err = chatlog.Open(path); err != nil {
		t.Fatalf("reopening a log this build migrated: %v", err)
	}
	if err := log.Close(); err != nil {
		t.Fatal(err)
	}
	db, err := sql.Open("sqlite3", path)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := db.Exec(`INSERT INTO schema_migrations (version) VALUES (9007199254740991)`); err != nil {
		t.Fatal(err)
	}
	if err := db.Close(); err != nil {
		t.Fatal(err)
	}
	if _, err := chatlog.Open(path); err == nil || !strings.Contains(err.Error(), "9007199254740991") {
		t.Fatalf("opened a log holding a migration this build does not know: %v", err)
	}
}

// logBefore is a log that holds every migration before targetVersion.
func logBefore(t *testing.T, targetVersion int64) (path string, db *sql.DB) {
	t.Helper()
	path = filepath.Join(t.TempDir(), "chatlog.db")
	db, err := sql.Open("sqlite3", path)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := db.Exec(`CREATE TABLE schema_migrations (version INTEGER PRIMARY KEY)`); err != nil {
		t.Fatal(err)
	}
	files, err := os.ReadDir("migrations")
	if err != nil {
		t.Fatal(err)
	}
	names := make([]string, 0, len(files))
	for _, f := range files {
		if strings.HasSuffix(f.Name(), ".sql") {
			names = append(names, f.Name())
		}
	}
	slices.Sort(names)
	for _, name := range names {
		verStr, _, _ := strings.Cut(name, "_")
		ver, err := strconv.ParseInt(verStr, 10, 64)
		if err != nil {
			t.Fatal(err)
		}
		if ver >= targetVersion {
			continue
		}
		raw, err := os.ReadFile(filepath.Join("migrations", name))
		if err != nil {
			t.Fatal(err)
		}
		if _, err := db.Exec(string(raw)); err != nil {
			t.Fatalf("apply %s: %v", name, err)
		}
		if _, err := db.Exec(`INSERT INTO schema_migrations (version) VALUES (?)`, ver); err != nil {
			t.Fatal(err)
		}
	}
	return path, db
}

func TestDesiredAppliedMigrationBackfillsPreMigrationChats(t *testing.T) {
	path, db := logBefore(t, 1797817781580891)
	if _, err := db.Exec(`INSERT INTO chat (id, position, agent_session, agent_config, journal_host, journal_offset, out_seq, harness, leaving_for)
		VALUES ('settled', 5, 'sess-1', '', 'inc-1/agent-1', 100, 2, 'claude', ''),
		       ('compacted', 6, 'sess-2', '', 'inc-1/agent-2', 120, 2, 'opencode', ''),
		       ('leaving', 4, 'sess-3', '', 'inc-1/agent-3', 80, 1, 'claude', '{"harness":"codex","model":"gpt-6.2-astra","effort":"high"}')`); err != nil {
		t.Fatal(err)
	}
	if _, err := db.Exec(`INSERT INTO entry (chat, seq, id, kind, data, changed) VALUES
		('settled', 1, 'i/1', 'notice', '{"event":"instructions","instructions":2,"at":1}', 1),
		('settled', 2, 'm/1', 'notice', '{"event":"model","model":{"harness":"claude","id":"opus","effort":"high"},"at":2}', 2),
		('compacted', 1, 'i/1', 'notice', '{"event":"instructions","instructions":1,"at":1}', 1),
		('compacted', 2, 'c/1', 'notice', '{"event":"compacted","compaction":{"trigger":"full"},"at":2}', 2),
		('compacted', 3, 'm/1', 'notice', '{"event":"model","model":{"harness":"opencode","id":"m1"},"at":3}', 3),
		('leaving', 1, 'i/1', 'notice', '{"event":"instructions","instructions":3,"at":1}', 1)`); err != nil {
		t.Fatal(err)
	}
	if err := db.Close(); err != nil {
		t.Fatal(err)
	}

	log, err := chatlog.Open(path)
	if err != nil {
		t.Fatal(err)
	}
	defer log.Close()
	ctx := context.Background()

	settled, err := log.Chat("settled").Head(ctx)
	if err != nil {
		t.Fatal(err)
	}
	if settled.Desired != (chatlog.Desired{Harness: "claude", Model: "opus", Effort: "high", InstructionsVersion: 2}) || settled.DesiredGen != 1 {
		t.Fatalf("settled desired = (%+v, gen=%d)", settled.Desired, settled.DesiredGen)
	}
	if settled.Applied != (chatlog.Applied{Agent: "agent-1", Harness: "claude", Model: "opus", Effort: "high", InstructionsVersion: 2, Instructed: true, DesiredGen: 1}) {
		t.Fatalf("settled applied = %+v", settled.Applied)
	}

	compacted, err := log.Chat("compacted").Head(ctx)
	if err != nil {
		t.Fatal(err)
	}
	if compacted.Applied.Instructed || compacted.Applied.InstructionsVersion != 1 {
		t.Fatalf("compacted applied = %+v, want instructed=false version=1", compacted.Applied)
	}

	leaving, err := log.Chat("leaving").Head(ctx)
	if err != nil {
		t.Fatal(err)
	}
	if leaving.Desired != (chatlog.Desired{Harness: "codex", Model: "gpt-6.2-astra", Effort: "high", InstructionsVersion: 3}) {
		t.Fatalf("leaving desired = %+v", leaving.Desired)
	}
}

func TestAChatFromBeforeKnowsWhichInstructionsItsSessionWasOpenedWith(t *testing.T) {
	path, db := logBefore(t, 1797991695810989)
	if _, err := db.Exec(`INSERT INTO chat (id, position, agent_session, agent_config, journal_host, journal_offset, out_seq, applied) VALUES
		('in-session', 1, 's', '', '', 0, 0, '{"harness":"codex","instructions_version":7,"instructed":true,"instructions_in_session":true}'),
		('in-prompt', 1, 's', '', '', 0, 0, '{"harness":"opencode","instructions_version":7,"instructed":true}'),
		('new', 0, '', '', '', 0, 0, '')`); err != nil {
		t.Fatal(err)
	}
	if err := db.Close(); err != nil {
		t.Fatal(err)
	}
	log, err := chatlog.Open(path)
	if err != nil {
		t.Fatal(err)
	}
	defer log.Close()
	for id, want := range map[string]chatlog.Applied{
		"in-session": {Harness: "codex", InstructionsVersion: 7, Instructed: true, InstructionsInSession: true, InstructionsLoaded: 7},
		"in-prompt":  {Harness: "opencode", InstructionsVersion: 7, Instructed: true},
		"new":        {},
	} {
		if head, err := log.Chat(id).Head(context.Background()); err != nil || head.Applied != want {
			t.Fatalf("the chat %s holds %+v (%v), want %+v", id, head.Applied, err, want)
		}
	}
}
