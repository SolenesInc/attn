package daemon_test

import (
	"os"
	"path/filepath"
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

// The fake plays agy.journal, attn's own journal of a live agy 1.5.24 chat: a reply, a call agy asks permission for
// with a string id, a background command stopped while agy holds the turn open, and the words sent after the stop.
func TestAnAgyChatStoppedWhileItsCommandRunsTakesTheNextWords(t *testing.T) {
	w := newWorld(t, fakeagent.Agy)
	app := w.App()
	session := acpChat(t, w, app, fakeagent.Agy, "Reply with exactly one word: hello")
	opened := w.AwaitACPRead(acpNew)
	attnServerOf(t, opened)
	if !strings.Contains(opened.Instructions, "attn_record") {
		t.Fatalf("session/new gave agy the instructions %q under _meta, want attn's launch instructions", opened.Instructions)
	}
	if got, want := strings.Join(rowTexts(idleRows(t, app, session, 0)), " | "), "user: Reply with exactly one word: hello | assistant: hello"; got != want {
		t.Fatalf("the chat's rows are %q, want %q", got, want)
	}

	mark := sendToChat(t, app, session, "words-1", "List the files in this folder.")
	rows := turnRows(t, app, session, mark)
	if call := rows[len(rows)-2]; call.Tag != "call" || call.Status != "done" || !strings.Contains(rows[len(rows)-1].Text, "a.txt") {
		t.Fatalf("after the call agy asked permission for, the rows are %+v, want the call done and its answer", rows)
	}

	running := sendToChat(t, app, session, "words-2", "Start the shell command sleep 20; echo finished in the background, and end your turn right away without waiting for it.")
	watchChat(t, app, session, "screen-1", nil).awaitRow(func(r chatRow) bool { return strings.HasPrefix(r.Text, "Started") })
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
	sendToChat(t, app, session, "words-2", "again")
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

// The fake Pi answers initialize as pi.journal recorded pi-acp 0.0.36: no systemPrompt and no MCP over HTTP. Signed in,
// it takes the first prompt. The fake OpenCode takes attn's tools and no systemPrompt.
func TestAChatsAgentThatTakesNoSystemPromptFindsAttnsInstructionsInFrontOfItsFirstPromptNamingTheWayItReachesAttn(t *testing.T) {
	w := newWorld(t, fakeagent.Pi, fakeagent.OpenCode)
	w.SignInToACP(fakeagent.PiACPAgentName)
	app := w.App()
	for _, c := range []struct {
		agent      fakeagent.Harness
		names      string
		namesNot   string
		withServer bool
	}{
		{fakeagent.Pi, "attn seed show", "attn_record", false},
		{fakeagent.OpenCode, "attn_record", "attn seed show", true},
	} {
		session := acpChat(t, w, app, c.agent, "hello")
		if opened := w.AwaitACPRead(acpNew); (len(opened.Servers) > 0) != c.withServer || opened.Instructions != "" {
			t.Fatalf("%s: session/new named the servers %+v and the instructions %q", c.agent, opened.Servers, opened.Instructions)
		}
		first := w.AwaitACPRead(acpPrompt).Text
		if !strings.HasSuffix(first, "hello") || !strings.Contains(first, c.names) || strings.Contains(first, c.namesNot) {
			t.Fatalf("%s's first prompt is %q, want attn's launch instructions naming %q and not %q in front of the words", c.agent, first, c.names, c.namesNot)
		}
		if last := idleRows(t, app, session, 0); last[len(last)-1].Text != "you said: hello" {
			t.Fatalf("%s's chat ends with %+v", c.agent, last[len(last)-1])
		}
	}
}

// Signed out, the fake Pi refuses session/new with Authentication required, as pi-acp 0.0.35 does.
func TestAPiChatWithNoSignInEndsItsFirstRunWithWhatPiAsks(t *testing.T) {
	w := newWorld(t, fakeagent.Pi)
	app := w.App()
	session := acpChat(t, w, app, fakeagent.Pi, "Reply with exactly one word: hello")
	if read := w.AwaitACPRead(acpNew); len(read.Servers) != 0 {
		t.Fatalf("session/new named %+v, want no MCP server for an agent that takes none over HTTP", read.Servers)
	}
	rows := idleRows(t, app, session, 0)
	if len(rows) != 2 || rows[1].Tag != "end" || rows[1].Outcome != "failed" || !strings.Contains(rows[1].Message, "Authentication required") {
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
	if len(rows) != 2 || rows[1].Tag != "end" || rows[1].Outcome != "failed" || !strings.Contains(rows[1].Message, "The 'gpt-5.5' model is not supported when using Codex with a ChatGPT account.") || rows[1].Reason != "" {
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

// Each chat harness's fake answers a switch to a model with the thought_level its agent answered for that model in the
// sweeps on seed s-w2xhhp, and claude-agent-acp states each model's efforts to a client that declares JetBrains' AIR, as
// 0.115.1 did. Codex's fake lists three models its sweep never reached and refuses a switch to them.
func TestEachChatModelOffersTheEffortsItsAgentOffersOnIt(t *testing.T) {
	w := newWorld(t, fakeagent.Agy, fakeagent.Pi)
	w.SignInToACP(fakeagent.PiACPAgentName)
	w.PlayRecordedClaude()
	app := w.App()
	for _, tc := range []struct {
		harness, agent, starting, effort string
		has                              map[string][]string
		unknown                          []string
	}{
		{"claude", fakeagent.ScriptedACPAgentName, "opus", "high", map[string][]string{"claude-opus-4-6": {"low", "medium", "high", "max"}, "claude-haiku-4-5-20251001": {}}, nil},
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

// The scripted claude-agent-acp states efforts for Opus, which its stand-in runs, that its thought_level does not offer.
func TestClaudesStatedEffortsThatDisagreeWithItsOwnLeaveEveryOtherModelUnknown(t *testing.T) {
	w := newWorld(t)
	w.StateClaudeEfforts(map[string][]string{"default": {"low", "medium", "high", "max"}, fakeagent.FakeACPDefaultRuns: {"low", "medium", "high", "max"}, "haiku": {"low"}})
	app := w.App()
	catalog := harnessCatalog(app, "claude", protocol.SessionKindChat, true)
	if !catalog.Success || len(catalog.Models) != len(fakeagent.FakeACPModels) {
		t.Fatalf("Claude's models answered %+v", catalog)
	}
	own := fakeagent.FakeACPEfforts[1:]
	for _, m := range catalog.Models {
		want, support := []string{}, protocol.ModelCapabilitySupportUnknown
		if m.ID == "default" || m.ID == fakeagent.FakeACPDefaultRuns {
			want, support = own, protocol.ModelCapabilitySupportSupported
		}
		if m.EffortSupport != support || !slices.Equal(m.EffortLevels, want) {
			t.Errorf("%s offers %q (%s), want %q (%s)", m.ID, m.EffortLevels, m.EffortSupport, want, support)
		}
	}
	logged, err := os.ReadFile(filepath.Join(w.Dir, "daemon.log"))
	if want := `claude: agent version "" states the efforts ["low" "medium" "high" "max"] for its starting model default`; err != nil || !strings.Contains(string(logged), want) {
		t.Fatalf("the daemon log does not say %q (%v)", want, err)
	}
}

func TestAClaudeStandInThatStatesNoEffortsKeepsItsOwnAndEveryOtherModelKeepsWhatItStates(t *testing.T) {
	w := newWorld(t)
	w.StateClaudeEfforts(map[string][]string{fakeagent.FakeACPDefaultRuns: {"low", "medium", "high", "max"}, "haiku": {"low"}})
	app := w.App()
	catalog := harnessCatalog(app, "claude", protocol.SessionKindChat, true)
	if !catalog.Success || len(catalog.Models) != len(fakeagent.FakeACPModels) {
		t.Fatalf("Claude's models answered %+v", catalog)
	}
	want := map[string][]string{"default": fakeagent.FakeACPEfforts[1:], fakeagent.FakeACPDefaultRuns: fakeagent.FakeACPEfforts[1:], "haiku": {"low"}}
	for _, m := range catalog.Models {
		if m.EffortSupport != protocol.ModelCapabilitySupportSupported || !slices.Equal(m.EffortLevels, want[m.ID]) {
			t.Errorf("%s offers %q (%s), want %q", m.ID, m.EffortLevels, m.EffortSupport, want[m.ID])
		}
	}
}
