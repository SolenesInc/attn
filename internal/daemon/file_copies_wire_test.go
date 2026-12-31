package daemon_test

import (
	"os"
	"path/filepath"
	"slices"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/daemon"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func opensCopy(t *testing.T, app *testworld.Peer, askID, path string) bool {
	t.Helper()
	opened := testworld.OpenFileShownBy(app, protocol.FileOwner{AskID: &askID}, testworld.PathOn("", path))
	if opened.Success && opened.File.CopyMadeAt == nil {
		t.Fatalf("%s opened as the file itself, want its copy or a refusal", path)
	}
	return opened.Success
}

func TestAnOpenAsksCopyOutlivesSevenDaysAndAClosedOnesDoesNot(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	kept := w.EveryPassOf(pausepoint.FileCopyKept)
	app, shop := w.TrustedApp(), t.TempDir()
	setSetting(t, app, "asks_enabled", "true")
	asker := w.Spawn(app, fakeagent.Claude, shop)
	w.Launched(asker)
	askLinking := func(name string) (string, string) {
		t.Helper()
		path := filepath.Join(shop, name)
		writeFileAt(t, path, []byte(name))
		asked, err := w.Client().AskOpen(protocol.SessionID(asker), "", "Read [it]("+name+").\n", "", shop)
		if err != nil {
			t.Fatal(err)
		}
		<-kept
		if err := os.Remove(path); err != nil {
			t.Fatal(err)
		}
		return asked.ID, path
	}
	passEightDays := func() {
		for range 8 {
			w.advance(24 * time.Hour)
			w.awaitArmed(daemon.FileCachePruneTimer)
		}
	}
	open, openPath := askLinking("open.pdf")
	closed, closedPath := askLinking("closed.pdf")
	if dismissed := dismissAsk(app, closed); !dismissed.Success {
		t.Fatal(protocol.Deref(dismissed.Error))
	}

	passEightDays()
	if !opensCopy(t, app, open, openPath) {
		t.Error("an open ask lost its copy within 8 days")
	}
	if opensCopy(t, app, closed, closedPath) {
		t.Error("a closed ask still has its copy after 8 days")
	}
	if dismissed := dismissAsk(app, open); !dismissed.Success {
		t.Fatal(protocol.Deref(dismissed.Error))
	}
	passEightDays()
	if opensCopy(t, app, open, openPath) {
		t.Error("an ask still has its copy 8 days after it was closed")
	}
}

func TestACopyAnswersOnlyItsOwnAskInItsOwnProfileAndOnlyForAFileThatIsGone(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	kept := w.EveryPassOf(pausepoint.FileCopyKept)
	app, shop := w.TrustedApp(), t.TempDir()
	setSetting(t, app, "asks_enabled", "true")
	asker := w.Spawn(app, fakeagent.Claude, shop)
	w.Launched(asker)
	ask := func(markdown string) string {
		t.Helper()
		asked, err := w.Client().AskOpen(protocol.SessionID(asker), "", markdown, "", shop)
		if err != nil {
			t.Fatal(err)
		}
		return asked.ID
	}
	report := filepath.Join(shop, "report.pdf")
	writeFileAt(t, report, []byte("the report"))
	linking, other := ask("Read [it](report.pdf).\n"), ask("Nothing to read.\n")
	<-kept
	if err := os.Remove(report); err != nil {
		t.Fatal(err)
	}

	if !opensCopy(t, app, linking, report) {
		t.Fatal("the ask that links a file that is gone opens no copy")
	}
	if opensCopy(t, app, other, report) {
		t.Error("an ask opened the copy of another ask's file")
	}
	if opensCopy(t, w.TrustedApp(string(createProfile(app, "Other").ID)), linking, report) {
		t.Error("another profile opened the copy")
	}
	if err := os.Mkdir(report, 0o755); err != nil {
		t.Fatal(err)
	}
	if opensCopy(t, app, linking, report) {
		t.Error("a folder where the file was opened the copy")
	}
	if err := os.Remove(report); err != nil {
		t.Fatal(err)
	}
	writeFileAt(t, report, []byte("no longer yours"))
	if err := os.Chmod(report, 0); err != nil {
		t.Fatal(err)
	}
	if os.Getuid() != 0 && opensCopy(t, app, linking, report) {
		t.Error("a file that may not be read opened the copy")
	}
}

func TestACopyThatOpensInATileIsNoRecentFile(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	kept := w.EveryPassOf(pausepoint.FileCopyKept)
	app, shop := w.TrustedApp(), t.TempDir()
	setSetting(t, app, "asks_enabled", "true")
	asker := w.Spawn(app, fakeagent.Claude, shop)
	w.Launched(asker)
	plan, live := filepath.Join(shop, "plan.md"), filepath.Join(shop, "live.md")
	writeFileAt(t, plan, []byte("# The plan\n"))
	writeFileAt(t, live, []byte("# Live\n"))
	asked, err := w.Client().AskOpen(protocol.SessionID(asker), "", "Read [it](plan.md).\n", "", shop)
	if err != nil {
		t.Fatal(err)
	}
	<-kept
	if err := os.Remove(plan); err != nil {
		t.Fatal(err)
	}
	opened := testworld.OpenFileShownBy(app, protocol.FileOwner{AskID: &asked.ID}, testworld.PathOn("", plan))
	if !opened.Success || opened.File.CopyMadeAt == nil {
		t.Fatalf("the ask's link opened no copy: %+v", opened)
	}

	for _, path := range []string{opened.File.Place.Path, live} {
		shown := testworld.Request(app, protocol.OpenMarkdownMessage{
			Cmd: protocol.CmdOpenMarkdown, RequestID: protocol.Ptr(path), Path: path,
		}, protocol.EventOpenMarkdownResult, func(r protocol.OpenMarkdownResultMessage) bool {
			return protocol.Deref(r.RequestID) == path
		})
		if !shown.Success {
			t.Fatalf("opening %s: %s", path, protocol.Deref(shown.Error))
		}
	}
	if recent := paths(recentFiles(app, 0)); !slices.Equal(recent, []string{live}) {
		t.Errorf("recent files are %v, want only %s", recent, live)
	}
}
