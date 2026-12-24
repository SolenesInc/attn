package checkout

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"flag"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/protocol"
)

var update = flag.Bool("update", false, "write testdata/corpus.jsonl again from what this package answers")

const corpusFile = "testdata/corpus.jsonl"

// TestCorpus checks the answers that the Rust port in rust/attn-git is checked against too.
func TestCorpus(t *testing.T) {
	root := t.TempDir()
	if err := os.WriteFile(filepath.Join(root, "file"), nil, 0o600); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink("gone", filepath.Join(root, "dangling")); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink("loop", filepath.Join(root, "loop")); err != nil {
		t.Fatal(err)
	}
	var made bytes.Buffer
	out := json.NewEncoder(&made)
	record := func(name string, got any, err error) {
		line := map[string]any{"name": name, "got": got}
		if err != nil {
			line = map[string]any{"name": name, "error": strings.ReplaceAll(err.Error(), root, "{ROOT}")}
		}
		if err := out.Encode(line); err != nil {
			t.Fatal(err)
		}
	}
	for _, name := range []string{"", ".", "gone", "file", "file/under", "dangling", "loop"} {
		path := root + "/" + name
		local := Local(path)
		inspection, err := local.Require()
		record("local "+name, []bool{local.Present(), local.Missing(), local.Err() != nil, inspection.Exists, inspection.IsDirectory}, nil)
		record("require "+name, "", err)
		record("ready "+name, "started", WithReady(" "+path+"\n", func(Ready) error { return nil }))
	}
	record("ready nothing", "started", WithReady(" ", func(Ready) error { return nil }))
	_, err := Verdict{}.Require()
	record("never inspected", "", err)

	branch := "topic"
	target := Target{Machine: "studio", Cwd: "/work/web", Refs: []string{"main"}, WorktreeBranch: &branch}
	var asked []protocol.CheckoutInspectMessage
	inspector := func(exists, isDirectory bool, err error) Inspector {
		return func(_ context.Context, msg protocol.CheckoutInspectMessage) (protocol.CheckoutInspection, error) {
			asked = append(asked, msg)
			return protocol.CheckoutInspection{Cwd: msg.Cwd + "/", Exists: exists, IsDirectory: isDirectory}, err
		}
	}
	found := NewResolver(inspector(true, true, nil), inspector(false, false, nil))
	down := NewResolver(inspector(true, true, errors.New("bridge down")), inspector(true, false, nil))
	ctx := context.Background()
	for _, admit := range []struct {
		name  string
		admit func() (Admission, error)
	}{
		{"found", func() (Admission, error) { return found.Admit(ctx, "a", target) }},
		{"found for no start", func() (Admission, error) { return found.Admit(ctx, "", target) }},
		{"gone", func() (Admission, error) { return found.AdmitPresent(ctx, "a", "studio", "/work/web") }},
		{"down", func() (Admission, error) { return down.Admit(ctx, "a", target) }},
		{"a file", func() (Admission, error) { return down.AdmitPresent(ctx, "a", "studio", "/work/web") }},
		{"recorded", func() (Admission, error) { return AdmitRecorded("a", "studio", "/work/gone") }},
		{"recorded for no start", func() (Admission, error) { return AdmitRecorded("", "studio", "/work/gone") }},
	} {
		asked = nil
		admission, err := admit.admit()
		record(admit.name+": asked", append([]protocol.CheckoutInspectMessage{}, asked...), nil)
		record(admit.name, "admitted", err)
		if err != nil {
			continue
		}
		for _, use := range [][2]string{{"a", "studio"}, {"b", "studio"}, {"a", ""}} {
			directory, err := admission.Directory(use[0], use[1])
			record(admit.name+": "+strings.Join(use[:], " on "), directory, err)
		}
	}
	if *update {
		if err := os.MkdirAll("testdata", 0o755); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(corpusFile, made.Bytes(), 0o644); err != nil {
			t.Fatal(err)
		}
	}
	recorded, err := os.ReadFile(corpusFile)
	if err != nil {
		t.Fatal(err)
	}
	if !bytes.Equal(recorded, made.Bytes()) {
		t.Fatalf("%s differs from what this package answers; run the test with -update and read the difference\n%s", corpusFile, made.Bytes())
	}
}
