package main

import (
	"crypto/sha256"
	"encoding/hex"
	"errors"
	"flag"
	"fmt"
	"maps"
	"os"
	"os/exec"
	"path/filepath"
	"regexp"
	"slices"
	"strings"
	"time"

	"github.com/victorarias/attn/internal/sdkparity"
)

// bumpCommand moves the pin to an SDK release and records the corpus at it, then verifies the port there. With
// --verify it only verifies the port at the current pin, as the release automation does after it classifies new rows.
func bumpCommand(args []string) error {
	flags := flag.NewFlagSet("bump", flag.ContinueOnError)
	verifyOnly := flags.Bool("verify", false, "verify the port at the current pin without moving it")
	if err := flags.Parse(args); err != nil {
		return err
	}
	if *verifyOnly == (flags.NArg() == 1) || flags.NArg() > 1 {
		return errors.New("usage: sdk-parity bump <sdk-version> | bump --verify")
	}
	if !*verifyOnly {
		batch := filepath.Join(runsDir(), "bump-"+time.Now().Format("20060102-150405"))
		if err := movePin(flags.Arg(0), batch); err != nil {
			return err
		}
	}
	return verifyPin()
}

// movePin writes the pin, records every scenario and fixture at it, keeping each committed recording whose metadata
// and normalized channels did not change, then rebuilds the manifest and sweep and checks classification.
func movePin(version, batch string) error {
	f, err := fetch(version)
	if err != nil {
		return err
	}
	if n, ok := pairNumber(f.SDK, sdkSeries); !ok || f.CLI != cliSeries+fmt.Sprint(n) {
		return fmt.Errorf("SDK %s carries CLI %s; the pin pairs %sN with %sN", f.SDK, f.CLI, sdkSeries, cliSeries)
	}
	p, err := readPin()
	if err != nil {
		return err
	}
	was := p
	p.SDK, p.CLI = f.SDK, f.CLI
	if err := writePin(p); err != nil {
		return err
	}
	fmt.Printf("== pin: SDK %s with CLI %s, floor %s (was SDK %s with CLI %s)\n", p.SDK, p.CLI, p.Floor, was.SDK, was.CLI)
	versionDir, err := versionDir(f.SDK)
	if err != nil {
		return err
	}
	records := recordBatch()
	standIns := &standIns{dir: records}
	names, err := allScenarios()
	if err != nil {
		return err
	}
	fmt.Printf("== record: %d scenarios at SDK %s on CLI %s\n", len(names), f.SDK, f.CLI)
	fresh := filepath.Join(batch, "recordings")
	var failed []string
	for _, name := range names {
		if err := recordScenario(name, f, versionDir, records, standIns, recordTo{dir: fresh}); err != nil {
			if errors.As(err, new(interrupted)) {
				return err
			}
			fmt.Printf("%s: FAILED: %v\n", name, err)
			failed = append(failed, name)
		}
	}
	recorded := slices.DeleteFunc(slices.Clone(names), func(n string) bool { return slices.Contains(failed, n) })
	if err := settleAll(filepath.Join(corpusDir(), "recordings"), fresh, recorded); err != nil {
		return err
	}
	fixtures, err := fixtureNames()
	if err != nil {
		return err
	}
	fmt.Printf("== fixtures: %d\n", len(fixtures))
	freshFixtures := filepath.Join(batch, "fixtures")
	var settled []string
	for _, name := range fixtures {
		if err := recordFixture(name, f, versionDir, fixtureBatch(), freshFixtures); err != nil {
			fmt.Printf("%s: FAILED: %v\n", name, err)
			failed = append(failed, "fixtures/"+name)
			continue
		}
		settled = append(settled, name)
	}
	if err := settleAll(filepath.Join(corpusDir(), "fixtures"), freshFixtures, settled); err != nil {
		return err
	}
	fmt.Println("== manifest")
	if err := manifestCommand([]string{f.SDK}); err != nil {
		return err
	}
	fmt.Println("== sweep")
	if err := sweepCommand(nil); err != nil {
		fmt.Printf("sweep: FAILED: %v\n", err)
		failed = append(failed, "sweep")
	}
	fmt.Println("== transcripts")
	if err := transcriptsCommand(nil); err != nil {
		fmt.Printf("transcripts: FAILED: %v\n", err)
		failed = append(failed, "transcripts")
	}
	problems, err := checkClassification()
	if err != nil {
		return err
	}
	if len(failed) > 0 {
		return fmt.Errorf("bump: %d recordings or steps failed at SDK %s: %s; the pin moved, and the failed recordings keep their committed files", len(failed), f.SDK, strings.Join(failed, ", "))
	}
	if len(problems) > 0 {
		return fmt.Errorf("bump: classify the %d rows above in corpus/classification, then run go run ./scripts/sdk-parity bump --verify", len(problems))
	}
	return nil
}

// syncProbes checks classification, updates rule probes for the current pin, records any new or changed scenarios in a
// fresh batch, and updates the manifest when new recordings were written.
func syncProbes() error {
	problems, err := checkClassification()
	if err != nil {
		return err
	}
	if len(problems) > 0 {
		return fmt.Errorf("bump: classify the %d rows above in corpus/classification, then run go run ./scripts/sdk-parity bump --verify", len(problems))
	}
	fmt.Println("== probes")
	if err := probesCommand(nil); err != nil {
		return err
	}
	stale, err := unrecordedScenarios()
	if err != nil {
		return err
	}
	if len(stale) == 0 {
		return nil
	}
	p, err := readPin()
	if err != nil {
		return err
	}
	f, versionDir, err := requireFetched(p)
	if err != nil {
		return err
	}
	records := recordBatch()
	standIns := &standIns{dir: records}
	fmt.Printf("== record the %d probes and scenarios with no current recording\n", len(stale))
	var failed []string
	for _, name := range stale {
		if err := os.RemoveAll(filepath.Join(records, filepath.FromSlash(name))); err != nil {
			return err
		}
		if err := recordScenario(name, f, versionDir, records, standIns, recordTo{dir: filepath.Join(corpusDir(), "recordings")}); err != nil {
			if errors.As(err, new(interrupted)) {
				return err
			}
			fmt.Printf("%s: FAILED: %v\n", name, err)
			failed = append(failed, name)
		}
	}
	fmt.Println("== manifest, with the new recordings")
	if err := manifestCommand([]string{f.SDK}); err != nil {
		return err
	}
	problems, err = checkClassification()
	if err != nil {
		return err
	}
	if len(failed) > 0 {
		return fmt.Errorf("bump: %d probe recordings failed at SDK %s: %s", len(failed), f.SDK, strings.Join(failed, ", "))
	}
	if len(problems) > 0 {
		return fmt.Errorf("bump: classify the %d rows above in corpus/classification, then run go run ./scripts/sdk-parity bump --verify", len(problems))
	}
	return nil
}

func checkClassification() ([]string, error) {
	m, err := loadManifest()
	if err != nil {
		return nil, err
	}
	files, err := classificationFiles()
	if err != nil {
		return nil, err
	}
	problems := sdkparity.Classify(m, files).Problems
	fmt.Printf("== classification: %d problems\n", len(problems))
	for _, problem := range problems {
		fmt.Println("problem: " + problem)
	}
	return problems, nil
}

// verifyPin updates rule probes for the current pin, then runs the tests that read the corpus and the live tier on the
// pinned CLI and checks the floor and oldestDesktopSdk, and fails when any of them fails.
func verifyPin() error {
	if err := syncProbes(); err != nil {
		return err
	}
	steps := []struct {
		name string
		run  func() error
	}{
		{"tests", func() error {
			return goTests("./internal/claudesdk/...", "./internal/sdkparity/...", "./internal/fakeagent/...", "./internal/harness/internal/claude/...", "./internal/harness/internal/streamjson/...", "./scripts/sdk-parity/...")
		}},
		{"vision check test", func() error {
			return goTests("-run", "^TestVisionCheckAnswersAsTheHeadlessRecordingShows$", "./cmd/attnd")
		}},
		{"live on the pinned CLI", func() error { return liveCommand(nil) }},
		{"floor", checkFloor},
		{"oldestDesktopSdk of the pinned CLI", func() error { return oldestSDKCommand(nil) }},
	}
	var failed []string
	for _, step := range steps {
		fmt.Printf("== %s\n", step.name)
		err := step.run()
		if errors.As(err, new(interrupted)) {
			return err
		}
		if err != nil {
			fmt.Printf("== %s: FAILED: %v\n", step.name, err)
			failed = append(failed, step.name)
			continue
		}
		fmt.Printf("== %s: passed\n", step.name)
	}
	if len(failed) > 0 {
		return fmt.Errorf("bump: %s failed", strings.Join(failed, ", "))
	}
	fmt.Println("bump: every check passed")
	return nil
}

func goTests(args ...string) error {
	cmd := exec.Command(filepath.Join(repoRoot(), "scripts", "test-go.sh"), append([]string{"--packages"}, args...)...)
	cmd.Dir, cmd.Stdout, cmd.Stderr = repoRoot(), os.Stdout, os.Stderr
	return cmd.Run()
}

// settleAll moves each fresh recording into the committed folder, unless the committed one shows the same normalized
// channels, and prints what changed.
func settleAll(committed, fresh string, names []string) error {
	var kept, added []string
	changed := map[string][]sdkparity.Channel{}
	var identity []string
	for _, name := range names {
		outcome, err := settleRecording(filepath.Join(committed, filepath.FromSlash(name)), filepath.Join(fresh, filepath.FromSlash(name)))
		if err != nil {
			return fmt.Errorf("%s: %w", name, err)
		}
		switch {
		case outcome.added:
			added = append(added, name)
		case len(outcome.changed) == 0:
			kept = append(kept, name)
		default:
			changed[name] = outcome.changed
			for _, d := range outcome.identity {
				identity = append(identity, name+": "+d)
			}
		}
	}
	fmt.Printf("kept %d recordings whose normalized channels did not change; rewrote %d; added %d\n", len(kept), len(changed), len(added))
	for _, name := range slices.Sorted(maps.Keys(changed)) {
		var chans []string
		for _, c := range changed[name] {
			chans = append(chans, string(c))
		}
		fmt.Printf("  changed: %s (%s)\n", name, strings.Join(chans, ", "))
	}
	for _, name := range added {
		fmt.Printf("  added: %s\n", name)
	}
	fmt.Printf("identity: %d env differences beyond the SDK version\n", len(identity))
	for _, d := range identity {
		fmt.Println("  identity: " + d)
	}
	return nil
}

type settled struct {
	added    bool
	changed  []sdkparity.Channel
	identity []string
}

// settleRecording keeps the committed recording when the fresh one shows the same normalized channels on every live
// channel, so raw ids and times do not churn git, and replaces it otherwise. identity lists the env differences left
// once the SDK version the old recording names reads as the new one: the SDK's identity rules changed.
func settleRecording(committedDir, freshDir string) (settled, error) {
	fresh, err := sdkparity.ReadRecording(os.DirFS(freshDir), ".")
	if err != nil {
		return settled{}, err
	}
	old, err := sdkparity.ReadRecording(os.DirFS(committedDir), ".")
	if errors.Is(err, os.ErrNotExist) {
		return settled{added: true}, replaceDir(committedDir, freshDir)
	}
	if err != nil {
		return settled{}, err
	}
	var out settled
	if old.Meta.Scenario != fresh.Meta.Scenario || old.Meta.ScenarioSHA256 != fresh.Meta.ScenarioSHA256 || old.Meta.SDK != fresh.Meta.SDK || old.Meta.CLI != fresh.Meta.CLI {
		out.changed = append(out.changed, "meta")
	}
	for _, d := range sdkparity.Diff(fresh.Meta.Scenario, sdkparity.Normalize(old), sdkparity.Normalize(fresh), sdkparity.Live, stableAcrossRuns()) {
		if !slices.Contains(out.changed, d.Channel) {
			out.changed = append(out.changed, d.Channel)
		}
	}
	if len(out.changed) == 0 {
		return out, nil
	}
	renamed := old
	renamed.Spawns = nil
	for _, s := range old.Spawns {
		s.Env = slices.Clone(s.Env)
		for i, e := range s.Env {
			s.Env[i] = strings.ReplaceAll(e, old.Meta.SDK, fresh.Meta.SDK)
		}
		renamed.Spawns = append(renamed.Spawns, s)
	}
	for _, d := range sdkparity.Diff(fresh.Meta.Scenario, sdkparity.Normalize(renamed), sdkparity.Normalize(fresh), sdkparity.Live, nil) {
		if d.Channel == sdkparity.ChannelEnv {
			out.identity = append(out.identity, d.String())
		}
	}
	return out, replaceDir(committedDir, freshDir)
}

func replaceDir(dst, src string) error {
	if err := os.RemoveAll(dst); err != nil {
		return err
	}
	if err := os.MkdirAll(filepath.Dir(dst), 0o755); err != nil {
		return err
	}
	return os.CopyFS(dst, os.DirFS(src))
}

// unrecordedScenarios names each scenario whose recording is missing or was made from another version of its file,
// as a probe the manifest newly calls for is.
func unrecordedScenarios() ([]string, error) {
	names, err := allScenarios()
	if err != nil {
		return nil, err
	}
	var stale []string
	for _, name := range names {
		sum, err := scenarioSHA256(name)
		if err != nil {
			return nil, err
		}
		r, err := committedRecording(name)
		if err != nil || r.Meta.ScenarioSHA256 != sum {
			stale = append(stale, name)
		}
	}
	return stale, nil
}

func scenarioSHA256(name string) (string, error) {
	data, err := os.ReadFile(filepath.Join(corpusDir(), "scenarios", filepath.FromSlash(name)+".json"))
	if err != nil {
		return "", err
	}
	sum := sha256.Sum256(data)
	return hex.EncodeToString(sum[:]), nil
}

func fixtureNames() ([]string, error) {
	paths, err := filepath.Glob(filepath.Join(corpusDir(), "fixtures", "*", "*.json"))
	if err != nil {
		return nil, err
	}
	var names []string
	for _, p := range paths {
		names = append(names, filepath.Base(filepath.Dir(p))+"/"+strings.TrimSuffix(filepath.Base(p), ".json"))
	}
	return names, nil
}

// checkFloor runs the floor CLI as the matrix runs the newest one. When it fails there, the floor has risen: it walks
// up the paired releases to the oldest that passes and writes it to pin.json and to both ports.
func checkFloor() error {
	p, err := readPin()
	if err != nil {
		return err
	}
	f, pinnedDir, err := requireFetched(p)
	if err != nil {
		return err
	}
	pinned, okPin := pairNumber(p.CLI, cliSeries)
	floor, okFloor := pairNumber(p.Floor, cliSeries)
	if !okPin || !okFloor {
		return fmt.Errorf("pin.json's cli %s and floor %s are not %sN releases", p.CLI, p.Floor, cliSeries)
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
	risen := p.CLI
	for _, n := range published {
		if n < floor || n >= pinned {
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
		fmt.Printf("== floor: CLI %s\n", cf.CLI)
		failures, err := probeCLI(newCLIRuns(matrixCLI{CLI: cf.CLI, Dir: dir}, f, pinnedDir, batch, standIns, portDriver), inForce, recorded)
		if err != nil {
			return err
		}
		if len(failures) == 0 {
			risen = cf.CLI
			break
		}
		fmt.Printf("CLI %s fails: %d failures\n", cf.CLI, len(failures))
	}
	if risen == p.Floor {
		fmt.Printf("floor: %s passes, unchanged\n", p.Floor)
		return nil
	}
	fmt.Printf("floor: %s, was %s; written to pin.json and to both ports\n", risen, p.Floor)
	p.Floor = risen
	return writePin(p)
}

// writePin writes pin.json and each port's version constants, which hold the same releases.
func writePin(p pin) error {
	if err := writeJSON(filepath.Join(corpusDir(), "pin.json"), p); err != nil {
		return err
	}
	for _, constants := range portVersions {
		path := filepath.Join(repoRoot(), filepath.FromSlash(constants.file))
		src, err := os.ReadFile(path)
		if err != nil {
			return err
		}
		out, err := constants.moveTo(src, p)
		if err != nil {
			return fmt.Errorf("%s: %w", path, err)
		}
		if err := os.WriteFile(path, out, 0o644); err != nil {
			return err
		}
	}
	return nil
}

type versionConstants struct {
	file            string
	sdk, cli, floor *regexp.Regexp
}

var portVersions = []versionConstants{
	{
		file:  "internal/claudesdk/version.go",
		sdk:   regexp.MustCompile(`(?m)^(\s*Pinned\s*=\s*Pin\{SDK: )"[^"]*"`),
		cli:   regexp.MustCompile(`(?m)^(\s*Pinned\s*=\s*Pin\{SDK: "[^"]*", CLI: )"[^"]*"`),
		floor: regexp.MustCompile(`(?m)^(\s*Floor\s*=\s*)"[^"]*"`),
	},
	{
		file:  "rust/attn-claude-sdk/src/claudesdk/version.rs",
		sdk:   regexp.MustCompile(`(?m)^(\s*sdk: )"[^"]*"`),
		cli:   regexp.MustCompile(`(?m)^(\s*cli: )"[^"]*"`),
		floor: regexp.MustCompile(`(?m)^(pub const FLOOR: &str = )"[^"]*"`),
	},
}

func (v versionConstants) moveTo(src []byte, p pin) ([]byte, error) {
	for _, constant := range []struct {
		line  *regexp.Regexp
		value string
	}{{v.sdk, p.SDK}, {v.cli, p.CLI}, {v.floor, p.Floor}} {
		if len(constant.line.FindAllIndex(src, -1)) != 1 {
			return nil, fmt.Errorf("holds no single line that matches %s", constant.line)
		}
		src = constant.line.ReplaceAll(src, []byte(fmt.Sprintf("${1}%q", constant.value)))
	}
	return src, nil
}
