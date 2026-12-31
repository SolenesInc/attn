package daemon_test

import (
	"bytes"
	"fmt"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/inbox"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

const aboveTheDaemonsOwnFilesBelowTheWorktreesLargeFile = 9 << 19

func TestMailForATenderWhoseWorktreeCannotComeBackOnAFullDiskWaitsAndArrivesOnceAfterwards(t *testing.T) {
	for _, removed := range []string{"outside attn", "by attn"} {
		t.Run(removed, func(t *testing.T) { fullDiskReturn(t, removed == "by attn") })
	}
}

func fullDiskReturn(t *testing.T, saved bool) {
	s := testworld.NewStack(t, testworld.WithAgents(fakeagent.Codex))
	ended := s.PassesOf(pausepoint.TenderWorktreeReturnEnded)
	s.Start()
	app, cli := s.App(), s.Client()
	repo := reopenRepoWithOrigin(t)
	worktree, cwd := nestedWorktree(t, repo, "feat/full-disk")
	if err := os.WriteFile(filepath.Join(worktree, "web", "model.bin"), bytes.Repeat([]byte("weights "), 1<<20), 0o644); err != nil {
		t.Fatal(err)
	}
	runGit(t, worktree, "add", "-A")
	runGit(t, worktree, "commit", "-q", "-m", "add the model")
	s.SetCodexFolderTrust(cwd, "trusted")
	request := brief(cwd, "Investigate the tracked task.")
	request.Agent = protocol.Ptr(string(fakeagent.Codex))
	request.Checkout = &protocol.DelegateCheckout{Kind: protocol.DelegateCheckoutKindReuse, Branch: "feat/full-disk"}
	delegated, err := cli.Delegate(request)
	if err != nil {
		t.Fatalf("delegate: %v", err)
	}
	session, seed := string(delegated.SessionID), delegated.SeedID
	first := s.Launched(session)
	first.Prompted()
	set, err := cli.WithGardenProfile(string(protocol.Deref(delegated.ProfileID)), delegated.SessionID).SeedWait(seed, client.SeedWaitOptions{Note: waitNote, In: "6h"})
	if err != nil || set.Close == nil {
		t.Fatalf("seed wait = %+v, %v; want the tender closing", set, err)
	}
	if protocol.Deref(set.Close.PendingCompact) {
		first.Reply("Waiting. <!-- attn:state=idle -->")
	}
	awaitClosed(app, session)
	if saved {
		if deleted := deleteThroughAttn(t, app, worktree); !deleted.Success {
			t.Fatalf("deleting %s: %s", worktree, protocol.Deref(deleted.Error))
		}
	} else {
		removeOutsideAttn(t, worktree)
	}

	s.Stop()
	s.StartWritingFilesOfAtMost(aboveTheDaemonsOwnFilesBelowTheWorktreesLargeFile)
	cli = s.Client()
	if err := s.InjectSession("sender", "sender", s.Path("sender"), "claude"); err != nil {
		t.Fatal(err)
	}
	for attempt := 1; attempt <= inbox.MaxAttempts; attempt++ {
		sendAgentMessage(t, cli, "sender", seed, fmt.Sprintf("message %d", attempt))
		select {
		case <-ended:
		case <-time.After(fakeagent.HangGuard):
			s.LogDaemonTail()
			t.Fatalf("full-disk attempt %d did not end within %s", attempt, fakeagent.HangGuard)
		}
		if shown := lifeShow(t, cli, seed); shown.Seed.Wait == nil || protocol.Deref(shown.Seed.Wait.ResumeBlocked) != "" {
			t.Fatalf("after full-disk failure %d the wait is %+v, want it still waiting and not blocked", attempt, shown.Seed.Wait)
		}
	}

	s.Stop()
	s.Start()
	resumed := s.Launched(session)
	if resumed.Cwd != cwd || !resumed.Resumed || resumed.ConversationID != first.ConversationID {
		t.Fatalf("the tender came back in %q resuming %v %q, want %s resuming %s", resumed.Cwd, resumed.Resumed, resumed.ConversationID, cwd, first.ConversationID)
	}
	if got := resumed.DeliveredPrompt(); !strings.Contains(got, waitNote) {
		t.Fatalf("the woken tender received %q, want the wait note", got)
	}
	var got []string
	for _, item := range seedMail(t, s.Client(), session, seed) {
		got = append(got, item.Content)
	}
	if want := []string{"message 1", "message 2", "message 3"}; strings.Join(got, "|") != strings.Join(want, "|") {
		t.Fatalf("the woken tender reads %q, want %q once each", got, want)
	}
	if refs := savedCheckoutRefs(t, repo); len(refs) != 0 {
		t.Errorf("saved checkout refs after the tender came back = %v, want none", refs)
	}
}
