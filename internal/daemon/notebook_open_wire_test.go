package daemon_test

import (
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
)

func TestOpeningANotebookNoteShowsItInTheLiveEditorBesideTheCallerAndOtherFilesInTheReader(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app := w.App()
	writer := w.Spawn(app, fakeagent.Claude, w.Path("shop"))
	other := w.Spawn(app, fakeagent.Claude, w.Path("shop"))
	agent := func(session string) agentToolsCaller {
		return agentToolsCaller{w: w, bearer: terminalCredential(t, w, app.Terminal(session))}
	}
	note := filepath.Join(fsNotebookRoot(t, w), "writing-inbox", "launch-post.md")
	outside := filepath.Join(w.Path("shop"), "plan.md")
	for _, path := range []string{note, outside} {
		fsWriteFile(t, path, []byte("# A title\n"))
	}
	open := func(session string, path string) {
		t.Helper()
		opened := narrowed[protocol.OpenResult](t, agent(session).mustCall(t, "open", map[string]any{"path": path}).StructuredContent)
		if opened.Opened != path {
			t.Fatalf("open of %s from %s = %+v", path, session, opened)
		}
	}
	editors := func() []layoutNode {
		var found []layoutNode
		for _, tile := range desktopTree(t, currentDesktop(t, w)).tiles() {
			if tile.TileKind == "notebook" {
				found = append(found, tile)
			}
		}
		return found
	}

	open(writer, note)
	if got := editors(); len(got) != 1 || got[0].TileParams != "writing-inbox/launch-post.md" || got[0].TileSessionID != writer {
		t.Fatalf("after open of a Notebook note the editor tiles are %+v, want one on writing-inbox/launch-post.md bound to %s", got, writer)
	}
	open(other, note)
	if got := editors(); len(got) != 1 || got[0].TileSessionID != other {
		t.Errorf("after a second session opened the note the editor tiles are %+v, want the one tile, now bound to %s", got, other)
	}

	open(writer, outside)
	readers := 0
	for _, tile := range desktopTree(t, currentDesktop(t, w)).tiles() {
		if tile.TileKind == "markdown" && strings.Contains(tile.TileParams, outside) {
			readers++
		}
	}
	if readers != 1 || len(editors()) != 1 {
		t.Errorf("after open of a file outside the Notebook there are %d markdown tiles for it and %d editor tiles, want 1 and 1", readers, len(editors()))
	}
	if _, err := os.Stat(note); err != nil {
		t.Fatal(err)
	}
}
