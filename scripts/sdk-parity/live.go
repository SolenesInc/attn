package main

import (
	"errors"
	"flag"
	"fmt"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"time"

	"github.com/victorarias/attn/internal/sdkparity"
)

// liveCommand runs each scenario in force with the reference and with the port, on the pinned CLI or the one --cli
// names, or on the scripted CLI for a scenario with a cli script, and compares every channel of the live tier.
func liveCommand(args []string) error {
	flags := flag.NewFlagSet("live", flag.ContinueOnError)
	family := flags.String("family", "", "run only this family's scenarios in force")
	cliPath := flags.String("cli", "", "run this claude in place of the pinned CLI")
	if err := flags.Parse(args); err != nil {
		return err
	}
	p, err := readPin()
	if err != nil {
		return err
	}
	f, versionDir, err := requireFetched(p)
	if err != nil {
		return err
	}
	if *cliPath != "" {
		if f.CLI, err = isolatedVersion(*cliPath); err != nil {
			return err
		}
	}
	names := flags.Args()
	if len(names) == 0 {
		if names, err = inForceScenarios(*family); err != nil {
			return err
		}
	}
	if len(names) == 0 {
		return errors.New("no scenario is in force")
	}
	batch := filepath.Join(runsDir(), "live-"+time.Now().Format("20060102-150405"))
	standIns := &standIns{dir: batch}
	cli := "CLI " + f.CLI
	if *cliPath != "" {
		cli += " at " + *cliPath
	}
	failed := 0
	for _, name := range names {
		diffs, err := liveScenario(name, f, versionDir, *cliPath, batch, standIns)
		switch {
		case errors.As(err, new(interrupted)):
			return err
		case err != nil:
			fmt.Printf("%s: FAILED: %v\n", name, err)
			failed++
		case len(diffs) > 0:
			for _, d := range diffs {
				fmt.Printf("%s: %s\n", name, d)
			}
			fmt.Printf("%s: the port differs from the reference on %d channels\n", name, len(diffs))
			failed++
		default:
			fmt.Printf("%s: the port matches the reference on every live channel (%s)\n", name, cli)
		}
	}
	if failed > 0 {
		return fmt.Errorf("live: %d of %d scenarios differ", failed, len(names))
	}
	fmt.Printf("live: %d of %d scenarios match on %s\n", len(names), len(names), cli)
	return nil
}

func liveScenario(name string, f fetched, versionDir, cliPath, batch string, standIns *standIns) ([]sdkparity.Difference, error) {
	sc, path, err := loadScenario(name)
	if err != nil {
		return nil, err
	}
	scripted, err := standIns.scripted(sc)
	if err != nil {
		return nil, err
	}
	tripwire := firstRecordingTripwire
	dir := filepath.Join(corpusDir(), "recordings", filepath.FromSlash(sc.Name))
	if prior, err := sdkparity.ReadRecording(os.DirFS(dir), "."); err == nil && prior.Meta.DurationMS > 0 {
		tripwire = time.Duration(prior.Meta.DurationMS*tripwireFactor) * time.Millisecond
	}
	var sides [2]sdkparity.Recording
	for i, port := range []bool{false, true} {
		side := map[bool]string{false: "reference", true: "port"}[port]
		root := filepath.Join(batch, filepath.FromSlash(sc.Name), side)
		result, err := runReference(runSpec{
			scenario: sc, scenarioPath: path, fetched: f, versionDir: versionDir, root: root,
			tripwire: tripwire, standIn: scripted, port: port, cli: cliPath,
		})
		if err != nil {
			return nil, fmt.Errorf("%s: %w", side, err)
		}
		if len(result.refused) > 0 {
			return nil, fmt.Errorf("the %s tried to reach %s; see %s", side, strings.Join(result.refused, ", "), filepath.Join(root, "refused-hosts.log"))
		}
		if bad := sdkparity.CheckYielded(result.recording); len(bad) > 0 {
			return nil, fmt.Errorf("the %s yielded what its stdout does not hold: %s", side, bad[0])
		}
		sides[i] = result.recording
	}
	return sdkparity.Diff(sc.Name, sdkparity.Normalize(sides[0]), sdkparity.Normalize(sides[1]), sdkparity.Live, sdkparity.Deviations()), nil
}

// inForceScenarios names every recorded scenario in force, or a family's.
func inForceScenarios(family string) ([]string, error) {
	m, err := loadManifest()
	if err != nil {
		return nil, err
	}
	files, err := classificationFiles()
	if err != nil {
		return nil, err
	}
	c := sdkparity.Classify(m, files)
	names, err := allScenarios()
	if err != nil {
		return nil, err
	}
	var in []string
	for _, name := range names {
		sc, _, err := loadScenario(name)
		if err != nil {
			return nil, err
		}
		if family != "" && sc.Family() != family {
			continue
		}
		r, err := sdkparity.ReadRecording(os.DirFS(filepath.Join(corpusDir(), "recordings")), name)
		if err != nil {
			continue
		}
		if c.InForce(m, sc, r) {
			in = append(in, name)
		}
	}
	slices.Sort(in)
	return in, nil
}
