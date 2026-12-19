package main

import (
	"bytes"
	"encoding/json"
	"errors"
	"flag"
	"fmt"
	"io/fs"
	"maps"
	"os"
	"os/exec"
	"path/filepath"
	"slices"
	"strings"

	"github.com/victorarias/attn/internal/sdkparity"
)

// probesCommand writes the rule probes a manifest calls for into the scenario folders, each frame and request filled
// from its sdk.d.ts declaration at the pin, and deletes the probes no row calls for any more with their recordings.
func probesCommand(args []string) error {
	flags := flag.NewFlagSet("probes", flag.ContinueOnError)
	manifestPath := flags.String("manifest", filepath.Join(corpusDir(), "manifest.json"), "the manifest whose rows call for probes")
	out := flags.String("out", filepath.Join(corpusDir(), "scenarios"), "the folder of family scenario folders the probes go into")
	if err := flags.Parse(args); err != nil {
		return err
	}
	if flags.NArg() != 0 {
		return errors.New("usage: sdk-parity probes [--manifest path] [--out dir]")
	}
	data, err := os.ReadFile(*manifestPath)
	if err != nil {
		return err
	}
	m, err := sdkparity.ReadManifest(data)
	if err != nil {
		return fmt.Errorf("%s: %w", *manifestPath, err)
	}
	examples, err := declaredExamples(m.SDK)
	if err != nil {
		return err
	}
	files, err := classificationFiles()
	if err != nil {
		return err
	}
	probes, err := sdkparity.RuleProbes(m, sdkparity.Classify(m, files), examples)
	if err != nil {
		return err
	}
	var added, changed, removed []string
	for _, name := range slices.Sorted(maps.Keys(probes)) {
		path := filepath.Join(*out, filepath.FromSlash(name)+".json")
		before, err := os.ReadFile(path)
		switch {
		case errors.Is(err, fs.ErrNotExist):
			added = append(added, name)
		case err != nil:
			return err
		case bytes.Equal(before, probes[name]):
			continue
		default:
			changed = append(changed, name)
		}
		if err := os.MkdirAll(filepath.Dir(path), 0o755); err != nil {
			return err
		}
		if err := os.WriteFile(path, probes[name], 0o644); err != nil {
			return err
		}
	}
	stale, err := filepath.Glob(filepath.Join(*out, "*", "probe-*.json"))
	if err != nil {
		return err
	}
	for _, path := range stale {
		name := filepath.ToSlash(strings.TrimSuffix(strings.TrimPrefix(path, *out+string(filepath.Separator)), ".json"))
		if _, ok := probes[name]; ok {
			continue
		}
		if err := os.Remove(path); err != nil {
			return err
		}
		if err := os.RemoveAll(filepath.Join(filepath.Dir(*out), "recordings", filepath.FromSlash(name))); err != nil {
			return err
		}
		removed = append(removed, name)
	}
	fmt.Printf("%d rule probes for SDK %s in %s\n", len(probes), m.SDK, *out)
	for _, group := range []struct {
		what  string
		names []string
	}{{"added", added}, {"changed", changed}, {"removed", removed}} {
		fmt.Printf("%s: %d\n", group.what, len(group.names))
		for _, name := range group.names {
			fmt.Println("  " + name)
		}
	}
	if todo := append(added, changed...); len(todo) > 0 {
		fmt.Printf("record them: go run ./scripts/sdk-parity record %s\n", strings.Join(todo, " "))
	}
	return nil
}

// declaredExamples runs examples.mjs over the cached SDK's declarations with the pinned TypeScript compiler.
func declaredExamples(sdk string) (map[string]json.RawMessage, error) {
	cache, err := cacheDir()
	if err != nil {
		return nil, err
	}
	if _, err := readFetched(filepath.Join(cache, sdk)); err != nil {
		return nil, fmt.Errorf("SDK %s is not in the cache; run sdk-parity fetch %s: %w", sdk, sdk, err)
	}
	version, err := typeScriptVersion()
	if err != nil {
		return nil, err
	}
	node, err := nodeBinary()
	if err != nil {
		return nil, err
	}
	cmd := exec.Command(node, filepath.Join(repoRoot(), "scripts", "sdk-parity", "node", "examples.mjs"), filepath.Join(cache, sdk, "sdk"), filepath.Join(cache, "tools", "typescript-"+version))
	var stderr bytes.Buffer
	cmd.Stderr = &stderr
	out, err := cmd.Output()
	if err != nil {
		return nil, fmt.Errorf("examples.mjs: %w: %s", err, stderr.String())
	}
	var examples map[string]json.RawMessage
	return examples, json.Unmarshal(out, &examples)
}
