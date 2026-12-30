package main

import (
	"encoding/json"
	"flag"
	"fmt"
	"os"
	"path/filepath"
	"runtime"
	"strconv"
	"strings"

	"github.com/victorarias/attn/testhistory"
)

type freshness struct {
	testhistory.HistoryState
	Machine string `json:"machine"`
	Lane    string `json:"lane"`
}

type explanation struct {
	Unit        string                     `json:"unit"`
	Lanes       []testhistory.LaneStanding `json:"lanes,omitempty"`
	CostMS      *int64                     `json:"cost_ms,omitempty"`
	CostSamples int                        `json:"cost_samples"`
	Command     string                     `json:"command,omitempty"`
	Freshness   freshness                  `json:"freshness"`
}

func explainCommand(args []string) int {
	flags := flag.NewFlagSet("explain", flag.ContinueOnError)
	unit := flags.String("test", "", "")
	asJSON := flags.Bool("json", false, "")
	if err := flags.Parse(args); err != nil || *unit == "" || flags.NArg() != 0 {
		fmt.Fprint(os.Stderr, usage)
		return 2
	}
	root, err := git("rev-parse", "--show-toplevel")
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
	lane := testhistory.Lane{OS: runtime.GOOS, Arch: runtime.GOARCH}
	machine := machineClass()
	result := explanation{
		Unit:      *unit,
		Lanes:     history.Lanes,
		Command:   rerunCommand(*unit, root),
		Freshness: freshness{HistoryState: history.HistoryState, Machine: machine, Lane: lane.String()},
	}
	for _, cost := range history.Costs {
		if cost.Lane == lane && cost.Machine == machine {
			result.CostMS, result.CostSamples = &cost.MS, cost.Samples
		}
	}
	if *asJSON {
		return printJSON(result)
	}
	fmt.Println(result.Unit)
	if len(result.Lanes) == 0 {
		fmt.Println("  no failure on main in the history window")
	} else {
		for _, laneStanding := range result.Lanes {
			fmt.Printf("  %s: %s\n", laneStanding.Lane, laneStanding.Describe())
			if len(laneStanding.Anchor.Evidence) > 0 {
				fmt.Printf("    failure receipts: %s\n", strings.Join(laneStanding.Anchor.Evidence, " "))
			}
			for _, commit := range laneStanding.PassRevisions {
				fmt.Printf("    pass at %s\n", short(commit))
			}
		}
	}
	if result.CostMS != nil {
		fmt.Printf("  cost on %s: %s, median of %d samples\n", machine, seconds(*result.CostMS), result.CostSamples)
	}
	if result.Command != "" {
		fmt.Println("  rerun: " + result.Command)
	}
	return 0
}

func rerunCommand(unit, root string) string {
	fields := strings.Fields(unit)
	switch testhistory.UnitRunner(unit) {
	case testhistory.RunnerGo:
		if len(fields) == 3 {
			return fmt.Sprintf("./scripts/test-go.sh --packages -count=1 -run '^%s$' %s", fields[2], fields[1])
		}
	case testhistory.RunnerCargo:
		if strings.HasPrefix(unit, testhistory.TestWorldTarget+" ") && len(fields) == 5 {
			return "scripts/testworld.sh --exact " + fields[4]
		}
		if workspace, ok := testhistory.CargoSuiteWorkspaces[unit]; ok {
			if unit == testhistory.CargoRustSuiteUnit {
				return "(cd " + workspace + " && cargo test --workspace --exclude attn-testworld)"
			}
			return "(cd " + workspace + " && cargo test --workspace)"
		}
		var args []string
		switch {
		case len(fields) == 3 && (fields[2] == "--lib" || fields[2] == "--doc"):
			args = []string{"-p", fields[1], fields[2]}
		case len(fields) == 4 && (fields[2] == "--test" || fields[2] == "--bin"):
			args = []string{"-p", fields[1], fields[2], fields[3]}
		default:
			return ""
		}
		workspace := "native"
		if _, err := os.Stat(filepath.Join(root, "rust", fields[1], "Cargo.toml")); err == nil {
			workspace = "rust"
		}
		return "(cd " + workspace + " && cargo test " + strings.Join(args, " ") + ")"
	}
	return ""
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
