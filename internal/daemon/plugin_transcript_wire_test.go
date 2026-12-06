package daemon_test

import (
	"testing"
)

func reportTranscript(driver *driverPeer, session, runID, path string) error {
	return driver.report("session.report_transcript_path", map[string]any{"session_id": session, "run_id": runID, "path": path})
}

func TestAPluginTranscriptReportIsAcceptedOnlyForItsOwnRunWithAnAbsolutePath(t *testing.T) {
	w := newWorld(t)
	app := w.App()
	driver := connectDriver(t, w, "attn-plug", "plug", map[string]bool{"state_reporting": true})
	awaitDriverAvailable(app, "plug")
	session, run := spawnDriven(w, app, driver, w.Path("shop"))
	path := w.Path("plug-session.jsonl")
	for _, refused := range []struct {
		name, session, run, path string
	}{
		{name: "for another run", session: session, run: "run-other", path: path},
		{name: "for an unknown session", session: "nobody", run: run.RunID, path: path},
		{name: "with a relative path", session: session, run: run.RunID, path: "sessions/s.jsonl"},
	} {
		if err := reportTranscript(driver, refused.session, refused.run, refused.path); err == nil {
			t.Errorf("a transcript report %s was accepted", refused.name)
		}
	}
	if err := reportTranscript(driver, run.SessionID, run.RunID, path); err != nil {
		t.Fatal(err)
	}
}
