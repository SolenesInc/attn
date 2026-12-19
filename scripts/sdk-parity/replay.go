package main

import (
	"errors"
	"flag"
	"fmt"
	"io"
	"os"
	"path/filepath"
	"strings"
	"time"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/sdkparity"
)

// replayCommand runs the reference against each committed recording through the player executable and compares
// what it did with the recording: every channel the replay tier compares, and stdout. The api channel stays out,
// because the player sends the fake API nothing.
func replayCommand(args []string) error {
	flags := flag.NewFlagSet("replay-ts", flag.ContinueOnError)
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
	names := flags.Args()
	if len(names) == 0 {
		if names, err = allScenarios(); err != nil {
			return err
		}
	}
	batch := filepath.Join(runsDir(), "replay-ts-"+time.Now().Format("20060102-150405"))
	failed, err := replayAll(os.Stdout, names, f, versionDir, batch, &standIns{dir: batch})
	if err != nil {
		return err
	}
	if len(failed) > 0 {
		return fmt.Errorf("%d of %d recordings were not reproduced", len(failed), len(names))
	}
	return nil
}

// replayAll replays the reference against each named recording and returns those it did not reproduce. It stops
// only when interrupted.
func replayAll(w io.Writer, names []string, f fetched, versionDir, batch string, standIns *standIns) ([]string, error) {
	var failed []string
	for _, name := range names {
		diffs, err := replayScenario(w, name, f, versionDir, batch, standIns)
		switch {
		case errors.As(err, new(interrupted)):
			return failed, err
		case err != nil:
			fmt.Fprintf(w, "%s: FAILED: %v\n", name, err)
			failed = append(failed, name)
		case len(diffs) > 0:
			for _, d := range diffs {
				fmt.Fprintf(w, "%s: %s\n", name, d)
			}
			fmt.Fprintf(w, "%s: the reference against the player differs from the recording on %d channels\n", name, len(diffs))
			failed = append(failed, name)
		default:
			fmt.Fprintf(w, "%s: the reference against the player reproduces the recording on every compared channel\n", name)
		}
	}
	fmt.Fprintf(w, "replay-ts: %d of %d recordings reproduced\n", len(names)-len(failed), len(names))
	return failed, nil
}

func replayScenario(w io.Writer, name string, f fetched, versionDir, batch string, standIns *standIns) ([]sdkparity.Difference, error) {
	sc, path, err := loadScenario(name)
	if err != nil {
		return nil, err
	}
	dir := filepath.Join(corpusDir(), "recordings", filepath.FromSlash(sc.Name))
	want, err := sdkparity.ReadRecording(os.DirFS(dir), ".")
	if err != nil {
		return nil, fmt.Errorf("no recording to replay: %w", err)
	}
	if want.Meta.SDK != f.SDK || want.Meta.CLI != f.CLI {
		return nil, fmt.Errorf("recorded on SDK %s and CLI %s; the pin is SDK %s and CLI %s", want.Meta.SDK, want.Meta.CLI, f.SDK, f.CLI)
	}
	player, err := standIns.player(dir)
	if err != nil {
		return nil, err
	}
	root := filepath.Join(batch, filepath.FromSlash(sc.Name))
	tripwire := firstRecordingTripwire
	if want.Meta.DurationMS > 0 {
		tripwire = time.Duration(want.Meta.DurationMS*tripwireFactor) * time.Millisecond
	}
	result, err := runReference(runSpec{scenario: sc, scenarioPath: path, fetched: f, versionDir: versionDir, root: root, tripwire: tripwire, standIn: player})
	if err != nil {
		return nil, err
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
	devs := sdkparity.Deviations()
	diffs := sdkparity.Diff(sc.Name, wantChannels, gotChannels, sdkparity.Replay, devs)
	stdout := func(c sdkparity.Channels) sdkparity.Channels {
		return sdkparity.Channels{sdkparity.ChannelStdout: c[sdkparity.ChannelStdout]}
	}
	return append(diffs, sdkparity.Diff(sc.Name, stdout(wantChannels), stdout(gotChannels), sdkparity.Live, devs)...), nil
}
