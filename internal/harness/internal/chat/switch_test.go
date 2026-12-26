package chat

import (
	"context"
	"errors"
	"io"
	"os"
	"path/filepath"
	"strings"
	"syscall"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/chatlog"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/harness/internal/chatdef"
	"github.com/victorarias/attn/internal/harnesshost"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/procreap"
	"github.com/victorarias/attn/internal/ptyhost"
	"github.com/victorarias/attn/internal/ptyhost/ptyhosttest"
	"github.com/victorarias/attn/internal/stepclock"
)

type endsAt struct {
	point string
	end   func()
}

func (e endsAt) Hold(name string, _ error) {
	if name == e.point {
		e.end()
	}
}

func (e endsAt) Armed() []string { return []string{e.point} }

func TestAnAgentThatAnotherHarnessLeftRunningEndsWhenTheCallThatTakesItsChatHasRunOutOfTime(t *testing.T) {
	bin := os.Getenv("ATTN_TEST_PTY_HOST")
	if bin == "" {
		t.Fatal("ATTN_TEST_PTY_HOST is unset: run this test through scripts/test-go.sh")
	}
	for _, tc := range []struct {
		name         string
		attnStopsToo bool
	}{
		{name: "while attn runs"},
		{name: "as attn stops, which leaves the agent and its journal", attnStopsToo: true},
	} {
		t.Run(tc.name, func(t *testing.T) {
			dir := ptyhosttest.Root(t, "left")
			log, err := chatlog.Open(filepath.Join(dir, "chatlog.db"))
			if err != nil {
				t.Fatal(err)
			}
			t.Cleanup(func() { log.Close() })
			dataRoot := filepath.Join(dir, "data")
			hosts := harnesshost.New(harnesshost.Config{DataRoot: dataRoot, DaemonInstanceID: "test", Artifact: ptyhost.Artifact{ID: "test", Path: bin}})
			t.Cleanup(func() {
				hosts.Close()
				for _, r := range harnesshost.ReapDataDir(dataRoot) {
					if r.Outcome != procreap.ReapTerminated && r.Outcome != procreap.ReapAlreadyGone {
						t.Errorf("harness host %s (pid %d) %s: %v", r.ID, r.PID, r.Outcome, r.Err)
					}
				}
			})

			lives := filepath.Join(dir, "lives")
			if err := syscall.Mkfifo(lives, 0o600); err != nil {
				t.Fatal(err)
			}
			ctx := context.Background()
			host, pid, err := hosts.Start(ctx, harnesshost.Agent{ID: "a-left", Argv: []string{"/bin/sh", "-c", "exec sleep 3600 > '" + lives + "'"}, Cwd: dir})
			if err != nil {
				t.Fatal(err)
			}
			open, err := os.Open(lives)
			if err != nil {
				t.Fatal(err)
			}
			t.Cleanup(func() { open.Close() })

			left := Agent{Host: host, ID: "a-left"}
			cl := log.Chat("s-left")
			if _, held, err := cl.Hold(ctx, "other"); err != nil || !held {
				t.Fatalf("Hold = (%v, %v), want held", held, err)
			}
			if _, err := cl.Commit(ctx, chatlog.Batch{Journal: &chatlog.Mark{Host: left.Journal()}, Leaving: &harness.Choice{Harness: "test-acp"}}); err != nil {
				t.Fatal(err)
			}

			watch, err := host.Watch(ctx, left.ID)
			if err != nil {
				t.Fatal(err)
			}
			t.Cleanup(watch.Close)
			journal, err := os.Open(harnesshost.JournalPath(host.AgentDir(left.ID)))
			if err != nil {
				t.Fatal(err)
			}
			t.Cleanup(func() { journal.Close() })

			life, stopAttn := context.WithCancel(ctx)
			t.Cleanup(stopAttn)
			call, runOut := context.WithCancel(ctx)
			t.Cleanup(runOut)
			restore, err := pausepoint.InProcess(endsAt{pausepoint.ChatSwitchHeld, func() {
				runOut()
				if tc.attnStopsToo {
					stopAttn()
				}
			}})
			if err != nil {
				t.Fatal(err)
			}
			t.Cleanup(restore)
			h := New(chatdef.Definition{
				Protocol: chatdef.ACP,
				Harness:  harness.Harness{ID: "test-acp", DisplayName: "Test ACP"},
			}, &stubHost{clock: stepclock.New(), life: stubLife{ctx: life}, events: &stubEvents{}, dir: dir}, Deps{
				Hosts: func() (*harnesshost.Hosts, error) { return hosts, nil },
				Log:   func() (*chatlog.Log, error) { return log, nil },
			}, func(*Chat) Mapper { return &stubMapper{} })
			c, err := h.chat("s-left")
			if err != nil {
				t.Fatal(err)
			}
			_ = c.claim(call)
			if call.Err() == nil {
				t.Fatal("the chat was never taken")
			}

			if tc.attnStopsToo {
				_, err = os.Stat(host.AgentDir(left.ID))
				if err != nil || !procreap.ProcessAlive(pid) {
					t.Fatalf("the agent lives = %v and its journal's folder gives %v, want both there", procreap.ProcessAlive(pid), err)
				}
				return
			}
			if err := open.SetReadDeadline(time.Now().Add(fakeagent.HangGuard)); err != nil {
				t.Fatal(err)
			}
			if _, err := io.Copy(&strings.Builder{}, open); err != nil {
				t.Fatalf("the agent that the other harness left still runs: %v", err)
			}
			var said strings.Builder
			hung := time.After(fakeagent.HangGuard)
			for {
				if _, err := io.Copy(&said, journal); err != nil {
					t.Fatal(err)
				}
				_, err := os.Stat(host.AgentDir(left.ID))
				if strings.Contains(said.String(), "\nx ") && errors.Is(err, os.ErrNotExist) {
					break
				}
				select {
				case <-watch.Wake:
				case <-watch.Lost:
					t.Fatal("the harness host went away before the folder of the agent that ended did")
				case <-hung:
					t.Fatalf("the folder of the agent that ended is still there; its journal: %q", said.String())
				}
			}
		})
	}
}
