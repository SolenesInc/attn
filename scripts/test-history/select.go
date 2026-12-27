package main

import (
	"encoding/json"
	"flag"
	"fmt"
	"io"
	"os"
	"strconv"
	"strings"
	"time"

	"github.com/victorarias/attn/testhistory"
)

type selectionContext struct {
	key      testhistory.CostKey
	state    testhistory.HistoryState
	failures testhistory.Failures
}

func checkoutContext() (selectionContext, error) {
	root, err := repoRoot()
	if err != nil {
		return selectionContext{}, err
	}
	if err := os.Chdir(root); err != nil {
		return selectionContext{}, err
	}
	return selectionContext{key: selectionKey()}, nil
}

func loadContext() (selectionContext, error) {
	context, err := checkoutContext()
	if err != nil {
		return selectionContext{}, err
	}
	service, err := newHistoryService()
	if err != nil {
		return selectionContext{}, err
	}
	reply, err := service.failures(repository())
	if err != nil {
		return selectionContext{}, err
	}
	context.state, context.failures = reply.HistoryState, testhistory.FailuresOf(reply.Lanes)
	return context, nil
}

func (c selectionContext) request(at tree, base string, groupNames []string) (testhistory.SelectRequest, error) {
	recipes, err := at.recipes()
	if err != nil {
		return testhistory.SelectRequest{}, err
	}
	inventory, err := at.inventory()
	if err != nil {
		return testhistory.SelectRequest{}, err
	}
	rustCrates, err := at.rustCrates()
	if err != nil {
		return testhistory.SelectRequest{}, err
	}
	changed, err := changesBetween(base, at)
	if err != nil {
		return testhistory.SelectRequest{}, err
	}
	groups := recipes.SelectedGroups(changed.paths)
	if groupNames != nil {
		if groups, err = recipes.Named(groupNames); err != nil {
			return testhistory.SelectRequest{}, err
		}
	}
	return testhistory.SelectRequest{
		Groups: groups, ChangedTests: changed.tests, Inventory: inventory, RustCrates: rustCrates,
		Failures: c.failures, HostOS: c.key.Lane.OS,
	}, nil
}

type freshness struct {
	testhistory.HistoryState
	Machine string `json:"machine"`
	Lane    string `json:"lane"`
}

func (c selectionContext) freshness() freshness {
	return freshness{HistoryState: c.state, Machine: c.key.Machine, Lane: c.key.Lane.String()}
}

type selectReport struct {
	testhistory.Selection
	Freshness freshness `json:"freshness"`
}

type groupFlags []string

func (g *groupFlags) String() string        { return strings.Join(*g, " ") }
func (g *groupFlags) Set(name string) error { *g = append(*g, name); return nil }

func selectCommand(args []string) int {
	flags := flag.NewFlagSet("select", flag.ContinueOnError)
	mainRef := flags.String("main", "origin/main", "")
	asJSON := flags.Bool("json", false, "")
	var groups groupFlags
	flags.Var(&groups, "group", "")
	if err := flags.Parse(args); err != nil || flags.NArg() != 0 {
		fmt.Fprint(os.Stderr, usage)
		return 2
	}
	context, err := loadContext()
	if err != nil {
		return fail(err)
	}
	base, err := git("merge-base", *mainRef, "HEAD")
	if err != nil {
		return fail(fmt.Errorf("no merge base with %s: %v", *mainRef, err))
	}
	var names []string
	if len(groups) > 0 {
		names = groups
	}
	request, err := context.request(worktree, base, names)
	if err != nil {
		return fail(err)
	}
	report := selectReport{Selection: testhistory.Select(request), Freshness: context.freshness()}
	if *asJSON {
		return printJSON(report)
	}
	printSelection(os.Stdout, report)
	return 0
}

func printSelection(out io.Writer, report selectReport) {
	fmt.Fprintf(out, "test-history select: groups %s; a Go or testworld test that failed on main runs once it passes there again, until it has passed on %d main revisions\n", joinOrNone(report.Groups), report.ClearedAfter)
	printHistory(out, report.Freshness)
	for _, choice := range report.Choices {
		fmt.Fprintf(out, "%-11s %s\n", strings.ToUpper(string(choice.Status)), choice.Unit)
		for _, reason := range choiceReasons(choice) {
			fmt.Fprintf(out, "            %s\n", reason)
		}
	}
}

func printHistory(out io.Writer, f freshness) {
	evidence := "no main evidence yet"
	if f.NewestEvidence != "" {
		evidence = fmt.Sprintf("newest main evidence %s, %d commits behind main at %s", short(f.NewestEvidence), f.BehindHead, short(f.MainHead))
	}
	fmt.Fprintf(out, "history: %d receipts since %s; %s\n", f.Receipts, f.WindowStart.Local().Format(time.RFC3339), evidence)
}

func choiceReasons(choice testhistory.Choice) []string {
	var reasons []string
	switch {
	case choice.Baseline:
		reasons = append(reasons, "in the baseline")
	case choice.Changed:
		reasons = append(reasons, "changed by this landing")
	}
	if choice.Standing != nil {
		reason := choice.Standing.Describe()
		if left := choice.PassesLeft(); left > 0 && choice.Status == testhistory.Selected {
			reason = fmt.Sprintf("%s; passed on %d main revisions since, runs until %d more pass", choice.Standing.Failure(), choice.Standing.PassesSince, left)
		}
		reasons = append(reasons, reason)
	}
	if choice.Note != "" {
		reasons = append(reasons, choice.Note)
	}
	return reasons
}

func joinOrNone(list []string) string {
	if len(list) == 0 {
		return "(none)"
	}
	return strings.Join(list, " ")
}

func seconds(ms int64) string { return strconv.FormatFloat(float64(ms)/1000, 'f', 1, 64) + "s" }

func short(commit string) string {
	if len(commit) > 9 {
		return commit[:9]
	}
	return commit
}

func fail(err error) int {
	fmt.Fprintln(os.Stderr, "test-history:", err)
	return 1
}

func printJSON(value any) int {
	encoder := json.NewEncoder(os.Stdout)
	encoder.SetIndent("", "  ")
	if err := encoder.Encode(value); err != nil {
		return fail(err)
	}
	return 0
}

type explanation struct {
	Unit         string                `json:"unit"`
	Available    bool                  `json:"available"`
	Note         string                `json:"note,omitempty"`
	Standing     *testhistory.Standing `json:"standing,omitempty"`
	ClearedAfter int                   `json:"cleared_after"`
	CostMS       *int64                `json:"cost_ms,omitempty"`
	CostSamples  int                   `json:"cost_samples"`
	Command      string                `json:"command,omitempty"`
	Freshness    freshness             `json:"freshness"`
}

func printLanes(lanes []testhistory.LaneStanding) {
	for _, lane := range lanes {
		fmt.Printf("  %s: %s\n", lane.Lane, lane.Describe())
		if len(lane.Anchor.Evidence) > 0 {
			fmt.Printf("    failure receipts: %s\n", strings.Join(lane.Anchor.Evidence, " "))
		}
		for _, commit := range lane.PassRevisions {
			fmt.Printf("    pass at %s\n", short(commit))
		}
	}
}

func explainCommand(args []string) int {
	flags := flag.NewFlagSet("explain", flag.ContinueOnError)
	unit := flags.String("test", "", "")
	asJSON := flags.Bool("json", false, "")
	if err := flags.Parse(args); err != nil || *unit == "" || flags.NArg() != 0 {
		fmt.Fprint(os.Stderr, usage)
		return 2
	}
	context, err := checkoutContext()
	if err != nil {
		return fail(err)
	}
	service, err := newHistoryService()
	if err != nil {
		return fail(err)
	}
	history, err := service.unit(repository(), *unit)
	if err != nil {
		return fail(err)
	}
	context.state = history.HistoryState
	inventory, err := worktree.inventory()
	if err != nil {
		return fail(err)
	}
	rustCrates, err := worktree.rustCrates()
	if err != nil {
		return fail(err)
	}
	result := explanation{Unit: *unit, ClearedAfter: testhistory.ClearedAfter, Command: testhistory.RecipeCommand(*unit, rustCrates), Freshness: context.freshness()}
	result.Note = inventory.Unavailable(*unit)
	result.Available = result.Note == ""
	if standing, ok := (testhistory.Failures{*unit: history.Lanes}).Standing(*unit, context.key.Lane.OS); ok {
		result.Standing = &standing
	}
	for _, cost := range history.Costs {
		if cost.Lane == context.key.Lane && cost.Machine == context.key.Machine {
			result.CostMS, result.CostSamples = &cost.MS, cost.Samples
		}
	}
	if *asJSON {
		return printJSON(result)
	}
	fmt.Println(result.Unit)
	if !result.Available {
		fmt.Println("  unavailable: " + result.Note)
	}
	switch {
	case testhistory.LeftToMain(*unit):
		fmt.Println("  main runs every scenario after a landing: a landing runs this one only when it changes it")
		printLanes(history.Lanes)
	case testhistory.TestsACrate(*unit):
		fmt.Println("  main runs every crate's tests after a landing: a landing runs this one only when it changes its crate or its baseline holds it")
		printLanes(history.Lanes)
	case result.Standing == nil:
		fmt.Println("  no failure on main in the lane a landing here runs it in: landings run it only from the baseline or when they change it")
	default:
		printLanes(result.Standing.Lanes)
		switch left := result.ClearedAfter - result.Standing.PassesSince; {
		case !result.Available:
		case result.Standing.PassesSince == 0:
			fmt.Printf("  red on main in %s: landings list it and do not run it until it passes there\n", result.Standing.Lane)
		case left > 0:
			fmt.Printf("  landings run it until it passes on %d more main revisions in %s\n", left, result.Standing.Lane)
		default:
			fmt.Printf("  cleared: %d passing main revisions in its least cleared lane, %s\n", result.Standing.PassesSince, result.Standing.Lane)
		}
		if result.Available {
			fmt.Println("  a landing whose baseline holds it, or that changes it, runs it whatever its history")
		}
	}
	for _, lane := range history.Lanes {
		if lane.RaceDetectorOnly() {
			fmt.Printf("  %s: %s\n    landings run without the race detector, so this failure does not choose the test\n", lane.Lane, lane.Describe())
		}
	}
	if result.CostMS != nil {
		fmt.Printf("  cost on %s: %s, median of %d samples\n", context.key.Machine, seconds(*result.CostMS), result.CostSamples)
	}
	if result.Command != "" {
		fmt.Println("  rerun: " + result.Command)
	}
	return 0
}
