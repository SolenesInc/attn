package enginecompare_test

import (
	"bytes"
	"encoding/json"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/google/uuid"
	"github.com/victorarias/attn/internal/config"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestAnAppThatSaysHelloAgainForAnotherProfileStopsGettingTheOldProfilesTerminals(t *testing.T) {
	successors(t, func(t *testing.T, binary string) {
		s := testworld.NewStack(t)
		s.Start()
		id := uuid.NewString()
		work := act(s.App(), id, protocol.ProfileCreateMessage{Cmd: protocol.CmdProfileCreate, RequestID: id, Name: "Work"}).Profile.ID
		s.Stop()

		s.StartBinary(binary)
		app := s.App()
		home := app.SelectedProfile()
		shell := s.Spawn(app, shellHarness, s.Path("shell"))
		terminal := app.Terminal(shell)
		app.TypeLine(shell, "echo before-the-switch")
		app.AwaitScreen(shell, "before-the-switch")

		token, err := os.ReadFile(filepath.Join(s.Dir, config.ClientTokenFile))
		if err != nil {
			t.Fatal(err)
		}
		app.Send(protocol.ClientHelloMessage{Cmd: protocol.CmdClientHello, ClientKind: protocol.ClientKindNativeApp, Version: "protocol-" + protocol.ProtocolVersion, Capabilities: []string{protocol.CapabilityBinaryPtyOutput}, ClientToken: protocol.Ptr(strings.TrimSpace(string(token))), ProfileID: protocol.Ptr(work)})
		app.Sync()
		switched := app.EventCount()

		observer := s.AppOn(home)
		observer.TypeLine(shell, "echo after-the-switch")
		observer.AwaitScreen(shell, "after-the-switch")
		app.Sync()

		if bytes.Contains(app.Screen(shell), []byte("after-the-switch")) {
			t.Errorf("an app now on Work still got the output of the Home shell %s", terminal)
		}
		for _, raw := range app.Log()[switched:] {
			var frame struct {
				Event string `json:"event"`
				ID    string `json:"id"`
			}
			if json.Unmarshal(raw, &frame) == nil && frame.ID == terminal && (frame.Event == protocol.EventPtyOutput || frame.Event == protocol.EventPtyResized) {
				t.Errorf("an app now on Work still got %s for the Home terminal %s", frame.Event, terminal)
			}
		}
	})
}
