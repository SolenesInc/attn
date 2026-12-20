//go:build (darwin && arm64) || (linux && amd64) || (linux && arm64)

package linked

import (
	"strings"
	"testing"
)

func TestEchoReturnsWhatGoSent(t *testing.T) {
	for _, text := range []string{"", "attnd", "naïve ✓", "a\x00b", strings.Repeat("x", 1<<20)} {
		if got := Echo(text); got != text {
			t.Fatalf("Echo(%.40q) = %.40q", text, got)
		}
	}
}

func TestAPanicInRustIsRaisedInGoAndTheLibraryKeepsWorking(t *testing.T) {
	func() {
		defer func() {
			got, _ := recover().(string)
			message, raised := strings.CutPrefix(got, "Rust panicked in a linked call: ")
			if !raised || message == "" {
				t.Fatalf("recovered %q, want the Rust panic's message", got)
			}
		}()
		echoFrame([]byte{5, 0, 0, 0, 'a'})
	}()
	if got := Echo("after"); got != "after" {
		t.Fatalf("Echo after a panic = %q", got)
	}
}
