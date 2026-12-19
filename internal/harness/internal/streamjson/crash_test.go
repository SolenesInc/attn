package streamjson_test

import (
	"context"
	"encoding/json"
	"errors"
	"os"
	"os/exec"
	"syscall"
	"testing"

	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/sdkparity"
	"github.com/victorarias/attn/internal/sdkparity/corpus"
)

const clientEnv = "ATTN_STREAMJSON_TEST_CLIENT"

// client is what one daemon's life does with the world's chat: it brings the chat harness up and, when it delivers,
// picks the model and sends the prompt, then runs until the chat has read the agent's line Until, or with Finish,
// stops the idle agent and runs until the chat has read its exit.
type client struct {
	Root         string
	Instructions string
	Model        string
	Effort       string
	Deliver      string
	Until        int
	Finish       bool
}

func TestStreamJSONClientProcess(t *testing.T) {
	raw := os.Getenv(clientEnv)
	if raw == "" {
		t.Skip("runs only as the client process of this package's crash tests")
	}
	var c client
	if err := json.Unmarshal([]byte(raw), &c); err != nil {
		t.Fatal(err)
	}
	w := at(t, c.Root, c.Instructions)
	w.open()
	defer w.close()
	w.start()
	if c.Deliver != "" {
		if _, err := w.h.Model(context.Background(), session, c.Model, c.Effort); err != nil {
			t.Fatal(err)
		}
		w.deliver("input-1", c.Deliver, harness.VoiceUser)
	}
	w.until("the line the client runs to", "", func(j journalRead) bool { return j.written >= c.Until })
	if c.Finish {
		w.fireIdle()
		w.until("the agent exits", "", func(j journalRead) bool { return j.exited })
	}
}

// run runs a client process, and with crashAt set, holds it to dying at that crash point.
func (w *world) run(c client, crashAt string) {
	w.t.Helper()
	c.Root, c.Instructions = w.root, w.instructs
	raw, err := json.Marshal(c)
	if err != nil {
		w.t.Fatal(err)
	}
	cmd := exec.Command(os.Args[0], "-test.run=^TestStreamJSONClientProcess$", "-test.count=1")
	cmd.Env = append(os.Environ(), clientEnv+"="+string(raw))
	if crashAt != "" {
		cmd.Env = append(cmd.Env, "ATTN_CRASH_AT="+crashAt)
	}
	out, err := cmd.CombinedOutput()
	if crashAt == "" {
		if err != nil {
			w.t.Fatalf("client to line %d: %v\n%s", c.Until, err, out)
		}
		return
	}
	var exit *exec.ExitError
	if !errors.As(err, &exit) || exit.Sys().(syscall.WaitStatus).Signal() != syscall.SIGKILL {
		w.t.Fatalf("client crashing at %s: %v, want it killed there\n%s", crashAt, err, out)
	}
}

// TestACrashAroundTheBatchThatAnswersAToolAskSendsTheAnswerOnce kills the chat's daemon at each stream-json crash point
// of the commit that holds Claude's can_use_tool ask, and holds the restarted run to the reference: one answer, and
// the stdin, argv, env and lifecycle the recording has.
func TestACrashAroundTheBatchThatAnswersAToolAskSendsTheAnswerOnce(t *testing.T) {
	var e *corpus.Entry
	for _, c := range attnChatRecordings(t) {
		if c.Name == "attn-chat/tool-call" {
			e = &c
		}
	}
	if e == nil {
		t.Fatal("the corpus has no attn-chat/tool-call recording")
	}
	outs := outsOf(*e.Recording, 0)
	ask := nth(outs, "control_request/can_use_tool", 1)
	if ask < 0 {
		t.Fatal("attn-chat/tool-call never asks to use a tool")
	}
	first := optionsOf(t, e.Scenario.Queries[0])
	prompt := usersOf(*e.Recording, 0)[0].Message.Content
	for _, crash := range []struct {
		point string
		read  int
	}{{pausepoint.StreamJSONBatchCommitting, ask}, {pausepoint.StreamJSONBatchCommitted, ask + 1}} {
		point := crash.point
		t.Run(point, func(t *testing.T) {
			s := standFor(t, *e)
			s.gated = true
			w := newWorld(t, s, first.SystemPrompt.Append)
			w.release(ask)
			w.run(client{Model: first.Model, Effort: first.Effort, Deliver: prompt, Until: ask}, "")
			w.release(1)
			w.written(ask + 1)
			w.run(client{Until: len(outs)}, point)
			if read := w.read(w.head()).written; read != crash.read {
				t.Fatalf("the daemon died having committed %d of the agent's lines, want %d: the crash missed the ask's batch", read, crash.read)
			}
			w.release(len(outs) - ask - 1)
			w.run(client{Until: len(outs), Finish: true}, "")
			sdkparity.Compare(t, *e.Recording, w.played(e.Recording.Meta), sdkparity.ChatReplay)
		})
	}
}
