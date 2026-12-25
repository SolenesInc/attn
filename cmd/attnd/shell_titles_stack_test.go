package main_test

import (
	"os"
	"path/filepath"
	"syscall"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestShellTitlesFollowProgramsFoldersNamesAndDaemonRestart(t *testing.T) {
	t.Parallel()
	s := testworld.NewStack(t)
	if err := os.MkdirAll(s.Path("zsh-config"), 0700); err != nil {
		t.Fatal(err)
	}
	if err := os.MkdirAll(s.Path("warehouse"), 0700); err != nil {
		t.Fatal(err)
	}
	s.Vars = append(s.Vars, "SHELL=/bin/zsh", "ZDOTDIR="+s.Path("zsh-config"))
	s.Start()
	app := s.App()
	shell := s.Spawn(app, fakeagent.Harness(protocol.SessionAgentShell), s.Path("shop"))
	await := func(title string) protocol.Session {
		return testworld.AwaitSession(app, shell, func(x protocol.Session) bool { return protocol.Deref(x.Title) == title })
	}
	first := await("shop")
	if first.Label != "" {
		t.Fatalf("new shell name=%q, want unnamed", first.Label)
	}
	release := filepath.Join(s.Dir, "release")
	if err := syscall.Mkfifo(release, 0600); err != nil {
		t.Fatal(err)
	}
	app.TypeLine(shell, `sh -c 'printf "\033]0;building the shop\007"; cat `+release+`'`)
	await("building the shop")
	s.Stop()
	s.Start()
	app = s.App()
	recovered := initialSession(t, app, shell)
	if protocol.Deref(recovered.Title) != "building the shop" {
		t.Fatalf("restarted title=%q", protocol.Deref(recovered.Title))
	}
	if got := s.Attn("session", "rename", "my server", "--session", shell); got.Code != 0 {
		t.Fatal(got.Stderr)
	}
	testworld.AwaitSession(app, shell, func(x protocol.Session) bool {
		return x.Label == "my server" && protocol.Deref(x.Title) == "building the shop"
	})
	if got := s.Attn("session", "rename", "", "--session", shell); got.Code != 0 {
		t.Fatal(got.Stderr)
	}
	testworld.AwaitSession(app, shell, func(x protocol.Session) bool { return x.Label == "" && protocol.Deref(x.Title) == "building the shop" })
	if err := os.WriteFile(release, []byte("done\n"), 0600); err != nil {
		t.Fatal(err)
	}
	await("shop")
	app.TypeLine(shell, "cd "+s.Path("warehouse"))
	await("warehouse")
}

func TestAClosedShellIsListedByTheTitleItsProgramSet(t *testing.T) {
	t.Parallel()
	s := testworld.NewStack(t)
	s.Start()
	app := s.App()
	shell := s.Spawn(app, fakeagent.Harness(protocol.SessionAgentShell), s.Path("shop"))
	app.TypeLine(shell, `printf '\033]0;%s the shop\007' building; cat`)
	testworld.AwaitSession(app, shell, func(x protocol.Session) bool { return protocol.Deref(x.Title) == "building the shop" })
	app.Send(protocol.UnregisterMessage{Cmd: protocol.CmdUnregister, ID: protocol.SessionID(shell)})
	closed := testworld.Await(app, protocol.EventSessionClosed, func(e protocol.WebSocketEvent) bool {
		return e.SessionLedgerEntry != nil && string(e.SessionLedgerEntry.ID) == shell
	})
	if got := closed.SessionLedgerEntry.Label; got != "building the shop" {
		t.Fatalf("the closed shell is listed as %q, want the title its program set", got)
	}
}
