package daemon_test

import (
	"encoding/json"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/google/uuid"

	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/daemon"
	"github.com/victorarias/attn/internal/homemove"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/store"
	"github.com/victorarias/attn/internal/testworld"
	"github.com/victorarias/attn/internal/who"
)

func TestHeldAndYieldedHomeFenceBlocksOutpostSettingsAskAndStartupMutations(t *testing.T) {
	for _, tc := range []struct {
		name           string
		step           homemove.Step
		wantRefusalSub string
	}{
		{
			name:           "committing-move-hold",
			step:           homemove.StepCommitting,
			wantRefusalSub: "moving to another machine",
		},
		{
			name:           "rolled-back-yield",
			step:           homemove.StepRolledBack,
			wantRefusalSub: "rolled a move back",
		},
	} {
		t.Run(tc.name, func(t *testing.T) {
			w := newWorld(t)
			app := w.App()
			setSetting(t, app, setting.Theme.Key, "dark")
			liveSession := w.Spawn(app, protocol.AgentShellValue, w.Path("shop"))
			testworld.AwaitSession(app, liveSession, func(s protocol.Session) bool { return s.ID == protocol.SessionID(liveSession) })

			askShellSession := w.Spawn(app, protocol.AgentShellValue, w.Path("shop"))
			askShell := testworld.AwaitSession(app, askShellSession, func(s protocol.Session) bool { return s.ID == protocol.SessionID(askShellSession) })

			moveCheckSession := w.Spawn(app, protocol.AgentShellValue, w.Path("shop"))
			testworld.AwaitSession(app, moveCheckSession, func(s protocol.Session) bool { return s.ID == protocol.SessionID(moveCheckSession) })

			app.Close()
			w.stop()

			plannedWorktree := filepath.Join(w.Dir, "should-not-create-worktree")
			pendingLaunchID := protocol.SessionID("launch-held-" + tc.name)
			updateRunID := "upd-held-" + tc.name
			closedAskID := "ask-closed-" + tc.name
			seedStore, err := store.NewWithDB(filepath.Join(w.Dir, "home.db"))
			if err != nil {
				t.Fatalf("open home.db to seed startup records: %v", err)
			}
			now := time.Now().UTC()
			if _, err := seedStore.CreateUpdateRun(updateRunID, "fleet", string(protocol.UpdatePhaseStaging), "", now); err != nil {
				seedStore.Close()
				t.Fatalf("seed update run: %v", err)
			}
			if err := seedStore.SetUpdateRunTarget(updateRunID, "different-target-build"); err != nil {
				seedStore.Close()
				t.Fatalf("seed update target: %v", err)
			}
			if err := seedStore.SetUpdateRunOutpost(updateRunID, store.UpdateRunOutpost{
				ID:    "outpost-1",
				Name:  "remote-box",
				Role:  store.UpdateRoleOutpost,
				State: store.UpdateOutpostStaging,
			}); err != nil {
				seedStore.Close()
				t.Fatalf("seed update outpost row: %v", err)
			}
			reqJSON, err := json.Marshal(map[string]any{
				"spawn": protocol.SpawnSessionMessage{
					Cmd:   protocol.CmdSpawnSession,
					ID:    pendingLaunchID,
					Agent: protocol.AgentShellValue,
					Cwd:   w.Path("shop"),
					Cols:  80,
					Rows:  24,
				},
				"policy": map[string]any{
					"user_started":     true,
					"starts_launching": true,
				},
				"worktree": map[string]any{
					"main_repo": w.Path("shop"),
					"planned":   plannedWorktree,
					"branch":    "feat-held-launch",
				},
			})
			if err != nil {
				seedStore.Close()
				t.Fatalf("marshal launch request: %v", err)
			}
			if err := seedStore.AddWithLaunchUnlessTeardown(
				&protocol.Session{
					ID:        pendingLaunchID,
					Label:     "held-launch",
					Agent:     protocol.AgentShellValue,
					Directory: w.Path("shop"),
					State:     protocol.SessionStateLaunching,
					ProfileID: askShell.ProfileID,
				},
				"held-launch",
				store.SessionLaunch{
					Request: reqJSON,
					Steps: []protocol.LaunchStep{
						{Kind: protocol.LaunchStepKindWorktree, Label: "Create worktree", State: protocol.LaunchStepStatePending},
					},
				},
			); err != nil {
				seedStore.Close()
				t.Fatalf("seed unfinished launch: %v", err)
			}
			selfMachine, err := seedStore.SelfMachine()
			if err != nil || selfMachine.ID == "" {
				seedStore.Close()
				t.Fatalf("SelfMachine = (%+v, %v), want non-empty machine ID", selfMachine, err)
			}
			if err := seedStore.AddAsk(store.Ask{
				ID:        closedAskID,
				SessionID: protocol.SessionID(liveSession),
				To:        who.ToSession(protocol.SessionID(liveSession)),
				Subject:   "Closed ask",
				Markdown:  "Already settled",
				BaseDir:   w.Path("shop"),
				Host:      selfMachine.ID,
				Cwd:       w.Path("shop"),
				CreatedAt: now.Format(time.RFC3339Nano),
			}, time.Time{}); err != nil {
				seedStore.Close()
				t.Fatalf("seed ask: %v", err)
			}
			if err := seedStore.PlaceInAsk(protocol.SessionID(askShellSession), protocol.TerminalID(askShellSession), closedAskID); err != nil {
				seedStore.Close()
				t.Fatalf("bind ask terminal: %v", err)
			}
			if err := seedStore.CloseAsk(closedAskID); err != nil {
				seedStore.Close()
				t.Fatalf("close seeded ask: %v", err)
			}
			if err := seedStore.PlaceInMoveCheck(protocol.SessionID(moveCheckSession), protocol.TerminalID(moveCheckSession), "space"); err != nil {
				seedStore.Close()
				t.Fatalf("bind move-check terminal: %v", err)
			}
			if err := seedStore.Close(); err != nil {
				t.Fatalf("close seed store: %v", err)
			}

			rec := homemove.Record{
				ID:   "move-" + tc.name,
				Side: homemove.SideFrom,
				From: homemove.Machine{ID: "self-id", Name: "home"},
				To:   homemove.Machine{ID: "outpost-1", Name: "remote-box"},
				Step: tc.step,
			}
			if err := homemove.Write(w.Dir, rec); err != nil {
				t.Fatalf("write home-move record: %v", err)
			}
			w.start()

			app = w.App()
			cli := w.Client()

			var sawAskShell, sawMoveCheckShell, sawPendingLaunch bool
			for _, s := range app.Initial.Sessions {
				if s.ID == protocol.SessionID(askShellSession) {
					sawAskShell = true
				}
				if s.ID == protocol.SessionID(moveCheckSession) {
					sawMoveCheckShell = true
				}
				if s.ID == pendingLaunchID {
					sawPendingLaunch = true
				}
			}
			if !sawAskShell {
				t.Fatalf("settleAskTerminals closed ask-bound shell %s on %s boot", askShellSession, tc.name)
			}
			if !sawMoveCheckShell {
				t.Fatalf("settleStartupMoveCheckTerminals closed move-check shell %s on %s boot", moveCheckSession, tc.name)
			}
			if !sawPendingLaunch {
				t.Fatalf("unfinished launch %s disappeared on %s boot", pendingLaunchID, tc.name)
			}
			if _, err := os.Stat(plannedWorktree); !os.IsNotExist(err) {
				t.Fatalf("resumeLaunches created worktree %s on %s boot (err=%v)", plannedWorktree, tc.name, err)
			}

			addErr := testworld.Request(app, protocol.AddOutpostMessage{
				Cmd:         protocol.CmdAddOutpost,
				Name:        "blocked-outpost",
				Destination: "user@blocked.example",
			}, protocol.EventCommandError, func(m protocol.CommandErrorMessage) bool {
				return protocol.Deref(m.Cmd) == protocol.CmdAddOutpost
			})
			if !strings.Contains(addErr.Error, tc.wantRefusalSub) {
				t.Fatalf("add_outpost under %s = %q, want refusal mentioning %q", tc.name, addErr.Error, tc.wantRefusalSub)
			}
			checkApp := w.App()
			for _, o := range checkApp.Initial.Outposts {
				if o.Name == "blocked-outpost" {
					t.Fatalf("add_outpost mutated machines table under %s: %+v", tc.name, o)
				}
			}
			checkApp.Close()

			if _, err := cli.SetSetting(client.SettingsCaller{}, setting.Theme.Key, "light"); err == nil {
				t.Fatalf("home setting write succeeded under %s, want refusal", tc.name)
			}
			entries, err := cli.Settings(client.SettingsCaller{}, setting.Theme.Key, false)
			if err != nil {
				t.Fatalf("read theme setting: %v", err)
			}
			if len(entries.Entries) != 1 || protocol.Deref(entries.Entries[0].Value) != "dark" {
				t.Fatalf("theme setting mutated under %s: %+v", tc.name, entries.Entries)
			}

			if _, err := cli.SetSetting(client.SettingsCaller{}, setting.ProjectsDirectory.Key, "~/projects-local"); err != nil {
				t.Fatalf("machine setting write failed under %s: %v", tc.name, err)
			}

			var askRes protocol.Ask
			if err := cli.RunCommand("ask", protocol.SessionID(liveSession), command.AskArgs{
				Markdown: ":::question\nShould we ship?\n:::\n",
				BaseDir:  w.Dir,
			}, &askRes); err == nil || !strings.Contains(err.Error(), tc.wantRefusalSub) {
				t.Fatalf("ask command under %s = %v, want refusal mentioning %q", tc.name, err, tc.wantRefusalSub)
			}

			spawnID := protocol.SessionID(uuid.NewString())
			app.Send(protocol.SpawnSessionMessage{
				Cmd:   protocol.CmdSpawnSession,
				ID:    spawnID,
				Agent: protocol.AgentShellValue,
				Cwd:   w.Dir,
				Cols:  80,
				Rows:  24,
				Host:  protocol.Ptr("outpost-1"),
			})
			spawnRes := testworld.Await(app, protocol.EventSpawnResult, func(m protocol.SpawnResultMessage) bool {
				return m.ID == spawnID
			})
			if spawnRes.Success {
				t.Fatalf("spawn on outpost succeeded under %s", tc.name)
			}

			app.Close()
			w.stop()

			verifyStore, err := store.NewWithDB(filepath.Join(w.Dir, "home.db"))
			if err != nil {
				t.Fatalf("reopen home.db to verify startup mutations: %v", err)
			}
			defer verifyStore.Close()
			run, err := verifyStore.LatestUpdateRun()
			if err != nil {
				t.Fatalf("LatestUpdateRun: %v", err)
			}
			if run == nil || run.ID != updateRunID || !run.Open() || run.Phase != string(protocol.UpdatePhaseStaging) || run.Outcome != "" {
				t.Fatalf("update_run mutated during %s startup: %+v", tc.name, run)
			}
			if len(run.Outposts) != 1 || run.Outposts[0].State != store.UpdateOutpostStaging {
				t.Fatalf("update_run_outposts mutated during %s startup: %+v", tc.name, run.Outposts)
			}
			if unfinished := verifyStore.UnfinishedLaunches(); len(unfinished) != 1 || unfinished[0] != pendingLaunchID {
				t.Fatalf("session_launches mutated during %s startup: %+v", tc.name, unfinished)
			}
			closedBindings, err := verifyStore.TerminalsOfClosedAsks()
			if err != nil {
				t.Fatalf("TerminalsOfClosedAsks: %v", err)
			}
			if len(closedBindings) != 1 || closedBindings[0].SessionID != protocol.SessionID(askShellSession) {
				t.Fatalf("closed-ask terminal binding mutated during %s startup: %+v", tc.name, closedBindings)
			}
			moveCheckBindings, err := verifyStore.TerminalsOfAllMoveChecks()
			if err != nil {
				t.Fatalf("TerminalsOfAllMoveChecks: %v", err)
			}
			if len(moveCheckBindings) != 1 || moveCheckBindings[0].SessionID != protocol.SessionID(moveCheckSession) {
				t.Fatalf("move-check terminal binding mutated during %s startup: %+v", tc.name, moveCheckBindings)
			}
		})
	}

	t.Run("startup-skips-home-mutations-when-held-from-first-boot", func(t *testing.T) {
		s := testworld.NewStack(t)
		rec := homemove.Record{
			ID:   "move-startup-held",
			Side: homemove.SideFrom,
			From: homemove.Machine{ID: "self-id", Name: "home"},
			To:   homemove.Machine{ID: "outpost-1", Name: "remote-box"},
			Step: homemove.StepCommitting,
		}
		if err := homemove.Write(s.Dir, rec); err != nil {
			t.Fatalf("write home-move record: %v", err)
		}
		s.Start()
		collections, err := s.Client().DocCollections()
		if err != nil {
			t.Fatalf("DocCollections: %v", err)
		}
		for _, col := range collections.Collections {
			if col.Namespace == "core/crew" || col.Namespace == "core/garden" {
				t.Fatalf("startup declared home collection %s/%s while home was held", col.Namespace, col.Collection)
			}
		}
	})

	t.Run("home-hold-and-resume-lifecycle", func(t *testing.T) {
		daemon.VerifyHomeHoldAndResumeLifecycle(t, t.TempDir())
	})

	t.Run("home-context-lifecycle-and-role-transitions", func(t *testing.T) {
		daemon.VerifyHomeContextLifecycleAndRoleTransitions(t, t.TempDir())
	})
}
