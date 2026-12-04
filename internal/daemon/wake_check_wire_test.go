package daemon_test

import (
	"os"
	"slices"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func wakeCheckOf(t *testing.T, cli *client.Client, seed string) protocol.WakeCheck {
	t.Helper()
	wait := lifeShow(t, cli, seed).Seed.Wait
	if wait == nil || wait.Ended != nil || wait.Check == nil {
		t.Fatalf("the wait of %s is %+v, want it open with a wake check", seed, wait)
	}
	return *wait.Check
}

func wakesOK(t *testing.T, cli *client.Client, seed, after string) {
	t.Helper()
	if check := wakeCheckOf(t, cli, seed); check.State != protocol.WakeCheckStateOk || check.Reason != nil {
		t.Fatalf("after %s the wake check of %s is %s (%q), want ok with no reason", after, seed, check.State, protocol.Deref(check.Reason))
	}
}

func atRisk(t *testing.T, cli *client.Client, seed, reason string) {
	t.Helper()
	if check := wakeCheckOf(t, cli, seed); check.State != protocol.WakeCheckStateAtRisk || !strings.Contains(protocol.Deref(check.Reason), reason) {
		t.Fatalf("the wake check of %s is %s (%q), want at_risk naming %q", seed, check.State, protocol.Deref(check.Reason), reason)
	}
}

func TestAWaitWhoseTendersWorktreeIsRemovedIsAtRiskRefusesANewWaitAndClearsWhenItIsBack(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	cli := w.Client()
	delegated := seedResumeDelegate(t, w, fakeagent.Codex, "api")
	tender := w.Launched(string(delegated.SessionID))
	tender.Prompted()
	waitingAndClosed(t, w, cli, delegated, tender)
	wakesOK(t, cli, delegated.SeedID, "the tender closed")

	if err := os.RemoveAll(delegated.Directory); err != nil {
		t.Fatal(err)
	}
	reason := "the original directory no longer exists"
	atRisk(t, cli, delegated.SeedID, reason)

	asUser := cli.WithGardenProfile(protocol.Deref(delegated.ProfileID), "")
	_, err := asUser.SeedWait(delegated.SeedID, client.SeedWaitOptions{Note: "Look again tomorrow.", In: "24h"})
	if err == nil || !strings.Contains(err.Error(), reason) || !strings.Contains(err.Error(), "--handover") {
		t.Fatalf("a new wait on %s while its tender's worktree is gone = %v, want a refusal naming %q and the handover", delegated.SeedID, err, reason)
	}
	if wait := lifeShow(t, cli, delegated.SeedID).Seed.Wait; wait == nil || wait.Note != waitNote {
		t.Fatalf("the refused wait replaced the open one: %+v", wait)
	}

	if err := os.MkdirAll(delegated.Directory, 0o755); err != nil {
		t.Fatal(err)
	}
	wakesOK(t, cli, delegated.SeedID, "the worktree came back")
}

func TestAPullRequestWaitWithNoWatchForItsSeedIsAtRiskUntilTheSeedWatchesItAgain(t *testing.T) {
	serveWatchedPullRequest(t, watchedPullRequestGitHub{state: "OPEN", mergeStateStatus: "BLOCKED"})
	w := newWorld(t, fakeagent.Codex)
	cli := w.Client()
	delegated := seedResumeDelegate(t, w, fakeagent.Codex, "pull-request-wait")
	session, seed := delegated.SessionID, delegated.SeedID
	w.Launched(string(session)).Prompted()
	asTender := cli.WithGardenProfile(protocol.Deref(delegated.ProfileID), session)
	if _, err := asTender.SeedWait(seed, client.SeedWaitOptions{Note: waitNote, In: "6h", PullRequests: []string{watchedPullRequestURL}, Stay: true}); err != nil {
		t.Fatalf("seed wait --pr: %v", err)
	}
	wakesOK(t, cli, seed, "--pr addressed the watch to the seed")

	if err := cli.UnwatchSessionPullRequest(session, seed, watchedPullRequestURL); err != nil {
		t.Fatalf("unwatch the pull request for %s: %v", seed, err)
	}
	atRisk(t, cli, seed, "no watch on github.com:victorarias/attn#71 sends its updates to "+seed)
	if err := cli.WatchSessionPullRequest(session, "", watchedPullRequestURL, protocol.PullRequestWatchModeGreen, ""); err != nil {
		t.Fatalf("watch the pull request for the session: %v", err)
	}
	atRisk(t, cli, seed, "attn pr watch "+watchedPullRequestURL+" --seed "+seed)

	if err := cli.WatchSessionPullRequest(session, seed, watchedPullRequestURL, protocol.PullRequestWatchModeGreen, ""); err != nil {
		t.Fatalf("watch the pull request for %s again: %v", seed, err)
	}
	wakesOK(t, cli, seed, "the watch was addressed to the seed again")
}

func TestATenderWaitingOnItsPullRequestWithItsSessionClosedIsResumedWhenTheChecksFail(t *testing.T) {
	gh := serveWatchedPullRequest(t, watchedPullRequestGitHub{state: "OPEN", mergeStateStatus: "BLOCKED"})
	w := newWorld(t, fakeagent.Codex)
	cli := w.Client()
	delegated := seedResumeDelegate(t, w, fakeagent.Codex, "release")
	session, seed := delegated.SessionID, delegated.SeedID
	first := w.Launched(string(session))
	first.Prompted()
	if err := cli.WatchSessionPullRequest(session, "", watchedPullRequestURL, protocol.PullRequestWatchModeGreen, ""); err != nil {
		t.Fatalf("the tender watches its pull request: %v", err)
	}

	waiting, err := cli.WithGardenProfile(protocol.Deref(delegated.ProfileID), session).
		SeedWait(seed, client.SeedWaitOptions{Note: waitNote, In: "6h", PullRequests: []string{watchedPullRequestURL}})
	if err != nil {
		t.Fatalf("seed wait --pr: %v", err)
	}
	endsTurnAndCloses(t, w, waiting, first)
	set := lifeShow(t, cli, seed).Seed.Wait
	if set == nil || !slices.Contains(set.Conditions, protocol.SeedWaitCondition{Kind: protocol.SeedWaitConditionKindPullRequest, Target: "github.com:victorarias/attn#71"}) {
		t.Fatalf("the wait of %s is %+v, want the pull request among its conditions", seed, set)
	}
	if len(set.PullRequests) != 1 || set.PullRequests[0].URL != watchedPullRequestURL || set.Check == nil || set.Check.State != protocol.WakeCheckStateOk {
		t.Fatalf("the wait of %s watches %+v with check %+v, want the tender's watch moved to the seed and the wake ok", seed, set.PullRequests, set.Check)
	}
	stillClosed(t, cli, delegated, "the pending checks")

	gh.set(func(gh *watchedPullRequestGitHub) { gh.failedChecks = []string{"Daemon (1)"} })
	w.tickSchedulesUntil("the failed checks resume the tender", func() bool { return protocol.Deref(showSession(t, cli, string(session)).ClosedAt) == "" })
	resumed := w.Launched(string(session))
	if !resumed.Resumed || resumed.ConversationID != first.ConversationID {
		t.Fatalf("the failed checks ran %s %q, want them resuming conversation %s", resumed.Harness, resumed.Argv, first.ConversationID)
	}
	if got := resumed.DeliveredPrompt(); !strings.Contains(got, waitNote) {
		t.Fatalf("the tender woken by the failed checks received %q, want its note", got)
	}
	if mail := readInbox(t, cli, string(session), 0).Items; len(mail) != 1 || mail[0].Address != "seed:"+seed ||
		!strings.Contains(mail[0].Content, "Pull request monitor: checks failed") || !strings.Contains(mail[0].Content, "Daemon (1)") {
		t.Fatalf("the tender woken by the failed checks holds %+v, want one update to its seed naming the failed check, and none to the session whose watch moved", mail)
	}
	endedBy(t, cli, seed, protocol.SeedWaitEndCauseCondition, true)
}

func TestATenderClosingItselfIntoAWaitItCouldNotWakeFromIsRefusedAndStaysOpen(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	cli := w.Client()
	delegated := seedResumeDelegate(t, w, fakeagent.Codex, "gone")
	w.Launched(string(delegated.SessionID)).Prompted()
	if err := os.RemoveAll(delegated.Directory); err != nil {
		t.Fatal(err)
	}

	asTender := cli.WithGardenProfile(protocol.Deref(delegated.ProfileID), delegated.SessionID)
	_, err := asTender.SeedWait(delegated.SeedID, client.SeedWaitOptions{Note: waitNote, In: "6h"})
	if reason := "the original directory no longer exists"; err == nil || !strings.Contains(err.Error(), reason) {
		t.Fatalf("a tender whose worktree is gone closing itself into a wait = %v, want a refusal naming %q", err, reason)
	}
	if wait := lifeShow(t, cli, delegated.SeedID).Seed.Wait; wait != nil {
		t.Fatalf("the refused wait was set: %+v", wait)
	}
	if closed := protocol.Deref(showSession(t, cli, string(delegated.SessionID)).ClosedAt); closed != "" {
		t.Fatalf("the refused wait closed its tender at %s, want it open", closed)
	}
}

func TestPullRequestFeedbackPostedBeforeAWaitMovesTheWatchToTheSeedStillReachesTheTender(t *testing.T) {
	gh := serveWatchedPullRequest(t, watchedPullRequestGitHub{state: "OPEN", mergeStateStatus: "BLOCKED"})
	w := newWorld(t, fakeagent.Codex)
	app, cli := w.App(), w.Client()
	delegated := seedResumeDelegate(t, w, fakeagent.Codex, "feedback")
	session, seed := delegated.SessionID, delegated.SeedID
	w.Launched(string(session)).Prompted()
	if err := cli.WatchSessionPullRequest(session, "", watchedPullRequestURL, protocol.PullRequestWatchModeGreen, ""); err != nil {
		t.Fatalf("the tender watches its pull request: %v", err)
	}
	awaitWatchedPullRequest(app, string(session), func(pr protocol.SessionPullRequest) bool { return protocol.Deref(pr.ReadinessState) == "blocked" })

	gh.set(func(gh *watchedPullRequestGitHub) {
		gh.comments = append(gh.comments, map[string]any{
			"id": "comment-review", "bodyText": "Split the migration", "createdAt": "2026-11-04T10:00:00Z",
			"author": map[string]any{"__typename": "User", "login": "reviewer"},
		})
	})
	if _, err := cli.WithGardenProfile(protocol.Deref(delegated.ProfileID), session).
		SeedWait(seed, client.SeedWaitOptions{Note: waitNote, In: "6h", PullRequests: []string{watchedPullRequestURL}, Stay: true}); err != nil {
		t.Fatalf("seed wait --pr: %v", err)
	}

	var mail []protocol.AgentInboxItem
	w.tickSchedulesUntil("the moved watch reports the comment", func() bool {
		mail = append(mail, readInbox(t, cli, string(session), 0).Items...)
		return strings.Contains(inboxContents(mail), "Split the migration")
	})
	for _, item := range mail {
		if strings.Contains(item.Content, "Split the migration") && item.Address != "seed:"+seed {
			t.Fatalf("the comment reached %s, want the seed's mailbox", item.Address)
		}
	}
}

func TestWakeCheckReportsTenderResumeOffAndProjectsSettingAndCrewChanges(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app, cli := w.App(), w.Client()
	delegated := seedResumeDelegate(t, w, fakeagent.Codex, "off-check")
	tender := w.Launched(string(delegated.SessionID))
	tender.Prompted()
	waitingAndClosed(t, w, cli, delegated, tender)
	wakesOK(t, cli, delegated.SeedID, "the tender closed")

	awaitWakeCheck := func(mark int, seed string, state protocol.WakeCheckState, reason string) {
		t.Helper()
		testworld.AwaitSince(app, mark, protocol.EventGardenSeedsChanged, func(m protocol.GardenSeedsChangedMessage) bool {
			return slices.ContainsFunc(m.Seeds, func(s protocol.Seed) bool {
				return s.ID == seed && s.Wait != nil && s.Wait.Check != nil &&
					s.Wait.Check.State == state && (reason == "" || strings.Contains(protocol.Deref(s.Wait.Check.Reason), reason))
			})
		})
	}

	mark := len(app.Log())
	setSetting(t, app, "garden.tender_resume", "off")
	awaitWakeCheck(mark, delegated.SeedID, protocol.WakeCheckStateAtRisk, "garden.tender_resume=off")

	mark = len(app.Log())
	setSetting(t, app, "garden.tender_resume", "on")
	awaitWakeCheck(mark, delegated.SeedID, protocol.WakeCheckStateOk, "")

	if _, err := cli.CrewCreate("Fern", "codex"); err != nil {
		t.Fatal(err)
	}
	day, err := cli.CrewStart("Fern", "", "")
	if err != nil {
		t.Fatal(err)
	}
	w.Launched(string(day.SessionID)).Prompted()
	memberSeed := plantSeedAs(t, cli, string(day.SessionID), "Wait on member")
	lifeMove(t, cli, string(day.SessionID), memberSeed, "tend", "", "")
	if _, err := cli.WithGardenProfile("", day.SessionID).SeedWait(memberSeed, client.SeedWaitOptions{Note: waitNote, In: "6h", Stay: true}); err != nil {
		t.Fatalf("member seed wait: %v", err)
	}
	wakesOK(t, cli, memberSeed, "member wait set")

	mark = len(app.Log())
	retireCrew(t, cli, "fern")
	awaitWakeCheck(mark, memberSeed, protocol.WakeCheckStateAtRisk, "retired")
}

func TestSeedWaitWithPRRefusesToCloseWhenTheSessionHoldsAnUnreadPRWatchNotice(t *testing.T) {
	gh := serveWatchedPullRequest(t, watchedPullRequestGitHub{state: "OPEN", mergeStateStatus: "BLOCKED"})
	w := newWorld(t, fakeagent.Codex)
	app, cli := w.App(), w.Client()
	delegated := seedResumeDelegate(t, w, fakeagent.Codex, "unread-pr-wait")
	session, seed := delegated.SessionID, delegated.SeedID
	first := w.Launched(string(session))
	first.Prompted()
	if err := cli.WatchSessionPullRequest(session, "", watchedPullRequestURL, protocol.PullRequestWatchModeGreen, ""); err != nil {
		t.Fatalf("watch PR: %v", err)
	}
	awaitWatchedPullRequest(app, string(session), func(pr protocol.SessionPullRequest) bool { return protocol.Deref(pr.ReadinessState) == "blocked" })

	gh.set(func(gh *watchedPullRequestGitHub) { gh.mergeStateStatus = "CLEAN" })
	w.tickSchedulesUntil("the PR ready notice arrives in the session inbox", func() bool {
		prs, err := cli.PullRequests(session, "")
		return err == nil && len(prs) == 1 && protocol.Deref(prs[0].ReadinessState) == "ready"
	})

	asTender := cli.WithGardenProfile(protocol.Deref(delegated.ProfileID), session)
	_, err := asTender.SeedWait(seed, client.SeedWaitOptions{Note: waitNote, In: "6h", PullRequests: []string{watchedPullRequestURL}})
	if err == nil || !strings.Contains(err.Error(), "unread item(s)") {
		t.Fatalf("seed wait --pr with an unread PR notice on the session = %v, want unread wake refusal", err)
	}
	if wait := lifeShow(t, cli, seed).Seed.Wait; wait != nil {
		t.Fatalf("the refused wait was saved: %+v", wait)
	}
	if closed := protocol.Deref(showSession(t, cli, string(session)).ClosedAt); closed != "" {
		t.Fatalf("the refused wait closed its tender at %s", closed)
	}

	if mail := readInbox(t, cli, string(session), 0).Items; len(mail) == 0 {
		t.Fatal("expected the unread PR notice in the session inbox")
	}
	if _, err := asTender.SeedWait(seed, client.SeedWaitOptions{Note: waitNote, In: "6h", PullRequests: []string{watchedPullRequestURL}}); err != nil {
		t.Fatalf("seed wait --pr after reading the PR notice: %v", err)
	}
}
