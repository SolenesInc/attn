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
	"sync"
	"time"

	"github.com/victorarias/attn/internal/sdkparity"
)

// liveCommand runs each real-CLI scenario in force (or those named) with the reference and with the port in parallel,
// on the pinned CLI or the one --cli names, and compares every channel of the live tier.
func liveCommand(args []string) error {
	flags := flag.NewFlagSet("live", flag.ContinueOnError)
	family := flags.String("family", "", "run only this family's real-CLI scenarios in force")
	cliPath := flags.String("cli", "", "run this claude in place of the pinned CLI")
	jobs := flags.Int("j", defaultParallelJobs, "scenarios to run in parallel")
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
		if names, err = realInForceScenarios(*family); err != nil {
			return err
		}
	}
	if len(names) == 0 {
		return errors.New("no real-CLI scenario is in force")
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
	started := time.Now()
	outcomes, err := run.runAll(ctx, names, *jobs)
	if err != nil {
		return err
	}
	failed := 0
	for _, o := range outcomes {
		switch {
		case o.err != nil:
			fmt.Printf("%s: FAILED: %v\n", o.name, o.err)
			failed++
		case len(o.diffs) > 0:
			for _, d := range o.diffs {
				fmt.Printf("%s: %s\n", o.name, d)
			}
			fmt.Printf("%s: the port differs from the reference on %d channels\n", o.name, len(o.diffs))
			failed++
		default:
			fmt.Printf("%s: the port matches the reference on every live channel (%s)\n", o.name, cli)
		}
	}
	took := time.Since(started).Round(time.Second)
	if failed > 0 {
		return fmt.Errorf("live: %d of %d scenarios differ on %s (%s)", failed, len(outcomes), cli, took)
	}
	fmt.Printf("live: %d of %d scenarios match on %s in %s\n", len(outcomes), len(outcomes), cli, took)
	return nil
}

type liveOutcome struct {
	name      string
	reference sdkparity.Recording
	diffs     []sdkparity.Difference
	err       error
	took      time.Duration
}

type cliRuns struct {
	f          fetched
	versionDir string
	cliPath    string
	batch      string
	standIns   *standIns
	portDriver string
}

func newCLIRuns(cli, dir string, pinned fetched, pinnedDir, batch string, standIns *standIns, portDriver string) *cliRuns {
	run := &cliRuns{f: pinned, versionDir: pinnedDir, batch: filepath.Join(batch, cli), standIns: standIns, portDriver: portDriver}
	if cli != pinned.CLI {
		run.f.CLI = cli
		run.cliPath = filepath.Join(dir, "cli", "claude")
	}
	return run
}

func (c *cliRuns) runAll(ctx context.Context, names []string, jobs int) ([]liveOutcome, error) {
	if len(names) == 0 {
		return nil, nil
	}
	if jobs < 1 {
		jobs = 1
	}
	if jobs > len(names) {
		jobs = len(names)
	}
	slowSet := map[string]bool{}
	if slow, err := scenariosTagged(sdkparity.TagSlow); err == nil {
		for _, n := range slow {
			slowSet[n] = true
		}
	}
	ordered := slices.Clone(names)
	slices.SortStableFunc(ordered, func(a, b string) int {
		if slowSet[a] != slowSet[b] {
			if slowSet[a] {
				return -1
			}
			return 1
		}
		return 0
	})
	work := make(chan string, len(ordered))
	for _, name := range ordered {
		work <- name
	}
	close(work)
	out := make(chan liveOutcome, len(ordered))
	var wg sync.WaitGroup
	for range jobs {
		wg.Go(func() {
			for name := range work {
				if ctx.Err() != nil {
					return
				}
				t := time.Now()
				var o liveOutcome
				var err error
				if slowSet[name] {
					o, err = c.compareAtOnce(ctx, name)
				} else {
					o, err = c.compare(ctx, name)
				}
				if ctx.Err() != nil {
					return
				}
				o.name, o.err, o.took = name, err, time.Since(t)
				out <- o
			}
		})
	}
	wg.Wait()
	close(out)
	if err := context.Cause(ctx); err != nil {
		return nil, err
	}
	outcomes := make([]liveOutcome, 0, len(ordered))
	for o := range out {
		outcomes = append(outcomes, o)
	}
	slices.SortFunc(outcomes, func(a, b liveOutcome) int { return strings.Compare(a.name, b.name) })
	return outcomes, nil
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

func (c *cliRuns) compareAtOnce(ctx context.Context, name string) (liveOutcome, error) {
	var reference, port sdkparity.Recording
	var referenceErr, portErr error
	var sides sync.WaitGroup
	sides.Go(func() { reference, referenceErr = c.side(ctx, name, "reference") })
	sides.Go(func() { port, portErr = c.side(ctx, name, "port") })
	sides.Wait()
	if err := errors.Join(referenceErr, portErr); err != nil {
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

// realInForceScenarios names every recorded scenario in force that drives the real CLI (sc.CLI == nil).
func realInForceScenarios(family string) ([]string, error) {
	inForce, err := inForceScenarios(family)
	if err != nil {
		return nil, err
	}
	var real []string
	for _, name := range inForce {
		sc, _, err := loadScenario(name)
		if err != nil {
			return nil, err
		}
		if sc.CLI == nil {
			real = append(real, name)
		}
	}
	return real, nil
}
