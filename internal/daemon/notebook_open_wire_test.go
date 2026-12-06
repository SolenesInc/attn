package daemon_test

import (
	"path/filepath"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
)

func TestOpeningANotebookNoteShowsItInTheLiveEditorBesideTheCallerAndAReviewInTheReader(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app := w.App()
	writer := w.Spawn(app, fakeagent.Claude, w.Path("shop"))
	other := w.Spawn(app, fakeagent.Claude, w.Path("shop"))
	agent := func(session string) agentToolsCaller {
		return agentToolsCaller{w: w, bearer: terminalCredential(t, w, app.Terminal(session))}
	}
	note := filepath.Join(fsNotebookRoot(t, w), "writing-inbox", "launch-post.md")
	review := filepath.Join(fsNotebookRoot(t, w), "writing-inbox", "review.md")
	fsWriteFile(t, note, []byte("# A title\n"))
	fsWriteFile(t, review, []byte("---\nattn: review\n---\n# A change\n"))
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

	open(writer, review)
	readers := 0
	for _, tile := range desktopTree(t, currentDesktop(t, w)).tiles() {
		if tile.TileKind == "markdown" && strings.Contains(tile.TileParams, "review.md") {
			readers++
		}
	}
	if readers != 1 || len(editors()) != 1 {
		t.Errorf("after open of a review document in the Notebook there are %d markdown tiles for it and %d editor tiles, want 1 and 1", readers, len(editors()))
	}
}
