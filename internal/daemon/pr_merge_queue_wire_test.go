package daemon_test

import (
	"testing"

	"github.com/victorarias/attn/internal/github/mockserver"
	"github.com/victorarias/attn/internal/protocol"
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
