package enginecompare_test

import (
	"os"
	"testing"

	"github.com/google/uuid"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func isIn(state protocol.SessionState) func(protocol.Session) bool {
	return func(s protocol.Session) bool { return s.State == state }
}

func takeTurn(app *testworld.Peer, run *fakeagent.Run, session, prompt string) {
	app.T.Helper()
	app.TypeLine(session, prompt)
	if got := run.Prompted(); got != prompt {
		app.T.Fatalf("the agent was prompted with %q, want %q", got, prompt)
	}
	working := testworld.AwaitSession(app, session, isIn(protocol.SessionStateWorking))
	run.Reply("Done with " + prompt + ". <!-- attn:state=idle -->")
	testworld.AwaitStateAfter(app, working, isIn(protocol.SessionStateIdle))
}

func TestAnAgentWorksOnWhileTheDaemonsTakeTurns(t *testing.T) {
	for _, harness := range []fakeagent.Harness{fakeagent.Claude, fakeagent.Codex} {
		t.Run(string(harness), func(t *testing.T) {
			successors(t, func(t *testing.T, binary string) {
				s := testworld.NewStack(t, testworld.WithAgents(harness))
				s.Start()
				app := s.App()
				session := s.Spawn(app, harness, s.Path("shop"))
				run := s.Launched(session)
				takeTurn(app, run, session, "add a discount field")
				s.Stop()

				s.StartBinary(binary)
				app = s.App()
				testworld.AwaitSessionFromConnect(app, session, isIn(protocol.SessionStateIdle))
				takeTurn(app, run, session, "price the cart")
				reloaded := testworld.Request(app, protocol.ReloadSessionMessage{Cmd: protocol.CmdReloadSession, ID: protocol.SessionID(session), Cols: 100, Rows: 30},
					protocol.EventReloadSessionResult, func(r protocol.ReloadSessionResultMessage) bool { return string(r.ID) == session })
				if !reloaded.Success {
					t.Fatalf("reloading the agent = %s", protocol.Deref(reloaded.Error))
				}
				resumed := s.Launched(session)
				if !resumed.Resumed || resumed.ConversationID != run.ConversationID {
					t.Fatalf("the reloaded agent is in conversation %s (resumed=%v), want it back in %s", resumed.ConversationID, resumed.Resumed, run.ConversationID)
				}
				s.Stop()

				s.Start()
				app = s.App()
				testworld.AwaitSessionFromConnect(app, session, isIn(protocol.SessionStateIdle))
				takeTurn(app, resumed, session, "ship it")
				closeSession(app, session)
			})
		})
	}
}

func TestAnAgentsLaunchThatAKillCutGoesOnUnderTheOtherDaemon(t *testing.T) {
	daemons := func(t *testing.T) map[string][2]string {
		goes, rust := testworld.AttnBinary(t), setting(t, "ATTN_COMPARE_ATTN")
		return map[string][2]string{"from go to rust": {goes, rust}, "from rust to go": {rust, goes}}
	}
	for name, turns := range daemons(t) {
		t.Run(name, func(t *testing.T) {
			s := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude))
			s.StartBinary(turns[0], "ATTN_CRASH_AT=launch-step-running-crash")
			app := s.App()
			shop := s.Path("shop")
			if err := os.MkdirAll(shop, 0o755); err != nil {
				t.Fatal(err)
			}
			session := uuid.NewString()
			app.Send(protocol.SpawnSessionMessage{
				Cmd: protocol.CmdSpawnSession, ID: protocol.SessionID(session), Agent: string(fakeagent.Claude), Cwd: shop, ProfileID: app.SelectedProfile(),
				Placement: &protocol.SessionPlacement{}, Cols: 100, Rows: 30, InitialPrompt: protocol.Ptr("add a discount field"),
			})
			s.AwaitCrash()

			s.StartBinary(turns[1])
			app = s.App()
			run := s.Launched(session)
			if got := run.Prompted(); got != "add a discount field" {
				t.Fatalf("the agent was prompted with %q, want the prompt that its launch carried", got)
			}
			testworld.AwaitSessionFromConnect(app, session, func(x protocol.Session) bool {
				return x.Launch == nil && x.State == protocol.SessionStateWorking
			})
		})
	}
}
