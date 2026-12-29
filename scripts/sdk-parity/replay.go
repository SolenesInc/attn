package main

import (
	"bytes"
	"context"
	"flag"
	"fmt"
	"io"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"sync"
	"time"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/sdkparity"
)

const defaultParallelJobs = 8

// replayCommand runs an SDK release (the pin by default, or --sdk) against each committed recording through the
// player executable in parallel and compares every replay channel and stdout. The api channel stays out, because the
// player sends the fake API nothing.
func replayCommand(args []string) error {
	flags := flag.NewFlagSet("replay-ts", flag.ContinueOnError)
	sdk := flags.String("sdk", "", "SDK release to replay; defaults to the pin")
	jobs := flags.Int("j", defaultParallelJobs, "scenarios to replay in parallel")
	if err := flags.Parse(args); err != nil {
		return err
	}
	version := *sdk
	if version == "" {
		p, err := readPin()
		if err != nil {
			return err
		}
		version = p.SDK
	}
	f, versionDir, err := fetchSDK(version)
	if err != nil {
		return err
	}
	names := flags.Args()
	if len(names) == 0 {
		if names, err = allScenarios(); err != nil {
			return err
		}
	}
	batch := filepath.Join(runsDir(), "replay-ts-"+time.Now().Format("20060102-150405"))
	standIns := &standIns{dir: batch}
	ctx, stop := untilInterrupted()
	defer stop()
	started := time.Now()
	outcomes, err := replayAll(ctx, names, f, versionDir, batch, standIns, *jobs)
	if err != nil {
		return err
	}
	failed := 0
	for _, o := range outcomes {
		if o.playerNotes != "" {
			fmt.Print(o.playerNotes)
		}
		if o.err != nil {
			fmt.Printf("%s: FAILED: %v\n", o.name, o.err)
			failed++
			continue
		}
		if len(o.diffs) > 0 {
			for _, d := range o.diffs {
				fmt.Printf("%s: %s\n", o.name, d)
			}
			fmt.Printf("%s: SDK %s against the player differs from the recording on %d channels\n", o.name, f.SDK, len(o.diffs))
			failed++
			continue
		}
		fmt.Printf("%s: SDK %s against the player reproduces the recording on every compared channel\n", o.name, f.SDK)
	}
	fmt.Printf("replay-ts: SDK %s reproduced %d of %d recordings in %s\n", f.SDK, len(outcomes)-failed, len(outcomes), time.Since(started).Round(time.Second))
	if failed > 0 {
		return fmt.Errorf("%d of %d recordings were not reproduced", failed, len(outcomes))
	}
	return nil
}

type replayOutcome struct {
	name        string
	diffs       []sdkparity.Difference
	playerNotes string
	err         error
	took        time.Duration
}

func replayAll(ctx context.Context, names []string, f fetched, versionDir, batch string, standIns *standIns, jobs int) ([]replayOutcome, error) {
	if len(names) == 0 {
		return nil, nil
	}
	if jobs < 1 {
		jobs = 1
	}
	if jobs > len(names) {
		jobs = len(names)
	}
	if _, err := standIns.player(""); err != nil {
		return nil, err
	}
	work := make(chan string, len(names))
	for _, name := range names {
		work <- name
	}
	close(work)
	out := make(chan replayOutcome, len(names))
	var wg sync.WaitGroup
	for range jobs {
		wg.Go(func() {
			for name := range work {
				if ctx.Err() != nil {
					return
				}
				var notes bytes.Buffer
				t := time.Now()
				diffs, err := replayScenario(ctx, &notes, name, f, versionDir, batch, standIns)
				if ctx.Err() != nil {
					return
				}
				out <- replayOutcome{name: name, diffs: diffs, playerNotes: notes.String(), err: err, took: time.Since(t)}
			}
		})
	}
	wg.Wait()
	close(out)
	if err := context.Cause(ctx); err != nil {
		return nil, err
	}
	outcomes := make([]replayOutcome, 0, len(names))
	for o := range out {
		outcomes = append(outcomes, o)
	}
	slices.SortFunc(outcomes, func(a, b replayOutcome) int { return strings.Compare(a.name, b.name) })
	return outcomes, nil
}

func replayScenario(ctx context.Context, w io.Writer, name string, f fetched, versionDir, batch string, standIns *standIns) ([]sdkparity.Difference, error) {
	sc, path, err := loadScenario(name)
	if err != nil {
		return nil, err
	}
	dir := filepath.Join(corpusDir(), "recordings", filepath.FromSlash(sc.Name))
	want, err := sdkparity.ReadRecording(os.DirFS(dir), ".")
	if err != nil {
		return nil, fmt.Errorf("no recording to replay: %w", err)
	}
	player, err := standIns.player(dir)
	if err != nil {
		return nil, err
	}
	root := filepath.Join(batch, filepath.FromSlash(sc.Name))
	tripwire := recordedTripwire(want.Meta.DurationMS)
	result, err := runReferenceUntil(ctx, runSpec{scenario: sc, scenarioPath: path, fetched: f, versionDir: versionDir, root: root, tripwire: tripwire, standIn: player})
	if err != nil {
		return nil, err
	}
	if len(result.refused) > 0 {
		return nil, fmt.Errorf("SDK %s tried to reach %s; see %s", f.SDK, strings.Join(result.refused, ", "), filepath.Join(root, "refused-hosts.log"))
	}
	logs, _ := filepath.Glob(filepath.Join(root, "tap", "*", "stderr.log"))
	for _, log := range logs {
		said, _ := os.ReadFile(log)
		for _, line := range strings.Split(string(said), "\n") {
			if strings.HasPrefix(line, fakeagent.PlayerVoice) {
				fmt.Fprintf(w, "%s: the player said: %s\n", name, line)
			}
		}
	}
	got := result.recording
	wantChannels, gotChannels := sdkparity.Normalize(want), sdkparity.Normalize(got)
	devs := stableAcrossRuns()
	diffs := sdkparity.Diff(sc.Name, wantChannels, gotChannels, sdkparity.Replay, devs)
	stdout := func(c sdkparity.Channels) sdkparity.Channels {
		return sdkparity.Channels{sdkparity.ChannelStdout: c[sdkparity.ChannelStdout]}
	}
	return append(diffs, sdkparity.Diff(sc.Name, stdout(wantChannels), stdout(gotChannels), sdkparity.Live, devs)...), nil
}

func diffChannels(diffs []sdkparity.Difference) []string {
	var chans []string
	for _, d := range diffs {
		c := string(d.Channel)
		if !slices.Contains(chans, c) {
			chans = append(chans, c)
		}
	}
	return chans
}

func hasChannel(diffs []sdkparity.Difference, ch sdkparity.Channel) bool {
	return slices.ContainsFunc(diffs, func(d sdkparity.Difference) bool { return d.Channel == ch })
}
