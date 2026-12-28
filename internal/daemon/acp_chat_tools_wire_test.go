package daemon_test

import (
	"slices"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
)

const (
	acpNew    = "session/new"
	acpResume = "session/resume"
)

// awaitChatOpened is the next session that an agent opened for a chat, past those that only ask a harness for its models.
func awaitChatOpened(w *world) fakeagent.ACPRead {
	w.T.Helper()
	for {
		opened := w.AwaitACPRead(acpNew)
		if slices.ContainsFunc(opened.Servers, func(s fakeagent.ACPServer) bool { return s.Name == "attn" }) {
			return opened
		}
	}
}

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
	for _, h := range []fakeagent.Harness{fakeagent.Codex, fakeagent.Pi} {
		t.Run(string(h), func(t *testing.T) {
			w := newWorld(t, h)
			if h == fakeagent.Pi {
				w.SignInToACP(fakeagent.PiACPAgentName)
			}
			app, cli := w.App(), w.Client()

			first := acpChat(t, w, app, h, "presence")
			opened := w.AwaitACPRead(acpNew)
			firstTools := attnServerOf(t, opened)
			intentMap := intentMapServedTo(t, agentToolsCaller{w: w, bearer: bearerOf(firstTools)})
			if strings.Count(opened.Instructions, intentMap) != 1 || !strings.Contains(opened.Instructions, "attn_record") {
				t.Fatalf("session/new appended the instructions %q, want attn's launch instructions, with its intent map once", opened.Instructions)
			}
			if client, err := (agentToolsCaller{w: w, bearer: bearerOf(firstTools), endpoint: firstTools.URL}).connect(t); err != nil || client.InitializeResult().Instructions != "" {
				t.Errorf("the server at %s answered %v or repeats the intent map the launch carries", firstTools.URL, err)
			}
			rows := idleRows(t, app, first, 0)
			if answer := rows[len(rows)-1].Text; !strings.Contains(answer, first) {
				t.Fatalf("the chat's presence call answered %q, want it to name the chat's session %s", answer, first)
			}

			mark := len(app.Log())
			second := acpChat(t, w, app, h, "presence")
			secondTools := attnServerOf(t, w.AwaitACPRead(acpNew))
			rows = turnRows(t, app, second, mark)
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

func servedInstructions(t *testing.T, w *world, server fakeagent.ACPServer, endpoint string) string {
	t.Helper()
	client, err := agentToolsCaller{w: w, bearer: bearerOf(server), endpoint: endpoint}.connect(t)
	if err != nil {
		t.Fatal(err)
	}
	return client.InitializeResult().Instructions
}

func TestAnAgyChatKeepsOneCurrentMapInItsLaunchAcrossASettingChange(t *testing.T) {
	w := newWorld(t, fakeagent.Agy)
	app := w.App()
	setSetting(t, app, "artifacts_enabled", "true")
	session := acpChat(t, w, app, fakeagent.Agy, "Reply with exactly one word: hello")

	kept := w.AwaitACPRead(acpNew)
	if kept.Instructions != "" || len(kept.Servers) != 0 {
		t.Fatalf("session/new gave agy the instructions %q and servers %+v, want neither: agy keeps them beside every later launch", kept.Instructions, kept.Servers)
	}
	requireLaunch := func() string {
		t.Helper()
		opened := w.AwaitACPRead(acpResume)
		server := attnServerOf(t, opened)
		theMap := servedInstructions(t, w, server, "")
		if !strings.Contains(theMap, "seed_show") {
			t.Fatalf("the default endpoint serves %q, want the map", theMap)
		}
		if got := strings.Count(opened.Instructions, theMap); got != 1 {
			t.Fatalf("agy's launch carries the current map %d times, want once:\n%s", got, opened.Instructions)
		}
		if served := servedInstructions(t, w, server, server.URL); served != "" {
			t.Fatalf("the server of an agent whose launch carries the map also says %q", served)
		}
		return theMap
	}
	before := requireLaunch()
	if prompt := w.AwaitACPRead(acpPrompt).Text; prompt != "Reply with exactly one word: hello" {
		t.Fatalf("agy's first prompt is %q, want the user's words alone", prompt)
	}
	idleRows(t, app, session, 0)

	setSetting(t, app, "artifacts_enabled", "false")
	mark := sendToChat(t, app, session, "words-1", "Reply with exactly one word: hello")
	if after := requireLaunch(); after == before {
		t.Fatal("the map is the same with artifacts off")
	}
	if rows := turnRows(t, app, session, mark); rows[len(rows)-1].Text != "hello" {
		t.Fatalf("after the setting change agy's chat ends with %+v, want its answer", rows[len(rows)-1])
	}
}

func TestAnOpenCodeChatGetsTheMapFromItsServerAlone(t *testing.T) {
	w := newWorld(t, fakeagent.OpenCode)
	app := w.App()
	session := acpChat(t, w, app, fakeagent.OpenCode, "hello")
	opened := awaitChatOpened(w)
	launched := opened.Instructions + w.AwaitACPRead(acpPrompt).Text
	idleRows(t, app, session, 0)

	server := attnServerOf(t, opened)
	theMap := servedInstructions(t, w, server, "")
	if !strings.Contains(theMap, "seed_show") || servedInstructions(t, w, server, server.URL) != theMap {
		t.Fatalf("OpenCode's server does not serve the whole map:\n%s", theMap)
	}
	if strings.Contains(launched, theMap) {
		t.Fatalf("OpenCode's launch carries a second copy of the map:\n%s", launched)
	}
}
