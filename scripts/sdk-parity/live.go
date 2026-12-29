package main

import (
	"context"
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
	portDriver, err := buildPortDriver()
	if err != nil {
		return err
	}
	batch := filepath.Join(runsDir(), "live-"+time.Now().Format("20060102-150405"))
	run := &cliRuns{f: f, versionDir: versionDir, cliPath: *cliPath, batch: batch, standIns: &standIns{dir: batch}, portDriver: portDriver}
	cli := "CLI " + f.CLI
	if *cliPath != "" {
		cli += " at " + *cliPath
	}
	ctx, stop := untilInterrupted()
	defer stop()
	failed := 0
	for _, name := range names {
		outcome, err := run.compare(ctx, name)
		switch {
		case errors.As(err, new(interrupted)):
			return err
		case err != nil:
			fmt.Printf("%s: FAILED: %v\n", name, err)
			failed++
		case len(outcome.diffs) > 0:
			for _, d := range outcome.diffs {
				fmt.Printf("%s: %s\n", name, d)
			}
			fmt.Printf("%s: the port differs from the reference on %d channels\n", name, len(outcome.diffs))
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

type liveOutcome struct {
	reference sdkparity.Recording
	diffs     []sdkparity.Difference
}

type cliRuns struct {
	f          fetched
	versionDir string
	cliPath    string
	batch      string
	standIns   *standIns
	portDriver string
	references map[string]sdkparity.Recording
}

func newCLIRuns(cli, dir string, pinned fetched, pinnedDir, batch string, standIns *standIns, portDriver string) *cliRuns {
	run := &cliRuns{f: pinned, versionDir: pinnedDir, batch: filepath.Join(batch, cli), standIns: standIns, portDriver: portDriver, references: map[string]sdkparity.Recording{}}
	if cli != pinned.CLI {
		run.f.CLI = cli
		run.cliPath = filepath.Join(dir, "cli", "claude")
	}
	return run
}

func (c *cliRuns) live(ctx context.Context, name string) (liveOutcome, error) {
	outcome, err := c.compare(ctx, name)
	if err == nil {
		c.references[name] = outcome.reference
	}
	return outcome, err
}

func (c *cliRuns) reference(ctx context.Context, name string) (sdkparity.Recording, error) {
	if r, ok := c.references[name]; ok {
		return r, nil
	}
	r, err := c.side(ctx, name, "reference")
	if err == nil {
		c.references[name] = r
	}
	return r, err
}

func (c *cliRuns) compare(ctx context.Context, name string) (liveOutcome, error) {
	reference, err := c.side(ctx, name, "reference")
	if err != nil {
		return liveOutcome{}, err
	}
	port, err := c.side(ctx, name, "port")
	if err != nil {
		return liveOutcome{}, err
	}
	return liveOutcome{reference: reference, diffs: liveDiffs(name, reference, port)}, nil
}

func liveDiffs(name string, reference, port sdkparity.Recording) []sdkparity.Difference {
	return sdkparity.Diff(name, sdkparity.Normalize(reference), sdkparity.Normalize(port), sdkparity.Live, sdkparity.Deviations())
}

// equalLengthDirs names the reference's and the port's run folders with one length, since the run root's path reaches
// the model's token counts (diag-live-root-length: "reference" against "port" moved post_tokens by 2 to 5).
var equalLengthDirs = map[string]string{"reference": "ref", "port": "prt"}

// side runs one scenario once on the CLI at cliPath (the pinned one when empty), or on the scripted CLI for a
// scenario with a cli script, with the reference or, for side "port", the Rust port, under batch/<scenario>/<side>.
func (c *cliRuns) side(ctx context.Context, name, side string) (sdkparity.Recording, error) {
	sc, path, err := loadScenario(name)
	if err != nil {
		return sdkparity.Recording{}, err
	}
	scripted, err := c.standIns.scripted(sc)
	if err != nil {
		return sdkparity.Recording{}, err
	}
	tripwire := firstRecordingTripwire
	if prior, err := committedRecording(sc.Name); err == nil {
		tripwire = recordedTripwire(prior.Meta.DurationMS)
	}
	dir, ok := equalLengthDirs[side]
	if !ok {
		dir = side
	}
	portDriver := ""
	if side == "port" {
		portDriver = c.portDriver
	}
	root := filepath.Join(c.batch, filepath.FromSlash(sc.Name), dir)
	result, err := runReferenceUntil(ctx, runSpec{
		scenario: sc, scenarioPath: path, fetched: c.f, versionDir: c.versionDir, root: root,
		tripwire: tripwire, standIn: scripted, portDriver: portDriver, cli: c.cliPath,
	})
	if err != nil {
		return sdkparity.Recording{}, fmt.Errorf("%s: %w", side, err)
	}
	if len(result.refused) > 0 {
		return sdkparity.Recording{}, fmt.Errorf("the %s tried to reach %s; see %s", side, strings.Join(result.refused, ", "), filepath.Join(root, "refused-hosts.log"))
	}
	if bad := sdkparity.CheckYielded(result.recording); len(bad) > 0 {
		return sdkparity.Recording{}, fmt.Errorf("the %s yielded what its stdout does not hold: %s", side, bad[0])
	}
	return result.recording, nil
}

func committedRecording(name string) (sdkparity.Recording, error) {
	return sdkparity.ReadRecording(os.DirFS(filepath.Join(corpusDir(), "recordings", filepath.FromSlash(name))), ".")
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

func realCLIRecordings() ([]string, error) {
	names, err := allScenarios()
	if err != nil {
		return nil, err
	}
	var real []string
	for _, name := range names {
		sc, _, err := loadScenario(name)
		if err != nil {
			return nil, err
		}
		if sc.CLI != nil {
			continue
		}
		if _, err := os.Stat(filepath.Join(corpusDir(), "recordings", filepath.FromSlash(name), "meta.json")); err == nil {
			real = append(real, name)
		}
	}
	slices.Sort(real)
	return real, nil
}
