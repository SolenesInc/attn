// Package corpus holds the parity corpus: scenarios, the reference's recordings of them, the
// pin and the deviations, embedded so tests and stand-ins read them without file paths.
package corpus

import (
	"embed"
	"fmt"
	"io/fs"
	"path"
	"sort"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/sdkparity"
)

//go:embed pin.json deviations.txt manifest.json classification scenarios recordings fixtures transcripts
var FS embed.FS

type Entry struct {
	Name      string
	Path      string
	Data      []byte
	Scenario  sdkparity.Scenario
	Recording *sdkparity.Recording
}

func ScenarioNames() ([]string, error) {
	var names []string
	err := fs.WalkDir(FS, "scenarios", func(p string, d fs.DirEntry, err error) error {
		if err != nil || d.IsDir() || !strings.HasSuffix(p, ".json") {
			return err
		}
		names = append(names, strings.TrimSuffix(strings.TrimPrefix(p, "scenarios/"), ".json"))
		return nil
	})
	sort.Strings(names)
	return names, err
}

func RecordingNames() ([]string, error) {
	var names []string
	err := fs.WalkDir(FS, "recordings", func(p string, d fs.DirEntry, err error) error {
		if err != nil || d.IsDir() || path.Base(p) != "meta.json" {
			return err
		}
		names = append(names, strings.TrimPrefix(path.Dir(p), "recordings/"))
		return nil
	})
	sort.Strings(names)
	return names, err
}

// FixtureNames lists each fixture spec, fixtures/<family>/<name>.json: control requests the reference never sends,
// whose answers from the real CLI sit beside it in fixtures/<family>/<name>/.
func FixtureNames() ([]string, error) {
	paths, err := fs.Glob(FS, "fixtures/*/*.json")
	var names []string
	for _, p := range paths {
		names = append(names, strings.TrimSuffix(strings.TrimPrefix(p, "fixtures/"), ".json"))
	}
	return names, err
}

// TranscriptCases is every transcripts/<call>/<name>.json, by <call>/<name>.
func TranscriptCases() (map[string]sdkparity.TranscriptCase, error) {
	paths, err := fs.Glob(FS, "transcripts/*/*.json")
	if err != nil {
		return nil, err
	}
	cases := map[string]sdkparity.TranscriptCase{}
	for _, p := range paths {
		data, err := FS.ReadFile(p)
		if err != nil {
			return nil, err
		}
		c, err := sdkparity.ReadTranscriptCase(data)
		if err != nil {
			return nil, fmt.Errorf("%s: %w", p, err)
		}
		cases[strings.TrimSuffix(strings.TrimPrefix(p, "transcripts/"), ".json")] = c
	}
	return cases, nil
}

func Manifest() (sdkparity.Manifest, error) {
	data, err := FS.ReadFile("manifest.json")
	if err != nil {
		return sdkparity.Manifest{}, err
	}
	return sdkparity.ReadManifest(data)
}

func ClassificationFiles() (map[string][]byte, error) {
	entries, err := fs.ReadDir(FS, "classification")
	if err != nil {
		return nil, err
	}
	files := map[string][]byte{}
	for _, e := range entries {
		family, ok := strings.CutSuffix(e.Name(), ".txt")
		if !ok {
			continue
		}
		if files[family], err = FS.ReadFile("classification/" + e.Name()); err != nil {
			return nil, err
		}
	}
	return files, nil
}

// InForce is every recorded scenario whose rows the classification no longer leaves planned, the ones each tier
// holds the port to.
func InForce(t testing.TB) []Entry {
	t.Helper()
	m, err := Manifest()
	if err != nil {
		t.Fatal(err)
	}
	files, err := ClassificationFiles()
	if err != nil {
		t.Fatal(err)
	}
	c := sdkparity.Classify(m, files)
	var in []Entry
	for _, e := range Load(t) {
		if e.Recording != nil && c.InForce(m, e.Scenario, *e.Recording) {
			in = append(in, e)
		}
	}
	return in
}

func Load(t testing.TB) []Entry {
	t.Helper()
	names, err := ScenarioNames()
	if err != nil {
		t.Fatal(err)
	}
	m, err := Manifest()
	if err != nil {
		t.Fatal(err)
	}
	var entries []Entry
	for _, name := range names {
		p := "scenarios/" + name + ".json"
		data, err := FS.ReadFile(p)
		if err != nil {
			t.Fatal(err)
		}
		sc, err := sdkparity.ParseScenario(p, data, m)
		if err != nil {
			t.Fatal(err)
		}
		e := Entry{Name: name, Path: p, Data: data, Scenario: sc}
		if rec, err := sdkparity.ReadRecording(FS, "recordings/"+name); err == nil {
			e.Recording = &rec
		}
		entries = append(entries, e)
	}
	return entries
}
