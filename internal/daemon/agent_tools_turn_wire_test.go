package daemon_test

import (
	"encoding/json"
	"testing"

	"github.com/modelcontextprotocol/go-sdk/mcp"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/testworld"
)

type sessionTools struct {
	w       *world
	app     *testworld.Peer
	session string
	agent   agentToolsCaller
	shapes  *toolShapes
}

func newSessionTools(t *testing.T, settings ...string) sessionTools {
	t.Helper()
	w := newWorld(t, fakeagent.Claude)
	app := w.App()
	for _, key := range settings {
		setSetting(t, app, key, "true")
	}
	session := w.Spawn(app, fakeagent.Claude, w.Path("shop"))
	agent := agentToolsCaller{w: w, bearer: terminalCredential(t, w, app.Terminal(session))}
	return sessionTools{w: w, app: app, session: session, agent: agent, shapes: newToolShapes(t, agent, listOfferedTools(t, agent))}
}

func structuredAs(t *testing.T, result *mcp.CallToolResult, into any) {
	t.Helper()
	data, err := json.Marshal(result.StructuredContent)
	if err == nil {
		err = json.Unmarshal(data, into)
	}
	if err != nil {
		t.Fatalf("decoding %s: %v", resultText(result), err)
	}
}
