package main

import (
	"encoding/json"
	"flag"
	"fmt"
	"io"
	"os"
	"sort"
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
	fmt.Fprintf(out, "test-history select: groups %s; a Go test that failed on main runs once it passes there again, until it has passed on %d main revisions\n", joinOrNone(report.Groups), report.ClearedAfter)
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

type replayPoint struct {
	Commit     string                     `json:"commit"`
	SelectedAt time.Time                  `json:"selected_at"`
	Available  int                        `json:"available_receipts"`
	Observed   int                        `json:"observed_receipts"`
	Failures   map[string][]string        `json:"failures"`
	Changed    []string                   `json:"changed_tests"`
	Selections map[string]replaySelection `json:"selections"`
	Actual     *actualLanding             `json:"actual_landing,omitempty"`
	Freshness  freshness                  `json:"freshness"`
}

type replaySelection struct {
	Groups      []string `json:"groups"`
	Selected    []string `json:"selected"`
	Unavailable []string `json:"unavailable,omitempty"`
	EstimateMS  int64    `json:"estimate_ms"`
	Unpriced    []string `json:"unpriced,omitempty"`
	Included    []string `json:"included"`
	Missed      []string `json:"missed"`
}

type actualLanding struct {
	WallMS       int64    `json:"wall_ms"`
	Components   int      `json:"components"`
	Attempts     int      `json:"attempts"`
	Missing      []string `json:"missing,omitempty"`
	Unattributed int      `json:"unattributed"`
}

type replayer struct {
	main testhistory.Mainline
	key  testhistory.CostKey
}

func replayCommand(args []string) int {
	flags := flag.NewFlagSet("replay", flag.ContinueOnError)
	mainRef := flags.String("main", "origin/main", "")
	from := flags.String("from", "", "")
	receipts := flags.String("receipts", "", "")
	machine := flags.String("machine", "", "")
	if err := flags.Parse(args); err != nil || *from == "" || *receipts == "" || flags.NArg() != 0 {
		fmt.Fprint(os.Stderr, usage)
		return 2
	}
	main, err := mainline(*mainRef)
	if err != nil {
		return fail(err)
	}
	since, err := historySince(*mainRef)
	if err != nil {
		return fail(err)
	}
	loaded, err := loadReceipts(since, *receipts)
	if err != nil {
		return fail(err)
	}
	context, err := checkoutContext()
	if err != nil {
		return fail(err)
	}
	r := replayer{main: main, key: context.key}
	if *machine != "" {
		r.key.Machine = *machine
	}
	log, err := git("log", "--first-parent", "--reverse", "--format=%H %ct", *from+".."+*mainRef)
	if err != nil {
		return fail(err)
	}
	observed := testhistory.BuildHealth(loaded.receipts, main)
	encoder := json.NewEncoder(os.Stdout)
	for _, line := range strings.Split(log, "\n") {
		fields := strings.Fields(line)
		if len(fields) != 2 {
			continue
		}
		unix, _ := strconv.ParseInt(fields[1], 10, 64)
		point, err := r.at(loaded, observed, fields[0], time.Unix(unix, 0).UTC())
		if err != nil {
			return fail(fmt.Errorf("replay at %s: %w", short(fields[0]), err))
		}
		if err := encoder.Encode(point); err != nil {
			return fail(err)
		}
	}
	return 0
}

func stateOf(receipts []testhistory.Receipt, main testhistory.Mainline, since time.Time) testhistory.HistoryState {
	state := testhistory.HistoryState{MainCommits: main.Len(), Receipts: len(receipts), WindowStart: since, BehindHead: main.Len()}
	if main.Len() > 0 {
		state.MainHead = main.Commit(main.Len() - 1)
	}
	newest := -1
	for _, receipt := range receipts {
		if position, ok := testhistory.HealthEvidence(receipt, main); ok {
			newest = max(newest, position)
		}
	}
	if newest >= 0 {
		state.NewestEvidence, state.BehindHead = main.Commit(newest), main.Len()-1-newest
	}
	return state
}

func (c replayer) at(loaded history, observed testhistory.Health, commit string, at time.Time) (replayPoint, error) {
	point := replayPoint{Commit: commit, SelectedAt: at, Selections: map[string]replaySelection{}}
	position, _ := c.main.Position(commit)
	point.Failures = observed.FailedAt(position)
	var landed []testhistory.Receipt
	for _, receipt := range loaded.receipts {
		evidence, ok := testhistory.HealthEvidence(receipt, c.main)
		if !ok || evidence != position {
			continue
		}
		point.Observed++
		landed = append(landed, receipt)
	}
	available := loaded.availableAt(at)
	beforeMain := c.main.Before(commit)
	before := selectionContext{key: c.key, failures: testhistory.BuildHealth(available, beforeMain).Failures(), state: stateOf(available, beforeMain, at.Add(-testhistory.Window))}
	point.Available = len(available)
	point.Freshness = before.freshness()
	recent, err := before.request(tree{revision: commit}, commit+"^", nil)
	if err != nil {
		return replayPoint{}, err
	}
	point.Changed = recent.ChangedTests
	costs := testhistory.BuildCosts(available, c.key)
	baseline := testhistory.SelectRequest{Groups: recent.Groups, Inventory: recent.Inventory}
	for name, request := range map[string]testhistory.SelectRequest{"baseline": baseline, "landing": recent} {
		selection := testhistory.Select(request)
		result := replaySelection{
			Groups: selection.Groups, Selected: selection.Units(testhistory.Selected), Unavailable: selection.Units(testhistory.Unavailable),
			Included: []string{}, Missed: []string{},
		}
		result.EstimateMS, result.Unpriced = costs.Estimate(result.Selected)
		selected := map[string]bool{}
		for _, unit := range result.Selected {
			selected[unit] = true
		}
		for _, unit := range keys(point.Failures) {
			if selected[unit] {
				result.Included = append(result.Included, unit)
			} else {
				result.Missed = append(result.Missed, unit)
			}
		}
		point.Selections[name] = result
	}
	point.Actual = c.actualBaseline(landed, point.Selections["baseline"].Selected)
	return point, nil
}

func (c replayer) actualBaseline(receipts []testhistory.Receipt, baseline []string) *actualLanding {
	if len(baseline) == 0 {
		return nil
	}
	components := map[string][]int64{}
	var goUnits []string
	for _, unit := range baseline {
		if testhistory.UnitRunner(unit) == testhistory.RunnerGo {
			goUnits = append(goUnits, unit)
		} else {
			components[unit] = nil
		}
	}
	sort.Strings(goUnits)
	if len(goUnits) > 0 {
		components[strings.Join(goUnits, "\n")] = nil
	}
	actual := &actualLanding{Components: len(components)}
	for _, receipt := range receipts {
		if len(receipt.Command.RequestedUnits) == 0 || receipt.Diagnostics.MachineClass != c.key.Machine || receipt.Command.WallMS == nil {
			continue
		}
		requested := append([]string(nil), receipt.Command.RequestedUnits...)
		sort.Strings(requested)
		key := strings.Join(requested, "\n")
		if _, baselineRun := components[key]; !baselineRun {
			actual.Unattributed++
			continue
		}
		components[key] = append(components[key], *receipt.Command.WallMS)
		actual.Attempts++
	}
	for key, walls := range components {
		if len(walls) == 0 {
			actual.Missing = append(actual.Missing, strings.ReplaceAll(key, "\n", ", "))
			continue
		}
		sort.Slice(walls, func(i, j int) bool { return walls[i] < walls[j] })
		actual.WallMS += walls[len(walls)/2]
	}
	sort.Strings(actual.Missing)
	if actual.Attempts == 0 && actual.Unattributed == 0 {
		return nil
	}
	return actual
}
