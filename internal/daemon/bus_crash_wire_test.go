package daemon_test

import (
	"testing"

	"github.com/victorarias/attn/internal/pausepoint"
)

func TestADocumentCommittedBeforeACrashStillReachesDurableConsumersOnRestart(t *testing.T) {
	inWorld(t, func(t *testing.T, w *world) {
		cli, app := w.Client(), w.App()
		defineRequests(t, cli, gateNS)
		w.settle()

		announce := w.PauseAt(pausepoint.BusAnnounce)
		answered := make(chan struct{})
		go func() {
			defer close(answered)
			_, _ = cli.DocPut(gateNS, requests, "a", `{"status":"open"}`, nil)
		}()
		announce.Await()
		committed := busStatus(t, app).Head
		w.stopMidWork()
		announce.Release()
		<-answered

		w.start()
		app = w.App()
		if kept := get(t, w.Client(), gateNS, "a"); kept.Document == nil || kept.Document.Body != `{"status":"open"}` {
			t.Fatalf("after the crash the committed document reads %+v", kept)
		}
		w.settle()
		if bells := consumer(t, busStatus(t, app), "garden-seed-bells"); bells.Cursor < committed {
			t.Errorf("after the restart %s reads at %d, short of the write committed at %d before the crash", bells.Name, bells.Cursor, committed)
		}
	})
}
