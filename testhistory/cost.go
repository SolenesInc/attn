package testhistory

import (
	"sort"
	"strings"
)

type CostKey struct {
	Lane    Lane
	Machine string
}

type Costs struct {
	key   CostKey
	units map[string][]int64
}

type CostBook map[CostKey]*Costs

func (b CostBook) Add(receipt Receipt) {
	key := CostKey{Lane: receipt.Lane, Machine: receipt.Diagnostics.MachineClass}
	costs := b[key]
	if costs == nil {
		costs = &Costs{key: key, units: map[string][]int64{}}
		b[key] = costs
	}
	costs.Add(receipt)
}

func (b CostBook) Unit(unit string) []UnitCost {
	var found []UnitCost
	for key, costs := range b {
		if ms, ok := costs.UnitMS(unit); ok {
			found = append(found, UnitCost{Lane: key.Lane, Machine: key.Machine, MS: ms, Samples: costs.Samples(unit)})
		}
	}
	sort.Slice(found, func(i, j int) bool {
		if found[i].Lane != found[j].Lane {
			return found[i].Lane.String() < found[j].Lane.String()
		}
		return found[i].Machine < found[j].Machine
	})
	return found
}

func (c *Costs) Add(receipt Receipt) {
	exit := receipt.Command.Exit
	if receipt.Lane != c.key.Lane || receipt.Diagnostics.MachineClass != c.key.Machine || receipt.Command.WallMS == nil || exit == nil || exit.Code != 0 || exit.Signal != "" {
		return
	}
	if receipt.Runner == RunnerGo {
		c.addGo(receipt)
	} else {
		c.addCommand(receipt)
	}
}

func wholeUnits(runner Runner, argv []string) bool {
	if runner == RunnerCargo {
		return !cargoFiltered(argv)
	}
	for i, arg := range argv {
		if !strings.HasPrefix(arg, "-") {
			continue
		}
		flag, value, inline := strings.Cut(strings.TrimPrefix(arg, "-"), "=")
		flag = strings.TrimPrefix(flag, "-")
		if !inline && i+1 < len(argv) {
			value = argv[i+1]
		}
		switch {
		case runner == RunnerGo && (flag == "skip" || flag == "run" && strings.Contains(value, "/")):
			return false
		}
	}
	return true
}

var cargoValueFlags = map[string]bool{
	"-p": true, "--package": true, "--test": true, "--bin": true, "--example": true, "--bench": true,
	"-F": true, "--features": true, "--target": true, "--target-dir": true, "--manifest-path": true,
	"-j": true, "--jobs": true, "--exclude": true, "--profile": true, "--color": true, "--config": true,
	"-Z": true, "--test-threads": true, "--format": true,
}

func cargoFiltered(argv []string) bool {
	afterTest := false
	for i := 0; i < len(argv); i++ {
		arg := argv[i]
		switch {
		case !afterTest:
			afterTest = arg == "test"
		case arg == "--skip" || arg == "--exact" || arg == "--ignored":
			return true
		case cargoValueFlags[arg]:
			i++
		case !strings.HasPrefix(arg, "-"):
			return true
		}
	}
	return false
}

func (c *Costs) addGo(receipt Receipt) {
	if !wholeUnits(RunnerGo, receipt.Command.Argv) {
		return
	}
	packageRan := map[string]bool{}
	var tests []Result
	for _, result := range receipt.Results {
		if result.Cached || result.Attempt > 1 {
			return
		}
		if result.Case != "" || result.ElapsedMS == nil {
			continue
		}
		fields := strings.Fields(result.Unit)
		switch {
		case len(fields) == 2 && result.Outcome == Pass:
			packageRan[result.Unit] = true
		case len(fields) == 3 && result.Outcome == Pass:
			tests = append(tests, result)
		}
	}
	for _, test := range tests {
		if packageRan[goPackageUnit(test.Unit)] {
			c.units[test.Unit] = append(c.units[test.Unit], *test.ElapsedMS)
		}
	}
}

func (c *Costs) addCommand(receipt Receipt) {
	if !wholeUnits(receipt.Runner, receipt.Command.Argv) {
		return
	}
	unit := ""
	for _, result := range receipt.Results {
		if result.Case != "" {
			continue
		}
		if unit != "" && result.Unit != unit {
			return
		}
		unit = result.Unit
		if result.Outcome != Pass {
			return
		}
	}
	if unit != "" {
		c.units[unit] = append(c.units[unit], *receipt.Command.WallMS)
	}
}

func goPackageUnit(unit string) string {
	fields := strings.Fields(unit)
	return fields[0] + " " + fields[1]
}

func median(samples []int64) (int64, bool) {
	if len(samples) == 0 {
		return 0, false
	}
	sorted := append([]int64(nil), samples...)
	sort.Slice(sorted, func(i, j int) bool { return sorted[i] < sorted[j] })
	return sorted[len(sorted)/2], true
}

func (c Costs) UnitMS(unit string) (int64, bool) {
	return median(c.units[unit])
}

func (c Costs) Samples(unit string) int { return len(c.units[unit]) }
