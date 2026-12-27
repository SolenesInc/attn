package testhistory

import (
	"bufio"
	"fmt"
	"regexp"
	"strings"
)

type Group struct {
	Name    string
	Pattern *regexp.Regexp
	Units   []string
}

type Recipe struct {
	Unit  string
	Line  int
	Group string
}

type RecipeList struct {
	Groups  []Group
	Recipes []Recipe
}

var landingRunners = map[Runner]bool{RunnerGo: true, RunnerCargo: true}

func ParseRecipeList(text string) (RecipeList, error) {
	var list RecipeList
	scanner := bufio.NewScanner(strings.NewReader(text))
	for line := 1; scanner.Scan(); line++ {
		fields := strings.Fields(scanner.Text())
		if len(fields) == 0 || strings.HasPrefix(fields[0], "#") {
			continue
		}
		if fields[0] == "group" {
			if len(fields) != 3 {
				return RecipeList{}, fmt.Errorf("line %d: want \"group <name> <pattern>\"", line)
			}
			pattern, err := regexp.Compile(fields[2])
			if err != nil {
				return RecipeList{}, fmt.Errorf("line %d: %w", line, err)
			}
			list.Groups = append(list.Groups, Group{Name: fields[1], Pattern: pattern})
			continue
		}
		if len(list.Groups) == 0 {
			return RecipeList{}, fmt.Errorf("line %d: %q comes before any group", line, scanner.Text())
		}
		unit := strings.Join(fields, " ")
		if err := checkLandingUnit(unit); err != nil {
			return RecipeList{}, fmt.Errorf("line %d: %w", line, err)
		}
		group := &list.Groups[len(list.Groups)-1]
		group.Units = append(group.Units, unit)
		list.Recipes = append(list.Recipes, Recipe{Unit: unit, Line: line, Group: group.Name})
	}
	return list, scanner.Err()
}

func checkLandingUnit(unit string) error {
	fields := strings.Fields(unit)
	runner := UnitRunner(unit)
	switch {
	case !landingRunners[runner]:
		return fmt.Errorf("%q: landing tests run go and cargo units", unit)
	case runner == RunnerGo && len(fields) != 3:
		return fmt.Errorf("%q: want \"go <package> <TestName>\"", unit)
	case runner == RunnerCargo:
		if _, ok := cargoTestArgs(unit); !ok {
			return fmt.Errorf("%q: want \"cargo .\", \"cargo rust/attnd-linked\", \"cargo rust\", \"cargo <package> --lib\", \"cargo <package> --doc\", \"cargo <package> --test|--bin <name>\" or \"%s <test>\"", unit, TestWorldTarget)
		}
	}
	return nil
}

func UnitRunner(unit string) Runner {
	runner, _, _ := strings.Cut(unit, " ")
	return Runner(runner)
}

func (list RecipeList) SelectedGroups(changed []string) []Group {
	var groups []Group
	for _, group := range list.Groups {
		for _, path := range changed {
			if group.Pattern.MatchString(path) {
				groups = append(groups, group)
				break
			}
		}
	}
	return groups
}

func RecipeCommand(unit string, rustCrates map[string]bool) string {
	if checkLandingUnit(unit) != nil {
		return ""
	}
	fields := strings.Fields(unit)
	if UnitRunner(unit) == RunnerGo {
		return fmt.Sprintf("./scripts/test-go.sh --packages -count=1 -run '^%s$' %s", fields[2], fields[1])
	}
	if isTestWorldTest(unit) {
		return "scripts/testworld.sh --exact " + fields[4]
	}
	args, _ := cargoTestArgs(unit)
	return "(cd " + cargoWorkspace(unit, rustCrates) + " && cargo test " + strings.Join(args, " ") + ")"
}

func cargoWorkspace(unit string, rustCrates map[string]bool) string {
	if workspace, ok := CargoSuiteWorkspaces[unit]; ok {
		return workspace
	}
	if rustCrates[strings.Fields(unit)[1]] {
		return CargoSuiteWorkspaces[CargoRustSuiteUnit]
	}
	return CargoSuiteWorkspaces[CargoSuiteUnit]
}

func (list RecipeList) Named(names []string) ([]Group, error) {
	var groups []Group
	for _, name := range names {
		found := false
		for _, group := range list.Groups {
			if group.Name == name {
				groups, found = append(groups, group), true
				break
			}
		}
		if !found {
			return nil, fmt.Errorf("no group %s in the landing test list", name)
		}
	}
	return groups, nil
}

func cargoTestArgs(unit string) ([]string, bool) {
	fields := strings.Fields(unit)
	switch {
	case CargoSuiteWorkspaces[unit] != "":
		if unit == CargoRustSuiteUnit {
			return []string{"--workspace", "--exclude", testWorldCrate}, true
		}
		return []string{"--workspace"}, true
	case len(fields) == 3 && (fields[2] == "--lib" || fields[2] == "--doc"):
		return []string{"-p", fields[1], fields[2]}, true
	case len(fields) == 5 && isTestWorldTest(unit):
		return []string{"-p", fields[1], fields[2], fields[3], "--", "--exact", fields[4]}, true
	case len(fields) == 4 && (fields[2] == "--test" || fields[2] == "--bin"):
		return []string{"-p", fields[1], fields[2], fields[3]}, true
	}
	return nil, false
}
