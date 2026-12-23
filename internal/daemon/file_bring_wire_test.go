package daemon_test

import (
	"encoding/base64"
	"errors"
	"os"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/daemon"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestABroughtFileLeavesSevenDaysAfterItsLastUse(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app := w.TrustedApp()
	setSetting(t, app, "asks_enabled", "true")
	asker := w.Spawn(app, fakeagent.Claude, w.Path("shop"))
	w.Launched(asker)
	shot := func(name string) protocol.AskImage {
		writeFileAt(t, w.Path("shop", name), []byte(name))
		return protocol.AskImage{Path: w.Path("shop", name), DataBase64: base64.StdEncoding.EncodeToString([]byte(name))}
	}
	used, unused := shot("used.png"), shot("unused.png")
	asked, err := w.Client().AskOpen(protocol.SessionID(asker), "", "![a](used.png) ![b](unused.png)"+askQuestion, "", w.Path("shop"), used, unused)
	if err != nil {
		t.Fatal(err)
	}
	bring := func(image protocol.AskImage) string {
		t.Helper()
		brought := testworld.BringFile(app, testworld.PictureOf(asked.ID, image.Path), nil)
		if !brought.Success {
			t.Fatal(protocol.Deref(brought.Error))
		}
		return *brought.Path
	}
	pass := func(days int) {
		for range days {
			w.advance(24 * time.Hour)
			w.awaitArmed(daemon.FileCachePruneTimer)
		}
	}
	held := func(path string) bool {
		_, err := os.Stat(path)
		if err != nil && !errors.Is(err, os.ErrNotExist) {
			t.Fatal(err)
		}
		return err == nil
	}

	usedPath, unusedPath := bring(used), bring(unused)
	pass(6)
	if !held(usedPath) || !held(unusedPath) {
		t.Fatal("a file left the cache within 7 days of its use")
	}
	if again := bring(used); again != usedPath {
		t.Fatalf("the same version was brought again to %s, want %s", again, usedPath)
	}
	pass(2)
	if held(unusedPath) {
		t.Error("a file is still in the cache 8 days after its last use")
	}
	if !held(usedPath) {
		t.Error("a file left the cache 2 days after its last use")
	}
	pass(6)
	if held(usedPath) {
		t.Error("a file is still in the cache 8 days after its last use")
	}
}
