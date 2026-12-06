package daemon_test

import (
	"fmt"
	"slices"
	"testing"

	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestASessionsPullRequestsComeBackNewestFirstAndOncePerSession(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app := w.App()
	cli := w.Client()
	s1 := w.Spawn(app, fakeagent.Claude, w.Path("shop"))
	s2 := w.Spawn(app, fakeagent.Claude, w.Path("shop"))
	recordPullRequest(t, cli, s1, shopPull(1))
	recordPullRequest(t, cli, s1, shopPull(2))
	recordPullRequest(t, cli, s2, shopPull(1))
	recordPullRequest(t, cli, s1, shopPull(1))
	if got := pullNumbers(queriedSession(t, cli, s1)); !slices.Equal(got, []int{2, 1}) {
		t.Errorf("first session's pull requests after recording #1 again = %v, want [2 1]", got)
	}
	if got := pullNumbers(queriedSession(t, cli, s2)); !slices.Equal(got, []int{1}) {
		t.Errorf("second session's pull requests = %v, want [1]", got)
	}

	if err := cli.ForgetSessionPullRequest(protocol.SessionID(s1), shopPull(1)); err != nil {
		t.Fatalf("forget: %v", err)
	}
	testworld.AwaitSession(app, s1, func(s protocol.Session) bool { return slices.Equal(pullNumbers(s), []int{2}) })
	if got := pullNumbers(queriedSession(t, cli, s2)); !slices.Equal(got, []int{1}) {
		t.Errorf("second session's pull requests after the first forgot #1 = %v, want its own kept", got)
	}
	if err := cli.UpdateState(protocol.TerminalID(w.Terminal(s1)), protocol.StateWorking); err != nil {
		t.Fatal(err)
	}
	if got := pullNumbers(queriedSession(t, cli, s1)); !slices.Equal(got, []int{2}) {
		t.Fatalf("a later state report restored the forgotten pull request: %v", got)
	}
	recordPullRequest(t, cli, s1, shopPull(1))
	if got := pullNumbers(queriedSession(t, cli, s1)); !slices.Equal(got, []int{1, 2}) {
		t.Fatalf("reporting the forgotten pull request again = %v, want [1 2]", got)
	}
}

func TestADriverReportsPullRequestsOnlyForItsOwnRun(t *testing.T) {
	inBubbleWithAgents(t, func(t *testing.T, w *world) {
		app, cli := w.App(), w.Client()
		driver := connectDriver(t, w, "snipe-plugin", "snipe", map[string]bool{"state_reporting": true})
		session, run := spawnDriven(w, app, driver, w.Path("shop"))
		for _, refusal := range []struct{ session, run, url string }{
			{run.SessionID, "another-run", shopPull(1)},
			{"unknown-terminal", run.RunID, shopPull(1)},
			{run.SessionID, run.RunID, "https://github.com/acme/shop"},
		} {
			if err := driver.report("session.report_pull_request", map[string]any{
				"session_id": refusal.session, "run_id": refusal.run, "url": refusal.url,
			}); err == nil {
				t.Fatalf("accepted invalid report %+v", refusal)
			}
		}
		if got := pullNumbers(queriedSession(t, cli, session)); len(got) != 0 {
			t.Fatalf("refused reports recorded pull requests %v", got)
		}
		driver.mustReport("session.report_pull_request", map[string]any{
			"session_id": run.SessionID, "run_id": run.RunID, "url": shopPull(2),
		})
		testworld.AwaitSession(app, session, func(s protocol.Session) bool {
			return slices.Equal(pullNumbers(s), []int{2})
		})
	})
}

func shopPull(number int) string {
	return fmt.Sprintf("https://github.com/acme/shop/pull/%d", number)
}

func recordPullRequest(t *testing.T, cli *client.Client, session, url string) {
	t.Helper()
	if err := cli.RecordPullRequestCreated(protocol.SessionID(session), url); err != nil {
		t.Fatalf("%s records %s: %v", session, url, err)
	}
}

func pullNumbers(s protocol.Session) []int {
	numbers := make([]int, 0, len(s.PullRequests))
	for _, pr := range s.PullRequests {
		numbers = append(numbers, pr.Number)
	}
	return numbers
}

func seedStatus(t *testing.T, cli *client.Client, seed string) string {
	t.Helper()
	shown, err := cli.SeedShow("", seed)
	if err != nil {
		t.Fatalf("show %s: %v", seed, err)
	}
	return shown.Seed.Status
}
