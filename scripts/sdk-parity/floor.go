package main

import (
	"errors"
	"flag"
	"fmt"
	"path/filepath"
	"slices"
	"strings"
	"time"

	"github.com/victorarias/attn/internal/sdkparity"
)

// floorCommand probes paired CLIs downward from the pin and writes the oldest that passes, before the first that
// fails, to pin.json's floor. A CLI passes when the port matches the reference on it in every scenario in force, and
// the reference shows no error answer or silence its recording lacks in any recording of the real CLI.
func floorCommand(args []string) error {
	flags := flag.NewFlagSet("floor", flag.ContinueOnError)
	probe := flags.Bool("probe", false, "probe paired CLIs downward from the pin and write the floor")
	if err := flags.Parse(args); err != nil {
		return err
	}
	if !*probe || flags.NArg() > 0 {
		return errors.New("usage: sdk-parity floor --probe")
	}
	p, err := readPin()
	if err != nil {
		return err
	}
	f, pinnedDir, err := requireFetched(p)
	if err != nil {
		return err
	}
	pinned, ok := pairNumber(p.CLI, cliSeries)
	if !ok {
		return fmt.Errorf("pin.json's cli %s is not a %sN release", p.CLI, cliSeries)
	}
	published, _, err := publishedPairs()
	if err != nil {
		return err
	}
	inForce, err := inForceScenarios("")
	if err != nil {
		return err
	}
	recorded, err := realCLIRecordings()
	if err != nil {
		return err
	}
	portDriver, err := buildPortDriver()
	if err != nil {
		return err
	}
	batch := filepath.Join(runsDir(), "floor-"+time.Now().Format("20060102-150405"))
	standIns := &standIns{dir: batch}
	floor := p.CLI
	var table []string
	for _, n := range slices.Backward(published) {
		if n >= pinned {
			continue
		}
		cf, err := fetch(sdkSeries + fmt.Sprint(n))
		if err != nil {
			return err
		}
		dir, err := versionDir(cf.SDK)
		if err != nil {
			return err
		}
		fmt.Printf("== CLI %s\n", cf.CLI)
		started := time.Now()
		run := newCLIRuns(matrixCLI{CLI: cf.CLI, Dir: dir}, f, pinnedDir, batch, standIns, portDriver)
		failures, err := probeCLI(run, inForce, recorded)
		if err != nil {
			return err
		}
		took := time.Since(started).Round(time.Second)
		if len(failures) > 0 {
			table = append(table, fmt.Sprintf("%s  fails  %d failures, in %s: %s", cf.CLI, len(failures), took, strings.Join(failures, "; ")))
			break
		}
		table = append(table, fmt.Sprintf("%s  passes  %d in force match the port, %d recordings show no new error answer or silence, in %s", cf.CLI, countReal(inForce, recorded), len(recorded), took))
		floor = cf.CLI
	}
	fmt.Println("== floor probe: SDK " + p.SDK + " against paired CLIs, downward from " + p.CLI)
	for _, row := range table {
		fmt.Println(row)
	}
	if floor == p.Floor {
		fmt.Printf("floor: %s, unchanged\n", floor)
		return nil
	}
	fmt.Printf("floor: %s, was %s; written to pin.json. Move claudesdk.Floor and the Rust port's FLOOR with it\n", floor, p.Floor)
	p.Floor = floor
	return writeJSON(filepath.Join(corpusDir(), "pin.json"), p)
}

// probeCLI checks one CLI and returns each scenario that fails on it with why; it stops only when interrupted.
func probeCLI(run *cliRuns, inForce, recorded []string) ([]string, error) {
	ctx, stop := untilInterrupted()
	defer stop()
	var failures []string
	for _, name := range inForce {
		if !slices.Contains(recorded, name) {
			continue
		}
		outcome, err := run.live(ctx, name)
		switch {
		case errors.As(err, new(interrupted)):
			return nil, err
		case err != nil:
			failures = append(failures, fmt.Sprintf("%s: %v", name, err))
		case len(outcome.diffs) > 0:
			failures = append(failures, fmt.Sprintf("%s: the port differs from the reference: %s", name, outcome.diffs[0]))
		}
	}
	for _, name := range recorded {
		got, err := run.reference(ctx, name)
		switch {
		case errors.As(err, new(interrupted)):
			return nil, err
		case err != nil:
			failures = append(failures, fmt.Sprintf("%s: %v", name, err))
			continue
		}
		want, err := committedRecording(name)
		if err != nil {
			return nil, err
		}
		if added := sdkparity.NewBreaks(want, got); len(added) > 0 {
			failures = append(failures, fmt.Sprintf("%s: new: %s", name, strings.Join(added, ", ")))
		}
	}
	for _, f := range failures {
		fmt.Println(f)
	}
	return failures, nil
}

func countReal(inForce, recorded []string) int {
	n := 0
	for _, name := range inForce {
		if slices.Contains(recorded, name) {
			n++
		}
	}
	return n
}
