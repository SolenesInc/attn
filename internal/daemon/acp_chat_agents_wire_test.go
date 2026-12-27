package daemon_test

import (
	"slices"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func sendToChat(t *testing.T, app *testworld.Peer, session, request, text string) int {
	t.Helper()
	mark := len(app.Log())
	requireTalked(t, request, talkToChat(app, request, protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: request, SessionID: protocol.SessionID(session), Text: text}))
	return mark
}

const agyToolsPrompt = "Call these MCP tools once each, in this order: attn_record of the server attn with the script return presence(), skill of attn with the command seed_note, ask of attn with the markdown Test note, attn_do of attn with the script return presence(), and ask of the server other. Then reply with one word: done"

// The fake plays agy.journal, attn's own journal of live agy chats. 1.5.24: a reply, a call agy asks permission for
// with a string id, a background command stopped while agy holds the turn open, and the words sent after the stop.
// 1.5.25: a turn in which agy asks permission for each MCP call, three of attn's approved tools first. 1.5.27, against
// a local stand-in for its model: the same calls through call_mcp_tool.
func TestAnAgyChatStoppedWhileItsCommandRunsTakesTheNextWordsAndAsksAboutNoApprovedAttnTool(t *testing.T) {
	w := newWorld(t, fakeagent.Agy)
	app := w.App()
	session := acpChat(t, w, app, fakeagent.Agy, "Reply with exactly one word: hello")
	opened := w.AwaitACPRead(acpResume)
	attnServerOf(t, opened)
	if !strings.Contains(opened.Instructions, "attn_record") {
		t.Fatalf("session/resume gave agy the instructions %q under _meta, want attn's launch instructions", opened.Instructions)
	}
	if got, want := strings.Join(rowTexts(idleRows(t, app, session, 0)), " | "), "user: Reply with exactly one word: hello | assistant: hello"; got != want {
		t.Fatalf("the chat's rows are %q, want %q", got, want)
	}

	setPermissionMode(t, app, session, protocol.ChatPermissionModeAcceptEdits)
	screen := watchChat(t, app, session, "screen-"+session, nil)
	mark := sendToChat(t, app, session, "words-1", "List the files in this folder.")
	asking := screen.awaitRow(func(r chatRow) bool { return r.Approval != nil && r.Approval.State == "waiting" })
	if asking.Approval.Command != "ls -la /tmp/agyc25-scratch" || asking.Summary != "List files in workspace" {
		t.Fatalf("the call agy asks about shows the command %q under %q, want agy's command as the card's command, under what agy said it does", asking.Approval.Command, asking.Summary)
	}
	allowTheWaitingCall(t, app, screen, session)
	rows := turnRows(t, app, session, mark)
	if call := rows[len(rows)-2]; call.Tag != "call" || call.Status != "done" || !strings.Contains(rows[len(rows)-1].Text, "a.txt") {
		t.Fatalf("after the call agy asked permission for, the rows are %+v, want the call done and its answer", rows)
	}

	running := sendToChat(t, app, session, "words-2", "Start the shell command sleep 20; echo finished in the background, and end your turn right away without waiting for it.")
	allowTheWaitingCall(t, app, screen, session)
	screen.awaitRow(func(r chatRow) bool { return strings.HasPrefix(r.Text, "Started") })
	requireTalked(t, "stop", talkToChat(app, "stop-1", protocol.ChatStopMessage{Cmd: protocol.CmdChatStop, RequestID: "stop-1", SessionID: protocol.SessionID(session)}))
	if got := w.AwaitACPRead("session/cancel").Method; got != "session/cancel" {
		t.Fatalf("the stop sent %q", got)
	}
	turnEnded(app, session, running)

	mark = sendToChat(t, app, session, "words-3", "Reply with exactly one word: done")
	rows = turnRows(t, app, session, mark)
	var calls []chatRow
	for _, r := range rows {
		if r.Tag == "call" {
			calls = append(calls, r)
		}
	}
	if got := rows[len(rows)-1].Text; got != "done" || len(calls) != 2 || calls[1].Status != "failed" {
		t.Fatalf("after the stop the rows are %q with calls %+v, want the stopped command failed once and the next words answered", rowTexts(rows), calls)
	}

	mark = sendToChat(t, app, session, "words-4", agyToolsPrompt)
	for _, want := range []string{"attn_do", "Run mcp_other_ask"} {
		if asked := allowTheWaitingCall(t, app, screen, session); asked.Summary != want {
			t.Fatalf("agy's call %q waits on a card, want the next card for %q", asked.Summary, want)
		}
	}
	if rows = turnRows(t, app, session, mark); rows[len(rows)-1].Text != "done" {
		t.Fatalf("after its calls agy's chat ends with %+v, want its answer", rows[len(rows)-1])
	}

	mark = sendToChat(t, app, session, "words-5", "Call these MCP tools once each")
	for _, want := range []string{"attn_do", "ask"} {
		if asked := allowTheWaitingCall(t, app, screen, session); asked.Summary != want {
			t.Fatalf("agy 1.5.27's call %q waits on a card, want the next card for %q", asked.Summary, want)
		}
	}
	if rows = turnRows(t, app, session, mark); rows[len(rows)-1].Text != "Local response." {
		t.Fatalf("after 1.5.27's calls agy's chat ends with %+v, want its answer", rows[len(rows)-1])
	}
}

// The fake answers initialize and session/new with opencode.journal, OpenCode 2.4.5 with no sign-in, and each prompt
// as the scripted agent does.
func TestAnOpenCodeChatGetsAttnsToolsOverHTTPAndAttnsInstructionsInFrontOfItsFirstPromptOnly(t *testing.T) {
	w := newWorld(t, fakeagent.OpenCode)
	app := w.App()
	session := acpChat(t, w, app, fakeagent.OpenCode, "")
	opened := w.AwaitACPRead(acpNew)
	attnServerOf(t, opened)
	if opened.Instructions != "" {
		t.Fatalf("session/new gave OpenCode the instructions %q, which it states no way to take", opened.Instructions)
	}
	if rows := idleRows(t, app, session, 0); len(rows) != 0 {
		t.Fatalf("a chat opened with no words shows %q", rowTexts(rows))
	}

	held, release := acpChatFake(fakeagent.OpenCode).held(t)
	turns := sendToChat(t, app, session, "words-1", held)
	if first := w.AwaitACPRead(acpPrompt).Text; !strings.Contains(first, "attn_record") || !strings.HasSuffix(first, held) {
		t.Fatalf("OpenCode's first prompt is %q, want attn's launch instructions in front of the words", first)
	}
	requireTalked(t, "a send queued behind the first", talkToChat(app, "words-2", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-2", SessionID: protocol.SessionID(session), Text: "again", AfterTurn: protocol.Ptr(true)}))
	release()
	if next := w.AwaitACPRead(acpPrompt).Text; next != "again" {
		t.Fatalf("OpenCode's second prompt, queued behind its first, is %q, want the words alone, since its session took the instructions", next)
	}
	turnEnded(app, session, turns)
	mark := sendToChat(t, app, session, "words-3", "last")
	if next := w.AwaitACPRead(acpPrompt).Text; next != "last" {
		t.Fatalf("OpenCode's third prompt is %q, want the words alone", next)
	}
	if got, want := strings.Join(rowTexts(turnRows(t, app, session, mark)), " | "), "user: "+held+" | assistant: before the gate | call:  | assistant: after the gate | user: again | assistant: you said: again | user: last | assistant: you said: last"; got != want {
		t.Fatalf("the chat's rows are %q, want %q without attn's instructions", got, want)
	}
}

// The fake pi-acp runs attn's own launcher, and the fake pi loads attn's own extension from it.
func TestAPiChatTakesAttnsMapInItsSystemPromptAndAChangedMapReachesItOpenWithoutTouchingItsPrompts(t *testing.T) {
	w := newWorld(t, fakeagent.Pi)
	w.SignInToACP(fakeagent.PiACPAgentName)
	app := w.App()
	session := acpChat(t, w, app, fakeagent.Pi, "hello")
	opened := w.AwaitACPRead(acpNew)
	if server := attnServerOf(t, opened); !strings.HasSuffix(server.URL, "/mcp?map=launch") {
		t.Errorf("Pi runs attn's server at %s, want the address that leaves the map to Pi's system prompt", server.URL)
	}
	if !strings.HasPrefix(opened.Instructions, "USER_APPEND_SYSTEM") || !strings.Contains(opened.Instructions, "seed_show") || strings.Contains(opened.Instructions, "bot_new") {
		t.Fatalf("Pi's system prompt gained %q, want the user's own APPEND_SYSTEM.md, then attn's map of its tools without the bots, which are off", opened.Instructions)
	}
	if first := w.AwaitACPRead(acpPrompt).Text; first != "hello" {
		t.Fatalf("Pi's first prompt is %q, want the words alone", first)
	}
	idleRows(t, app, session, 0)

	turnBotsOn(t, app)
	sendToChat(t, app, session, "words-1", "and now?")
	if resumed := w.AwaitACPRead("session/load"); resumed.Session != opened.Session || !strings.Contains(resumed.Instructions, "bot_new") {
		t.Fatalf("with bots on, Pi came back to session %q with %q, want %q with a map that names them", resumed.Session, resumed.Instructions, opened.Session)
	}
	if next := w.AwaitACPRead(acpPrompt).Text; next != "and now?" {
		t.Fatalf("Pi's prompt after its map changed is %q, want the words alone", next)
	}
}

// Signed out, the fake Pi refuses session/new with Authentication required, as pi-acp 0.0.35 does.
func TestAPiChatWithNoSignInEndsItsFirstRunWithWhatPiAsks(t *testing.T) {
	w := newWorld(t, fakeagent.Pi)
	app := w.App()
	session := acpChat(t, w, app, fakeagent.Pi, "Reply with exactly one word: hello")
	w.AwaitACPRead(acpNew)
	rows := idleRows(t, app, session, 0)
	if len(rows) != 2 || rows[1].Tag != "end" || rows[1].Outcome != "failed" || !strings.Contains(protocol.Deref(rows[1].failed().Details), "Authentication required") {
		t.Fatalf("the chat's rows are %+v, want the words and a failed end that says pi needs a sign-in", rows)
	}
}

// pi.journal recorded pi-acp 0.0.36 failing the prompt with OpenAI's refusal of openai/gpt-5.5, pi's starting model,
// on a ChatGPT sign-in.
func TestAPiTurnThatPiEndsWithAnErrorFailsWithPisMessage(t *testing.T) {
	w := newWorld(t, fakeagent.Pi)
	w.SignInToACP(fakeagent.PiACPAgentName)
	app := w.App()
	session := acpChat(t, w, app, fakeagent.Pi, fakeagent.RecordedPrompt)
	rows := idleRows(t, app, session, 0)
	if len(rows) != 2 || rows[1].Tag != "end" || rows[1].Outcome != "failed" || !strings.Contains(protocol.Deref(rows[1].failed().Details), "The 'gpt-5.5' model is not supported when using Codex with a ChatGPT account.") || rows[1].failed().Kind != protocol.ChatFailureKindUnknown {
		t.Fatalf("the chat's rows are %+v, want the words and a failed run that says why OpenAI refused the model", rows)
	}
}

// The fake answers session/new as pi.journal recorded pi-acp 0.0.36 signed in to OpenAI: pi's models under model and
// its thinking levels under thought_level, and each switch with the thinking levels pi offered on that model.
func TestASignedInPiChatOffersPisModelsAndEffortsAndRunsItsNextTurnOnThePick(t *testing.T) {
	w := newWorld(t, fakeagent.Pi)
	w.SignInToACP(fakeagent.PiACPAgentName)
	app := w.App()
	session := acpChat(t, w, app, fakeagent.Pi, "")
	testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })

	models := harnessCatalog(app, string(fakeagent.Pi), protocol.SessionKindChat, true)
	sol := slices.IndexFunc(models.Models, func(m protocol.HarnessModel) bool { return m.ID == "openai/gpt-6.2-sol" })
	if !models.Success || sol < 0 || !slices.Equal(models.Models[sol].EffortLevels, []string{"low", "medium", "high", "xhigh", "max"}) {
		t.Fatalf("Pi's models answered %+v; want openai/gpt-6.2-sol among them with pi's thinking levels", models)
	}
	w.DropACPReads(acpSetConfig)

	requireTalked(t, "pick Sol at low", pickModel(t, app, session, "model-1", "openai/gpt-6.2-sol", "low"))
	sending := sendToChat(t, app, session, "words-1", "model")
	for _, want := range []string{"model=openai/gpt-6.2-sol", "thought_level=low"} {
		if got := w.AwaitACPRead(acpSetConfig).Text; got != want {
			t.Fatalf("pi was set %q, want %q before the turn", got, want)
		}
	}
	if rows := rowTexts(turnRows(t, app, session, sending)); rows[len(rows)-1] != "assistant: on openai/gpt-6.2-sol at low" {
		t.Fatalf("the chat's rows are %q, want the turn on openai/gpt-6.2-sol at low", rows)
	}
}

// Each ACP chat harness's fake answers a switch to a model with the thought_level its agent answered for that model in
// the sweeps on seed s-w2xhhp. Codex's fake lists three models its sweep never reached and refuses a switch to them.
func TestEachChatModelOffersTheEffortsItsAgentOffersOnIt(t *testing.T) {
	w := newWorld(t, fakeagent.Agy, fakeagent.Pi)
	w.SignInToACP(fakeagent.PiACPAgentName)
	app := w.App()
	for _, tc := range []struct {
		harness, agent, starting, effort string
		has                              map[string][]string
		unknown                          []string
	}{
		{"codex", fakeagent.CodexACPAgentName, "gpt-6.2-sol", "low", map[string][]string{"gpt-6-luna": {"low", "medium", "high", "xhigh", "max"}, "gpt-6.2-astra": {"low", "medium", "high", "xhigh", "max", "ultra"}}, []string{"gpt-5.6-sol", "gpt-5.6-terra", "gpt-5.5"}},
		{"pi", fakeagent.PiACPAgentName, "openai/gpt-5.5", "medium", map[string][]string{"openai/gpt-4o": {"off"}, "openai/o3": {"low", "medium", "high"}, "openai/gpt-6.2-sol": {"low", "medium", "high", "xhigh", "max"}}, nil},
		{"agy", "agy", "gemini-4-neon", "high", map[string][]string{"gemini-4-carbon": {"low", "medium", "high"}, "gemini-4-hydrogen": {"low", "medium", "high", "xhigh"}, "gemini-pro-orchestrator": {}}, nil},
	} {
		t.Run(tc.harness, func(t *testing.T) {
			catalog := harnessCatalog(app, tc.harness, protocol.SessionKindChat, true)
			if !catalog.Success || len(catalog.Models) == 0 {
				t.Fatalf("%s's models answered %+v", tc.harness, catalog)
			}
			swept := fakeagent.SweptEfforts(tc.agent)
			for model, levels := range tc.has {
				if !slices.Equal(swept[model], levels) {
					t.Fatalf("the sweep has %s offering %q, the test expects %q", model, swept[model], levels)
				}
			}
			var defaults []string
			for _, m := range catalog.Models {
				levels, known := swept[m.ID]
				support := protocol.ModelCapabilitySupportUnknown
				switch {
				case known && len(levels) > 0:
					support = protocol.ModelCapabilitySupportSupported
				case known:
					support = protocol.ModelCapabilitySupportUnsupported
				}
				if m.EffortSupport != support || !slices.Equal(m.EffortLevels, levels) {
					t.Errorf("%s offers %q (%s), want %q (%s), as its agent offered on it", m.ID, m.EffortLevels, m.EffortSupport, levels, support)
				}
				if slices.Contains(tc.unknown, m.ID) == known {
					t.Errorf("%s is known %v to the sweep, want unknown only for %q", m.ID, known, tc.unknown)
				}
				if m.DefaultEffort != nil {
					defaults = append(defaults, m.ID+" at "+*m.DefaultEffort)
				}
			}
			if want := []string{tc.starting + " at " + tc.effort}; !slices.Equal(defaults, want) {
				t.Fatalf("the models with a default effort are %q, want only the starting model, %q", defaults, want)
			}
		})
	}
}
