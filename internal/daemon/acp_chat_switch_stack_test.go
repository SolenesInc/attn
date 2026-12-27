package daemon_test

import (
	"os"
	"strings"
	"sync"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestAChatSwitchInterruptedByADaemonKilledAtEachStepEndsOnThePickedHarnessWithEachInputSentOnce(t *testing.T) {
	t.Parallel()
	for _, way := range []struct {
		name     string
		from, to fakeagent.Harness
		model    string
		answer   string
	}{
		{"claude-to-codex", fakeagent.Claude, fakeagent.Codex, "gpt-6.2-astra", "you said: "},
		{"codex-to-claude", fakeagent.Codex, fakeagent.Claude, "claude-sonnet-fake", "claude heard: "},
	} {
		for _, point := range []string{pausepoint.ChatSwitchLeaving, pausepoint.ChatSwitchParked, pausepoint.ChatSwitchSaved, pausepoint.ChatSwitchHeld} {
			t.Run(way.name+"/"+point, func(t *testing.T) {
				t.Parallel()
				s := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude, fakeagent.Codex))
				var heard sync.Mutex
				var claudePrompts []string
				s.AnswerHeadlessTasks(func(task *fakeagent.HeadlessTask) {
					heard.Lock()
					claudePrompts = append(claudePrompts, task.Prompt)
					heard.Unlock()
					lines := strings.Split(task.Prompt, "\n")
					task.Answer("claude heard: " + lines[len(lines)-1])
				})
				claudeHeardSince := func(n int) []string {
					heard.Lock()
					defer heard.Unlock()
					return append([]string(nil), claudePrompts[n:]...)
				}
				turns := func() int { return s.ACPReadCount(acpPrompt) + len(claudeHeardSince(0)) }
				s.Start()
				app := s.App()
				setSetting(t, app, "chat_agents_enabled", "true")
				session := s.Spawn(app, way.from, s.Path("shop"), inChat)
				testworld.AwaitSession(app, session, func(x protocol.Session) bool { return x.State == protocol.SessionStateIdle })
				talkUntilIdle(t, app, session, "words-0", "first")

				pick := protocol.ChatModelMessage{Cmd: protocol.CmdChatModel, RequestID: "model-1", SessionID: protocol.SessionID(session), Harness: protocol.Ptr(string(way.to)), Model: way.model}
				s.Stop()
				s.StartCrashingAt(point)
				s.App().Send(pick)
				s.AwaitCrash()
				s.Start()
				app = s.App()
				requireTalked(t, "the pick sent again after the restart", talkToChat(app, "model-1", pick))
				testworld.AwaitSessionFromConnect(app, session, func(x protocol.Session) bool { return x.Agent == string(way.to) })

				before, claudeBefore := turns(), len(claudeHeardSince(0))
				rows := talkUntilIdle(t, app, session, "words-1", "hello")
				requireEachRowOnce(t, rows)
				if last := rows[len(rows)-1]; last.Tag != "assistant" || last.Text != way.answer+"hello" {
					t.Fatalf("the chat's rows are %q, want the words answered by %s", rowTexts(rows), way.to)
				}
				if got := turns() - before; got != 1 {
					t.Fatalf("the words sent after the switch reached the agents %d times, want once", got)
				}
				if rows = talkUntilIdle(t, app, session, "words-2", "again"); rows[len(rows)-1].Text != way.answer+"again" {
					t.Fatalf("the chat's rows are %q, want the next words answered once more", rowTexts(rows))
				}
				if got := turns() - before; got != 2 {
					t.Fatalf("two sends after the switch reached the agents %d times, want twice: one harness holds the chat", got)
				}
				if way.to == fakeagent.Claude {
					prompts := claudeHeardSince(claudeBefore)
					if !strings.HasPrefix(prompts[0], "This chat switched to you from another harness.") || !strings.Contains(prompts[0], "<user>\nfirst\n</user>") || !strings.HasSuffix(prompts[0], "\nhello") {
						t.Fatalf("Claude's first user line after the switch is %q, want the catch-up with the words sent to Codex, then the new words", prompts[0])
					}
					if strings.Contains(prompts[1], "switched to you") {
						t.Fatalf("Claude's next user line is %q, want no catch-up once Claude holds the chat", prompts[1])
					}
				}
			})
		}
	}
}

func TestAChatSwitchedFromTheModelItWasLaunchedOrDelegatedOnRunsThePickThroughAReloadAndARestart(t *testing.T) {
	t.Parallel()
	for _, row := range []struct {
		name   string
		launch func(t *testing.T, s *testworld.Stack, app *testworld.Peer) string
	}{
		{"launched-on-opus-at-high", func(t *testing.T, s *testworld.Stack, app *testworld.Peer) string {
			return s.Spawn(app, fakeagent.Claude, s.Path("shop"), inChat, func(m *protocol.SpawnSessionMessage) {
				m.Model, m.Effort, m.InitialPrompt = protocol.Ptr("claude-opus-fake"), protocol.Ptr("high"), protocol.Ptr("model")
			})
		}},
		{"delegated-on-sonnet", func(t *testing.T, s *testworld.Stack, _ *testworld.Peer) string {
			cwd := s.Path("shop")
			if err := os.MkdirAll(cwd, 0o755); err != nil {
				t.Fatal(err)
			}
			request := brief(cwd, "model")
			request.Agent, request.Kind, request.Model = protocol.Ptr(string(fakeagent.Claude)), protocol.Ptr(protocol.SessionKindChat), protocol.Ptr("claude-sonnet-fake")
			result, err := s.Client().Delegate(request)
			if err != nil {
				t.Fatal(err)
			}
			return string(result.SessionID)
		}},
	} {
		t.Run(row.name, func(t *testing.T) {
			t.Parallel()
			s := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude, fakeagent.Codex))
			s.AnswerHeadlessTasks(func(task *fakeagent.HeadlessTask) { task.Answer("done") })
			s.Start()
			app := s.App()
			setSetting(t, app, "chat_agents_enabled", "true")
			session := row.launch(t, s, app)
			testworld.AwaitSession(app, session, func(x protocol.Session) bool { return x.State == protocol.SessionStateIdle })

			switching := len(app.Log())
			requireTalked(t, "a pick of Codex's Astra at low", talkToChat(app, "model-1", protocol.ChatModelMessage{Cmd: protocol.CmdChatModel, RequestID: "model-1", SessionID: protocol.SessionID(session), Harness: protocol.Ptr(string(fakeagent.Codex)), Model: "gpt-6.2-astra", Effort: protocol.Ptr("low")}))
			testworld.AwaitSessionSince(app, switching, session, func(x protocol.Session) bool { return x.Agent == string(fakeagent.Codex) })
			runsThePick := func(when, request string) {
				t.Helper()
				rows := talkUntilIdle(t, app, session, request, "model")
				if last := rows[len(rows)-1]; last.Text != "on gpt-6.2-astra at low" {
					t.Fatalf("%s the chat's rows are %q, want its turn on Codex's Astra at low", when, rowTexts(rows))
				}
			}
			runsThePick("after the switch", "words-1")

			reloaded := testworld.Request(app, protocol.ReloadSessionMessage{Cmd: protocol.CmdReloadSession, ID: protocol.SessionID(session), Cols: 80, Rows: 24}, protocol.EventReloadSessionResult, func(r protocol.ReloadSessionResultMessage) bool { return string(r.ID) == session })
			if !reloaded.Success {
				t.Fatalf("reloading the switched chat failed: %s", protocol.Deref(reloaded.Error))
			}
			runsThePick("after a reload", "words-2")

			s.Stop()
			s.Start()
			app = s.App()
			testworld.AwaitSessionFromConnect(app, session, func(x protocol.Session) bool { return x.Agent == string(fakeagent.Codex) })
			runsThePick("after a restart", "words-3")
			if got := chatModelShown(t, app, session, "screen-1"); got.Harness != string(fakeagent.Codex) || protocol.Deref(got.Model) != "gpt-6.2-astra" || protocol.Deref(got.Effort) != "low" {
				t.Fatalf("after a restart the chat shows %+v, want Codex's Astra at low", got)
			}

			if closed := closeFromApp(app, session); !closed.Accepted {
				t.Fatalf("closing the switched chat was refused: %+v", closed)
			}
			awaitClosed(app, session)
			if verdict := reopenVerdict(t, s.Client(), session); verdict.Reopenable || !strings.Contains(protocol.Deref(verdict.Reason), "log goes when the chat closes") {
				t.Fatalf("the verdict on the closed switched chat = %+v, want no reopen because its log went", verdict)
			}
		})
	}
}
