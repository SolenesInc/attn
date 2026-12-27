package testhistory

import (
	"fmt"
	"sort"
	"strings"
	"time"
)

// Of 50 tests that failed on main again after passing there, across 312 main
// commits of CI history (bc2d33c36..69e37edd9, 2026-10-31), 40 did so within
// 30 passing revisions; 20 caught 34, 50 caught 44. At 30 a landing added a
// median of 7 tests, at most 36; on a 10-core Mac the largest set took the Go
// landing tests from 20.6s to 38.3s.
const ClearedAfter = 30

// Window bounds the history every decision reads: on 2026-12-07, 99% of 3,062 failures on main cleared within 10.5 days and the slowest in 21.2.
const Window = 14 * 24 * time.Hour

func CargoTestUnits(repoPath string) []string {
	rest, ok := strings.CutPrefix(repoPath, "native/crates/")
	if !ok {
		rest, ok = strings.CutPrefix(repoPath, "rust/")
	}
	if !ok || strings.HasPrefix(rest, "attnd-linked/") {
		return nil
	}
	pkg, file, ok := strings.Cut(rest, "/")
	if !ok {
		return nil
	}
	switch {
	case file == "src/lib.rs":
		return []string{"cargo " + pkg + " --lib", "cargo " + pkg + " --doc"}
	case file == "src/main.rs":
		return []string{"cargo " + pkg + " --bin " + pkg}
	}
	if name, ok := cargoTargetName(file, "src/bin/"); ok {
		return []string{"cargo " + pkg + " --bin " + name}
	}
	if name, ok := cargoTargetName(file, "tests/"); ok {
		return []string{"cargo " + pkg + " --test " + name}
	}
	return nil
}

func cargoTargetName(file, dir string) (string, bool) {
	rest, ok := strings.CutPrefix(file, dir)
	if !ok {
		return "", false
	}
	if name, ok := strings.CutSuffix(rest, "/main.rs"); ok && !strings.Contains(name, "/") {
		return name, true
	}
	if name, ok := strings.CutSuffix(rest, ".rs"); ok && !strings.Contains(name, "/") {
		return name, true
	}
	return "", false
}

type Inventory map[string]bool

func LeftToMain(unit string) bool {
	return UnitRunner(unit) == RunnerNative
}

func TestsTheApp(unit string, rustCrates map[string]bool) bool {
	return UnitRunner(unit) == RunnerCargo && cargoWorkspace(unit, rustCrates) == CargoSuiteWorkspaces[CargoSuiteUnit]
}

func onlyTheAppChanged(groups []Group) bool {
	for _, group := range groups {
		for _, unit := range group.Units {
			if unit != CargoSuiteUnit {
				return false
			}
		}
	}
	return true
}

func landingsRunItIn(unit, lane, hostOS string) bool {
	laneOS, _, _ := strings.Cut(lane, "/")
	return !LeftToMain(unit) && laneOS == hostOS
}

func (inventory Inventory) Has(unit string) bool {
	_, present := inventory[unit]
	return present
}

func (inventory Inventory) Unavailable(unit string) string {
	if LeftToMain(unit) {
		return ""
	}
	runs, present := inventory[unit]
	switch {
	case !present:
		return "not in this checkout: renamed, removed, or not a test"
	case !runs:
		return "its test file does not build on this platform"
	}
	return ""
}

func (inventory Inventory) testsNamed(unit string) []string {
	start, wholeFamily := strings.CutSuffix(unit, "*")
	if !wholeFamily {
		return []string{unit}
	}
	var units []string
	for candidate := range inventory {
		if strings.HasPrefix(candidate, start) {
			units = append(units, candidate)
		}
	}
	if len(units) == 0 {
		return []string{unit}
	}
	sort.Strings(units)
	return units
}

type SelectRequest struct {
	Groups       []Group
	ChangedTests []string
	Inventory    Inventory
	RustCrates   map[string]bool
	Failures     Failures
	HostOS       string
}

type Status string

const (
	Selected    Status = "selected"
	Cleared     Status = "cleared"
	Unavailable Status = "unavailable"
	Missing     Status = "missing"
	Red         Status = "red"
)

type Choice struct {
	Unit     string    `json:"unit"`
	Status   Status    `json:"status"`
	Baseline bool      `json:"baseline,omitempty"`
	Changed  bool      `json:"changed,omitempty"`
	Standing *Standing `json:"standing,omitempty"`
	Note     string    `json:"note,omitempty"`
	Command  string    `json:"command,omitempty"`
}

func (c Choice) PassesLeft() int {
	if c.Standing == nil {
		return 0
	}
	return max(0, ClearedAfter-c.Standing.PassesSince)
}

type Selection struct {
	ClearedAfter int      `json:"cleared_after"`
	Groups       []string `json:"groups"`
	Choices      []Choice `json:"choices"`
}

func (s Selection) Units(status Status) []string {
	var units []string
	for _, choice := range s.Choices {
		if choice.Status == status {
			units = append(units, choice.Unit)
		}
	}
	return units
}

func Select(request SelectRequest) Selection {
	selection := Selection{ClearedAfter: ClearedAfter, Groups: []string{}}
	choices := map[string]*Choice{}
	var order []string
	choose := func(unit string) *Choice {
		if choice := choices[unit]; choice != nil {
			return choice
		}
		choice := &Choice{Unit: unit, Command: RecipeCommand(unit, request.RustCrates)}
		if standing, ok := request.Failures.Standing(unit, request.HostOS); ok {
			choice.Standing = &standing
		}
		choices[unit] = choice
		order = append(order, unit)
		return choice
	}
	for _, group := range request.Groups {
		selection.Groups = append(selection.Groups, group.Name)
		for _, line := range group.Units {
			for _, unit := range request.Inventory.testsNamed(line) {
				choose(unit).Baseline = true
			}
		}
	}
	if len(request.Groups) == 0 {
		return selection
	}
	for _, unit := range request.ChangedTests {
		choose(unit).Changed = true
	}
	if !onlyTheAppChanged(request.Groups) {
		for _, unit := range request.Failures.Units() {
			if _, ok := request.Failures.Standing(unit, request.HostOS); ok && !TestsTheApp(unit, request.RustCrates) {
				choose(unit)
			}
		}
	}
	for _, unit := range order {
		choice := choices[unit]
		switch {
		case !choice.Baseline && !choice.Changed && choice.PassesLeft() == 0:
			choice.Status = Cleared
			choice.Note = fmt.Sprintf("passed on %d main revisions since, %d clear it", choice.Standing.PassesSince, ClearedAfter)
		case choice.Baseline && !request.Inventory.Has(unit):
			choice.Status, choice.Note = Missing, "not in this checkout; requested anyway, so the run fails until its baseline line names a test"
		case !choice.Changed && !request.Inventory.Has(unit):
			choice.Status, choice.Note = Missing, "failed on main, and no longer in this checkout"
		case request.Inventory.Unavailable(unit) != "":
			choice.Status, choice.Note = Unavailable, request.Inventory.Unavailable(unit)
		case !choice.Baseline && !choice.Changed && choice.Standing.PassesSince == 0:
			choice.Status, choice.Note = Red, "still red on main: the sheriff owns it; landings run it once it passes on main"
		default:
			choice.Status = Selected
		}
		selection.Choices = append(selection.Choices, *choice)
	}
	sort.SliceStable(selection.Choices, func(i, j int) bool {
		return statusOrder[selection.Choices[i].Status] < statusOrder[selection.Choices[j].Status]
	})
	return selection
}

var statusOrder = map[Status]int{Selected: 0, Red: 1, Unavailable: 2, Missing: 3, Cleared: 4}

func (c Costs) UnitMS(unit string) (int64, bool) {
	return median(c.units[unit])
}
