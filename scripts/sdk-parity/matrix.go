package main

import (
	"errors"
	"flag"
	"fmt"
	"io"
	"net"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"time"

	"github.com/victorarias/attn/internal/sdkparity"
)

// matrixCommand runs the nightly matrix. It reads the releases from npm and fetches each CLI it names, then runs the
// rest with no network: on Linux, in a user and network namespace holding only loopback.
func matrixCommand(args []string) error {
	flags := flag.NewFlagSet("matrix", flag.ContinueOnError)
	out := flags.String("out", "", "write matrix.txt and drift.txt under this folder")
	if err := flags.Parse(args); err != nil {
		return err
	}
	p, err := readPin()
	if err != nil {
		return err
	}
	pinned, ok := pairNumber(p.CLI, cliSeries)
	floor, okFloor := pairNumber(p.Floor, cliSeries)
	if !ok || !okFloor || p.SDK != sdkSeries+fmt.Sprint(pinned) {
		return fmt.Errorf("pin.json pairs SDK %s with CLI %s and floor %s; the matrix runs %sN with %sN", p.SDK, p.CLI, p.Floor, sdkSeries, cliSeries)
	}
	published, newest, err := publishedPairs()
	if err != nil {
		return err
	}
	roles := []matrixRole{{"pinned", pinned}, {"newest", newest}, {"floor", floor}}
	if n, ok := rotating(published, floor, pinned, time.Now().UTC().Unix()/86400); ok {
		roles = append(roles, matrixRole{"rotating", n})
	}
	batch := filepath.Join(runsDir(), "matrix-"+time.Now().Format("20060102-150405"))
	plan := matrixPlan{Out: *out, Batch: batch}
	if plan.Out == "" {
		plan.Out = filepath.Join(batch, "report")
	}
	for _, r := range roles {
		if i := slices.IndexFunc(plan.CLIs, func(c matrixCLI) bool { return c.Number == r.number }); i >= 0 {
			plan.CLIs[i].Roles = append(plan.CLIs[i].Roles, r.name)
			continue
		}
		f, err := fetch(sdkSeries + fmt.Sprint(r.number))
		if err != nil {
			return fmt.Errorf("the %s CLI: %w", r.name, err)
		}
		if f.CLI != cliSeries+fmt.Sprint(r.number) {
			return fmt.Errorf("the %s CLI: SDK %s carries CLI %s", r.name, f.SDK, f.CLI)
		}
		dir, err := versionDir(f.SDK)
		if err != nil {
			return err
		}
		plan.CLIs = append(plan.CLIs, matrixCLI{Roles: []string{r.name}, Number: r.number, CLI: f.CLI, Dir: dir})
	}
	if plan.Fakeagent, err = buildFakeagent(filepath.Join(batch, "bin")); err != nil {
		return err
	}
	if err := os.MkdirAll(plan.Out, 0o755); err != nil {
		return err
	}
	planPath := filepath.Join(batch, "plan.json")
	if err := writeJSON(planPath, plan); err != nil {
		return err
	}
	self, err := os.Executable()
	if err != nil {
		return err
	}
	cmd := offline(self, matrixRunCommand, planPath)
	cmd.Dir, cmd.Stdout, cmd.Stderr = repoRoot(), os.Stdout, os.Stderr
	if err := cmd.Start(); err != nil {
		return fmt.Errorf("start the matrix without network: %w", err)
	}
	if err := cmd.Wait(); err != nil {
		return fmt.Errorf("matrix: %w; the report is in %s", err, plan.Out)
	}
	return nil
}

const (
	matrixRunCommand    = "matrix-run"
	loopbackOnlyCommand = "loopback-only"
)

type matrixRole struct {
	name   string
	number int
}

type matrixPlan struct {
	CLIs      []matrixCLI `json:"clis"`
	Out       string      `json:"out"`
	Batch     string      `json:"batch"`
	Fakeagent string      `json:"fakeagent"`
}

// matrixCLI is one CLI the matrix runs, with every role it plays: pinned, newest, floor or rotating.
type matrixCLI struct {
	Roles  []string `json:"roles"`
	Number int      `json:"number"`
	CLI    string   `json:"cli"`
	Dir    string   `json:"dir"`
}

func (c matrixCLI) is(role string) bool { return slices.Contains(c.Roles, role) }

// rotating takes one paired release strictly between the floor and the pin, the next one each day, so every
// supported release runs within as many days as there are of them; outposts run their own claude, often at another
// version (F25).
func rotating(published []int, floor, pinned int, day int64) (int, bool) {
	var between []int
	for _, n := range published {
		if n > floor && n < pinned {
			between = append(between, n)
		}
	}
	if len(between) == 0 {
		return 0, false
	}
	return between[day%int64(len(between))], true
}

// matrixRun runs what the plan names with no network: the port against the reference on each CLI, the reference
// against every recording through the player, and the drift report on the newest CLI and the floor.
func matrixRun(args []string) error {
	if len(args) != 1 {
		return errors.New("usage: sdk-parity " + matrixRunCommand + " plan.json")
	}
	var plan matrixPlan
	if err := readJSON(args[0], &plan); err != nil {
		return err
	}
	report, err := os.Create(filepath.Join(plan.Out, "matrix.txt"))
	if err != nil {
		return err
	}
	defer report.Close()
	driftFile, err := os.Create(filepath.Join(plan.Out, "drift.txt"))
	if err != nil {
		return err
	}
	defer driftFile.Close()
	w := io.MultiWriter(os.Stdout, report)
	drift := io.MultiWriter(w, driftFile)
	started := time.Now()
	fmt.Fprintf(w, "network interfaces: %s\n", networkInterfaces())
	for _, c := range plan.CLIs {
		fmt.Fprintf(w, "CLI %s: %s\n", c.CLI, strings.Join(c.Roles, ", "))
	}
	pinnedDir := plan.CLIs[0].Dir
	f, err := readFetched(pinnedDir)
	if err != nil {
		return err
	}
	standIns := &standIns{dir: plan.Batch, fakeagent: plan.Fakeagent}
	inForce, err := inForceScenarios("")
	if err != nil {
		return err
	}
	recorded, err := realCLIRecordings()
	if err != nil {
		return err
	}
	var failures []string
	fail := func(format string, a ...any) {
		line := fmt.Sprintf(format, a...)
		fmt.Fprintln(w, "FAILED: "+line)
		failures = append(failures, line)
	}
	runs := map[string]*cliRuns{}
	for _, c := range plan.CLIs {
		run := newCLIRuns(c, f, pinnedDir, plan.Batch, standIns)
		runs[c.CLI] = run
		step := time.Now()
		fmt.Fprintf(w, "== live on CLI %s (%s)\n", c.CLI, strings.Join(c.Roles, ", "))
		for _, name := range inForce {
			if !c.is("pinned") && !slices.Contains(recorded, name) {
				continue
			}
			outcome, err := run.live(name)
			switch {
			case errors.As(err, new(interrupted)):
				return err
			case err != nil:
				fail("%s on CLI %s: %v", name, c.CLI, err)
			case len(outcome.diffs) > 0:
				for _, d := range outcome.diffs {
					fmt.Fprintf(w, "%s: %s\n", name, d)
				}
				fail("%s on CLI %s: the port differs from the reference on %d channels", name, c.CLI, len(outcome.diffs))
				if err := run.diagnose(w, name, outcome.reference); err != nil {
					return err
				}
			default:
				fmt.Fprintf(w, "%s: the port matches the reference on every live channel (CLI %s)\n", name, c.CLI)
			}
		}
		fmt.Fprintf(w, "== live on CLI %s took %s\n", c.CLI, time.Since(step).Round(time.Second))
	}
	step := time.Now()
	fmt.Fprintln(w, "== player fidelity: the reference against every recording through the player")
	names, err := allScenarios()
	if err != nil {
		return err
	}
	failed, err := replayAll(w, names, f, pinnedDir, filepath.Join(plan.Batch, "replay-ts"), standIns)
	if err != nil {
		return err
	}
	if len(failed) > 0 {
		fail("player fidelity: %d of %d recordings were not reproduced", len(failed), len(names))
		fmt.Fprintln(w, "== player fidelity, paired: each recording not reproduced, replayed once more")
		if _, err := replayAll(w, failed, f, pinnedDir, filepath.Join(plan.Batch, "replay-ts-paired"), standIns); err != nil {
			return err
		}
	}
	fmt.Fprintf(w, "== player fidelity took %s\n", time.Since(step).Round(time.Second))
	for _, c := range plan.CLIs {
		if !c.is("newest") && !c.is("floor") {
			continue
		}
		step := time.Now()
		run := runs[c.CLI]
		fmt.Fprintf(drift, "== drift: the reference on CLI %s (%s) against the recordings of CLI %s\n", c.CLI, strings.Join(c.Roles, ", "), f.CLI)
		broken := 0
		for _, name := range recorded {
			got, err := run.reference(name)
			if errors.As(err, new(interrupted)) {
				return err
			}
			if err != nil {
				fmt.Fprintf(drift, "%s: the reference failed: %v\n", name, err)
				broken++
				continue
			}
			want, err := committedRecording(name)
			if err != nil {
				return err
			}
			for _, d := range sdkparity.Diff(name, sdkparity.Normalize(want), sdkparity.Normalize(got), sdkparity.Live, stableAcrossRuns()) {
				fmt.Fprintf(driftFile, "%s: %s\n", name, d)
			}
			added := sdkparity.NewBreaks(want, got)
			for _, b := range added {
				fmt.Fprintf(drift, "%s: new: %s\n", name, b)
			}
			if len(added) > 0 {
				broken++
				if err := run.diagnoseBreaks(drift, name, want); err != nil {
					return err
				}
			}
		}
		switch {
		case broken == 0:
			fmt.Fprintf(drift, "drift on CLI %s: no recording shows a new error answer or silence\n", c.CLI)
		case c.is("newest"):
			fail("drift on the newest CLI %s: %d of %d recordings show a new error answer or silence, or the reference failed", c.CLI, broken, len(recorded))
		default:
			fmt.Fprintf(drift, "drift on the floor CLI %s: %d of %d recordings show a new error answer or silence, or the reference failed: the floor has risen; probe it with sdk-parity floor --probe at the next bump\n", c.CLI, broken, len(recorded))
		}
		fmt.Fprintf(w, "== drift on CLI %s took %s\n", c.CLI, time.Since(step).Round(time.Second))
	}
	fmt.Fprintf(w, "== matrix took %s\n", time.Since(started).Round(time.Second))
	if len(failures) > 0 {
		fmt.Fprintf(w, "matrix: %d failures:\n  %s\n", len(failures), strings.Join(failures, "\n  "))
		return fmt.Errorf("matrix: %d failures", len(failures))
	}
	fmt.Fprintln(w, "matrix: every check passed")
	return nil
}

// cliRuns runs scenarios on one CLI and keeps each reference run, so a later check on that CLI reuses it.
type cliRuns struct {
	f          fetched
	versionDir string
	cliPath    string
	batch      string
	standIns   *standIns
	references map[string]sdkparity.Recording
}

// newCLIRuns runs c with the reference SDK at the pin, which pinned and pinnedDir name.
func newCLIRuns(c matrixCLI, pinned fetched, pinnedDir, batch string, standIns *standIns) *cliRuns {
	run := &cliRuns{f: pinned, versionDir: pinnedDir, batch: filepath.Join(batch, c.CLI), standIns: standIns, references: map[string]sdkparity.Recording{}}
	if c.CLI != pinned.CLI {
		run.f.CLI = c.CLI
		run.cliPath = filepath.Join(c.Dir, "cli", "claude")
	}
	return run
}

func (c *cliRuns) live(name string) (liveOutcome, error) {
	outcome, err := liveScenario(name, c.f, c.versionDir, c.cliPath, c.batch, c.standIns)
	if err == nil {
		c.references[name] = outcome.reference
	}
	return outcome, err
}

func (c *cliRuns) reference(name string) (sdkparity.Recording, error) {
	if r, ok := c.references[name]; ok {
		return r, nil
	}
	r, err := runSide(name, "reference", c.f, c.versionDir, c.cliPath, c.batch, c.standIns)
	if err == nil {
		c.references[name] = r
	}
	return r, err
}

// diagnose runs the reference once more beside a run where the port differed, and says whether the reference
// reproduces itself. A failure is diagnosed in pairs and never rerun: the CLI's own concurrency orders some frames
// (F22).
func (c *cliRuns) diagnose(w io.Writer, name string, first sdkparity.Recording) error {
	paired, err := runSide(name, "reference-paired", c.f, c.versionDir, c.cliPath, c.batch, c.standIns)
	switch {
	case errors.As(err, new(interrupted)):
		return err
	case err != nil:
		fmt.Fprintf(w, "%s: paired reference run failed: %v\n", name, err)
		return nil
	}
	diffs := sdkparity.Diff(name, sdkparity.Normalize(first), sdkparity.Normalize(paired), sdkparity.Live, stableAcrossRuns())
	if len(diffs) == 0 {
		fmt.Fprintf(w, "%s: paired reference run reproduces the first: the port differs, or the CLI varies too rarely for one pair to show\n", name)
		return nil
	}
	fmt.Fprintf(w, "%s: paired reference run differs from the first on %d channels, so the CLI may order these frames itself:\n%s\n", name, len(diffs), diffs[0])
	return nil
}

// diagnoseBreaks runs the reference once more beside a run with a new error answer or silence, and says whether the
// paired run shows the same.
func (c *cliRuns) diagnoseBreaks(w io.Writer, name string, want sdkparity.Recording) error {
	paired, err := runSide(name, "reference-paired-drift", c.f, c.versionDir, c.cliPath, c.batch, c.standIns)
	switch {
	case errors.As(err, new(interrupted)):
		return err
	case err != nil:
		fmt.Fprintf(w, "%s: paired reference run failed: %v\n", name, err)
		return nil
	}
	if added := sdkparity.NewBreaks(want, paired); len(added) > 0 {
		fmt.Fprintf(w, "%s: paired reference run shows them too: %s\n", name, strings.Join(added, "; "))
	} else {
		fmt.Fprintf(w, "%s: paired reference run shows none of them\n", name)
	}
	return nil
}

// realCLIRecordings names every recorded scenario the real CLI runs, the ones a CLI's version can change.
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

func networkInterfaces() string {
	ifaces, err := net.Interfaces()
	if err != nil {
		return err.Error()
	}
	var names []string
	for _, i := range ifaces {
		names = append(names, i.Name)
	}
	return strings.Join(names, ", ")
}
