package daemon_test

import (
	"slices"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestReportedPullRequestsLandOnTheirSessionNewestFirstOnceUntilForgotten(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	cli := w.Client()
	panes := spawnPanes(w, w.App(), w.Path("s1"), w.Path("s2"))
	s1, s2 := panes[0].session, panes[1].session
	app := w.App()
	const url = "https://github.com/victorarias/attn/pull/71"
	const later = "https://github.com/victorarias/attn/pull/72"

	recordPullRequest(t, cli, s1, url)
	recorded := testworld.AwaitSession(app, s1, func(s protocol.Session) bool { return len(s.PullRequests) == 1 }).PullRequests[0]
	if recorded.Repository != "github.com/victorarias/attn" || recorded.Number != 71 || recorded.State != "open" {
		t.Errorf("the recorded pull request = %+v, want github.com/victorarias/attn#71 open", recorded)
	}
	if recorded.CIStatus != nil || recorded.ReviewStatus != nil || recorded.StatusFetchedAt != nil {
		t.Errorf("the recorded pull request = %+v, want no status before GitHub is asked", recorded)
	}
	recordPullRequest(t, cli, s1, later)
	recordPullRequest(t, cli, s1, url)
	if got := pullNumbers(queriedSession(t, cli, s1)); !slices.Equal(got, []int{72, 71}) {
		t.Errorf("s1's pull requests after recording #71 again = %v, want [72 71]", got)
	}
	for _, refused := range []struct {
		name, session, url string
		wants              []string
	}{
		{"a url that is not a pull request", s1, "https://github.com/victorarias/attn/issues/12", []string{"pull request url"}},
		{"a session the daemon never heard of", "typo", url, []string{"unknown session", "typo"}},
	} {
		err := cli.RecordPullRequestCreated(protocol.SessionID(refused.session), refused.url)
		for _, want := range refused.wants {
			if err == nil || !strings.Contains(err.Error(), want) {
				t.Errorf("%s = %v, want a refusal naming %q", refused.name, err, want)
			}
		}
	}
	recordPullRequest(t, cli, s2, "https://ghe.example.test/acme/widget/pull/12")
	recordPullRequest(t, cli, s2, url)
	testworld.AwaitSession(app, s2, func(s protocol.Session) bool {
		return slices.Equal(pullNumbers(s), []int{71, 12}) && s.PullRequests[1].Repository == "ghe.example.test/acme/widget"
	})

	beforeForget := app.EventCount()
	if err := cli.ForgetSessionPullRequest(protocol.SessionID(s1), url); err != nil {
		t.Fatalf("forget: %v", err)
	}
	testworld.AwaitSessionSince(app, beforeForget, s1, func(s protocol.Session) bool { return slices.Equal(pullNumbers(s), []int{72}) })
	if landed := pullRequestChangesOf(app, s1); !slices.EqualFunc(landed, [][]int{{71}, {72, 71}, {72}}, slices.Equal) {
		t.Errorf("s1's pull requests reached the app as %v, want #71 once, then #72 above it, then #72 alone", landed)
	}
	if err := cli.ForgetSessionPullRequest(protocol.SessionID(s1), url); err == nil || !strings.Contains(err.Error(), "no pull request") {
		t.Errorf("forgetting twice = %v, want it to say there is no such pull request", err)
	}
	if got := pullNumbers(queriedSession(t, cli, s2)); !slices.Equal(got, []int{71, 12}) {
		t.Errorf("s2's pull requests after s1 forgot #71 = %v, want its own kept", got)
	}
	if err := cli.UpdateState(protocol.TerminalID(w.Terminal(s1)), protocol.StateWorking); err != nil {
		t.Fatal(err)
	}
	if got := pullNumbers(queriedSession(t, cli, s1)); !slices.Equal(got, []int{72}) {
		t.Errorf("a later state report restored the forgotten pull request: %v", got)
	}

	seen := map[string][]int{}
	for _, session := range w.App().Initial.Sessions {
		seen[string(session.ID)] = pullNumbers(session)
	}
	if !slices.Equal(seen[s1], []int{72}) || !slices.Equal(seen[s2], []int{71, 12}) {
		t.Errorf("a new app sees pull requests %v, want s1's #72 and s2's #71 and #12", seen)
	}

	recordPullRequest(t, cli, s1, url)
	if got := pullNumbers(queriedSession(t, cli, s1)); !slices.Equal(got, []int{71, 72}) {
		t.Errorf("recording the forgotten pull request again = %v, want [71 72]", got)
	}
}

func pullRequestChangesOf(app *testworld.Peer, id string) [][]int {
	changes := [][]int{}
	previous := []int{}
	for _, update := range sessionUpdatesOf(app, id) {
		if numbers := pullNumbers(update); !slices.Equal(numbers, previous) {
			changes = append(changes, numbers)
			previous = numbers
		}
	}
	return changes
}
