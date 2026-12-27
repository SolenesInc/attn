package daemon_test

import (
	"strings"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/pty"
	"github.com/victorarias/attn/internal/testworld"
)

func inWorldWithVerdicts(t *testing.T, script func(t *testing.T, w *world)) {
	t.Helper()
	prepared := prepareWorld(t, fakeagent.Claude)
	t.Setenv("ATTN_HEADLESS_TASKS", "on")
	inPreparedWorldWithFakeTerminals(t, prepared, script)
}

func (w *world) labeledTerminalClaude(t *testing.T, app *testworld.Peer) *terminalClaude {
	t.Helper()
	id := w.Spawn(app, fakeagent.Claude, w.Path("shop"), func(m *protocol.SpawnSessionMessage) {
		m.Label = protocol.Ptr("deploy work")
	})
	return w.bootTerminalClaude(t, id)
}

func (a *terminalClaude) stopWithBackgroundWork(text string) {
	a.t.Helper()
	a.w.settle()
	a.transcript.Answer(text)
	a.stop(client.StopFacts{BackgroundTasks: []protocol.BackgroundTask{{Kind: protocol.Ptr("background_session"), Description: protocol.Ptr("./deploy.sh staging")}}})
}

func (a *terminalClaude) compact(w *world, trigger string, statusFirst bool) {
	a.t.Helper()
	terminal := protocol.TerminalID(a.self)
	if statusFirst {
		a.term.ProgramStatus(pty.ProgramWorking)
		w.settle()
	}
	if err := a.cli.RecordCompaction(terminal, true, trigger); err != nil {
		a.t.Fatalf("%s starts compacting: %v", a.id, err)
	}
	if !statusFirst {
		a.term.ProgramStatus(pty.ProgramWorking)
	}
	w.advance(40 * time.Second)
	if got := queriedSession(a.t, a.cli, a.id); got.State != protocol.SessionStateWorking {
		a.t.Fatalf("%s is %s while compacting, want working", a.id, got.State)
	}
	if err := a.cli.RecordCompaction(terminal, false, trigger); err != nil {
		a.t.Fatalf("%s finishes compacting: %v", a.id, err)
	}
	a.term.ProgramStatus(pty.ProgramDone)
	w.advance(0)
}

func settleAgentTurn(t *testing.T, w *world, app *testworld.Peer, id string) {
	t.Helper()
	app.Send(protocol.SettleTurnMessage{Cmd: protocol.CmdSettleTurn, SessionID: protocol.SessionID(id)})
	w.advance(0)
	if got := queriedSession(t, w.Client(), id); protocol.Deref(got.TurnOwed) {
		t.Fatalf("%s still owes a turn after the user settled it", id)
	}
}

func TestAnIdleCompactionPutsTheAgentBackAsItWasAndOpensNoTurn(t *testing.T) {
	for _, tc := range []struct {
		name        string
		reply       string
		want        protocol.SessionState
		statusFirst bool
	}{
		{"idle, hook first", "Done. <!-- attn:state=idle -->", protocol.SessionStateIdle, false},
		{"idle, status first", "Done. <!-- attn:state=idle -->", protocol.SessionStateIdle, true},
		{"waiting, hook first", "Which one? <!-- attn:state=waiting_input -->", protocol.SessionStateWaitingInput, false},
		{"waiting, status first", "Which one? <!-- attn:state=waiting_input -->", protocol.SessionStateWaitingInput, true},
	} {
		t.Run(tc.name, func(t *testing.T) {
			inWorldWithFakeTerminals(t, func(t *testing.T, w *world) {
				app, cli := w.App(), w.Client()
				agent := w.terminalClaude(t, app, "shop")
				app.TypeLine(agent.id, "do the thing")
				w.settle()
				agent.term.ProgramStatus(pty.ProgramWorking)
				w.advance(time.Second)
				agent.reply(tc.reply)
				agent.term.ProgramStatus(pty.ProgramDone)
				w.advance(time.Minute)
				settleAgentTurn(t, w, app, agent.id)

				agent.compact(w, "auto", tc.statusFirst)
				w.advance(5 * time.Minute)

				got := queriedSession(t, cli, agent.id)
				if got.State != tc.want {
					t.Errorf("after the compaction the agent is %s (%s), want %s", got.State, protocol.Deref(got.StateReason), tc.want)
				}
				if protocol.Deref(got.TurnOwed) {
					t.Error("the compaction said nothing new, but it opened a turn")
				}
			})
		})
	}
}

func TestAnIdleCompactionLeavesAnOwedTurnOwed(t *testing.T) {
	inWorldWithFakeTerminals(t, func(t *testing.T, w *world) {
		app, cli := w.App(), w.Client()
		agent := w.terminalClaude(t, app, "shop")
		app.TypeLine(agent.id, "do the thing")
		w.advance(time.Second)
		agent.reply("Done. <!-- attn:state=idle -->")
		w.advance(time.Minute)
		owedSince := queriedSession(t, cli, agent.id).TurnOwed
		if !protocol.Deref(owedSince) {
			t.Fatal("the stop opened no turn")
		}

		agent.compact(w, "auto", false)

		if got := queriedSession(t, cli, agent.id); !protocol.Deref(got.TurnOwed) {
			t.Fatalf("the compaction closed the turn the user still owes: %s (%s)", got.State, protocol.Deref(got.StateReason))
		}
	})
}

func TestAnAgentWithBackgroundWorkDoesNotGoStuckAfterAnIdleCompaction(t *testing.T) {
	for _, tc := range []struct {
		name         string
		verdict      string
		wait         time.Duration
		wantState    protocol.SessionState
		wantReason   string
		expiresLater bool
	}{
		{"waiting verdict", "WAITING", time.Minute, protocol.SessionStateWaitingInput, "classifier_verdict", false},
		{"parked verdict, still inside its window", "PARKED", time.Minute, protocol.SessionStateWorking, "background_parked", true},
		{"parked verdict that expired", "PARKED", 31 * time.Minute, protocol.SessionStateIdle, "parked_expired", false},
	} {
		t.Run(tc.name, func(t *testing.T) {
			inWorldWithVerdicts(t, func(t *testing.T, w *world) {
				app, cli := w.App(), w.Client()
				agent := w.labeledTerminalClaude(t, app)
				app.TypeLine(agent.id, "deploy to staging")
				agent.term.ProgramStatus(pty.ProgramWorking)
				w.advance(time.Second)
				agent.stopWithBackgroundWork("The deploy is running.")
				agent.term.ProgramStatus(pty.ProgramDone)
				answerTurnVerdict(t, w, tc.verdict)
				w.advance(time.Minute)
				if err := cli.RecordNotification(protocol.TerminalID(agent.self), protocol.HookTurnPromptIdle, "Claude is waiting for your input"); err != nil {
					t.Fatalf("notify idle_prompt: %v", err)
				}
				w.advance(tc.wait)

				agent.compact(w, "auto", false)
				w.advance(2 * time.Minute)

				if got := queriedSession(t, cli, agent.id); got.State != tc.wantState || protocol.Deref(got.StateReason) != tc.wantReason {
					t.Fatalf("after the compaction the agent is %s (%s), want %s (%s)", got.State, protocol.Deref(got.StateReason), tc.wantState, tc.wantReason)
				}
				if tc.expiresLater {
					w.advance(28 * time.Minute)
					got := queriedSession(t, cli, agent.id)
					if got.State != protocol.SessionStateIdle || protocol.Deref(got.StateReason) != "parked_expired" {
						t.Fatalf("past the parked window the agent is %s (%s), want idle (parked_expired)", got.State, protocol.Deref(got.StateReason))
					}
					if !protocol.Deref(got.TurnOwed) {
						t.Fatal("the stop never reached the user: the expiry after the compaction opened no turn")
					}
				}
			})
		})
	}
}

func TestACompactionThatIsNotIdleStillEndsInATurn(t *testing.T) {
	t.Run("a compaction in the middle of a run", func(t *testing.T) {
		inWorldWithFakeTerminals(t, func(t *testing.T, w *world) {
			app, cli := w.App(), w.Client()
			agent := w.terminalClaude(t, app, "shop")
			app.TypeLine(agent.id, "do the thing")
			w.advance(time.Second)

			agent.compact(w, "auto", false)
			agent.reply("Done. <!-- attn:state=idle -->")
			w.advance(time.Minute)

			if got := queriedSession(t, cli, agent.id); !protocol.Deref(got.TurnOwed) {
				t.Fatalf("the run's stop opened no turn: %s (%s)", got.State, protocol.Deref(got.StateReason))
			}
		})
	})
	t.Run("a compaction the user asked for", func(t *testing.T) {
		inWorldWithFakeTerminals(t, func(t *testing.T, w *world) {
			app, cli := w.App(), w.Client()
			agent := w.terminalClaude(t, app, "shop")
			app.TypeLine(agent.id, "do the thing")
			w.advance(time.Second)
			agent.reply("Done. <!-- attn:state=idle -->")
			agent.term.ProgramStatus(pty.ProgramDone)
			w.advance(time.Minute)
			settleAgentTurn(t, w, app, agent.id)

			agent.compact(w, "manual", false)
			w.advance(time.Minute)

			if got := queriedSession(t, cli, agent.id); !protocol.Deref(got.TurnOwed) {
				t.Fatalf("the /compact the user asked for opened no turn: %s (%s)", got.State, protocol.Deref(got.StateReason))
			}
		})
	})
	t.Run("a turn the agent starts after an idle compaction", func(t *testing.T) {
		inWorldWithFakeTerminals(t, func(t *testing.T, w *world) {
			app, cli := w.App(), w.Client()
			agent := w.terminalClaude(t, app, "shop")
			app.TypeLine(agent.id, "do the thing")
			w.advance(time.Second)
			agent.reply("Done. <!-- attn:state=idle -->")
			agent.term.ProgramStatus(pty.ProgramDone)
			w.advance(time.Minute)
			settleAgentTurn(t, w, app, agent.id)
			agent.compact(w, "auto", false)
			w.advance(time.Minute)

			app.TypeLine(agent.id, "one more thing")
			w.advance(time.Second)
			agent.reply("Done again. <!-- attn:state=idle -->")
			w.advance(time.Minute)

			if got := queriedSession(t, cli, agent.id); !protocol.Deref(got.TurnOwed) {
				t.Fatalf("the next run's stop opened no turn: %s (%s)", got.State, protocol.Deref(got.StateReason))
			}
		})
	})
}

func TestAParkedAgentGetsRingsWithoutWaitingForItsWindowToExpire(t *testing.T) {
	inWorldWithVerdicts(t, func(t *testing.T, w *world) {
		app, cli := w.App(), w.Client()
		agent := w.labeledTerminalClaude(t, app)
		registerSessions(t, w, cli, "sender")
		app.TypeLine(agent.id, "deploy to staging")
		agent.term.ProgramStatus(pty.ProgramWorking)
		w.advance(time.Minute)
		sendAgentMessage(t, cli, "sender", agent.id, "sent while it works")
		w.advance(time.Minute)
		if got := agent.promptsContaining(inboxDoorbell); got != 0 {
			t.Fatalf("attn rang an agent that is working: %q", agent.prompts())
		}

		agent.stopWithBackgroundWork("The deploy is running.")
		agent.term.ProgramStatus(pty.ProgramDone)
		answerTurnVerdict(t, w, "PARKED")
		w.advance(0)

		if got := agent.promptsContaining(inboxDoorbell); got != 1 {
			t.Fatalf("mail sent before the agent parked rang %d times once it parked, want 1: %q", got, agent.prompts())
		}
		readInbox(t, cli, agent.id, 0)

		agent.stopWithBackgroundWork("Read it. The deploy is still running.")
		agent.term.ProgramStatus(pty.ProgramDone)
		answerTurnVerdict(t, w, "PARKED")
		w.advance(0)
		parked := queriedSession(t, cli, agent.id)
		if parked.State != protocol.SessionStateWorking || protocol.Deref(parked.StateReason) != "background_parked" {
			t.Fatalf("the agent is %s (%s), want it parked", parked.State, protocol.Deref(parked.StateReason))
		}
		sendAgentMessage(t, cli, "sender", agent.id, "sent while it is parked")
		w.advance(0)
		if got := agent.promptsContaining(inboxDoorbell); got != 2 {
			t.Fatalf("mail sent to a parked agent rang %d times in all, want 2: %q", got, agent.prompts())
		}
	})
}

func TestAnAgentThatLeavesACommandRunningIsParkedThoughClaudeSaysItWorks(t *testing.T) {
	inWorldWithVerdicts(t, func(t *testing.T, w *world) {
		app, cli := w.App(), w.Client()
		setSetting(t, app, "attention_supervisor", "false")
		agent := w.labeledTerminalClaude(t, app)
		registerSessions(t, w, cli, "sender")
		settleAgentTurn(t, w, app, agent.id)
		app.TypeLine(agent.id, "deploy to staging")
		agent.term.ProgramStatus(pty.ProgramWorking)
		w.advance(time.Second)

		agent.stopWithBackgroundWork("The deploy is running.")
		agent.term.ProgramStatusSaying(pty.ProgramWorking, "2 shells still running")
		answerTurnVerdict(t, w, "PARKED")
		w.advance(time.Minute)
		if err := cli.RecordNotification(protocol.TerminalID(agent.self), protocol.HookTurnPromptIdle, "Claude is waiting for your input"); err != nil {
			t.Fatalf("notify idle_prompt: %v", err)
		}
		w.advance(5 * time.Minute)
		agent.term.ProgramStatusSaying(pty.ProgramWorking, "1 shell still running")
		w.advance(time.Minute)

		parked := queriedSession(t, cli, agent.id)
		if parked.State != protocol.SessionStateWorking || protocol.Deref(parked.StateReason) != "background_parked" || protocol.Deref(parked.TurnOwed) {
			t.Fatalf("with its command running the agent is %s (%s), turn owed %v; want it parked with no turn owed",
				parked.State, protocol.Deref(parked.StateReason), protocol.Deref(parked.TurnOwed))
		}
		sendAgentMessage(t, cli, "sender", agent.id, "sent while its command runs")
		w.advance(0)
		if got := agent.promptsContaining(inboxDoorbell); got != 1 {
			t.Fatalf("mail sent while its command runs rang %d times, want 1: %q", got, agent.prompts())
		}
		agent.term.ProgramStatus(pty.ProgramWorking)
		w.advance(0)
		if taken := queriedSession(t, cli, agent.id); taken.State != protocol.SessionStateWorking || protocol.Deref(taken.StateReason) == "background_parked" {
			t.Fatalf("the turn that the ring began shows %s (%s), want it running", taken.State, protocol.Deref(taken.StateReason))
		}

		readInbox(t, cli, agent.id, 0)
		agent.stopWithBackgroundWork("Read it. The deploy is still running.")
		agent.term.ProgramStatusSaying(pty.ProgramWorking, "1 shell still running")
		answerTurnVerdict(t, w, "PARKED")
		w.advance(time.Minute)
		w.advance(28 * time.Minute)
		if got := queriedSession(t, cli, agent.id); protocol.Deref(got.StateReason) != "background_parked" {
			t.Fatalf("29 minutes in the agent is %s (%s), want it parked", got.State, protocol.Deref(got.StateReason))
		}
		w.advance(2 * time.Minute)
		expired := queriedSession(t, cli, agent.id)
		if expired.State != protocol.SessionStateIdle || protocol.Deref(expired.StateReason) != "parked_expired" || !protocol.Deref(expired.TurnOwed) {
			t.Fatalf("past the parked window the agent is %s (%s), turn owed %v; want idle (parked_expired) and the turn owed",
				expired.State, protocol.Deref(expired.StateReason), protocol.Deref(expired.TurnOwed))
		}
	})
}

func TestAnAgentThatFinishesOrAsksShowsItWhileACommandItLeftStillRuns(t *testing.T) {
	for verdict, want := range map[string]protocol.SessionState{
		"DONE":    protocol.SessionStateIdle,
		"WAITING": protocol.SessionStateWaitingInput,
	} {
		t.Run(verdict, func(t *testing.T) {
			inWorldWithVerdicts(t, func(t *testing.T, w *world) {
				app, cli := w.App(), w.Client()
				agent := w.labeledTerminalClaude(t, app)
				settleAgentTurn(t, w, app, agent.id)
				app.TypeLine(agent.id, "start the dev server")
				agent.term.ProgramStatus(pty.ProgramWorking)
				w.advance(time.Second)

				agent.stopWithBackgroundWork("The dev server runs on port 3000.")
				agent.term.ProgramStatusSaying(pty.ProgramWorking, "2 shells still running")
				answerTurnVerdict(t, w, verdict)
				w.advance(5 * time.Minute)
				agent.term.ProgramStatusSaying(pty.ProgramWorking, "1 shell still running")
				w.advance(time.Minute)
				rests := queriedSession(t, cli, agent.id)
				if rests.State != want || protocol.Deref(rests.StateReason) != "classifier_verdict" || !protocol.Deref(rests.TurnOwed) {
					t.Fatalf("with its command running the agent is %s (%s), turn owed %v; want %s (classifier_verdict) and the turn owed",
						rests.State, protocol.Deref(rests.StateReason), protocol.Deref(rests.TurnOwed), want)
				}

				agent.term.ProgramStatus(pty.ProgramWorking)
				w.advance(0)
				if resumed := queriedSession(t, cli, agent.id); resumed.State != protocol.SessionStateWorking {
					t.Fatalf("once Claude works again the agent is %s (%s), want it working", resumed.State, protocol.Deref(resumed.StateReason))
				}
			})
		})
	}
}

func TestARestartKeepsAnAgentThatLeftACommandRunningAsItWas(t *testing.T) {
	for verdict, want := range map[string]struct {
		state  protocol.SessionState
		reason string
	}{
		"PARKED":  {protocol.SessionStateWorking, "background_parked"},
		"DONE":    {protocol.SessionStateIdle, "classifier_verdict"},
		"WAITING": {protocol.SessionStateWaitingInput, "classifier_verdict"},
	} {
		t.Run(verdict, func(t *testing.T) {
			inWorldWithVerdicts(t, func(t *testing.T, w *world) {
				app, cli := w.App(), w.Client()
				agent := w.labeledTerminalClaude(t, app)
				settleAgentTurn(t, w, app, agent.id)
				app.TypeLine(agent.id, "deploy to staging")
				agent.term.ProgramStatus(pty.ProgramWorking)
				w.advance(time.Second)
				agent.stopWithBackgroundWork("The deploy is running.")
				agent.term.ProgramStatusSaying(pty.ProgramWorking, "2 shells still running")
				answerTurnVerdict(t, w, verdict)
				w.advance(time.Minute)
				agent.term.ProgramStatusSaying(pty.ProgramWorking, "1 shell still running")
				w.advance(time.Minute)
				before := queriedSession(t, cli, agent.id)
				if before.State != want.state || protocol.Deref(before.StateReason) != want.reason {
					t.Fatalf("before the restart the agent is %s (%s), want %s (%s)", before.State, protocol.Deref(before.StateReason), want.state, want.reason)
				}

				w.restart()
				cli = w.Client()
				agent.cli = cli
				w.advance(time.Second)
				after := queriedSession(t, cli, agent.id)
				if after.State != want.state || protocol.Deref(after.StateReason) != want.reason || after.StateSince != before.StateSince ||
					protocol.Deref(after.TurnOwed) != protocol.Deref(before.TurnOwed) {
					t.Fatalf("after the restart the agent is %s (%s) since %s, turn owed %v; want %s (%s) since %s, turn owed %v",
						after.State, protocol.Deref(after.StateReason), after.StateSince, protocol.Deref(after.TurnOwed),
						want.state, want.reason, before.StateSince, protocol.Deref(before.TurnOwed))
				}
				registerSessions(t, w, cli, "sender")
				sendAgentMessage(t, cli, "sender", agent.id, "sent while its command runs")
				w.advance(0)
				if got := agent.promptsContaining(inboxDoorbell); got != 1 {
					t.Fatalf("mail sent after the restart rang %d times, want 1: %q", got, agent.prompts())
				}

				agent.term.ProgramStatusSaying(pty.ProgramWorking, "Reading its inbox")
				w.advance(time.Second)
				w.restart()
				w.advance(time.Second)
				if running := queriedSession(t, w.Client(), agent.id); running.State != protocol.SessionStateWorking || protocol.Deref(running.StateReason) == "background_parked" {
					t.Fatalf("restarted in the turn that the ring began, the agent is %s (%s), want it running", running.State, protocol.Deref(running.StateReason))
				}
			})
		})
	}
}

func TestAnAgentAttnCannotReadGetsRings(t *testing.T) {
	inWorldWithFakeTerminals(t, func(t *testing.T, w *world) {
		app, cli := w.App(), w.Client()
		agent := w.terminalClaude(t, app, "shop")
		registerSessions(t, w, cli, "sender")
		app.TypeLine(agent.id, "do the thing")
		w.advance(time.Minute)
		sendAgentMessage(t, cli, "sender", agent.id, "sent while it works")
		if got := agent.givenContaining(inboxDoorbell); got != 0 {
			t.Fatalf("attn rang an agent that is working: it took %q and its mod holds %q", agent.prompts(), agent.term.HeldByMod())
		}

		w.advance(time.Minute)
		stuck := testworld.AwaitSession(app, agent.id, func(s protocol.Session) bool { return s.State == protocol.SessionStateUnknown })
		if reason := protocol.Deref(stuck.StateReason); reason != "stuck" {
			t.Fatalf("the silent agent is unknown (%s), want stuck", reason)
		}
		w.advance(0)
		if held := agent.term.HeldByMod(); len(held) != 1 || !strings.Contains(held[0], inboxDoorbell) {
			t.Fatalf("attn gave the mod of an agent in unknown %q, want the doorbell once", held)
		}
	})
}
