// Package corpus holds the parity corpus: scenarios, the reference's recordings of them, the
// pin and the deviations, embedded so tests and stand-ins read them without file paths.
package corpus

import (
	"embed"
	"io/fs"
	"path"
	"sort"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/sdkparity"
)

//go:embed pin.json deviations.txt scenarios recordings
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

func Load(t testing.TB) []Entry {
	t.Helper()
	names, err := ScenarioNames()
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
		sc, err := sdkparity.ParseScenario(p, data, sdkparity.Manifest{})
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
