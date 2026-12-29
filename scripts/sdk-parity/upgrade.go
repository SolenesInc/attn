package main

import (
	"crypto/sha256"
	"encoding/hex"
	"errors"
	"flag"
	"fmt"
	"os"
	"path/filepath"
	"regexp"
	"slices"
	"strings"
	"time"

	"github.com/victorarias/attn/internal/sdkparity"
)

// upgradeCommand moves the pin to an SDK release, re-records only the scenarios where the new SDK differs from the
// committed recordings (or scenarios whose file changed), updates any changed fixtures, manifest, sweep and
// transcripts, and lists any rows to classify.
func upgradeCommand(args []string) error {
	flags := flag.NewFlagSet("upgrade", flag.ContinueOnError)
	jobs := flags.Int("j", defaultParallelJobs, "scenarios to replay or record in parallel")
	if err := flags.Parse(args); err != nil {
		return err
	}
	if flags.NArg() != 1 {
		return errors.New("usage: sdk-parity upgrade [-j N] <sdk-version>")
	}
	started := time.Now()
	version := flags.Arg(0)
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
	batch := filepath.Join(runsDir(), "upgrade-"+time.Now().Format("20060102-150405"))
	standIns := &standIns{dir: batch}
	ctx, stop := untilInterrupted()
	defer stop()

	names, err := allScenarios()
	if err != nil {
		return err
	}
	stale, err := unrecordedScenarios()
	if err != nil {
		return err
	}
	toReplay := slices.DeleteFunc(slices.Clone(names), func(n string) bool { return slices.Contains(stale, n) })
	fmt.Printf("== replay %d committed recordings with SDK %s\n", len(toReplay), f.SDK)
	outcomes, err := replayAll(ctx, toReplay, f, versionDir, filepath.Join(batch, "replay"), standIns, *jobs)
	if err != nil {
		return err
	}
	var toRecord []string
	toRecord = append(toRecord, stale...)
	for _, o := range outcomes {
		if o.err != nil || len(o.diffs) > 0 {
			toRecord = append(toRecord, o.name)
		}
	}
	slices.Sort(toRecord)

	var failed []string
	if len(toRecord) == 0 {
		fmt.Printf("== recordings: 0 of %d scenarios differ; kept every committed recording unchanged\n", len(names))
	} else {
		fmt.Printf("== record %d changed or unrecorded scenarios at SDK %s on CLI %s\n", len(toRecord), f.SDK, f.CLI)
		records := recordBatch()
		recFailed, err := recordScenarios(toRecord, f, versionDir, records, standIns, recordTo{dir: filepath.Join(corpusDir(), "recordings")}, min(*jobs, 4))
		if err != nil {
			return err
		}
		for _, name := range recFailed {
			failed = append(failed, "recording:"+name)
		}
	}

	staleFix, err := staleFixtures()
	if err != nil {
		return err
	}
	if len(staleFix) > 0 {
		fmt.Printf("== record %d changed or missing fixtures\n", len(staleFix))
		fixBatch := fixtureBatch()
		for _, name := range staleFix {
			if err := recordFixture(name, f, versionDir, fixBatch, filepath.Join(corpusDir(), "fixtures")); err != nil {
				fmt.Printf("%s: FAILED: %v\n", name, err)
				failed = append(failed, "fixture:"+name)
			}
		}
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
	changedTranscripts, err := upgradeTranscripts(batch, versionDir)
	if err != nil {
		fmt.Printf("transcripts: FAILED: %v\n", err)
		failed = append(failed, "transcripts")
	} else if len(changedTranscripts) == 0 {
		fmt.Println("transcripts: 0 cases changed")
	} else {
		fmt.Printf("transcripts: rewrote %d changed cases: %s\n", len(changedTranscripts), strings.Join(changedTranscripts, ", "))
	}

	problems, err := checkClassification()
	if err != nil {
		return err
	}
	if len(problems) == 0 {
		if err := syncProbes(f, versionDir, standIns, min(*jobs, 4)); err != nil {
			return err
		}
	}

	if len(failed) > 0 {
		return fmt.Errorf("upgrade: %d steps failed at SDK %s: %s", len(failed), f.SDK, strings.Join(failed, ", "))
	}
	fmt.Printf("== upgrade to SDK %s finished in %s (%d recordings rewritten, %d rows to classify)\n",
		f.SDK, time.Since(started).Round(time.Second), len(toRecord), len(problems))
	if len(problems) > 0 {
		fmt.Println("classify the rows above in internal/sdkparity/corpus/classification/, then run go run ./scripts/sdk-parity verify")
	}
	return nil
}

func syncProbes(f fetched, versionDir string, standIns *standIns, jobs int) error {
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
	fmt.Printf("== record %d new or updated probes\n", len(stale))
	recFailed, err := recordScenarios(stale, f, versionDir, recordBatch(), standIns, recordTo{dir: filepath.Join(corpusDir(), "recordings")}, jobs)
	if err != nil {
		return err
	}
	if len(recFailed) > 0 {
		return fmt.Errorf("probes: %d recordings failed: %s", len(recFailed), strings.Join(recFailed, ", "))
	}
	fmt.Println("== manifest (with new probes)")
	return manifestCommand([]string{f.SDK})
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

func staleFixtures() ([]string, error) {
	paths, err := filepath.Glob(filepath.Join(corpusDir(), "fixtures", "*", "*.json"))
	if err != nil {
		return nil, err
	}
	var stale []string
	for _, p := range paths {
		name := filepath.Base(filepath.Dir(p)) + "/" + strings.TrimSuffix(filepath.Base(p), ".json")
		data, err := os.ReadFile(p)
		if err != nil {
			return nil, err
		}
		sum := sha256.Sum256(data)
		r, err := sdkparity.ReadRecording(os.DirFS(filepath.Join(corpusDir(), "fixtures", filepath.FromSlash(name))), ".")
		if err != nil || r.Meta.ScenarioSHA256 != hex.EncodeToString(sum[:]) {
			stale = append(stale, name)
		}
	}
	slices.Sort(stale)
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

// writePin writes pin.json and the port's version constants, which hold the same releases.
func writePin(p pin) error {
	if err := writeJSON(filepath.Join(corpusDir(), "pin.json"), p); err != nil {
		return err
	}
	path := filepath.Join(repoRoot(), filepath.FromSlash(portVersion))
	src, err := os.ReadFile(path)
	if err != nil {
		return err
	}
	out, err := movePortTo(src, p)
	if err != nil {
		return fmt.Errorf("%s: %w", path, err)
	}
	return os.WriteFile(path, out, 0o644)
}

const portVersion = "rust/attn-claude-sdk/src/claudesdk/version.rs"

var (
	sdkConstant   = regexp.MustCompile(`(?m)^(\s*sdk: )"[^"]*"`)
	cliConstant   = regexp.MustCompile(`(?m)^(\s*cli: )"[^"]*"`)
	floorConstant = regexp.MustCompile(`(?m)^(pub const FLOOR: &str = )"[^"]*"`)
)

func movePortTo(src []byte, p pin) ([]byte, error) {
	for _, constant := range []struct {
		line  *regexp.Regexp
		value string
	}{{sdkConstant, p.SDK}, {cliConstant, p.CLI}, {floorConstant, p.Floor}} {
		if len(constant.line.FindAllIndex(src, -1)) != 1 {
			return nil, fmt.Errorf("holds no single line that matches %s", constant.line)
		}
		src = constant.line.ReplaceAll(src, []byte(fmt.Sprintf("${1}%q", constant.value)))
	}
	return src, nil
}
