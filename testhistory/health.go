package testhistory

import (
	"fmt"
	"math"
	"sort"
	"strings"
)

type Mainline struct {
	commits   []string
	positions map[string]int
}

func NewMainline(oldestFirst []string) Mainline {
	positions := make(map[string]int, len(oldestFirst))
	for i, commit := range oldestFirst {
		positions[commit] = i
	}
	return Mainline{commits: oldestFirst, positions: positions}
}

func (m Mainline) Position(commit string) (int, bool) {
	position, ok := m.positions[commit]
	return position, ok
}

func (m Mainline) Commit(position int) string { return m.commits[position] }
func (m Mainline) Len() int                   { return len(m.commits) }

func (m Mainline) Extend(commits []string) Mainline {
	return NewMainline(append(append([]string(nil), m.commits...), commits...))
}

func (m Mainline) Before(commit string) Mainline {
	position, ok := m.positions[commit]
	if !ok {
		return m
	}
	return NewMainline(m.commits[:position])
}

const raceSuffix = "/race"

func (l Lane) String() string {
	lane := l.OS + "/" + l.Arch
	if l.Race {
		lane += raceSuffix
	}
	return lane
}

func (s LaneStanding) RaceDetectorOnly() bool {
	return strings.HasSuffix(s.Lane, raceSuffix)
}

type revisionOutcome struct {
	failedCases map[string]bool
	passedCases map[string]bool
	passedWhole bool
	reported    map[string]bool
	failedIn    []string
}

func (o *revisionOutcome) failed() bool { return len(o.failedCases) > 0 }

type Health struct {
	main   Mainline
	units  map[string]map[string]*failingLane
	newest int
}

type failingLane struct {
	from        int
	failedCases map[string]bool
	revisions   map[int]*revisionOutcome
}

func HealthEvidence(receipt Receipt, main Mainline) (int, bool) {
	if receipt.Revision.DirtyFingerprint != "" {
		return 0, false
	}
	return main.Position(receipt.Revision.Commit)
}

func BuildHealth(receipts []Receipt, main Mainline) Health {
	health := NewHealth(main)
	again := false
	for _, receipt := range receipts {
		_, refold := health.Add(receipt)
		again = again || refold
	}
	if again {
		for _, receipt := range receipts {
			health.Add(receipt)
		}
	}
	return health
}

func NewHealth(main Mainline) Health {
	return Health{main: main, units: map[string]map[string]*failingLane{}, newest: -1}
}

func (h *Health) Extend(commits []string) { h.main = h.main.Extend(commits) }

func (h *Health) Add(receipt Receipt) (refoldFrom int, refold bool) {
	position, ok := HealthEvidence(receipt, h.main)
	if !ok {
		return 0, false
	}
	lane := receipt.Lane.String()
	refoldFrom = math.MaxInt
	again := func(from int) {
		if from <= h.newest {
			refoldFrom, refold = min(refoldFrom, from), true
		}
	}
	for _, result := range receipt.Results {
		if result.Outcome != Fail || !schedulable(result.Unit) {
			continue
		}
		failing := h.track(result.Unit, lane)
		if position < failing.from {
			failing.from = position
			again(position)
		}
		if !failing.failedCases[result.Case] {
			failing.failedCases[result.Case] = true
			again(failing.from)
		}
	}
	h.newest = max(h.newest, position)
	for _, result := range receipt.Results {
		failing := h.units[result.Unit][lane]
		if failing == nil || result.Case != "" && !failing.failedCases[result.Case] {
			continue
		}
		outcome := failing.outcome(position)
		outcome.reported[result.Case] = true
		switch {
		case result.Outcome == Fail:
			outcome.failedCases[result.Case] = true
			outcome.failedIn = appendOnce(outcome.failedIn, receipt.InvocationID)
		case result.Outcome == Pass && !result.Cached:
			outcome.passedCases[result.Case] = true
			outcome.passedWhole = outcome.passedWhole || result.Case == "" && wholeUnits(receipt.Runner, receipt.Command.Argv)
		}
	}
	return refoldFrom, refold
}

func schedulable(unit string) bool {
	return UnitRunner(unit) != RunnerGo || len(strings.Fields(unit)) == 3
}

func appendOnce(list []string, value string) []string {
	for _, existing := range list {
		if existing == value {
			return list
		}
	}
	return append(list, value)
}

func (h Health) track(unit, lane string) *failingLane {
	lanes := h.units[unit]
	if lanes == nil {
		lanes = map[string]*failingLane{}
		h.units[unit] = lanes
	}
	failing := lanes[lane]
	if failing == nil {
		failing = &failingLane{from: math.MaxInt, failedCases: map[string]bool{"": true}, revisions: map[int]*revisionOutcome{}}
		lanes[lane] = failing
	}
	return failing
}

func (l *failingLane) outcome(position int) *revisionOutcome {
	outcome := l.revisions[position]
	if outcome == nil {
		outcome = &revisionOutcome{failedCases: map[string]bool{}, passedCases: map[string]bool{}, reported: map[string]bool{}}
		l.revisions[position] = outcome
	}
	return outcome
}

type Anchor struct {
	Commit   string   `json:"commit"`
	Position int      `json:"position"`
	Cases    []string `json:"cases,omitempty"`
	Evidence []string `json:"evidence,omitempty"`
}

type LaneStanding struct {
	Lane          string   `json:"lane"`
	Anchor        Anchor   `json:"anchor"`
	PassesSince   int      `json:"passes_since"`
	PassRevisions []string `json:"pass_revisions,omitempty"`
}

type Standing struct {
	LaneStanding
	Lanes []LaneStanding `json:"lanes,omitempty"`
}

type UnitLane struct {
	Unit string `json:"unit"`
	LaneStanding
}

type Failures map[string][]LaneStanding

func FailuresOf(lanes []UnitLane) Failures {
	failures := Failures{}
	for _, lane := range lanes {
		failures[lane.Unit] = append(failures[lane.Unit], lane.LaneStanding)
	}
	return failures
}

func (h Health) Failures() Failures {
	failures := Failures{}
	for unit, lanes := range h.units {
		for lane, failing := range lanes {
			if standing, ok := h.laneStanding(lane, failing.revisions); ok {
				failures[unit] = append(failures[unit], standing)
			}
		}
	}
	return failures
}

func (f Failures) Lanes() []UnitLane {
	var lanes []UnitLane
	for unit, standings := range f {
		for _, standing := range standings {
			lanes = append(lanes, UnitLane{Unit: unit, LaneStanding: standing})
		}
	}
	sort.Slice(lanes, func(i, j int) bool {
		if lanes[i].Unit != lanes[j].Unit {
			return lanes[i].Unit < lanes[j].Unit
		}
		return lanes[i].Lane < lanes[j].Lane
	})
	return lanes
}

func (f Failures) Units() []string {
	return sortedKeys(f)
}

func (f Failures) Standing(unit, hostOS string) (Standing, bool) {
	var lanes []LaneStanding
	for _, standing := range f[unit] {
		if !standing.RaceDetectorOnly() && landingsRunItIn(unit, standing.Lane, hostOS) {
			lanes = append(lanes, standing)
		}
	}
	if len(lanes) == 0 {
		return Standing{}, false
	}
	sort.Slice(lanes, func(i, j int) bool { return lessCleared(lanes[i], lanes[j]) })
	return Standing{LaneStanding: lanes[0], Lanes: lanes}, true
}

func sortedKeys[V any](set map[string]V) []string {
	keys := make([]string, 0, len(set))
	for key := range set {
		keys = append(keys, key)
	}
	sort.Strings(keys)
	return keys
}

func lessCleared(a, b LaneStanding) bool {
	if a.PassesSince != b.PassesSince {
		return a.PassesSince < b.PassesSince
	}
	if a.Anchor.Position != b.Anchor.Position {
		return a.Anchor.Position > b.Anchor.Position
	}
	return a.Lane < b.Lane
}

func (h Health) laneStanding(lane string, revisions map[int]*revisionOutcome) (LaneStanding, bool) {
	latestFailure := -1
	for position, outcome := range revisions {
		if outcome.failed() && position > latestFailure {
			latestFailure = position
		}
	}
	if latestFailure < 0 {
		return LaneStanding{}, false
	}
	failure := revisions[latestFailure]
	anchor := Anchor{Commit: h.main.Commit(latestFailure), Position: latestFailure, Evidence: append([]string(nil), failure.failedIn...)}
	for name := range failure.failedCases {
		if name != "" {
			anchor.Cases = append(anchor.Cases, name)
		}
	}
	sort.Strings(anchor.Cases)
	sort.Strings(anchor.Evidence)
	var passes []int
	for position, outcome := range revisions {
		if position > anchor.Position && covers(outcome, anchor.Cases) {
			passes = append(passes, position)
		}
	}
	sort.Ints(passes)
	standing := LaneStanding{Lane: lane, Anchor: anchor, PassesSince: len(passes)}
	for _, position := range passes {
		standing.PassRevisions = append(standing.PassRevisions, h.main.Commit(position))
	}
	return standing, true
}

func covers(outcome *revisionOutcome, cases []string) bool {
	if !outcome.passedCases[""] {
		return false
	}
	for _, name := range cases {
		if !outcome.passedCases[name] && !(outcome.passedWhole && !outcome.reported[name]) {
			return false
		}
	}
	return true
}

func (h Health) FailedAt(position int) map[string][]string {
	failed := map[string][]string{}
	for unit, lanes := range h.units {
		for lane, failing := range lanes {
			if outcome := failing.revisions[position]; outcome != nil && outcome.failed() {
				failed[unit] = append(failed[unit], lane)
			}
		}
	}
	for unit := range failed {
		sort.Strings(failed[unit])
	}
	return failed
}

func (s LaneStanding) Failure() string {
	cases := ""
	if len(s.Anchor.Cases) > 0 {
		cases = " (" + strings.Join(s.Anchor.Cases, ", ") + ")"
	}
	return fmt.Sprintf("failed on %s at %s%s", s.Lane, short(s.Anchor.Commit), cases)
}

func (s LaneStanding) Describe() string {
	return fmt.Sprintf("%s, %d passing main revisions since", s.Failure(), s.PassesSince)
}

func short(commit string) string {
	if len(commit) > 9 {
		return commit[:9]
	}
	return commit
}
