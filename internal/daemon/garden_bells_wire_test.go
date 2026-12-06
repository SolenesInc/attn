package daemon_test

import (
	"testing"

	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/protocol"
)

func plantSeedAs(t *testing.T, cli *client.Client, sessionID, title string) string {
	t.Helper()
	planted, err := cli.SeedPlant(protocol.SessionID(sessionID), title, "", "", "")
	if err != nil {
		t.Fatalf("plant %q: %v", title, err)
	}
	return planted.ID
}
