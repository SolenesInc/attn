package daemon_test

import (
	"context"
	"encoding/json"
	"strconv"
	"testing"

	"nhooyr.io/websocket"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestAnAppBehindOnATerminalsOutputStillReachesItsAgentAndIsToldOfAnotherSessionsStateChange(t *testing.T) {
	t.Setenv("ATTN_HARNESS_WS_WRITE_TIMEOUT", "1h")
	inWorldWithFakeTerminals(t, func(t *testing.T, w *world) {
		app := w.App()
		noisy := w.terminalClaude(t, app, "noisy")
		quiet := w.terminalClaude(t, app, "quiet")
		app.TypeLine(quiet.id, "tidy the imports")
		testworld.AwaitSession(app, quiet.id, func(s protocol.Session) bool {
			return s.State == protocol.SessionStateWorking
		})

		ctx, cancel := context.WithTimeout(context.Background(), fakeagent.HangGuard)
		defer cancel()
		behind := evictionStalledClient(t, w, "behind")
		attach, err := json.Marshal(protocol.AttachSessionMessage{Cmd: protocol.CmdAttachSession, ID: protocol.TerminalID(noisy.self)})
		if err != nil {
			t.Fatal(err)
		}
		if err := behind.Write(ctx, websocket.MessageText, attach); err != nil {
			t.Fatalf("attach the lagging app to %s: %v", noisy.id, err)
		}
		w.settle()
		for i := range 2*evictionFramesInFlight + 300 {
			screen := strconv.Itoa(i)
			if i < 2*evictionFramesInFlight {
				screen = evictionFrame
			}
			noisy.term.PaintScreen(screen)
			w.settle()
		}

		quiet.reply("Which alias should stay? <!-- attn:state=waiting_input -->")

		input, err := json.Marshal(protocol.PtyInputMessage{Cmd: protocol.CmdPtyInput, ID: protocol.TerminalID(noisy.self), Data: "stop printing\r"})
		if err != nil {
			t.Fatal(err)
		}
		if err := behind.Write(ctx, websocket.MessageText, input); err != nil {
			t.Fatalf("type into %s from the lagging app: %v", noisy.id, err)
		}
		noisy.awaitTaken(1, "the prompt that an app behind on its output typed")
		w.settle()
		if noisy.promptsContaining("stop printing") != 1 {
			t.Fatalf("a prompt typed by an app behind on %s's output did not reach %s; it got %q", noisy.id, noisy.id, noisy.prompts())
		}

		for told := false; !told; {
			_, data, err := behind.Read(ctx)
			if err != nil {
				t.Fatalf("an app behind on %s's output was never told %s is waiting for input: %v", noisy.id, quiet.id, err)
			}
			told = tellsState(data, quiet.id, protocol.SessionStateWaitingInput)
		}
	})
}

func TestAnAppThatSendsAheadOfABusyDaemonStaysConnectedAndGetsEveryAnswer(t *testing.T) {
	t.Setenv("ATTN_HARNESS_WS_WRITE_TIMEOUT", "1h")
	inWorldHeldAt(t, []string{pausepoint.DaemonInitialStateBuilt}, func(t *testing.T, w *world, held map[string]*testworld.Pause) {
		cli := w.Client()
		seed := plantSeedAs(t, cli, "", "Read while the daemon is busy")
		if _, err := editSeedBody(t, cli, seed, evictionFrame); err != nil {
			t.Fatal(err)
		}
		ctx, cancel := context.WithTimeout(context.Background(), fakeagent.HangGuard)
		defer cancel()
		app := evictionStalledClient(t, w, "ahead-of-a-busy-daemon")
		busy := held[pausepoint.DaemonInitialStateBuilt]
		busy.Await()
		commandsWait := w.PassesOf(pausepoint.ClientCommandAwaitsRoom)

		const reads = 400
		sent := make(chan error, 1)
		go func() {
			for i := range reads {
				read, err := json.Marshal(protocol.SeedDocumentGetMessage{Cmd: protocol.CmdSeedDocumentGet, SeedID: seed, RequestID: strconv.Itoa(i)})
				if err == nil {
					err = app.Write(ctx, websocket.MessageText, read)
				}
				if err != nil {
					sent <- err
					return
				}
			}
			sent <- nil
		}()
		w.settle()
		busy.Release()
		awaitPass(t, commandsWait)

		answered := map[string]bool{}
		for len(answered) < reads {
			_, data, err := app.Read(ctx)
			if err != nil {
				t.Fatalf("the daemon dropped an app that sent %d seed reads while it was busy, after answering %d of them: %v", reads, len(answered), err)
			}
			var result protocol.SeedDocumentGetResultMessage
			if json.Unmarshal(data, &result) == nil && result.Event == protocol.EventSeedDocumentGetResult {
				answered[result.RequestID] = true
			}
		}
		if err := <-sent; err != nil {
			t.Fatalf("send the seed reads: %v", err)
		}
	})
}

func tellsState(data []byte, id string, state protocol.SessionState) bool {
	var carrier struct {
		Session  *protocol.Session  `json:"session"`
		Sessions []protocol.Session `json:"sessions"`
	}
	if json.Unmarshal(data, &carrier) != nil {
		return false
	}
	if carrier.Session != nil {
		carrier.Sessions = append(carrier.Sessions, *carrier.Session)
	}
	for _, s := range carrier.Sessions {
		if string(s.ID) == id && s.State == state {
			return true
		}
	}
	return false
}
