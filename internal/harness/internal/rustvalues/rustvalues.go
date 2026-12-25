// Package rustvalues keeps what the Go adapters and chats answer, for the tests of rust/attn-adapters and rust/attn-chats
// to compare with.
package rustvalues

import (
	"bytes"
	"encoding/json"
	"flag"
	"os"
	"path/filepath"
	"testing"
)

var update = flag.Bool("update", false, "rewrite the values that the tests of the Rust crates read")

func Matches(t *testing.T, name string, values any) {
	t.Helper()
	matches(t, "attn-adapters", name, values)
}

// ChatsMatch is Matches for the values of rust/attn-chats.
func ChatsMatch(t *testing.T, name string, values any) {
	t.Helper()
	matches(t, "attn-chats", name, values)
}

func matches(t *testing.T, crate, name string, values any) {
	t.Helper()
	path := filepath.Join(repository(t), "rust", crate, "testdata", name)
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
		line, was, is := around(stored, printed.Bytes())
		t.Errorf("Go answers otherwise than %s says. Run this test with -update, then make the Rust agree. From line %d on it says\n%s\nand Go answers\n%s", path, line, was, is)
	}
}

// around gives the lines of both near the first one that differs.
func around(stored, printed []byte) (line int, was, is []byte) {
	const before, after = 12, 6
	a, b := bytes.SplitAfter(stored, []byte("\n")), bytes.SplitAfter(printed, []byte("\n"))
	at := 0
	for at < min(len(a), len(b)) && bytes.Equal(a[at], b[at]) {
		at++
	}
	near := func(lines [][]byte) []byte {
		return bytes.Join(lines[max(0, at-before):min(len(lines), at+after)], nil)
	}
	return max(0, at-before) + 1, near(a), near(b)
}

// Read gives the values that are stored under name, and nothing when they are to be written anew.
func Read[T any](t *testing.T, name string) (values T) {
	t.Helper()
	if *update {
		return values
	}
	stored, err := os.ReadFile(filepath.Join(repository(t), "rust/attn-adapters/testdata", name))
	if err == nil {
		err = json.Unmarshal(stored, &values)
	}
	if err != nil {
		t.Fatal(err)
	}
	return values
}

func repository(t *testing.T) string {
	t.Helper()
	dir, err := os.Getwd()
	if err != nil {
		t.Fatal(err)
	}
	for {
		if _, err := os.Stat(filepath.Join(dir, "go.mod")); err == nil {
			return dir
		}
		above := filepath.Dir(dir)
		if above == dir {
			t.Fatal("this test runs outside the repository")
		}
		dir = above
	}
}
