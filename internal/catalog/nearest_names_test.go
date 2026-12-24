package catalog

import (
	"encoding/json"
	"flag"
	"os"
	"slices"
	"testing"
)

var updateNearest = flag.Bool("update", false, "write what NearestNames answers to testdata/nearest_names.json")

// TestNearestNamesAreThoseRustFinds holds the names and queries that rust/attn-script answers too.
func TestNearestNamesAreThoseRustFinds(t *testing.T) {
	const path = "testdata/nearest_names.json"
	file, err := os.ReadFile(path)
	if err != nil {
		t.Fatal(err)
	}
	var corpus struct {
		Names []string `json:"names"`
		Near  []struct {
			Query string   `json:"query"`
			Want  []string `json:"want"`
		} `json:"near"`
	}
	if err := json.Unmarshal(file, &corpus); err != nil {
		t.Fatal(err)
	}
	for i, near := range corpus.Near {
		got := NearestNames(near.Query, corpus.Names, 10)
		if *updateNearest {
			corpus.Near[i].Want = got
		} else if !slices.Equal(got, near.Want) {
			t.Errorf("near %q are %q, want %q", near.Query, got, near.Want)
		}
	}
	if *updateNearest {
		file, err := json.MarshalIndent(corpus, "", " ")
		if err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(path, append(file, '\n'), 0o644); err != nil {
			t.Fatal(err)
		}
	}
}
