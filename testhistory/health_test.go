package testhistory_test

import (
	"fmt"
	"reflect"
	"sort"
	"testing"

	"pgregory.net/rapid"

	th "github.com/victorarias/attn/testhistory"
)

var (
	mac       = th.Lane{OS: "darwin", Arch: "arm64"}
	linux     = th.Lane{OS: "linux", Arch: "amd64"}
	raceLinux = th.Lane{OS: "linux", Arch: "amd64", Race: true}
)

const machine = "local 10cpu/32GB"

func commits(n int) []string {
	list := make([]string, n)
	for i := range list {
		list[i] = fmt.Sprintf("c%02d", i)
	}
	return list
}

type at struct {
	commit string
	lane   th.Lane
	dirty  bool
}

func on(commit string, lane th.Lane, dirty ...bool) at {
	return at{commit: commit, lane: lane, dirty: len(dirty) > 0 && dirty[0]}
}

func receipt(where at, results ...th.Result) th.Receipt {
	r := th.Receipt{
		Schema: th.Schema, InvocationID: fmt.Sprintf("%s-%s-%d", where.commit, where.lane, len(results)),
		Revision:    th.Revision{Commit: where.commit},
		Lane:        where.lane,
		Runner:      th.RunnerCargo,
		Diagnostics: th.Diagnostics{MachineClass: machine},
		Results:     results,
	}
	if len(results) > 0 {
		r.Runner = th.UnitRunner(results[0].Unit)
	}
	if where.dirty {
		r.Revision.DirtyFingerprint = "sha256:dirty"
	}
	return r
}

func result(unit string, outcome th.Outcome) th.Result {
	return th.Result{Unit: unit, Attempt: 1, Outcome: outcome}
}

func caseResult(unit, name string, outcome th.Outcome) th.Result {
	return th.Result{Unit: unit, Case: name, Attempt: 1, Outcome: outcome}
}

func filtered(r th.Receipt) th.Receipt {
	r.Command.Argv = []string{"cargo", "test", "-p", "a", "--lib", "scrolls"}
	return r
}

func cached(unit string) th.Result {
	return th.Result{Unit: unit, Attempt: 1, Outcome: th.Pass, Cached: true}
}

const unit = "cargo a --lib"

func laneOf(lanes []th.LaneStanding, name string) (th.LaneStanding, bool) {
	for _, lane := range lanes {
		if lane.Lane == name {
			return lane, true
		}
	}
	return th.LaneStanding{}, false
}

func TestHealthFollowsTheSpecification(t *testing.T) {
	main := th.NewMainline(commits(6))
	cases := []struct {
		name     string
		receipts []th.Receipt
		lane     string
		present  bool
		anchor   string
		passes   int
		cases    []string
	}{
		{name: "passes after a failure in the same lane clear it",
			receipts: []th.Receipt{
				receipt(on("c00", mac), result(unit, th.Pass)),
				receipt(on("c02", mac), result(unit, th.Fail)),
				receipt(on("c03", mac), result(unit, th.Pass)),
				receipt(on("c05", mac), result(unit, th.Pass)),
			}, lane: "darwin/arm64", present: true, anchor: "c02", passes: 2},
		{name: "cached passes, skips, expected failures and interruptions clear nothing",
			receipts: []th.Receipt{
				receipt(on("c01", mac), result(unit, th.Fail)),
				receipt(on("c02", mac), cached(unit)),
				receipt(on("c03", mac), result(unit, th.Skip)),
				receipt(on("c04", mac), result(unit, th.ExpectedFailure)),
				receipt(on("c05", mac), result(unit, th.Interrupted)),
			}, lane: "darwin/arm64", present: true, anchor: "c01"},
		{name: "repeated passes at one revision are one vote",
			receipts: []th.Receipt{
				receipt(on("c01", mac), result(unit, th.Fail)),
				receipt(on("c02", mac), result(unit, th.Pass)),
				receipt(on("c02", mac), result(unit, th.Pass), result(unit, th.Pass)),
				receipt(on("c02", mac), result(unit, th.Pass), result(unit, th.Pass), result(unit, th.Pass)),
			}, lane: "darwin/arm64", present: true, anchor: "c01", passes: 1},
		{name: "a failure wins over a pass at the same revision",
			receipts: []th.Receipt{
				receipt(on("c01", mac), result(unit, th.Pass)),
				receipt(on("c03", mac), result(unit, th.Pass)),
				receipt(on("c03", mac), result(unit, th.Pass), result(unit, th.Fail)),
				receipt(on("c04", mac), result(unit, th.Pass)),
			}, lane: "darwin/arm64", present: true, anchor: "c03", passes: 1},
		{name: "a retried attempt that failed is a failure",
			receipts: []th.Receipt{
				receipt(on("c02", mac), th.Result{Unit: unit, Case: "renders", Attempt: 1, Outcome: th.Fail, Detail: "retried"},
					th.Result{Unit: unit, Case: "renders", Attempt: 2, Outcome: th.Pass}, result(unit, th.Pass)),
			}, lane: "darwin/arm64", present: true, anchor: "c02", cases: []string{"renders"}},
		{name: "a pass must cover the cases that failed",
			receipts: []th.Receipt{
				receipt(on("c01", mac), caseResult(unit, "renders", th.Fail), result(unit, th.Fail)),
				filtered(receipt(on("c02", mac), caseResult(unit, "scrolls", th.Pass), result(unit, th.Pass))),
				receipt(on("c03", mac), caseResult(unit, "renders", th.Skip), result(unit, th.Pass)),
				receipt(on("c04", mac), caseResult(unit, "renders", th.Pass), result(unit, th.Pass)),
			}, lane: "darwin/arm64", present: true, anchor: "c01", passes: 1, cases: []string{"renders"}},
		{name: "a whole run that passes without a failed case it no longer has clears it",
			receipts: []th.Receipt{
				receipt(on("c01", mac), caseResult(unit, "renders", th.Fail), result(unit, th.Fail)),
				receipt(on("c02", mac), caseResult(unit, "renders its rows", th.Pass), result(unit, th.Pass)),
			}, lane: "darwin/arm64", present: true, anchor: "c01", passes: 1, cases: []string{"renders"}},
		{name: "passes on another platform clear nothing",
			receipts: []th.Receipt{
				receipt(on("c01", linux), result(unit, th.Fail)),
				receipt(on("c02", mac), result(unit, th.Pass)),
				receipt(on("c03", mac), result(unit, th.Pass)),
				receipt(on("c04", linux), result(unit, th.Pass)),
			}, lane: "linux/amd64", present: true, anchor: "c01", passes: 1},
		{name: "dirty and unlanded failures are not health evidence",
			receipts: []th.Receipt{
				receipt(on("c02", mac, true), result(unit, th.Fail)),
				receipt(on("elsewhere", mac), result(unit, th.Fail)),
			}, lane: "darwin/arm64"},
		{name: "race passes do not clear a failure without the race detector",
			receipts: []th.Receipt{
				receipt(on("c01", linux), result(unit, th.Fail)),
				receipt(on("c02", raceLinux), result(unit, th.Pass)),
			}, lane: "linux/amd64", present: true, anchor: "c01"},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			standing, ok := laneOf(th.BuildHealth(tc.receipts, main).Failures()[unit], tc.lane)
			if ok != tc.present {
				t.Fatalf("lane %s present = %v, want %v (%+v)", tc.lane, ok, tc.present, standing)
			}
			if !ok {
				return
			}
			got := []any{standing.Anchor.Commit, standing.PassesSince, standing.Anchor.Cases}
			want := []any{tc.anchor, tc.passes, tc.cases}
			if !reflect.DeepEqual(got, want) {
				t.Fatalf("standing = %v, want %v", got, want)
			}
		})
	}
}

func TestGoPackageResultsCarryNoHealth(t *testing.T) {
	main := th.NewMainline(commits(3))
	health := th.BuildHealth([]th.Receipt{
		receipt(on("c01", mac), result("go ./p", th.BuildFailure)),
		receipt(on("c02", mac), result("go ./q", th.Fail), result("go ./q TestA", th.Pass)),
	}, main)
	if lanes := health.Failures().Lanes(); len(lanes) != 0 {
		t.Fatalf("failure lanes = %v; package results carry no health", lanes)
	}
}

func wall(r th.Receipt, ms int64) th.Receipt {
	r.Command.WallMS = &ms
	r.Command.Exit = &th.Exit{}
	return r
}

func timed(unit string, outcome th.Outcome, ms int64) th.Result {
	r := result(unit, outcome)
	r.ElapsedMS = &ms
	return r
}

func TestCostIsTheMedianOfWholeUnitSamples(t *testing.T) {
	file, other := "cargo a --lib", "cargo b --lib"
	samples := []th.Receipt{
		wall(receipt(on("c00", mac), result(file, th.Pass)), 1000),
		wall(receipt(on("c01", mac), result(file, th.Pass)), 9000),
		wall(receipt(on("c02", mac), result(file, th.Pass)), 3000),
		wall(receipt(on("c03", mac), result(file, th.Pass), result(other, th.Pass)), 100),
		wall(receipt(on("c04", mac), result(file, th.Fail)), 100),
	}
	book := th.CostBook{}
	for i, s := range samples {
		s.InvocationID = fmt.Sprintf("sample%d", i)
		book.Add(s)
	}
	costs := book.Unit(file)
	if len(costs) != 1 || costs[0].MS != 3000 || costs[0].Samples != 3 {
		t.Fatalf("costs = %+v, want median 3000 over 3 samples", costs)
	}
	if len(book.Unit(other)) != 0 {
		t.Fatalf("a run of two targets priced one of them")
	}

	batch := wall(receipt(on("c00", mac),
		timed("go ./p", th.Pass, 5000), timed("go ./p TestA", th.Pass, 4000),
		th.Result{Unit: "go ./p TestA", Case: "sub", Attempt: 1, Outcome: th.Pass, ElapsedMS: &[]int64{4000}[0]},
	), 6000)
	goBook := th.CostBook{}
	goBook.Add(batch)
	if got := goBook.Unit("go ./p TestA"); len(got) != 1 || got[0].MS != 4000 {
		t.Fatalf("go test cost = %+v, want 4000", got)
	}
}

func TestACargoRunPricesItsTargetUnlessItFiltersTests(t *testing.T) {
	u := "cargo good --lib"
	cases := []struct {
		args  []string
		whole bool
	}{
		{[]string{"--no-fail-fast", "-p", "good", "--lib"}, true},
		{[]string{"--package", "good", "--lib", "--locked", "-j", "4"}, true},
		{[]string{"-p", "good", "--lib", "--", "--test-threads", "1", "--nocapture"}, true},
		{[]string{"-p", "good", "--lib", "holds"}, false},
		{[]string{"-p", "good", "--lib", "--", "holds"}, false},
		{[]string{"-p", "good", "--lib", "--", "--skip", "slow"}, false},
		{[]string{"-p", "good", "--lib", "--", "--exact", "tests::holds"}, false},
		{[]string{"-p", "good", "--lib", "--", "--ignored"}, false},
	}
	for _, tc := range cases {
		run := wall(receipt(on("c00", mac), result(u, th.Pass)), 3000)
		run.Runner = th.RunnerCargo
		run.Command.Argv = append([]string{"cargo", "test", "--message-format=json"}, tc.args...)
		book := th.CostBook{}
		book.Add(run)
		if got := len(book.Unit(u)) > 0; got != tc.whole {
			t.Errorf("cargo test %v priced its target: %v, want %v", tc.args, got, tc.whole)
		}
	}
}

var units = []string{"cargo a --lib", "cargo b --lib", "cargo c --lib", "cargo d --lib"}

func generateHistory(t *rapid.T, main []string) []th.Receipt {
	lanes := []th.Lane{mac, linux}
	outcomes := []th.Outcome{th.Pass, th.Pass, th.Pass, th.Fail, th.Skip, th.Interrupted, th.ExpectedFailure}
	count := rapid.IntRange(0, 24).Draw(t, "receipts")
	history := make([]th.Receipt, 0, count)
	for i := 0; i < count; i++ {
		commit := rapid.SampledFrom(append(main, "unlanded")).Draw(t, "commit")
		where := on(commit, rapid.SampledFrom(lanes).Draw(t, "lane"), rapid.Bool().Draw(t, "dirty"))
		var results []th.Result
		for _, u := range units {
			if rapid.Bool().Draw(t, "ran") {
				r := result(u, rapid.SampledFrom(outcomes).Draw(t, "outcome"))
				r.Cached = r.Outcome == th.Pass && rapid.IntRange(0, 4).Draw(t, "cached") == 0
				results = append(results, r)
				for _, name := range []string{"renders", "scrolls"} {
					if rapid.IntRange(0, 2).Draw(t, "case ran") == 0 {
						results = append(results, caseResult(u, name, rapid.SampledFrom([]th.Outcome{th.Pass, th.Fail, th.Skip}).Draw(t, "case outcome")))
					}
				}
			}
		}
		r := receipt(where, results...)
		r.InvocationID = fmt.Sprintf("r%d", i)
		if rapid.IntRange(0, 3).Draw(t, "filtered") == 0 {
			r = filtered(r)
		}
		if len(results) == 1 && results[0].Outcome == th.Pass {
			r = wall(r, rapid.Int64Range(100, 5000).Draw(t, "wall"))
		}
		history = append(history, r)
	}
	return history
}

type arrivals struct {
	health  th.Health
	main    th.Mainline
	arrived []th.Receipt
}

func newArrivals(known, main th.Mainline) *arrivals {
	return &arrivals{health: th.NewHealth(known), main: main}
}

func (a *arrivals) fold(r th.Receipt) {
	a.arrived = append(a.arrived, r)
	from, refold := a.health.Add(r)
	if !refold {
		return
	}
	for _, earlier := range a.arrived {
		if position, ok := th.HealthEvidence(earlier, a.main); ok && position >= from {
			a.health.Add(earlier)
		}
	}
}

func TestACaseThatFailsAfterARunSkippedItKeepsThatRunFromClearingIt(t *testing.T) {
	main := th.NewMainline(commits(2))
	arriving := newArrivals(main, main)
	for _, r := range []th.Receipt{
		receipt(on("c00", linux), result(unit, th.Fail), caseResult(unit, "renders", th.Fail)),
		receipt(on("c01", linux), result(unit, th.Pass), caseResult(unit, "scrolls", th.Skip)),
		receipt(on("c00", linux), result(unit, th.Fail), caseResult(unit, "scrolls", th.Fail)),
	} {
		r.InvocationID = fmt.Sprintf("r%d", len(arriving.arrived))
		arriving.fold(r)
	}
	standing, ok := laneOf(arriving.health.Failures()[unit], "linux/amd64")
	if !ok || standing.PassesSince != 0 || !reflect.DeepEqual(standing.Anchor.Cases, []string{"renders", "scrolls"}) {
		t.Fatalf("standing = %+v; the run at c01 skipped scrolls, so it clears nothing", standing)
	}
}

func TestFoldingReceiptsAsTheyArriveAndRefoldingWhenAskedSeesTheWholeHistory(t *testing.T) {
	rapid.Check(t, func(t *rapid.T) {
		list := commits(rapid.IntRange(1, 6).Draw(t, "commits"))
		main := th.NewMainline(list)
		history := generateHistory(t, list)
		whole := th.NewHealth(main)
		for range 2 {
			for _, r := range history {
				whole.Add(r)
			}
		}

		known := rapid.IntRange(0, len(list)).Draw(t, "commits known at first")
		arriving := newArrivals(th.NewMainline(list[:known]), main)
		var held []th.Receipt
		fold := arriving.fold
		extended := false
		extend := func() {
			arriving.health.Extend(list[known:])
			extended = true
			for _, r := range held {
				fold(r)
			}
		}
		extendAt := rapid.IntRange(0, len(history)).Draw(t, "main grows after")
		for i, r := range rapid.Permutation(history).Draw(t, "arrival") {
			if i == extendAt {
				extend()
			}
			if position, ok := th.HealthEvidence(r, main); ok && position >= known && !extended {
				held = append(held, r)
				continue
			}
			fold(r)
		}
		if !extended {
			extend()
		}
		if got, want := arriving.health.Failures().Lanes(), whole.Failures().Lanes(); !reflect.DeepEqual(got, want) {
			t.Fatalf("failures folded as they arrived:\n got %+v\nwant %+v", got, want)
		}
		if got, want := arriving.health.FailureRecords(), whole.FailureRecords(); !reflect.DeepEqual(got, want) {
			t.Fatalf("failure records folded as they arrived:\n got %+v\nwant %+v", got, want)
		}
	})
}

func TestNoEvidenceButAFreshPassClearsAFailure(t *testing.T) {
	rapid.Check(t, func(t *rapid.T) {
		list := commits(rapid.IntRange(2, 6).Draw(t, "commits"))
		main := th.NewMainline(list)
		history := generateHistory(t, list)
		before := th.BuildHealth(history, main)
		noise := rapid.SampledFrom([]th.Result{cached(units[0]), result(units[0], th.Skip), result(units[0], th.Interrupted), result(units[0], th.ExpectedFailure)}).Draw(t, "noise")
		where := at{rapid.SampledFrom(list).Draw(t, "commit"), rapid.SampledFrom([]th.Lane{mac, linux}).Draw(t, "lane"), false}
		after := th.BuildHealth(append(history, receipt(where, noise)), main)
		lanesBefore := before.Failures()[units[0]]
		lanesAfter := after.Failures()[units[0]]
		sort.Slice(lanesBefore, func(i, j int) bool { return lanesBefore[i].Lane < lanesBefore[j].Lane })
		sort.Slice(lanesAfter, func(i, j int) bool { return lanesAfter[i].Lane < lanesAfter[j].Lane })
		if !reflect.DeepEqual(lanesBefore, lanesAfter) {
			t.Fatalf("%v at %v changed health from %+v to %+v", noise.Outcome, where, lanesBefore, lanesAfter)
		}
	})
}
