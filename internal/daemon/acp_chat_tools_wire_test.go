package daemon_test

import (
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
)

const acpNew = "session/new"

func attnServerOf(t *testing.T, read fakeagent.ACPRead) fakeagent.ACPServer {
	t.Helper()
	if len(read.Servers) != 1 || read.Servers[0].Name != "attn" || read.Servers[0].Type != "http" || !strings.HasPrefix(read.Servers[0].Authorization, "Bearer ") {
		t.Fatalf("%s named the MCP servers %+v, want attn's alone, over HTTP with a bearer credential", read.Method, read.Servers)
	}
	return read.Servers[0]
}

func bearerOf(server fakeagent.ACPServer) string {
	return strings.TrimPrefix(server.Authorization, "Bearer ")
}

func TestAChatOverACPCallsAttnsToolsAsItsOwnSessionWithACredentialForItAlone(t *testing.T) {
	for _, h := range []fakeagent.Harness{fakeagent.ClaudeChat, fakeagent.CodexChat} {
		t.Run(string(h), func(t *testing.T) {
			w := newWorld(t, h)
			app, cli := w.App(), w.Client()

			first := acpChat(t, w, app, h, "presence")
			opened := w.AwaitACPRead(acpNew)
			firstTools := attnServerOf(t, opened)
			if !strings.Contains(opened.Instructions, "attn_record") {
				t.Fatalf("session/new appended the instructions %q, want attn's launch instructions, which teach its tools", opened.Instructions)
			}
			rows := idleRows(t, app, first, 0)
			if answer := rows[len(rows)-1].Text; !strings.Contains(answer, first) {
				t.Fatalf("the chat's presence call answered %q, want it to name the chat's session %s", answer, first)
			}

			mark := len(app.Log())
			second := acpChat(t, w, app, h, "presence")
			secondTools := attnServerOf(t, w.AwaitACPRead(acpNew))
			rows = idleRows(t, app, second, mark)
			if answer := rows[len(rows)-1].Text; !strings.Contains(answer, second) || strings.Contains(answer, first) {
				t.Fatalf("the second chat's presence call answered %q, want it to name %s alone", answer, second)
			}

			forged := strings.Replace(bearerOf(secondTools), second, first, 1)
			if _, err := (agentToolsCaller{w: w, bearer: forged, endpoint: secondTools.URL}).connect(t); err == nil || !strings.Contains(err.Error(), "Unauthorized") {
				t.Errorf("the second chat's credential renamed to the first chat connected with %v, want 401 Unauthorized", err)
			}

			closeSession(t, cli, first, "done")
			awaitClosed(app, first)
			if _, err := (agentToolsCaller{w: w, bearer: bearerOf(firstTools), endpoint: firstTools.URL}).connect(t); err == nil || !strings.Contains(err.Error(), "Unauthorized") {
				t.Errorf("the closed chat's credential connected with %v, want 401 Unauthorized", err)
			}
			if _, err := (agentToolsCaller{w: w, bearer: bearerOf(secondTools), endpoint: secondTools.URL}).connect(t); err != nil {
				t.Fatalf("the open chat's credential was refused: %v", err)
			}
		})
	}
}
