package ptybackend

import (
	"context"
	"fmt"
	"os"
	"path/filepath"
	"reflect"
	"strings"
	"syscall"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/pty"
	"github.com/victorarias/attn/internal/ptyhost/ptyhosttest"
)

type startsBackend func(*testing.T, WorkerBackendConfig) (testBackend, error)

func startsGoBackend(_ *testing.T, cfg WorkerBackendConfig) (testBackend, error) {
	return NewSharedHost(cfg)
}

func startsRustBackend(t *testing.T, cfg WorkerBackendConfig) (testBackend, error) {
	return newRustBackend(t, os.Getenv(rustDriverEnv), cfg)
}

// TestATerminalGoesOnUnderTheOtherDaemon: one of the Go and the Rust backend starts the terminals, and the other finds them
// after it, on the same host and on a newer build of it.
func TestATerminalGoesOnUnderTheOtherDaemon(t *testing.T) {
	if os.Getenv(rustDriverEnv) == "" {
		t.Skipf("%s names no Rust backend; scripts/rust-target-tests.sh builds one", rustDriverEnv)
	}
	for _, order := range []struct {
		name          string
		first, second startsBackend
	}{
		{"from Go to Rust", startsGoBackend, startsRustBackend},
		{"from Rust to Go", startsRustBackend, startsGoBackend},
	} {
		for _, build := range []string{"current", "next"} {
			t.Run(order.name+" on the "+build+" build", func(t *testing.T) {
				terminalsGoOn(t, order.first, order.second, build)
			})
		}
	}
}

func terminalsGoOn(t *testing.T, first, second startsBackend, build string) {
	ctx := context.Background()
	world := newHandoverWorld(t)
	world.starts = first
	before := world.backend(t, "current", ptyhosttest.Variant(t, "current"))

	const shown = harness.TerminalID("shown")
	if err := before.Spawn(ctx, SpawnOptions{ID: shown, CWD: world.root, Agent: "probe", Cols: 80, Rows: 24, AgentArgv: []string{"/bin/sh", "-c", shownProgram}}); err != nil {
		t.Fatal(err)
	}
	hostPID := before.WorkerPIDs(ctx)[string(shown)]
	t.Cleanup(func() {
		_ = syscall.Kill(hostPID, syscall.SIGTERM)
		_ = waitForPIDsGone(3*time.Second, hostPID)
	})
	_, live, err := before.Attach(ctx, shown, "before", AttachOptions{OmitReplay: true})
	if err != nil {
		t.Fatal(err)
	}
	if err := before.Input(ctx, shown, []byte("show\n")); err != nil {
		t.Fatal(err)
	}
	waitForStreamText(t, live, "everything-shown")
	_ = live.Close()

	gate := filepath.Join(world.root, "gate")
	if err := syscall.Mkfifo(gate, 0o600); err != nil {
		t.Fatal(err)
	}
	const queued, lines = harness.TerminalID("queued"), 20000
	script := fmt.Sprintf(`read _ < %s; awk 'NR != $1 { bad++ } END { print "lines=" NR, "bad=" bad+0 }'`, gate)
	if err := before.Spawn(ctx, SpawnOptions{ID: queued, CWD: world.root, Agent: "probe", Cols: 80, Rows: 24, AgentArgv: []string{"/bin/sh", "-c", script}}); err != nil {
		t.Fatal(err)
	}
	var paste strings.Builder
	for line := 1; line <= lines; line++ {
		fmt.Fprintf(&paste, "%d pasted line\n", line)
	}
	paste.WriteString("\x04")
	if err := before.Input(ctx, queued, []byte(paste.String())); err != nil {
		t.Fatal(err)
	}
	asLeft, pictureLeft := look(t, before, shown), picture(t, before, shown)
	if len(asLeft.attached.GhosttyPlacements) == 0 {
		t.Fatal("the picture is nowhere on the screen")
	}

	world.starts = second
	after := world.backend(t, build, ptyhosttest.Variant(t, build))
	if report, err := after.Recover(ctx); err != nil || report != (RecoveryReport{Recovered: 2}) {
		t.Fatalf("recovery by the other daemon = %+v, %v; want both terminals", report, err)
	}
	asFound := look(t, after, shown)
	if !reflect.DeepEqual(asFound, asLeft) {
		t.Fatalf("the terminal as the other daemon finds it:\n%+v\nas it was left:\n%+v", asFound, asLeft)
	}

	if found := picture(t, after, shown); !reflect.DeepEqual(found, pictureLeft) {
		t.Fatalf("the picture as the other daemon finds it = %+v, want %+v", found, pictureLeft)
	}

	if build != "current" {
		if err := after.UpgradeWorker(ctx, shown); err != nil {
			t.Fatal(err)
		}
		if format, known := after.SessionTerminalBuild(shown); !known || format != build {
			t.Fatalf("terminal build after the handover = %q, %t; want %s", format, known, build)
		}
		handedOver := look(t, after, shown)
		if handedOver.attached.GhosttySnapshotFormat != build || len(handedOver.attached.GhosttySnapshot) == 0 {
			t.Fatalf("snapshot after the handover = %d bytes of %q, want some of %s", len(handedOver.attached.GhosttySnapshot), handedOver.attached.GhosttySnapshotFormat, build)
		}
		if handedOver.text != asLeft.text || handedOver.screen != asLeft.screen {
			t.Fatalf("the terminal after the handover:\n%+v\nas it was left:\n%+v", handedOver, asLeft)
		}
	}
	if pids := after.WorkerPIDs(ctx); pids[string(shown)] != hostPID || pids[string(queued)] != hostPID {
		t.Fatalf("host pids under the other daemon = %v, want both in %d", pids, hostPID)
	}

	_, stream, err := after.Attach(ctx, queued, "after")
	if err != nil {
		t.Fatal(err)
	}
	defer stream.Close()
	if err := os.WriteFile(gate, []byte("go\n"), 0o600); err != nil {
		t.Fatal(err)
	}
	waitForStreamText(t, stream, fmt.Sprintf("lines=%d bad=0", lines))

	_, stream, err = after.Attach(ctx, shown, "after")
	if err != nil {
		t.Fatal(err)
	}
	defer stream.Close()
	if err := after.Input(ctx, shown, []byte("over\n")); err != nil {
		t.Fatal(err)
	}
	waitForStreamText(t, stream, "heard-over")
}

// shownProgram fills more than a screen, shows a picture, and then answers what it reads.
const shownProgram = `read _; seq 1 200 | sed s/^/line-/
printf '\033_Ga=T,q=2,f=24,s=2,v=2,i=77;AQIDBAUGBwgJCgsM\033\\'
printf '\neverything-%s\n' shown
while read word; do printf 'heard-%s\n' "$word"; done`

type looked struct {
	attached AttachInfo
	session  SessionInfo
	screen   string
	text     string
}

func picture(t *testing.T, backend testBackend, id harness.TerminalID) pty.KittyImage {
	t.Helper()
	image, err := backend.KittyImage(context.Background(), id, 77)
	if err != nil || len(image.Data) == 0 {
		t.Fatalf("picture = %+v, %v; want the one that the program showed", image, err)
	}
	return image
}

func look(t *testing.T, backend testBackend, id harness.TerminalID) looked {
	t.Helper()
	ctx := context.Background()
	attached, stream, err := backend.Attach(ctx, id, "look")
	if err != nil {
		t.Fatal(err)
	}
	defer stream.Close()
	session, err := backend.SessionInfo(ctx, id)
	if err != nil {
		t.Fatal(err)
	}
	session.LastSignal.At = session.LastSignal.At.UTC()
	snapshot, err := backend.ScreenSnapshot(ctx, id)
	if err != nil {
		t.Fatal(err)
	}
	text, err := backend.ReadText(ctx, id, "scrollback", 1000)
	if err != nil {
		t.Fatal(err)
	}
	if !strings.Contains(text.Text, "line-1\n") || !strings.Contains(text.Text, "line-200\n") {
		t.Fatalf("scrollback = %q, want all 200 lines", text.Text)
	}
	return looked{attached: attached, session: session, screen: screenText(snapshot.Screen), text: text.Text}
}
