package main

import (
	"encoding/json"
	"errors"
	"flag"
	"fmt"
	"io/fs"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"sync"
	"time"

	"github.com/victorarias/attn/internal/fakeclaudeapi"
	"github.com/victorarias/attn/internal/sdkparity"
)

const (
	recordRuns = 2
	// The longest timer the corpus exercises is the 65 s SessionStart hook in lifecycle/startup-hook-time-uncounted.
	firstRecordingTripwire = 5 * time.Minute
	tripwireFactor         = 10
	// Under load average 18 on ai-sandbox's 22 cores (bump run 4, 2026-12-20), scenarios recorded at 141-204 ms took up to 1,941 ms, 9.6 times their recording, and runs went up to 2.2 s past it.
	tripwireFloor = 30 * time.Second
)

func recordedTripwire(durationMS float64) time.Duration {
	if durationMS <= 0 {
		return firstRecordingTripwire
	}
	return max(time.Duration(durationMS*tripwireFactor)*time.Millisecond, tripwireFloor)
}

func recordCommand(args []string) error {
	flags := flag.NewFlagSet("record", flag.ContinueOnError)
	out := flags.String("out", "", "write each recording under this folder instead of the corpus")
	entry := flags.String("entrypoint", entrypoint, "attn, or sdk-ts to leave CLAUDE_CODE_ENTRYPOINT out of the base environment so the SDK sets its default")
	jobs := flags.Int("j", 4, "scenarios to record in parallel")
	if err := flags.Parse(args); err != nil {
		return err
	}
	if *entry != entrypoint && *entry != sdkEntrypoint {
		return fmt.Errorf("--entrypoint is %s or %s", entrypoint, sdkEntrypoint)
	}
	if *jobs < 1 {
		*jobs = 1
	}
	to := recordTo{dir: filepath.Join(corpusDir(), "recordings"), sdkEntrypoint: *entry == sdkEntrypoint}
	if *out != "" {
		to.dir = *out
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
	batch := recordBatch()
	standIns := &standIns{dir: batch}
	failed, err := recordScenarios(names, f, versionDir, batch, standIns, to, *jobs)
	if err != nil {
		return err
	}
	if len(failed) > 0 {
		return fmt.Errorf("%d of %d scenarios were not recorded: %s", len(failed), len(names), strings.Join(failed, ", "))
	}
	return nil
}

func recordScenarios(names []string, f fetched, versionDir, batch string, standIns *standIns, to recordTo, jobs int) ([]string, error) {
	if len(names) == 0 {
		return nil, nil
	}
	if jobs < 1 {
		jobs = 1
	}
	if jobs > len(names) {
		jobs = len(names)
	}
	type result struct {
		name string
		err  error
	}
	work := make(chan string, len(names))
	for _, name := range names {
		work <- name
	}
	close(work)
	results := make(chan result, len(names))
	var wg sync.WaitGroup
	for range jobs {
		wg.Go(func() {
			for name := range work {
				err := recordScenario(name, f, versionDir, batch, standIns, to)
				results <- result{name: name, err: err}
			}
		})
	}
	wg.Wait()
	close(results)
	var failed []string
	var stopped error
	for r := range results {
		if r.err == nil {
			continue
		}
		if errors.As(r.err, new(interrupted)) {
			stopped = r.err
			continue
		}
		fmt.Printf("%s: FAILED: %v\n", r.name, r.err)
		failed = append(failed, r.name)
	}
	slices.Sort(failed)
	return failed, stopped
}

func requireFetched(p pin) (fetched, string, error) {
	dir, err := versionDir(p.SDK)
	if err != nil {
		return fetched{}, "", err
	}
	f, err := readFetched(dir)
	if err != nil {
		return fetched{}, "", fmt.Errorf("SDK %s is not in the cache; run sdk-parity fetch %s: %w", p.SDK, p.SDK, err)
	}
	if !hasCLI(dir) {
		return fetched{}, "", fmt.Errorf("SDK %s is cached without its CLI; run sdk-parity fetch %s", p.SDK, p.SDK)
	}
	if f.CLI != p.CLI {
		return fetched{}, "", fmt.Errorf("the cached SDK %s carries CLI %s; pin.json names %s", p.SDK, f.CLI, p.CLI)
	}
	return f, dir, nil
}

func allScenarios() ([]string, error) {
	root := filepath.Join(corpusDir(), "scenarios")
	var names []string
	err := filepath.WalkDir(root, func(path string, d fs.DirEntry, err error) error {
		if err != nil || d.IsDir() || !strings.HasSuffix(path, ".json") {
			return err
		}
		rel, _ := filepath.Rel(root, path)
		names = append(names, strings.TrimSuffix(filepath.ToSlash(rel), ".json"))
		return nil
	})
	return names, err
}

func scenariosTagged(tag sdkparity.Tag) ([]string, error) {
	names, err := allScenarios()
	if err != nil {
		return nil, err
	}
	var tagged []string
	for _, name := range names {
		sc, _, err := loadScenario(name)
		if err != nil {
			return nil, err
		}
		if sc.Has(tag) {
			tagged = append(tagged, name)
		}
	}
	slices.Sort(tagged)
	return tagged, nil
}

func loadManifest() (sdkparity.Manifest, error) {
	var m sdkparity.Manifest
	data, err := os.ReadFile(filepath.Join(corpusDir(), "manifest.json"))
	if errors.Is(err, fs.ErrNotExist) {
		return m, nil
	}
	if err != nil {
		return m, err
	}
	return m, json.Unmarshal(data, &m)
}

// loadScenario reads a corpus scenario by its <family>/<name>, or a scenario file outside the corpus by its path.
func loadScenario(name string) (sdkparity.Scenario, string, error) {
	path := filepath.Join(corpusDir(), "scenarios", filepath.FromSlash(name)+".json")
	if strings.HasSuffix(name, ".json") {
		path = name
	}
	data, err := os.ReadFile(path)
	if err != nil {
		return sdkparity.Scenario{}, "", err
	}
	m, err := loadManifest()
	if err != nil {
		return sdkparity.Scenario{}, "", err
	}
	sc, err := sdkparity.ParseScenario(path, data, m)
	if err != nil {
		return sdkparity.Scenario{}, "", err
	}
	if _, err := fakeclaudeapi.ScenarioScript(sc); err != nil {
		return sdkparity.Scenario{}, "", err
	}
	return sc, path, nil
}

// standIns builds the stand-ins' executable once per batch, safe for concurrent workers.
type standIns struct {
	dir       string
	mu        sync.Mutex
	fakeagent string
}

// scripted is the scripted CLI for a scenario with a cli script, nil for one the real CLI runs.
func (s *standIns) scripted(sc sdkparity.Scenario) (*standIn, error) {
	if sc.CLI == nil {
		return nil, nil
	}
	return s.player("")
}

func (s *standIns) player(recording string) (*standIn, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.fakeagent == "" {
		bin, err := buildFakeagent(filepath.Join(s.dir, "bin"))
		if err != nil {
			return nil, err
		}
		s.fakeagent = bin
	}
	return &standIn{fakeagent: s.fakeagent, recording: recording}, nil
}

// recordTo says where recordings go and whether the base environment leaves the entrypoint to the SDK.
type recordTo struct {
	dir           string
	sdkEntrypoint bool
}

// recordBatch is where every scenario is recorded. The CLI counts the tokens of text that holds a run's root, so a
// recording made elsewhere would differ in its token counts.
func recordBatch() string {
	return filepath.Join(runsDir(), time.Now().Format("20060102-150405"))
}

func recordScenario(name string, f fetched, versionDir, batch string, standIns *standIns, to recordTo) error {
	sc, path, err := loadScenario(name)
	if err != nil {
		return err
	}
	cli, err := standIns.scripted(sc)
	if err != nil {
		return err
	}
	out := filepath.Join(to.dir, filepath.FromSlash(sc.Name))
	tripwire := firstRecordingTripwire
	if prior, err := committedRecording(sc.Name); err == nil {
		tripwire = recordedTripwire(prior.Meta.DurationMS)
	}
	runOne := func(root string) (runResult, error) {
		return runReference(runSpec{scenario: sc, scenarioPath: path, fetched: f, versionDir: versionDir, root: root, tripwire: tripwire, standIn: cli, sdkEntrypoint: to.sdkEntrypoint})
	}
	rootOf := func(i int) string {
		return filepath.Join(batch, filepath.FromSlash(sc.Name), fmt.Sprintf("reference-%d", i))
	}
	type recordOutcome struct {
		root   string
		result runResult
		err    error
	}
	var outcomes [recordRuns]recordOutcome
	var wg sync.WaitGroup
	for i := range recordRuns {
		root := rootOf(i)
		wg.Go(func() {
			res, err := runOne(root)
			outcomes[i] = recordOutcome{root: root, result: res, err: err}
		})
	}
	wg.Wait()
	for i := range recordRuns {
		if errors.As(outcomes[i].err, new(interrupted)) {
			return fmt.Errorf("run %d: %w", i, outcomes[i].err)
		}
	}
	var first runResult
	var longest time.Duration
	for i := range recordRuns {
		o := outcomes[i]
		if o.err != nil {
			return fmt.Errorf("run %d: %w", i, o.err)
		}
		if len(o.result.refused) > 0 {
			return fmt.Errorf("run %d tried to reach %s; see %s", i, strings.Join(o.result.refused, ", "), filepath.Join(o.root, "refused-hosts.log"))
		}
		fmt.Printf("%s: run %d: %d ms, %d stdin lines, %d stdout lines, %d yielded, %d api requests, refused hosts: none (%s)\n",
			sc.Name, i, o.result.duration.Milliseconds(), len(o.result.recording.Lines(sdkparity.DirIn)), len(o.result.recording.Lines(sdkparity.DirOut)),
			len(o.result.recording.Yielded), len(o.result.recording.API), o.root)
		if diffs := sdkparity.CheckYielded(o.result.recording); len(diffs) > 0 {
			return fmt.Errorf("run %d yielded what its stdout does not hold: %s", i, diffs[0])
		}
		longest = max(longest, o.result.duration)
		if i == 0 {
			first = o.result
			continue
		}
		diffs := sdkparity.Diff(sc.Name, sdkparity.Normalize(first.recording), sdkparity.Normalize(o.result.recording), sdkparity.Live, stableAcrossRuns())
		if len(diffs) > 0 {
			var text []string
			for _, d := range diffs {
				text = append(text, d.String())
			}
			return fmt.Errorf("run %d differs from run 0 after normalization:\n%s", i, strings.Join(text, "\n"))
		}
	}
	rec := first.recording
	rec.Meta.DurationMS = float64(longest.Milliseconds())
	rec.Meta.IdenticalRuns = recordRuns
	if err := os.RemoveAll(out); err != nil {
		return err
	}
	if err := rec.Write(out); err != nil {
		return err
	}
	fmt.Printf("%s: %d identical runs; recorded to %s\n", sc.Name, recordRuns, out)
	return nil
}

// stableAcrossRuns are the deviations a reference run may show against another: a SIGTERM sent twice 0.1 ms apart
// reaches the CLI as one or two, because the kernel and Go's runtime merge a signal sent while the same one is pending.
func stableAcrossRuns() []sdkparity.Deviation {
	var devs []sdkparity.Deviation
	for _, d := range sdkparity.Deviations() {
		if d.What == "repeated-sigterm" {
			devs = append(devs, d)
		}
	}
	return devs
}

func compareCommand(args []string) error {
	flags := flag.NewFlagSet("compare", flag.ContinueOnError)
	tierName := flags.String("tier", "live", "replay, chat-replay, live or accounts: which channels to compare")
	if err := flags.Parse(args); err != nil {
		return err
	}
	if flags.NArg() != 2 {
		return errors.New("usage: sdk-parity compare [--tier replay|chat-replay|live|accounts] <want-recording> <got-recording>")
	}
	tier, ok := map[string]sdkparity.Tier{"replay": sdkparity.Replay, "chat-replay": sdkparity.ChatReplay, "live": sdkparity.Live, "accounts": sdkparity.Accounts}[*tierName]
	if !ok {
		return fmt.Errorf("unknown tier %q", *tierName)
	}
	want, err := sdkparity.ReadRecording(os.DirFS(flags.Arg(0)), ".")
	if err != nil {
		return err
	}
	got, err := sdkparity.ReadRecording(os.DirFS(flags.Arg(1)), ".")
	if err != nil {
		return err
	}
	diffs := sdkparity.Diff(want.Meta.Scenario, sdkparity.Normalize(want), sdkparity.Normalize(got), tier, sdkparity.Deviations())
	for _, d := range diffs {
		fmt.Println(d)
	}
	if len(diffs) > 0 {
		fmt.Printf("%s: %d channel differences (%s tier)\n", want.Meta.Scenario, len(diffs), tier)
		os.Exit(1)
	}
	fmt.Printf("%s: identical on every %s channel\n", want.Meta.Scenario, tier)
	return nil
}
