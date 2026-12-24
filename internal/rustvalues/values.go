// Package rustvalues prints what Go answers, for the Rust daemon's tests to compare with.
package rustvalues

import (
	"bytes"
	"encoding/json"
	"flag"
	"fmt"
	"os"
	"strings"
	"testing"
)

var update = flag.Bool("update", false, "rewrite the values that the tests under rust/ read")

func Matches(t *testing.T, path string, values any) {
	t.Helper()
	var printed bytes.Buffer
	encoder := json.NewEncoder(&printed)
	encoder.SetEscapeHTML(false)
	encoder.SetIndent("", " ")
	if err := encoder.Encode(values); err != nil {
		t.Fatal(err)
	}
	if *update {
		if err := os.WriteFile(path, printed.Bytes(), 0o644); err != nil {
			t.Fatal(err)
		}
	}
	stored, err := os.ReadFile(path)
	if err != nil {
		t.Fatal(err)
	}
	if !bytes.Equal(stored, printed.Bytes()) {
		t.Errorf("Go answers otherwise than %s says. Run this test with -update, then make the Rust agree\n%s", path, firstDifference(stored, printed.Bytes()))
	}
}

// go test broke a 2.8 KB line of steps.json in two and printed the halves apart (2026-12-24).
const shownAroundDifference = 200

func firstDifference(stored, printed []byte) string {
	same := 0
	for same < min(len(stored), len(printed)) && stored[same] == printed[same] {
		same++
	}
	around := func(text []byte) string {
		start := bytes.LastIndexByte(text[:same], '\n') + 1
		rest, _, _ := bytes.Cut(text[same:], []byte("\n"))
		shown := text[max(start, same-shownAroundDifference) : same+min(len(rest), shownAroundDifference)]
		return strings.ToValidUTF8(string(shown), "")
	}
	return fmt.Sprintf("line %d\nstored: %s\nGo now: %s", bytes.Count(stored[:same], []byte("\n"))+1, around(stored), around(printed))
}
