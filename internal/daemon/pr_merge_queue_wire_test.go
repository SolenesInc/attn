package daemon_test

import (
	"path/filepath"
	"testing"

	"github.com/victorarias/attn/internal/github/mockserver"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/views"
)

func TestTheDashboardFollowsAPullRequestThroughTheMergeQueue(t *testing.T) {
	gh := mockserver.New()
	t.Cleanup(gh.Close)
	gh.AddPR(mockserver.MockPR{Repo: "acme/shop", Number: 1, Title: "Add checkout", Role: "author", MergeQueueState: "AWAITING_CHECKS", MergeQueuePosition: 2})
	gh.AddPR(mockserver.MockPR{Repo: "acme/shop", Number: 2, Title: "Fix the cart", Role: "author"})
	t.Setenv("ATTN_MOCK_GH_URL", gh.URL)
	t.Setenv("ATTN_MOCK_GH_TOKEN", "test-token")

	w := newWorld(t)
	app := w.App()
	cli := w.Client()
	assertQueue := func(what string, number int, state string, position int) {
		t.Helper()
		pr := prNumbered(t, queryPRs(t, cli, ""), number)
		if protocol.Deref(pr.MergeQueueState) != state || protocol.Deref(pr.MergeQueuePosition) != position {
			t.Errorf("%s: acme/shop#%d queue = %q at %d, want %q at %d", what, number,
				protocol.Deref(pr.MergeQueueState), protocol.Deref(pr.MergeQueuePosition), state, position)
		}
	}

	refreshPRs(t, app)
	assertQueue("first poll", 1, "AWAITING_CHECKS", 2)
	assertQueue("first poll", 2, "", 0)

	checkoutID := prNumbered(t, queryPRs(t, cli, ""), 1).ID
	fetchPRDetails(t, app, checkoutID)
	assertQueue("after a details read", 1, "AWAITING_CHECKS", 2)

	gh.UpdatePR("acme/shop", 1, func(pr *mockserver.MockPR) { pr.MergeQueueState, pr.MergeQueuePosition = "MERGEABLE", 1 })
	refreshPRs(t, app)
	assertQueue("after the queue moved", 1, "MERGEABLE", 1)

	gh.UpdatePR("acme/shop", 1, func(pr *mockserver.MockPR) { pr.MergeQueueState, pr.MergeQueuePosition = "", 0 })
	refreshPRs(t, app)
	assertQueue("after leaving the queue", 1, "", 0)
}

func TestTheShippedPullRequestsViewSaysWhereAPullRequestStandsInTheMergeQueue(t *testing.T) {
	gh := mockserver.New()
	t.Cleanup(gh.Close)
	gh.Config.SetKeepAlivesEnabled(false)
	gh.AddPR(mockserver.MockPR{Repo: "acme/shop", Number: 1, Title: "Add checkout", Role: "author", MergeQueueState: "QUEUED", MergeQueuePosition: 7})
	gh.AddPR(mockserver.MockPR{Repo: "acme/shop", Number: 2, Title: "Fix the cart", Role: "author"})
	t.Setenv("ATTN_MOCK_GH_URL", gh.URL)
	t.Setenv("ATTN_MOCK_GH_TOKEN", "test-token")
	shipped, _ := views.Shipped("pull-requests")
	inBubble(t, func(t *testing.T, w *world) {
		w.finishStartupWork()
		app, cli := w.App(), w.Client()
		placeSessions(t, w, app, cli, "s1")
		setSetting(t, app, "surfaces_enabled", "true")
		folder := w.Path("prs")
		view := filepath.Join(folder, "view.md")
		writeViewFolder(t, folder, map[string]string{"view.md": string(shipped[views.ViewFile])})
		if _, err := cli.OpenMarkdown(view, "s1"); err != nil {
			t.Fatalf("open: %v", err)
		}
		shown := awaitRunTile(app, view, 0, func(v *protocol.ViewDocument) bool {
			return len(pullRequestsOf(t, v).Yours) == 2
		})
		if len(shown.View.Problems) != 0 {
			t.Fatalf("the shipped view has problems: %+v", shown.View.Problems)
		}
		said := map[int]string{}
		for _, row := range pullRequestsOf(t, shown.View).Yours {
			said[row.Number] = row.QueueSaid
		}
		if said[1] != "Queue #7" || said[2] != "" {
			t.Errorf("queue_said by pull request = %v, want #1 to say %q and #2 nothing", said, "Queue #7")
		}
	})
}
