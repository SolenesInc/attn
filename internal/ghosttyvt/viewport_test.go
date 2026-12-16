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

	wide := strings.Repeat("a", 19) + "漢字"
	for _, line := range []string{url, wide} {
		for _, before := range []string{"", strings.Repeat("line\r\n", 25)} {
			if again := replayed(replayed([]byte(before + line))); !bytes.Contains(again, []byte(line)) {
				t.Fatalf("the replayed screen broke the wrapped line %q", line)
			}
		}
	}
}

func TestAReplayedViewportKeepsItsRowsWhereAWrappedLineWasEdited(t *testing.T) {
	screen := func(output []byte) *Terminal {
		term, err := New(20, 6, Options{})
		if err != nil {
			t.Fatalf("New: %v", err)
		}
		t.Cleanup(term.Close)
		term.Write(output)
		return term
	}

	wrapped := strings.Repeat("a", 30) + "\r\nthird"
	for name, output := range map[string]string{
		"the row below erased":                   wrapped + "\x1b[2;1H\x1b[2K",
		"a line inserted below":                  wrapped + "\x1b[2;1H\x1b[L",
		"the row below rewritten from a column":  wrapped + "\x1b[2;1H\x1b[2K\x1b[5Cmiddle",
		"the wrapped row left blank by a scroll": strings.Repeat("a", 20) + "\x1b[Tb",
		"wrapping turned off afterwards":         wrapped + "\x1b[?7l",
	} {
		source := screen([]byte(output))
		replayed := screen(source.SerializeViewport().VTDump)
		if got, want := replayed.ViewportText(), source.ViewportText(); got != want {
			t.Errorf("%s: the replayed screen reads\n%q\nwant\n%q", name, got, want)
		}
	}
}
