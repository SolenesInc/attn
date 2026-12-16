//go:build (darwin && arm64) || (linux && amd64) || (linux && arm64)

package ghosttyvt

import (
	"bytes"
	"strings"
	"testing"
)

func TestAReplayedViewportKeepsALineItWrapped(t *testing.T) {
	const url = "https://example.com/orchard/pull/1234567890/files"
	replayed := func(output []byte) []byte {
		term, err := New(20, 6, Options{})
		if err != nil {
			t.Fatalf("New: %v", err)
		}
		t.Cleanup(term.Close)
		term.Write(output)
		return term.SerializeViewport().VTDump
	}

	for _, before := range []string{"", strings.Repeat("line\r\n", 25)} {
		if again := replayed(replayed([]byte(before + url))); !bytes.Contains(again, []byte(url)) {
			t.Fatal("the replayed screen broke the wrapped line")
		}
	}
}
