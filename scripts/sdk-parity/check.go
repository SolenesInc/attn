package main

import (
	"bufio"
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

	"github.com/victorarias/attn/internal/sdkparity"
	"golang.org/x/mod/semver"
)

const (
	checkFindingsExitCode = 3
	checkErrorExitCode    = 1
	timeBudget            = 10 * time.Minute
)

type checkState struct {
	Pin              string   `json:"pin"`
	SDK              string   `json:"sdk"`
	Findings         []string `json:"findings"`
	OldestDesktopSDK string   `json:"oldest_desktop_sdk,omitempty"`
}

type checkFinding struct {
	Key    string
	Label  string
	Detail string
}

// checkCommand runs the newest SDK release (or a named one) against the committed recordings, options sweep,
// transcript cases, API declarations and the installed Claude Code's oldestDesktopSdk. It exits 0 when there is no
// new finding, 3 when there is at least one new finding, and 1 when it could not run.
func checkCommand(args []string) error {
	if err := runCheck(args); err != nil {
		var ee exitError
		if errors.As(err, &ee) {
			return ee
		}
		return exitError{code: checkErrorExitCode, err: err}
	}
	return nil
}

func runCheck(args []string) error {
	flags := flag.NewFlagSet("check", flag.ContinueOnError)
	jobs := flags.Int("j", defaultParallelJobs, "scenarios to replay in parallel")
	statePath := flags.String("state", "", "path to last-check.json (defaults to ~/.cache/attn-sdk-parity/last-check.json)")
	if err := flags.Parse(args); err != nil {
		return err
	}
	if flags.NArg() > 1 {
		return errors.New("usage: sdk-parity check [-j N] [--state path] [sdk-version]")
	}
	started := time.Now()
	p, err := readPin()
	if err != nil {
		return err
	}
	version := flags.Arg(0)
	if version == "" {
		latest, err := packageMeta(sdkPackage, "latest")
		if err != nil {
			return err
		}
		version = latest.Version
	}
	f, versionDir, err := fetchSDK(version)
	if err != nil {
		return err
	}
	cache, err := cacheDir()
	if err != nil {
		return err
	}
	stateFile := *statePath
	if stateFile == "" {
		stateFile = filepath.Join(cache, "last-check.json")
	}
	prior, err := readCheckState(stateFile)
	if err != nil {
		return err
	}
	committedManifest, err := loadManifest()
	if err != nil {
		return err
	}
	names, err := allScenarios()
	if err != nil {
		return err
	}
	batch := filepath.Join(runsDir(), "check-"+time.Now().Format("20060102-150405"))
	standIns := &standIns{dir: batch}
	ctx, stop := untilInterrupted()
	defer stop()

	var (
		replayOutcomes []replayOutcome
		replayErr      error
		replayTook     time.Duration

		sweepDiffs []sweepDiff
		sweepErr   error
		sweepTook  time.Duration

		transcriptDiffs []transcriptDiff
		transcriptErr   error
		transcriptTook  time.Duration

		declFindings []checkFinding
		otherDecls   []string
		declErr      error
		declTook     time.Duration

		installed  installedCLIVersion
		oldestErr  error
		oldestTook time.Duration
	)

	var wg sync.WaitGroup
	wg.Go(func() {
		t := time.Now()
		replayOutcomes, replayErr = replayAll(ctx, names, f, versionDir, batch, standIns, *jobs)
		replayTook = time.Since(t)
	})
	wg.Go(func() {
		t := time.Now()
		sweepDiffs, sweepErr = compareSweep(batch, f, versionDir)
		sweepTook = time.Since(t)
	})
	wg.Go(func() {
		t := time.Now()
		transcriptDiffs, transcriptErr = compareTranscripts(batch, versionDir)
		transcriptTook = time.Since(t)
	})
	wg.Go(func() {
		t := time.Now()
		var rows []sdkparity.ManifestRow
		rows, declErr = declarationRows(cache, filepath.Join(versionDir, "sdk"))
		if declErr == nil {
			declFindings, otherDecls = diffDeclarations(committedManifest.Rows, rows)
		}
		declTook = time.Since(t)
	})
	wg.Go(func() {
		t := time.Now()
		installed, oldestErr = installedOldestSDK()
		oldestTook = time.Since(t)
	})
	wg.Wait()

	if err := errors.Join(replayErr, sweepErr, transcriptErr, declErr, oldestErr); err != nil {
		return err
	}

	var suspects []string
	for _, o := range replayOutcomes {
		if o.err != nil || len(o.diffs) > 0 {
			suspects = append(suspects, o.name)
		}
	}
	var recheckOutcomes []replayOutcome
	if len(suspects) > 0 {
		t := time.Now()
		recheckOutcomes, replayErr = replayAll(ctx, suspects, f, versionDir, filepath.Join(batch, "recheck"), standIns, 1)
		replayTook += time.Since(t)
		if replayErr != nil {
			return replayErr
		}
	}
	confirmedReplay, transientScenarios := confirmReplayFindings(replayOutcomes, recheckOutcomes)

	var findings []checkFinding
	findings = append(findings, declFindings...)

	identitySeen := false
	for _, o := range confirmedReplay {
		if o.err != nil {
			findings = append(findings, checkFinding{
				Key:    "scenario:" + o.name,
				Label:  "acts differently",
				Detail: fmt.Sprintf("%s (error: %v)", o.name, o.err),
			})
			continue
		}
		if len(o.diffs) > 0 {
			if !identitySeen && hasChannel(o.diffs, sdkparity.ChannelEnv) {
				identitySeen = true
				findings = append(findings, checkFinding{
					Key:    "identity:env",
					Label:  "identity in env",
					Detail: fmt.Sprintf("%s changed env beyond %s", o.name, sdkparity.SDKPlaceholder),
				})
			}
			findings = append(findings, checkFinding{
				Key:    "scenario:" + o.name,
				Label:  "acts differently",
				Detail: fmt.Sprintf("%s (%s)", o.name, strings.Join(diffChannels(o.diffs), ", ")),
			})
		}
	}

	for _, d := range sweepDiffs {
		if !identitySeen && d.EnvDiff {
			identitySeen = true
			findings = append(findings, checkFinding{
				Key:    "identity:env",
				Label:  "identity in env",
				Detail: fmt.Sprintf("sweep %s changed env beyond %s", d.Case, sdkparity.SDKPlaceholder),
			})
		}
		findings = append(findings, checkFinding{
			Key:    "sweep:" + d.Case,
			Label:  "sweep differs",
			Detail: d.Case,
		})
	}

	for _, d := range transcriptDiffs {
		findings = append(findings, checkFinding{
			Key:    "transcript:" + d.Case,
			Label:  "transcript differs",
			Detail: d.Case,
		})
	}

	findings = append(findings, oldestSDKFindings(p.SDK, installed, prior.OldestDesktopSDK)...)

	changelogLines, err := changelogSincePin(filepath.Join(cache, "changelog", "CHANGELOG.md"), p.SDK, f.SDK)
	if err != nil {
		return err
	}

	hasNew, keys := evaluateCheckFindings(p.SDK, findings, prior)
	total := time.Since(started).Round(time.Second)

	if len(findings) == 0 {
		fmt.Printf("SDK %s against the pin %s: nothing changed for attn (%s)\n", f.SDK, p.SDK, total)
	} else {
		fmt.Printf("SDK %s against the pin %s:\n", f.SDK, p.SDK)
		printedSweep, totalSweep := 0, 0
		printedTranscript, totalTranscript := 0, 0
		for _, item := range findings {
			if strings.HasPrefix(item.Key, "sweep:") {
				totalSweep++
				if printedSweep >= 20 {
					continue
				}
				printedSweep++
			}
			if strings.HasPrefix(item.Key, "transcript:") {
				totalTranscript++
				if printedTranscript >= 20 {
					continue
				}
				printedTranscript++
			}
			fmt.Printf("  %-18s %s\n", item.Label, item.Detail)
		}
		if totalSweep > printedSweep {
			fmt.Printf("  %-18s ... and %d more sweep cases\n", "", totalSweep-printedSweep)
		}
		if totalTranscript > printedTranscript {
			fmt.Printf("  %-18s ... and %d more transcript cases\n", "", totalTranscript-printedTranscript)
		}
	}

	if len(transientScenarios) > 0 {
		fmt.Printf("differed once, matched on solo rerun: %s\n", strings.Join(transientScenarios, ", "))
	}
	if len(otherDecls) > 0 {
		fmt.Printf("other declaration changes (not findings): %d\n", len(otherDecls))
		for _, line := range otherDecls[:min(20, len(otherDecls))] {
			fmt.Printf("  %s\n", line)
		}
		if len(otherDecls) > 20 {
			fmt.Printf("  ... and %d more\n", len(otherDecls)-20)
		}
	}

	fmt.Printf("installed CLI %s (%s) serves SDKs from %s\n", installed.CLI, installed.Path, installed.OldestDesktopSDK)
	fmt.Printf("CHANGELOG since the pin: %d lines\n", len(changelogLines))
	for _, line := range changelogLines {
		fmt.Printf("  %s\n", line)
	}
	fmt.Printf("times: replay %s, sweep %s, transcripts %s, declarations %s, oldest-sdk %s, total %s\n",
		replayTook.Round(time.Second), sweepTook.Round(time.Second), transcriptTook.Round(time.Second),
		declTook.Round(time.Second), oldestTook.Round(time.Second), total)
	if total > timeBudget {
		fmt.Printf("note: check took %s, over the %s budget\n", total, timeBudget)
	}

	switch {
	case len(findings) == 0:
	case hasNew:
		fmt.Println("new findings")
	default:
		fmt.Println("same findings as before (already reported)")
	}

	nextState := checkState{
		Pin:              p.SDK,
		SDK:              f.SDK,
		Findings:         keys,
		OldestDesktopSDK: installed.OldestDesktopSDK,
	}
	if err := writeCheckState(stateFile, nextState); err != nil {
		return err
	}
	if hasNew {
		return exitError{code: checkFindingsExitCode}
	}
	return nil
}

func confirmReplayFindings(first, second []replayOutcome) (confirmed []replayOutcome, transient []string) {
	byName := make(map[string]replayOutcome, len(second))
	for _, o := range second {
		byName[o.name] = o
	}
	for _, o := range first {
		if o.err == nil && len(o.diffs) == 0 {
			continue
		}
		rerun, ok := byName[o.name]
		if !ok {
			confirmed = append(confirmed, o)
			continue
		}
		if rerun.err == nil && len(rerun.diffs) == 0 {
			transient = append(transient, o.name)
			continue
		}
		confirmed = append(confirmed, rerun)
	}
	return confirmed, transient
}

func oldestSDKFindings(pinSDK string, installed installedCLIVersion, priorOldest string) []checkFinding {
	var out []checkFinding
	if priorOldest != "" && installed.OldestDesktopSDK != priorOldest {
		out = append(out, checkFinding{
			Key:    "oldest-sdk:moved:" + installed.OldestDesktopSDK,
			Label:  "oldest SDK moved",
			Detail: fmt.Sprintf("%s -> %s (CLI %s)", priorOldest, installed.OldestDesktopSDK, installed.CLI),
		})
	}
	if semver.Compare("v"+pinSDK, "v"+installed.OldestDesktopSDK) < 0 {
		out = append(out, checkFinding{
			Key:    "oldest-sdk:pin-below:" + installed.OldestDesktopSDK,
			Label:  "pin below oldest",
			Detail: fmt.Sprintf("pin %s < oldest SDK %s served by CLI %s", pinSDK, installed.OldestDesktopSDK, installed.CLI),
		})
	}
	return out
}

func evaluateCheckFindings(pinSDK string, findings []checkFinding, prior checkState) (hasNew bool, keys []string) {
	seen := map[string]bool{}
	for _, f := range findings {
		if !seen[f.Key] {
			seen[f.Key] = true
			keys = append(keys, f.Key)
		}
	}
	slices.Sort(keys)
	priorKeys := map[string]bool{}
	if prior.Pin == pinSDK {
		for _, k := range prior.Findings {
			priorKeys[k] = true
		}
	}
	for _, k := range keys {
		if !priorKeys[k] {
			hasNew = true
			break
		}
	}
	return hasNew, keys
}

func isDeclarationRow(r sdkparity.ManifestRow) bool {
	switch r.Kind {
	case "meta", "entry", "changelog", "capture":
		return false
	}
	return true
}

func apiSurfaceCategory(r sdkparity.ManifestRow) (kind, name string, ok bool) {
	switch {
	case strings.HasPrefix(r.ID, "member:Options."):
		field := strings.TrimPrefix(r.ID, "member:Options.")
		if !strings.Contains(field, ".") {
			return "option", "Options." + field, true
		}
	case strings.HasPrefix(r.ID, "member:Query.") && r.Kind == "method":
		method := strings.TrimPrefix(r.ID, "member:Query.")
		if !strings.Contains(method, ".") {
			return "Query method", "Query." + method, true
		}
	case strings.HasPrefix(r.ID, "export:") && r.Kind == "function":
		return "export", strings.TrimPrefix(r.ID, "export:"), true
	case strings.HasPrefix(r.ID, "enum:HookEvent="):
		return "hook event", strings.TrimPrefix(r.ID, "enum:HookEvent="), true
	case strings.HasPrefix(r.ID, "wire.control_request:"):
		return "control request", strings.TrimPrefix(r.ID, "wire.control_request:"), true
	case strings.HasPrefix(r.ID, "wire.stdout:"):
		return "output message", strings.TrimPrefix(r.ID, "wire.stdout:"), true
	}
	return "", "", false
}

// diffDeclarations splits declaration changes between committedRows and candidateRows into D2 API-surface findings
// (added or removed top-level Options fields, Query methods, exported functions, hook events, control requests, and
// output message kinds) and informational other changes.
func diffDeclarations(committedRows, candidateRows []sdkparity.ManifestRow) (findings []checkFinding, other []string) {
	committed := map[string]sdkparity.ManifestRow{}
	for _, r := range committedRows {
		if isDeclarationRow(r) {
			committed[r.ID] = r
		}
	}
	candidate := map[string]sdkparity.ManifestRow{}
	for _, r := range candidateRows {
		if isDeclarationRow(r) {
			candidate[r.ID] = r
		}
	}

	var allIDs []string
	for id := range committed {
		allIDs = append(allIDs, id)
	}
	for id := range candidate {
		if _, ok := committed[id]; !ok {
			allIDs = append(allIDs, id)
		}
	}
	slices.Sort(allIDs)

	for _, id := range allIDs {
		oldRow, inOld := committed[id]
		newRow, inNew := candidate[id]
		switch {
		case !inOld && inNew:
			if kind, name, ok := apiSurfaceCategory(newRow); ok {
				findings = append(findings, checkFinding{
					Key:    "api:added:" + id,
					Label:  "new " + kind,
					Detail: name,
				})
			} else {
				other = append(other, "added "+id)
			}
		case inOld && !inNew:
			if kind, name, ok := apiSurfaceCategory(oldRow); ok {
				findings = append(findings, checkFinding{
					Key:    "api:removed:" + id,
					Label:  "removed " + kind,
					Detail: name,
				})
			} else {
				other = append(other, "removed "+id)
			}
		case oldRow.Hash != newRow.Hash:
			other = append(other, "changed "+id)
		}
	}
	return findings, other
}

func changelogSincePin(path, pinSDK, candidateSDK string) ([]string, error) {
	if semver.Compare("v"+candidateSDK, "v"+pinSDK) <= 0 {
		return nil, nil
	}
	file, err := os.Open(path)
	if err != nil {
		return nil, err
	}
	defer file.Close()
	var lines []string
	release := ""
	inRange := false
	scanner := bufio.NewScanner(file)
	for scanner.Scan() {
		line := scanner.Text()
		if strings.HasPrefix(line, "## ") {
			release = strings.TrimSpace(strings.TrimPrefix(line, "## "))
			inRange = semver.IsValid("v"+release) &&
				semver.Compare("v"+release, "v"+pinSDK) > 0 &&
				semver.Compare("v"+release, "v"+candidateSDK) <= 0
			continue
		}
		if inRange && strings.HasPrefix(line, "- ") {
			lines = append(lines, release+": "+strings.TrimPrefix(line, "- "))
		}
	}
	return lines, scanner.Err()
}

func readCheckState(path string) (checkState, error) {
	data, err := os.ReadFile(path)
	if errors.Is(err, fs.ErrNotExist) {
		return checkState{}, nil
	}
	if err != nil {
		return checkState{}, err
	}
	var s checkState
	if err := json.Unmarshal(data, &s); err != nil {
		return checkState{}, fmt.Errorf("%s: %w", path, err)
	}
	return s, nil
}

func writeCheckState(path string, s checkState) error {
	if err := os.MkdirAll(filepath.Dir(path), 0o755); err != nil {
		return err
	}
	data, err := json.MarshalIndent(s, "", "  ")
	if err != nil {
		return err
	}
	tmp := path + ".tmp"
	if err := os.WriteFile(tmp, append(data, '\n'), 0o644); err != nil {
		return err
	}
	return os.Rename(tmp, path)
}
