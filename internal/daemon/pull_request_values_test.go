package daemon_test

import (
	"testing"
	"time"

	"github.com/victorarias/attn/internal/daemon"
	"github.com/victorarias/attn/internal/rustvalues"
)

func TestThePullRequestsOfTheRustDaemon(t *testing.T) {
	now := time.Date(2026, 12, 25, 12, 0, 0, 0, time.UTC)
	ago := func(d time.Duration) string { return now.Add(-d).Format(time.RFC3339) }
	var values struct {
		Due      []daemon.PullRequestDueCase         `json:"due"`
		Observed []daemon.PullRequestObservationCase `json:"observed"`
		News     []daemon.PullRequestNewsCase        `json:"news"`
	}
	values.Due = []daemon.PullRequestDueCase{
		{},
		{Checked: "not a date"},
		{Checked: ago(-time.Hour)},
		{Checked: ago(30 * time.Second), Watched: true},
		{Checked: ago(29 * time.Second), Watched: true},
		{Checked: ago(30 * time.Second), Activity: ago(3*time.Minute - time.Second)},
		{Checked: ago(30 * time.Second), Activity: ago(3 * time.Minute)},
		{Checked: ago(30 * time.Second), Activity: ago(-time.Hour)},
		{Checked: ago(2 * time.Minute), Activity: ago(10*time.Minute - time.Second)},
		{Checked: ago(2 * time.Minute), Activity: ago(10 * time.Minute)},
		{Checked: ago(10 * time.Minute), Activity: ago(10 * time.Minute)},
		{Checked: ago(10*time.Minute - time.Second)},
		{Checked: ago(10 * time.Minute)},
	}
	for i := range values.Due {
		values.Due[i].Due = daemon.PullRequestDue(values.Due[i], now)
	}
	values.Observed = []daemon.PullRequestObservationCase{
		{},
		{State: "OPEN", Merged: true, Checks: []string{"SUCCESS"}, Decision: " approved "},
		{State: "MERGED", Checks: []string{"pending", "success"}, Decision: "CHANGES_REQUESTED"},
		{State: "CLOSED", Merged: true, Checks: []string{"pending", "Failed"}, Decision: "REVIEW_REQUIRED"},
		{State: "CLOSED", Checks: []string{"failure"}, Decision: "SOMETHING_ELSE"},
		{State: "open", Checks: []string{"neutral"}},
	}
	for i := range values.Observed {
		values.Observed[i].Status = daemon.PullRequestObserved(values.Observed[i])
	}
	values.News = []daemon.PullRequestNewsCase{
		{To: "session:s-1", Event: "ready:abc", Kind: "ready"},
		{To: "seed:s-7k3f9m", Event: "ready:abc", Kind: "checks_failed", Details: []string{"unit", " ", " lint ", "Build"}},
		{To: "member:alex", Event: "e1", Kind: "thread_reopened", Details: []string{"a.go:3"}},
		{To: "session:s-1", Event: "not-found", Kind: "watch ended", Details: []string{"two\nlines"}},
		{To: "session:s-1", Event: "x", Kind: "some_other_kind"},
	}
	for i := range values.News {
		values.News[i] = daemon.PullRequestNews(values.News[i], "github.com:o/r#7", "2026-12-25T10:00:00.5Z")
	}
	rustvalues.Matches(t, "../../rust/attnd/testdata/pull_requests.json", values)
}
