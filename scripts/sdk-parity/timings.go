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

type envFlags []string

func (e *envFlags) String() string { return strings.Join(*e, " ") }

func (e *envFlags) Set(v string) error {
	if !strings.Contains(v, "=") {
		return fmt.Errorf("--env takes K=V, not %q", v)
	}
	*e = append(*e, v)
	return nil
}

// timingsCommand runs the reference on one scenario again and again and prints, for each lifecycle event (stdin end,
// a signal, death, exit), its delay after the event before it in the same process, run by run. A window is the
// samples' spread doubled: from the fastest run minus half the spread to the slowest plus half. A signal sent again
// while the first is pending reaches a process as one or two, because the kernel and Go's runtime merge a pending
// signal, so a repeat counts once and its gap is printed beside the run.
func timingsCommand(args []string) error {
	flags := flag.NewFlagSet("timings", flag.ContinueOnError)
	runs := flags.Int("runs", 20, "how many reference runs")
	var env envFlags
	flags.Var(&env, "env", "K=V added to the base environment of the driver and so of the CLI; repeatable")
	if err := flags.Parse(args); err != nil {
		return err
	}
	if flags.NArg() != 1 {
		return errors.New("usage: sdk-parity timings [--runs N] [--env K=V] <family/name>")
	}
	p, err := readPin()
	if err != nil {
		return err
	}
	f, versionDir, err := requireFetched(p)
	if err != nil {
		return err
	}
	sc, path, err := loadScenario(flags.Arg(0))
	if err != nil {
		return err
	}
	batch := filepath.Join(runsDir(), "timings-"+time.Now().Format("20060102-150405"))
	cli, err := (&standIns{dir: batch}).scripted(sc)
	if err != nil {
		return err
	}
	fmt.Printf("%s: %d runs on SDK %s and CLI %s; env added: %v\n", sc.Name, *runs, f.SDK, f.CLI, []string(env))
	var steps []string
	var samples [][]float64
	for i := range *runs {
		root := filepath.Join(batch, filepath.FromSlash(sc.Name), fmt.Sprintf("run-%d", i))
		result, err := runReference(runSpec{scenario: sc, scenarioPath: path, fetched: f, versionDir: versionDir, root: root, tripwire: firstRecordingTripwire, standIn: cli, extraEnv: env})
		if err != nil {
			return fmt.Errorf("run %d: %w", i, err)
		}
		names, delays, repeats := sdkparity.LifecycleDelays(result.recording.Wire)
		if i == 0 {
			steps = names
			samples = make([][]float64, len(names))
		}
		if !slices.Equal(names, steps) {
			return fmt.Errorf("run %d has lifecycle %v; run 0 had %v", i, names, steps)
		}
		var parts []string
		for k, d := range delays {
			samples[k] = append(samples[k], d)
			parts = append(parts, fmt.Sprintf("%s %.3f ms", names[k], d))
		}
		for _, r := range repeats {
			parts = append(parts, fmt.Sprintf("repeated %s %.3f ms later", r.Name, r.Gap))
		}
		fmt.Printf("run %2d: %s (%s)\n", i, strings.Join(parts, ", "), root)
	}
	for k, name := range steps {
		s := samples[k]
		lo, hi := slices.Min(s), slices.Max(s)
		spread := hi - lo
		fmt.Printf("%s: min %.3f ms, max %.3f ms, spread %.3f ms, window %.3f to %.3f ms\n", name, lo, hi, spread, lo-spread/2, hi+spread/2)
	}
	return nil
}
