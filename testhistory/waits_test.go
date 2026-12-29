package testhistory_test

import (
	"fmt"
	"strings"
	"testing"
	"time"

	th "github.com/victorarias/attn/testhistory"
)

func TestATestWhoseLatestCIPassesSitOutTheSameWaitIsAFixedWait(t *testing.T) {
	t.Parallel()
	start := time.Date(2026, 11, 1, 0, 0, 0, 0, time.UTC)
	timings := map[string][]int64{
		"go ./p TestWaitsOutATimer":     append(varying(5, 3_000, 0), varying(20, 90_100, 1)...),
		"go ./p TestWasDeleted":         varying(20, 90_100, 1),
		"go ./q TestDoesSlowWork":       varying(20, 20_000, 1_000),
		"go ./r TestHadItsWaitFixed":    append(varying(19, 90_100, 1), 2_000),
		"go ./s TestWaitsUnderTheFloor": varying(20, 10_000, 1),
	}
	var receipts []th.Receipt
	for unit, elapsed := range timings {
		for i, ms := range elapsed {
			receipts = append(receipts, goPass("ci", strings.Fields(unit)[1], "c00", unit, ms, start.Add(time.Duration(i)*time.Hour)))
		}
	}
	cancelled := goPass("ci", "./p", "c00", "go ./p TestOther", 1_000, start.Add(30*time.Hour))
	cancelled.Complete = false
	receipts = append(receipts, cancelled, goPass("ci", "./p", "a-pull-request", "go ./p TestOther", 1_000, start.Add(31*time.Hour)))
	for i := range 20 {
		receipts = append(receipts, goPass("local", "./t", "c00", "go ./t TestWaitsOnlyOnThisMachine", 30_000, start.Add(time.Duration(i)*time.Hour)))
	}

	want := []th.FixedWait{{Lane: "linux/amd64", Unit: "go ./p TestWaitsOutATimer", Passes: 20, MedianMS: 90_110, FastestMS: 90_100, SlowestMS: 90_119}}
	if waits := th.FixedWaits(receipts, th.NewMainline(commits(1))); fmt.Sprint(waits) != fmt.Sprint(want) {
		t.Fatalf("fixed waits = %+v, want %+v", waits, want)
	}
}

func varying(n int, ms, step int64) []int64 {
	elapsed := make([]int64, n)
	for i := range elapsed {
		elapsed[i] = ms + int64(i)*step
	}
	return elapsed
}

func goPass(kind, job, commit, unit string, ms int64, started time.Time) th.Receipt {
	return th.Receipt{
		Runner: th.RunnerGo, Source: th.Source{Kind: kind, Job: job}, Revision: th.Revision{Commit: commit}, Lane: linux,
		Command: th.Command{StartedAt: started}, Results: []th.Result{{Unit: unit, Attempt: 1, Outcome: th.Pass, ElapsedMS: &ms}}, Complete: true,
	}
}
