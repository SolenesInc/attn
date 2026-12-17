package daemon_test

import (
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func chromiumEngine(app *testworld.Peer, match func(string) bool) string {
	app.T.Helper()
	if state, _ := app.Initial.Settings["browser_chromium_engine"].(string); match(state) {
		return state
	}
	updated := testworld.Await(app, protocol.EventSettingsUpdated, func(m protocol.SettingsUpdatedMessage) bool {
		state, _ := m.Settings["browser_chromium_engine"].(string)
		return match(state)
	})
	state, _ := updated.Settings["browser_chromium_engine"].(string)
	return state
}

func failedOnItsDigest(state string) bool {
	return strings.HasPrefix(state, "failed: ") && strings.Contains(state, "digest")
}

func isReady(state string) bool { return state == "ready" }

func programsHolds(t *testing.T, w *world) []string {
	t.Helper()
	entries, err := os.ReadDir(filepath.Join(w.Dir, "programs"))
	if err != nil && !os.IsNotExist(err) {
		t.Fatal(err)
	}
	var names []string
	for _, entry := range entries {
		names = append(names, entry.Name())
	}
	return names
}

func TestTurningChromiumOnDownloadsThePinnedEngineOnceAndNeverPlacesOneThatFailsItsDigest(t *testing.T) {
	w := &world{World: prepareWorld(t)}
	engine := w.ServeChromiumEngine()
	w.start()
	app := w.App()
	framework := filepath.Join(w.Dir, "programs", "chromium", testworld.ChromiumFrameworkFile)

	engine.Corrupt()
	setSetting(t, app, "browser_chromium_enabled", "true")
	chromiumEngine(app, failedOnItsDigest)
	if held := programsHolds(t, w); len(held) != 0 {
		t.Fatalf("a download that fails its digest left %v in programs; want nothing", held)
	}

	setSetting(t, app, "browser_chromium_enabled", "false")
	setSetting(t, app, "browser_chromium_enabled", "true")
	chromiumEngine(app, isReady)
	if got, err := os.ReadFile(framework); err != nil || string(got) != "engine" {
		t.Fatalf("the engine's framework reads %q, %v; want the archive's", got, err)
	}
	if held := programsHolds(t, w); len(held) != 1 || held[0] != "chromium" {
		t.Fatalf("programs holds %v after the download; want only chromium", held)
	}

	engine.Hold()
	setSetting(t, app, "browser_chromium_enabled", "false")
	setSetting(t, app, "browser_chromium_enabled", "true")
	mark := app.EventCount()
	app.Send(protocol.GetSettingsMessage{Cmd: protocol.CmdGetSettings})
	current := testworld.AwaitSince(app, mark, protocol.EventSettingsUpdated, func(protocol.SettingsUpdatedMessage) bool { return true })
	if state := current.Settings["browser_chromium_engine"]; state != "ready" {
		t.Fatalf("turning Chromium on again with the pinned engine in place shows %v; want ready, with nothing downloading", state)
	}
	engine.Release()
	w.restart()
	chromiumEngine(w.App(), isReady)
	if asked := engine.Requests(); asked != 2 {
		t.Fatalf("attn asked for the engine %d times; want 2, the corrupt download and the one it placed", asked)
	}

	engine.Publish("2.0.0")
	engine.Corrupt()
	w.restart()
	chromiumEngine(w.App(), failedOnItsDigest)
	if got, err := os.ReadFile(framework); err != nil || string(got) != "engine" {
		t.Fatalf("after a newer pin failed its digest, the engine's framework reads %q, %v; want the engine before it", got, err)
	}

	w.restart()
	chromiumEngine(w.App(), isReady)
	if asked := engine.Requests(); asked != 4 {
		t.Fatalf("attn asked for the engine %d times; want 4, with the newer pin downloaded once more", asked)
	}
}
