package main_test

import (
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestADelegateWhoseAgentOutlivesARestartStillFailsWhenItExitsBeforeItsFirstTurn(t *testing.T) {
	t.Parallel()
	s := testworld.NewStack(t, testworld.WithAgents(fakeagent.Codex))
	s.Start()
	cwd := s.Path("api")
	if err := os.MkdirAll(cwd, 0o755); err != nil {
		t.Fatal(err)
	}
	request := protocol.DelegateMessage{
		Cmd: protocol.CmdDelegate, RequestID: "outlives-restart", Cwd: cwd,
		Agent: protocol.Ptr("codex"), Label: protocol.Ptr("outlives-restart"),
		Assignment: protocol.DelegateAssignment{Kind: protocol.DelegateAssignmentKindNew, Brief: protocol.Ptr("Say hello")},
	}
	boot := s.HoldNextBoot()
	accepted, err := s.Client().StartDelegation(request)
	if err != nil {
		t.Fatal(err)
	}
	boot.Await()
	s.Terminal(string(accepted.SessionID))

	s.Stop()
	exitReported := s.PauseAt(pausepoint.PtyExitRuntimeRemoved)
	resuming := s.PauseAt(pausepoint.DelegationLaunchRecovering)
	s.Start()
	resuming.Await()
	const screen = `Error: Model "gpt-5.6-sol" is ambiguous across providers`
	s.ExitAtNextBoot(1, screen)
	boot.Release()
	exitReported.Await()
	defer exitReported.Release()
	resuming.Release()
	result, err := s.Client().Delegate(request)
	for _, want := range []string{"codex exited with code 1 before its first turn", "is ambiguous across providers"} {
		if err == nil || !strings.Contains(err.Error(), want) {
			t.Errorf("after the restart the delegation = %+v, %v; want the failure to say %q", result, err, want)
		}
	}
}

func TestAHandoverInterruptedByARestartFinishesOnTheSuccessorThatOutlivedIt(t *testing.T) {
	t.Parallel()
	s := testworld.NewStack(t, testworld.WithAgents(fakeagent.Codex))
	s.AskAtEveryPoint()
	s.Start()
	cli := s.Client()
	cwd := s.Path("api")
	if err := os.MkdirAll(cwd, 0o755); err != nil {
		t.Fatal(err)
	}
	s.SetCodexFolderTrust(cwd, "trusted")
	predecessor, err := cli.Delegate(protocol.DelegateMessage{
		Cmd: protocol.CmdDelegate, RequestID: "first", Cwd: cwd, Agent: protocol.Ptr("codex"),
		Assignment: protocol.DelegateAssignment{Kind: protocol.DelegateAssignmentKindNew, Brief: protocol.Ptr("Investigate the tracked task.")},
	})
	if err != nil {
		t.Fatal(err)
	}
	s.Launched(string(predecessor.SessionID))
	handover := protocol.DelegateMessage{
		Cmd: protocol.CmdDelegate, RequestID: "handover", Cwd: cwd, Agent: protocol.Ptr("codex"),
		Assignment: protocol.DelegateAssignment{
			Kind: protocol.DelegateAssignmentKindSeed, SeedID: protocol.Ptr(predecessor.SeedID),
			Handover: &protocol.DelegateHandover{Note: protocol.Ptr("Continue from the failing test.")},
		},
	}
	boot := s.HoldNextBoot()
	started := s.PauseAt(pausepoint.LaunchTerminalStarted)
	accepted, err := cli.StartDelegation(handover)
	if err != nil {
		t.Fatal(err)
	}
	started.Await()
	boot.Await()

	s.Kill()
	s.Start()
	boot.Release()
	successor := s.Launched(string(accepted.SessionID))
	result, err := s.Client().Delegate(handover)
	if err != nil || result.SessionID != accepted.SessionID {
		t.Fatalf("after the restart the handover = %+v, %v; want it finished on %s", result, err, accepted.SessionID)
	}
	if prompt := successor.Prompted(); !strings.Contains(prompt, `seed_show({seed: "`+predecessor.SeedID+`"})`) {
		t.Errorf("the successor that outlived the restart was prompted %q, want a pointer to its seed", prompt)
	}
	shown, err := s.Client().SeedShow("", predecessor.SeedID)
	if err != nil {
		t.Fatal(err)
	}
	handoffs := 0
	for _, note := range shown.Notes {
		if note.Kind == "handoff" {
			handoffs++
		}
	}
	if stackTenderSession(shown.Seed) != accepted.SessionID || handoffs != 1 {
		t.Errorf("after the restart the seed is tended by %q with %d handoff notes, want %s with one", stackTenderSession(shown.Seed), handoffs, accepted.SessionID)
	}
	sessions := s.App().Initial.Sessions
	if len(sessions) != 2 {
		t.Errorf("after the restart there are %d sessions, want the predecessor and its one successor", len(sessions))
	}
	for _, session := range sessions {
		if session.Launch != nil {
			t.Errorf("after the handover finished, session %s still shows a launch: %+v", session.ID, session.Launch)
		}
	}
}

func TestADelegationOfASeedInterruptedByARestartFinishesOnItsAgentThatOutlivedIt(t *testing.T) {
	t.Parallel()
	s := testworld.NewStack(t, testworld.WithAgents(fakeagent.Codex))
	s.AskAtEveryPoint()
	s.Start()
	cwd := s.Path("api")
	if err := os.MkdirAll(cwd, 0o755); err != nil {
		t.Fatal(err)
	}
	s.SetCodexFolderTrust(cwd, "trusted")
	planted, err := s.Client().SeedPlant("", "Say hello", "Say hello to the team.", "", "")
	if err != nil {
		t.Fatal(err)
	}
	request := protocol.DelegateMessage{
		Cmd: protocol.CmdDelegate, RequestID: "seeded", Cwd: cwd, Agent: protocol.Ptr("codex"),
		Assignment: protocol.DelegateAssignment{Kind: protocol.DelegateAssignmentKindSeed, SeedID: protocol.Ptr(planted.ID)},
	}
	boot := s.HoldNextBoot()
	started := s.PauseAt(pausepoint.LaunchTerminalStarted)
	accepted, err := s.Client().StartDelegation(request)
	if err != nil {
		t.Fatal(err)
	}
	started.Await()
	boot.Await()

	s.Kill()
	s.Start()
	boot.Release()
	s.Launched(string(accepted.SessionID))
	result, err := s.Client().Delegate(request)
	if err != nil || result.SessionID != accepted.SessionID {
		t.Fatalf("after the restart the delegation = %+v, %v; want it finished on %s", result, err, accepted.SessionID)
	}
	shown, err := s.Client().SeedShow("", planted.ID)
	if err != nil {
		t.Fatal(err)
	}
	if tender := stackTenderSession(shown.Seed); tender != accepted.SessionID {
		t.Errorf("after the restart the seed is tended by %q, want %s", tender, accepted.SessionID)
	}
	for _, note := range shown.Notes {
		if note.Kind == "note" {
			t.Errorf("after the restart the seed carries the note %q, want none", note.Body)
		}
	}
}

func TestAfterACrashADelegationNeverAdoptsAWorktreeItCannotProveItCreated(t *testing.T) {
	t.Parallel()
	for _, row := range []struct {
		name, crashAt string
		checkout      protocol.DelegateCheckout
	}{
		{name: "a worktree that appeared before attn recorded creating it", crashAt: "delegation-worktree-journaled",
			checkout: protocol.DelegateCheckout{Kind: protocol.DelegateCheckoutKindExistingBranchWorktree, Branch: "feature/discount"}},
		{name: "a worktree that replaced the one attn created", crashAt: "delegation-worktree-owned",
			checkout: protocol.DelegateCheckout{Kind: protocol.DelegateCheckoutKindNewWorktree, Branch: "feature/discount", From: protocol.Ptr("main")}},
	} {
		t.Run(row.name, func(t *testing.T) {
			t.Parallel()
			s := testworld.NewStack(t, testworld.WithAgents(fakeagent.Codex))
			repo := s.Path("shop")
			gitRepo(t, repo)
			git := func(args ...string) {
				t.Helper()
				cmd := exec.Command("git", args...)
				cmd.Dir = repo
				if out, err := cmd.CombinedOutput(); err != nil {
					t.Fatalf("git %s: %v: %s", strings.Join(args, " "), err, out)
				}
			}
			worktree := filepath.Join(filepath.Dir(repo), "shop--feature-discount")
			request := protocol.DelegateMessage{
				Cmd: protocol.CmdDelegate, RequestID: "discount", Cwd: repo, Agent: protocol.Ptr("codex"), Checkout: &row.checkout,
				Assignment: protocol.DelegateAssignment{Kind: protocol.DelegateAssignmentKindNew, Brief: protocol.Ptr("Add a discount field")},
			}
			if row.checkout.Kind == protocol.DelegateCheckoutKindExistingBranchWorktree {
				git("branch", "feature/discount")
			}
			s.StartCrashingAt(row.crashAt)
			_, _ = s.Client().StartDelegation(request)
			s.AwaitCrash()

			if _, err := os.Stat(worktree); err == nil {
				git("worktree", "remove", "--force", worktree)
				git("branch", "-D", "feature/discount")
				git("worktree", "add", "-q", "-b", "feature/discount", worktree)
			} else {
				git("worktree", "add", "-q", worktree, "feature/discount")
			}
			work := filepath.Join(worktree, "mine.txt")
			if err := os.WriteFile(work, []byte("the user's work"), 0o644); err != nil {
				t.Fatal(err)
			}

			s.Start()
			if _, err := s.Client().Delegate(request); err == nil || !strings.Contains(err.Error(), "left untouched") {
				t.Errorf("after the crash the delegation ended with %v, want it failed leaving the worktree untouched", err)
			}
			if got, err := os.ReadFile(work); err != nil || string(got) != "the user's work" {
				t.Errorf("the worktree at %s now holds %q (%v), want the user's work intact", worktree, got, err)
			}
			if sessions := s.App().Initial.Sessions; len(sessions) != 0 {
				t.Errorf("after the refused delegation %d sessions run, want none", len(sessions))
			}
		})
	}
}

func TestADelegationCrashedAroundItsTendFinishesWithOnePlantAndOneTend(t *testing.T) {
	t.Parallel()
	for _, row := range []struct {
		name, crashAt, fails string
	}{
		{name: "after the plant", crashAt: "delegation-seed-planted"},
		{name: "after the tend", crashAt: "delegation-seed-tended"},
		{name: "after the plant, then its folder is gone", crashAt: "delegation-seed-planted", fails: "folder"},
		{name: "after the tend, then its agent exits", crashAt: "delegation-seed-tended", fails: "exit"},
		{name: "after the tend, then its agent cannot start", crashAt: "delegation-seed-tended", fails: "start"},
		{name: "during a launch step before the tend", crashAt: "launch-step-running-crash"},
	} {
		t.Run(row.name, func(t *testing.T) {
			t.Parallel()
			s := testworld.NewStack(t, testworld.WithAgents(fakeagent.Codex, fakeagent.Plug))
			cwd := s.Path("api")
			if err := os.MkdirAll(cwd, 0o755); err != nil {
				t.Fatal(err)
			}
			s.SetCodexFolderTrust(cwd, "trusted")
			agent := fakeagent.Codex
			if row.fails == "start" {
				agent = fakeagent.Plug
				s.Start()
				awaitAgentAvailable(s.App(), fakeagent.Plug)
				s.Stop()
			}
			const title = "Crash around the tend"
			request := protocol.DelegateMessage{
				Cmd: protocol.CmdDelegate, RequestID: "crash", Cwd: cwd, Agent: protocol.Ptr(string(agent)), Label: protocol.Ptr(title),
				Authorization: protocol.Ptr("Land it once its checks pass."),
				Assignment:    protocol.DelegateAssignment{Kind: protocol.DelegateAssignmentKindNew, Brief: protocol.Ptr("Say hello")},
			}
			crashing := s.PauseAt(row.crashAt)
			s.StartCrashingAt(row.crashAt)
			accepted, err := s.Client().StartDelegation(request)
			if err != nil {
				t.Fatal(err)
			}
			crashing.Await()
			crashing.Release()
			s.AwaitCrash()

			failure, sessions := "", 1
			switch row.fails {
			case "exit":
				failure = "the provider is unreachable"
				s.ExitAtNextBoot(1, "Error: "+failure)
			case "start":
				failure, sessions = "the provider is unreachable", 0
				defer s.RefusePlugLaunches("plug could not start: " + failure)()
			case "folder":
				failure, sessions = cwd, 0
				if err := os.RemoveAll(cwd); err != nil {
					t.Fatal(err)
				}
			}
			s.Start()
			result, err := s.Client().Delegate(request)
			if failure != "" {
				if err == nil || !strings.Contains(err.Error(), failure) {
					t.Fatalf("after the restart the delegation = %+v, %v; want it failed naming %q", result, err, failure)
				}
			} else if err != nil {
				t.Fatalf("after the restart the delegation = %+v, %v; want it finished", result, err)
			}

			seeds, err := s.Client().SeedList("", false, 0)
			if err != nil {
				t.Fatal(err)
			}
			var planted []string
			for _, seed := range seeds.Seeds {
				if seed.Title == title {
					planted = append(planted, seed.ID)
				}
			}
			if len(planted) != 1 {
				t.Fatalf("after the restart the garden holds %d seeds titled %q, want one", len(planted), title)
			}
			shown, err := s.Client().SeedShow("", planted[0])
			if err != nil {
				t.Fatal(err)
			}
			moves, err := s.Client().SeedNotes("", planted[0], client.SeedNotesQuery{Limit: 50, Kind: "move"})
			if err != nil {
				t.Fatal(err)
			}
			tends, failures := 0, 0
			for _, note := range moves.Notes {
				tends += strings.Count(note.Body, "delegated to ")
			}
			for _, note := range shown.Notes {
				if failure != "" && note.Kind == "note" && strings.Contains(note.Body, failure) {
					failures++
				}
			}
			wantTender, wantTends, wantFailures := accepted.SessionID, 1, 0
			switch row.fails {
			case "folder":
				wantTender, wantTends = "", 0
			case "start":
				wantTender = ""
			}
			if failure != "" {
				wantFailures = 1
			}
			if tender := stackTenderSession(shown.Seed); tends != wantTends || tender != wantTender {
				t.Errorf("after the restart the seed was tended %d times and is held by %q, want %d tends, by %q", tends, tender, wantTends, wantTender)
			}
			if failures != wantFailures {
				t.Errorf("after the restart the seed carries %d notes naming the failure, want %d: %+v", failures, wantFailures, shown.Notes)
			}
			if got := s.App().Initial.Sessions; len(got) != sessions || (sessions == 1 && got[0].ID != accepted.SessionID) {
				t.Errorf("after the restart the sessions are %+v, want %d: the delegate %s", got, sessions, accepted.SessionID)
			}
		})
	}
}
