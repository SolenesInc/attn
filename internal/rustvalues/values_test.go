// Package rustvalues prints what Go answers, for the Rust daemon's tests to compare with.
package rustvalues

import (
	"bytes"
	"encoding/json"
	"flag"
	"os"
	"testing"
)

var update = flag.Bool("update", false, "rewrite the values that the tests under rust/ read")

func matches(t *testing.T, path string, values any) {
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
		t.Errorf("Go answers otherwise than %s says. Run go test ./internal/rustvalues -update, then make the Rust agree", path)
	}
}
