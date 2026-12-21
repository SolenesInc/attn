package daemon_test

import (
	"strings"
	"testing"

	"github.com/google/uuid"

	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/homemove"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/testworld"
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

			app.Close()
			w.stop()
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
				Markdown: "Should we ship?",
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
}
