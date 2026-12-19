package streamjson

import (
	"os"
	"path/filepath"
	"strings"
	"testing"
)

func TestEveryStateAReleaseStoredDecodesAndRefusesWhatItDoesNotKnow(t *testing.T) {
	paths, err := filepath.Glob(filepath.Join("testdata", "states", "*.json"))
	if err != nil || len(paths) == 0 {
		t.Fatalf("no stored states to read: %v", err)
	}
	for _, path := range paths {
		t.Run(filepath.Base(path), func(t *testing.T) {
			stored, err := os.ReadFile(path)
			if err != nil {
				t.Fatal(err)
			}
			s, err := decodeSaved(stored)
			if err != nil {
				t.Fatalf("this build cannot read a state a release stored: %v", err)
			}
			if !s.Core.Ready() || !s.Core.RunOpen() || len(s.Core.Tasks()) == 0 || s.Sent == 0 || !s.Replied {
				t.Fatalf("read %+v, want a ready agent's open run whose prompt was answered while background work goes on", s)
			}
			unknown := strings.Replace(string(stored), `"schema":1,`, `"schema":1,"from_a_later_build":true,`, 1)
			if _, err := decodeSaved([]byte(unknown)); err == nil {
				t.Fatal("a state with a field this build does not know decodes, want it refused")
			}
		})
	}
}
