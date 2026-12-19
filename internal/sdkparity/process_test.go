package sdkparity_test

import (
	"bufio"
	"encoding/json"
	"os"
	"path/filepath"
	"slices"
	"syscall"
	"testing"
	"testing/synctest"
	"time"

	"github.com/victorarias/attn/internal/sdkparity"
)

func TestAProcessLogKeepsStdinEndBeforeASignalTheWriterSentAfterIt(t *testing.T) {
	pipe := func(t *testing.T) (*os.File, func()) {
		r, w, err := os.Pipe()
		if err != nil {
			t.Fatal(err)
		}
		t.Cleanup(func() { r.Close() })
		return r, func() { w.Close() }
	}
	socket := func(t *testing.T) (*os.File, func()) {
		fds, err := syscall.Socketpair(syscall.AF_UNIX, syscall.SOCK_STREAM, 0)
		if err != nil {
			t.Fatal(err)
		}
		r, w := os.NewFile(uintptr(fds[0]), "stdin"), os.NewFile(uintptr(fds[1]), "writer")
		t.Cleanup(func() { r.Close(); w.Close() })
		return r, func() { _ = syscall.Shutdown(int(w.Fd()), syscall.SHUT_WR) }
	}
	cases := []struct {
		name     string
		stdin    func(*testing.T) (*os.File, func())
		endFirst bool
		want     []string
	}{
		{"a pipe ended before the signal", pipe, true, []string{"stdin_end", "signal SIGTERM"}},
		{"a socket shut for writing before the signal", socket, true, []string{"stdin_end", "signal SIGTERM"}},
		{"a pipe still open at the signal", pipe, false, []string{"signal SIGTERM", "stdin_end"}},
		{"a socket still open at the signal", socket, false, []string{"signal SIGTERM", "stdin_end"}},
	}
	for _, c := range cases {
		t.Run(c.name, func(t *testing.T) {
			dir := t.TempDir()
			stdin, end := c.stdin(t)
			synctest.Test(t, func(t *testing.T) {
				log, err := sdkparity.ClaimProcessLog(dir, time.Now())
				if err != nil {
					t.Fatal(err)
				}
				defer log.Close()
				if c.endFirst {
					end()
				}
				go log.RecordSignal(stdin, syscall.SIGTERM)
				synctest.Wait()
				log.Record(sdkparity.WireEvent{Dir: sdkparity.DirStdinEnd})
				synctest.Wait()
				if got := lifecycle(t, log.Dir); !slices.Equal(got, c.want) {
					t.Fatalf("wire.jsonl holds %v, want %v", got, c.want)
				}
			})
		})
	}
}

func lifecycle(t *testing.T, dir string) []string {
	f, err := os.Open(filepath.Join(dir, "wire.jsonl"))
	if err != nil {
		t.Fatal(err)
	}
	defer f.Close()
	var events []string
	for lines := bufio.NewScanner(f); lines.Scan(); {
		var e sdkparity.WireEvent
		if err := json.Unmarshal(lines.Bytes(), &e); err != nil {
			t.Fatal(err)
		}
		text := e.Dir
		if e.Signal != "" {
			text += " " + e.Signal
		}
		events = append(events, text)
	}
	return events
}
