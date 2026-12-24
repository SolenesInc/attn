package enginecompare_test

import (
	"encoding/json"
	"fmt"
	"maps"
	"net"
	"path/filepath"
	"testing"

	"github.com/google/uuid"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func askOverTheSocket(t *testing.T, s *testworld.Stack, request any) map[string]any {
	t.Helper()
	conn, err := net.Dial("unix", filepath.Join(s.Dir, "attn.sock"))
	if err != nil {
		t.Fatal(err)
	}
	defer conn.Close()
	if err := json.NewEncoder(conn).Encode(request); err != nil {
		t.Fatal(err)
	}
	var answer map[string]any
	if err := json.NewDecoder(conn).Decode(&answer); err != nil {
		t.Fatal(err)
	}
	return answer
}

func TestASocketCommandFromATerminalOfAnotherProfileIsRefusedNamingBothProfilesAndNoRefusalCode(t *testing.T) {
	successors(t, func(t *testing.T, binary string) {
		s := testworld.NewStack(t)
		s.Start()
		app := s.App()
		id := uuid.NewString()
		work := act(app, id, protocol.ProfileCreateMessage{Cmd: protocol.CmdProfileCreate, RequestID: id, Name: "Work"}).Profile.ID
		terminal := app.Terminal(s.Spawn(app, shellHarness, s.Path("home")))
		s.Stop()

		s.StartBinary(binary)
		answer := askOverTheSocket(t, s, map[string]any{"cmd": protocol.CmdRunCommand, "command": "agent list", "caller_id": terminal, "profile_id": work})
		home := app.SelectedProfile()
		want := map[string]any{"ok": false, "error": fmt.Sprintf("request targets profile %q; client belongs to profile %q", work, home)}
		if !maps.Equal(answer, want) {
			t.Errorf("a terminal of Home asking for the agents of Work got %v, want %v", answer, want)
		}
	})
}
