package daemon_test

import (
	"context"
	"encoding/json"
	"strconv"
	"strings"
	"sync"
	"testing"
	"testing/synctest"

	"nhooyr.io/websocket"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestAStateChangeReachesAnAppWhoseQueueIsFullOfAnotherSessionsOutput(t *testing.T) {
	inBubbleWithAgents(t, func(t *testing.T, w *world) {
		app := w.App()
		noisy := w.bubbleClaude(t, app, "noisy")
		quiet := w.bubbleClaude(t, app, "quiet")
		app.TypeLine(quiet.id, "tidy the imports")
		testworld.AwaitSession(app, quiet.id, func(s protocol.Session) bool {
			return s.State == protocol.SessionStateWorking
		})

		ctx, cancel := context.WithTimeout(context.Background(), fakeagent.HangGuard)
		defer cancel()
		behind := transportDial(t, ctx, w)
		evictionHello(t, ctx, behind, "behind")
		attach, err := json.Marshal(protocol.AttachSessionMessage{Cmd: protocol.CmdAttachSession, ID: protocol.TerminalID(noisy.self)})
		if err != nil {
			t.Fatal(err)
		}
		if err := behind.Write(ctx, websocket.MessageText, attach); err != nil {
			t.Fatalf("attach the lagging app to %s: %v", noisy.id, err)
		}
		synctest.Wait()
		app.Send(protocol.PtyInputMessage{Cmd: protocol.CmdPtyInput, ID: protocol.TerminalID(noisy.self), Data: strings.Repeat("x", 1000)})
		synctest.Wait()

		quiet.reply("Which alias should stay? <!-- attn:state=waiting_input -->")

		var mu sync.Mutex
		var told, dropped bool
		go func() {
			for {
				_, data, err := behind.Read(context.Background())
				mu.Lock()
				if err != nil {
					dropped = true
					mu.Unlock()
					return
				}
				told = told || tellsState(data, quiet.id, protocol.SessionStateWaitingInput)
				mu.Unlock()
			}
		}()
		synctest.Wait()

		mu.Lock()
		defer mu.Unlock()
		switch {
		case !told && dropped:
			t.Fatalf("an app behind on %s's output was disconnected instead of told %s is waiting for input", noisy.id, quiet.id)
		case !told:
			t.Fatalf("an app still connected after catching up on %s's output was never told %s is waiting for input", noisy.id, quiet.id)
		}
	})
}

func TestAPromptTypedByAnAppBehindOnATerminalsOutputReachesTheAgent(t *testing.T) {
	inBubbleWithAgents(t, func(t *testing.T, w *world) {
		app := w.App()
		noisy := w.bubbleClaude(t, app, "noisy")
		quiet := w.bubbleClaude(t, app, "quiet")
		app.TypeLine(quiet.id, "tidy the imports")

		ctx, cancel := context.WithTimeout(context.Background(), fakeagent.HangGuard)
		defer cancel()
		behind := transportDial(t, ctx, w)
		evictionHello(t, ctx, behind, "behind")
		send := func(message any) {
			t.Helper()
			data, err := json.Marshal(message)
			if err != nil {
				t.Fatal(err)
			}
			if err := behind.Write(ctx, websocket.MessageText, data); err != nil {
				t.Fatalf("send %T from the lagging app: %v", message, err)
			}
			synctest.Wait()
		}
		send(protocol.AttachSessionMessage{Cmd: protocol.CmdAttachSession, ID: protocol.TerminalID(noisy.self)})
		app.Send(protocol.PtyInputMessage{Cmd: protocol.CmdPtyInput, ID: protocol.TerminalID(noisy.self), Data: strings.Repeat("x", 1000)})
		synctest.Wait()
		quiet.reply("Which alias should stay? <!-- attn:state=waiting_input -->")

		send(protocol.PtyInputMessage{Cmd: protocol.CmdPtyInput, ID: protocol.TerminalID(noisy.self), Data: "stop printing\r"})

		if noisy.promptsContaining("stop printing") != 1 {
			t.Fatalf("a prompt typed by an app behind on %s's output did not reach %s; it got %q", noisy.id, noisy.id, noisy.prompts())
		}
	})
}

func TestAnAppThatSendsAheadOfABusyDaemonStaysConnectedAndGetsEveryAnswer(t *testing.T) {
	inBubbleHeldAt(t, []string{pausepoint.DaemonInitialStateBuilt}, func(t *testing.T, w *world, held map[string]*testworld.Pause) {
		seed := plantSeedAs(t, w.Client(), "", "Read while the daemon is busy")
		ctx, cancel := context.WithTimeout(context.Background(), fakeagent.HangGuard)
		defer cancel()
		app := transportDial(t, ctx, w)
		evictionHello(t, ctx, app, "ahead-of-a-busy-daemon")
		busy := held[pausepoint.DaemonInitialStateBuilt]
		busy.Await()

		const reads = 300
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
		synctest.Wait()
		busy.Release()
		synctest.Wait()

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
