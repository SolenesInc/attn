package github_test

import (
	"context"
	"net/http"
	"testing"

	"github.com/victorarias/attn/internal/github"
	"github.com/victorarias/attn/internal/github/mockserver"
	"github.com/victorarias/attn/internal/protocol"
)

func TestFetchAllMarksTheMergeQueueEntriesOfPullRequests(t *testing.T) {
	gh := mockserver.New()
	t.Cleanup(gh.Close)
	gh.AddPR(mockserver.MockPR{Repo: "acme/shop", Number: 1, Role: "author", MergeQueueState: "QUEUED", MergeQueuePosition: 2})
	gh.AddPR(mockserver.MockPR{Repo: "acme/shop", Number: 2, Role: "author"})
	gh.AddPR(mockserver.MockPR{Repo: "acme/api", Number: 3, Role: "reviewer", MergeQueueState: "AWAITING_CHECKS", MergeQueuePosition: 1})

	client, err := github.NewClientForHost(context.Background(), t.Logf, "github.com", gh.URL, "test-token")
	if err != nil {
		t.Fatal(err)
	}
	prs, err := client.FetchAll()
	if err != nil {
		t.Fatalf("FetchAll: %v", err)
	}

	type queued struct {
		state    string
		position int
	}
	got := map[string]queued{}
	for _, pr := range prs {
		got[pr.ID] = queued{protocol.Deref(pr.MergeQueueState), protocol.Deref(pr.MergeQueuePosition)}
	}
	want := map[string]queued{
		"github.com:acme/shop#1": {"QUEUED", 2},
		"github.com:acme/shop#2": {},
		"github.com:acme/api#3":  {"AWAITING_CHECKS", 1},
	}
	for id, entry := range want {
		if got[id] != entry {
			t.Errorf("%s merge queue entry = %+v, want %+v", id, got[id], entry)
		}
	}
	if len(got) != len(want) {
		t.Errorf("FetchAll returned %d pull requests, want %d", len(got), len(want))
	}
}

func TestFetchAllStillListsPullRequestsWhenTheMergeQueueLookupFails(t *testing.T) {
	gh := mockserver.New()
	t.Cleanup(gh.Close)
	gh.GraphQLHTTPStatus = http.StatusNotFound
	gh.AddPR(mockserver.MockPR{Repo: "acme/shop", Number: 1, Role: "author", MergeQueueState: "QUEUED", MergeQueuePosition: 1})
	client, err := github.NewClientForHost(context.Background(), t.Logf, "github.com", gh.URL, "test-token")
	if err != nil {
		t.Fatal(err)
	}
	prs, err := client.FetchAll()
	if err != nil {
		t.Fatalf("FetchAll with GraphQL answering 404: %v", err)
	}
	if len(prs) != 1 || protocol.Deref(prs[0].MergeQueueState) != "" {
		t.Errorf("FetchAll = %+v, want the one pull request, unmarked", prs)
	}
}
