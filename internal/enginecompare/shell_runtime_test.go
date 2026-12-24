package enginecompare_test

import (
	"database/sql"
	"path/filepath"
	"testing"

	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestAShellIsLastSeenAndAskedOfAModelWhenItStartedEvenAfterItGoesToWork(t *testing.T) {
	successors(t, func(t *testing.T, binary string) {
		s := testworld.NewStack(t)
		s.Start()
		s.Stop()

		s.StartBinary(binary)
		app := s.App()
		shell := s.Spawn(app, shellHarness, s.Path("shell"))
		started := testworld.AwaitSession(app, shell, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
		app.TypeLine(shell, "cat")
		working := testworld.AwaitSession(app, shell, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })
		if working.LastSeen != started.LastSeen || protocol.Deref(working.LastModelRequestAt) != started.LastSeen {
			t.Errorf("a working shell is last seen at %s and asked of a model at %s, want both at its start, %s", working.LastSeen, protocol.Deref(working.LastModelRequestAt), started.LastSeen)
		}
		var request sql.NullString
		var seen string
		db := open(t, "file:"+filepath.Join(s.Dir, "home.db")+"?mode=ro")
		if err := db.QueryRow("SELECT last_model_request_at, last_seen FROM session_runtime WHERE session_id = ?", shell).Scan(&request, &seen); err != nil {
			t.Fatal(err)
		}
		if request.String != started.LastSeen || seen != started.LastSeen {
			t.Errorf("the stored shell is last seen at %s and asked of a model at %v, want both at its start, %s", seen, request, started.LastSeen)
		}
	})
}
