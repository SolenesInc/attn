package main

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"flag"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"slices"
	"strings"
	"sync"
	"time"
)

type verifyStepResult struct {
	name   string
	took   time.Duration
	detail string
	err    error
}

// verifyCommand runs the full upgrade verification suite at the current pin: Rust contract & sweep tests, port replay
// (directly, without building attnd), Go corpus/package tests, pinned SDK replay against all committed recordings,
// forward options sweep check, live port-vs-SDK on the pinned CLI and floor CLI, and oldest-sdk on the pinned CLI.
func verifyCommand(args []string) error {
	flags := flag.NewFlagSet("verify", flag.ContinueOnError)
	jobs := flags.Int("j", 6, "scenarios to run in parallel within each lane")
	if err := flags.Parse(args); err != nil {
		return err
	}
	if flags.NArg() > 0 {
		return errors.New("usage: sdk-parity verify [-j N]")
	}
	started := time.Now()
	p, err := readPin()
	if err != nil {
		return err
	}
	problems, err := checkClassification()
	if err != nil {
		return err
	}
	if len(problems) > 0 {
		return fmt.Errorf("verify: %d classification problems; fix them in corpus/classification first", len(problems))
	}

	pinned, err := fetch(p.SDK)
	if err != nil {
		return err
	}
	pinnedDir, err := versionDir(p.SDK)
	if err != nil {
		return err
	}
	var floorFetched fetched
	var floorDir string
	if p.Floor != "" && p.Floor != p.CLI {
		n, ok := pairNumber(p.Floor, cliSeries)
		if !ok {
			return fmt.Errorf("pin.json floor %s is not a %sN release", p.Floor, cliSeries)
		}
		floorSDK := sdkSeries + fmt.Sprint(n)
		floorFetched, err = fetch(floorSDK)
		if err != nil {
			return fmt.Errorf("fetch floor %s: %w", p.Floor, err)
		}
		floorDir, err = versionDir(floorSDK)
		if err != nil {
			return err
		}
	}

	batch := filepath.Join(runsDir(), "verify-"+time.Now().Format("20060102-150405"))
	standIns := &standIns{dir: batch}
	if _, err := standIns.player(""); err != nil {
		return err
	}
	allNames, err := allScenarios()
	if err != nil {
		return err
	}
	realInForce, err := realInForceScenarios("")
	if err != nil {
		return err
	}

	ctx, stop := untilInterrupted()
	defer stop()

	var mu sync.Mutex
	var results []verifyStepResult
	record := func(r verifyStepResult) {
		mu.Lock()
		defer mu.Unlock()
		results = append(results, r)
		status := "passed"
		if r.err != nil {
			status = "FAILED"
		}
		if r.detail != "" {
			fmt.Printf("== %-22s %-6s (%s)  %s\n", r.name, status, r.took.Round(time.Second), r.detail)
		} else {
			fmt.Printf("== %-22s %-6s (%s)\n", r.name, status, r.took.Round(time.Second))
		}
		if r.err != nil {
			fmt.Printf("   error: %v\n", r.err)
		}
	}

	var lanes sync.WaitGroup

	// Lane A: build Rust examples, run Rust contract/sweep tests, then port replay + live on pinned CLI + live on floor CLI.
	lanes.Go(func() {
		t := time.Now()
		portDriver, transcriptCall, err := buildPortExamples("port_driver", "transcript_call")
		record(verifyStepResult{name: "build port examples", took: time.Since(t), err: err})
		if err != nil {
			return
		}

		t = time.Now()
		err = runCargoContractAndSweep()
		record(verifyStepResult{name: "rust contract & sweep", took: time.Since(t), err: err})

		var postBuild sync.WaitGroup
		postBuild.Go(func() {
			t := time.Now()
			err := runPortReplayDirect(portDriver, transcriptCall)
			record(verifyStepResult{name: "port replay", took: time.Since(t), err: err})
		})
		postBuild.Go(func() {
			t := time.Now()
			run := newCLIRuns(pinned.CLI, pinnedDir, pinned, pinnedDir, batch, standIns, portDriver)
			detail, err := runLiveVerify(ctx, run, realInForce, *jobs, "CLI "+pinned.CLI)
			record(verifyStepResult{name: "live pinned CLI", took: time.Since(t), detail: detail, err: err})
			if ctx.Err() != nil || floorDir == "" {
				return
			}
			t = time.Now()
			floorRun := newCLIRuns(floorFetched.CLI, floorDir, pinned, pinnedDir, batch, standIns, portDriver)
			detail, err = runLiveVerify(ctx, floorRun, realInForce, *jobs, "CLI "+floorFetched.CLI)
			if err != nil {
				err = fmt.Errorf("%w (if the upgraded port no longer supports CLI %s, raise FLOOR to %s in pin.json and %s)", err, floorFetched.CLI, p.CLI, portVersion)
			}
			record(verifyStepResult{name: "live floor CLI", took: time.Since(t), detail: detail, err: err})
		})
		postBuild.Wait()
	})

	// Lane B: Go corpus/package tests, pinned SDK replay against all committed recordings, sweep check, oldest-sdk.
	lanes.Go(func() {
		t := time.Now()
		err := runVerifyGoTests()
		record(verifyStepResult{name: "go corpus tests", took: time.Since(t), err: err})

		t = time.Now()
		outcomes, err := replayAll(ctx, allNames, pinned, pinnedDir, filepath.Join(batch, "sdk-replay"), standIns, *jobs)
		var detail string
		if err == nil {
			var bad []string
			for _, o := range outcomes {
				if o.err != nil {
					bad = append(bad, fmt.Sprintf("%s (%v)", o.name, o.err))
				} else if len(o.diffs) > 0 {
					bad = append(bad, fmt.Sprintf("%s (%s)", o.name, strings.Join(diffChannels(o.diffs), ", ")))
				}
			}
			detail = fmt.Sprintf("%d of %d recordings reproduced", len(outcomes)-len(bad), len(outcomes))
			if len(bad) > 0 {
				err = fmt.Errorf("%d recordings differ: %s", len(bad), strings.Join(bad[:min(10, len(bad))], "; "))
			}
		}
		record(verifyStepResult{name: "sdk replay", took: time.Since(t), detail: detail, err: err})

		if ctx.Err() != nil {
			return
		}
		t = time.Now()
		detail, err = runVerifySweep(batch, pinned, pinnedDir)
		record(verifyStepResult{name: "options sweep", took: time.Since(t), detail: detail, err: err})

		if ctx.Err() != nil {
			return
		}
		t = time.Now()
		err = oldestSDKCommand(nil)
		record(verifyStepResult{name: "oldest-sdk", took: time.Since(t), err: err})
	})

	lanes.Wait()
	if err := context.Cause(ctx); err != nil {
		return err
	}

	total := time.Since(started).Round(time.Second)
	fmt.Println("\n== verify summary")
	var failed []string
	for _, r := range results {
		status := "passed"
		if r.err != nil {
			status = "FAILED"
			failed = append(failed, r.name)
		}
		fmt.Printf("  %-22s %-6s %s\n", r.name, status, r.took.Round(time.Second))
	}
	fmt.Printf("  %-22s        %s\n", "total", total)
	if total > timeBudget {
		fmt.Printf("note: verify took %s, over the %s budget\n", total, timeBudget)
	}
	if len(failed) > 0 {
		return fmt.Errorf("verify: %s failed", strings.Join(failed, ", "))
	}
	fmt.Printf("verify: every check passed for SDK %s (CLI %s, floor %s) in %s\n", p.SDK, p.CLI, p.Floor, total)
	return nil
}

func buildPortExamples(first, second string) (string, string, error) {
	cmd := exec.Command("cargo", "build", "--locked", "-p", "attn-claude-sdk", "--example", first, "--example", second, "--message-format=json-render-diagnostics")
	cmd.Dir = filepath.Join(repoRoot(), "rust")
	cmd.Stderr = os.Stderr
	out, err := cmd.Output()
	if err != nil {
		return "", "", fmt.Errorf("cargo build --example %s --example %s: %w", first, second, err)
	}
	bins := map[string]string{}
	for line := range strings.Lines(string(out)) {
		var built struct {
			Target     struct{ Name string }
			Executable string
		}
		if json.Unmarshal([]byte(line), &built) == nil && built.Executable != "" {
			bins[built.Target.Name] = built.Executable
		}
	}
	if bins[first] == "" || bins[second] == "" {
		return "", "", fmt.Errorf("cargo build did not report both %s and %s executables", first, second)
	}
	return bins[first], bins[second], nil
}

func runCargoContractAndSweep() error {
	cmd := exec.Command("cargo", "test", "--locked", "-p", "attn-claude-sdk", "--test", "contract", "--test", "sweep")
	cmd.Dir = filepath.Join(repoRoot(), "rust")
	var buf bytes.Buffer
	cmd.Stdout, cmd.Stderr = &buf, &buf
	if err := cmd.Run(); err != nil {
		return fmt.Errorf("%w\n%s", err, bytes.TrimSpace(buf.Bytes()))
	}
	return nil
}

func runPortReplayDirect(portDriver, transcriptCall string) error {
	cmd := exec.Command("go", "test", "-count=1", "-run", "^(TestInForceScenariosReplayThroughTheRustDriver|TestEveryTranscriptCaseReplays)$", "./internal/sdkparity/portdriver")
	cmd.Dir = repoRoot()
	cmd.Env = append(os.Environ(), "ATTN_CLAUDESDK_DRIVER="+portDriver, "ATTN_CLAUDESDK_TRANSCRIPTS="+transcriptCall)
	var buf bytes.Buffer
	cmd.Stdout, cmd.Stderr = &buf, &buf
	if err := cmd.Run(); err != nil {
		return fmt.Errorf("%w\n%s", err, bytes.TrimSpace(buf.Bytes()))
	}
	return nil
}

func runVerifyGoTests() error {
	cmd := exec.Command("go", "test", "-count=1", "./internal/sdkparity", "./internal/sdkparity/corpus", "./internal/fakeagent", "./scripts/sdk-parity")
	cmd.Dir = repoRoot()
	var buf bytes.Buffer
	cmd.Stdout, cmd.Stderr = &buf, &buf
	if err := cmd.Run(); err != nil {
		return fmt.Errorf("%w\n%s", err, bytes.TrimSpace(buf.Bytes()))
	}
	return nil
}

func runVerifySweep(batch string, f fetched, versionDir string) (string, error) {
	m, err := loadManifest()
	if err != nil {
		return "", err
	}
	if err := checkGenerators(m); err != nil {
		return "", err
	}
	literals, err := optionsLiterals(versionDir)
	if err != nil {
		return "", err
	}
	cases, pairs := sweepCases()
	if err := checkSweepCoverage(literals, cases, pairs); err != nil {
		return "", err
	}
	got, err := runSweep(filepath.Join(batch, "sweep"), f, versionDir, slices.All(cases))
	if err != nil {
		return "", err
	}
	if err := checkRefusals(cases, got); err != nil {
		return "", err
	}
	if err := checkReaches(cases, got); err != nil {
		return "", err
	}
	committed, err := readCommittedSweep()
	if err != nil {
		return "", err
	}
	var bad []string
	for _, c := range cases {
		want, ok := committed[c.ID]
		if !ok || !bytes.Equal(want, got[c.ID]) {
			bad = append(bad, c.ID)
		}
	}
	if len(bad) > 0 {
		return "", fmt.Errorf("%d of %d sweep cases differ from corpus/sweep.jsonl: %s", len(bad), len(cases), strings.Join(bad[:min(10, len(bad))], ", "))
	}
	return fmt.Sprintf("%d cases match corpus/sweep.jsonl", len(cases)), nil
}

func runLiveVerify(ctx context.Context, run *cliRuns, names []string, jobs int, label string) (string, error) {
	outcomes, err := run.runAll(ctx, names, jobs)
	if err != nil {
		return "", err
	}
	var bad []string
	for _, o := range outcomes {
		switch {
		case o.err != nil:
			bad = append(bad, fmt.Sprintf("%s (%v)", o.name, o.err))
		case len(o.diffs) > 0:
			for _, d := range o.diffs {
				fmt.Printf("  %s (%s): %s\n", o.name, label, d)
			}
			bad = append(bad, fmt.Sprintf("%s (%s)", o.name, strings.Join(diffChannels(o.diffs), ", ")))
		}
	}
	detail := fmt.Sprintf("%d of %d scenarios match on %s", len(outcomes)-len(bad), len(outcomes), label)
	if len(bad) > 0 {
		return detail, fmt.Errorf("%d scenarios differ on %s: %s", len(bad), label, strings.Join(bad[:min(10, len(bad))], "; "))
	}
	return detail, nil
}
