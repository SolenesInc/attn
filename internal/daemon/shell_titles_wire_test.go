package daemon_test

import (
	"testing"

	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestAShellPublishesItsTitleToEveryReadAndKeepsDeliveringOutput(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app := w.App()
	caller := w.Spawn(app, fakeagent.Claude, w.Path("caller"))
	w.Launched(caller)
	cli := w.Client()
	shell := w.Spawn(app, shellHarness, w.Path("shop"))
	shellLabel := func(entries []protocol.SessionLedgerEntry) (string, bool) {
		for _, entry := range entries {
			if string(entry.ID) == shell {
				return entry.Label, true
			}
		}
		return "", false
	}
	listedName := func(want string) {
		t.Helper()
		r := terminalDo[protocol.TerminalListResult](t, cli, "terminal ls", protocol.SessionID(caller), map[string]any{"all": true})
		found := false
		for _, entry := range r.Terminals {
			if string(entry.SessionID) == shell {
				if entry.Name != want {
					t.Fatalf("listed shell name=%q, want %q", entry.Name, want)
				}
				found = true
			}
		}
		if !found {
			t.Fatalf("shell missing from terminal list: %+v", r.Terminals)
		}
		for _, all := range []bool{false, true} {
			if got, listed := shellLabel(ledger(t, cli, client.SessionListOptions{All: all}).Entries); !listed || got != want {
				t.Errorf("CLI ledger all=%v names the shell %q (listed %v), want %q", all, got, listed, want)
			}
			pageWS := ledgerListOverTheWebSocket(app, "live-shell-name", protocol.SessionListMessage{All: protocol.Ptr(all)})
			if !pageWS.Success || pageWS.Result == nil {
				t.Fatalf("app ledger all=%v: %+v", all, pageWS)
			}
			if got, listed := shellLabel(pageWS.Result.Entries); !listed || got != want {
				t.Errorf("app ledger all=%v names the shell %q (listed %v), want %q", all, got, listed, want)
			}
		}
		if got := showSession(t, cli, shell).Label; got != want {
			t.Errorf("CLI show name = %q, want %q", got, want)
		}
		shown := ledgerShowOverTheWebSocket(app, shell)
		if !shown.Success || shown.Entry == nil || shown.Entry.Label != want {
			t.Errorf("app show = %+v, want name %q", shown.Entry, want)
		}
	}
	testworld.AwaitSession(app, shell, func(s protocol.Session) bool { return protocol.Deref(s.Title) == "shop" })
	listedName("shop")
	app.TypeLine(shell, `printf '\033]0;shell prompt\007'; printf 'title output %s\n' delivered`)
	testworld.AwaitSession(app, shell, func(s protocol.Session) bool { return protocol.Deref(s.Title) == "shell prompt" })
	app.AwaitScreen(shell, "title output delivered")
	listedName("shell prompt")
	if err := cli.RenameSession(protocol.SessionID(shell), "my server"); err != nil {
		t.Fatal(err)
	}
	listedName("my server")
	if err := cli.RenameSession(protocol.SessionID(shell), ""); err != nil {
		t.Fatal(err)
	}
	listedName("shell prompt")
	if got := queriedSession(t, cli, shell).Label; got != "" {
		t.Errorf("reading the ledger fixed the automatic shell name: label=%q", got)
	}
}

func TestClosedShellsKeepTheirLastDisplayNameInHistory(t *testing.T) {
	w := newWorld(t)
	app := w.App()
	cli := w.Client()
	closedNames := make(map[string]string)
	for _, mode := range []string{"normal exit", "app close", "CLI close", "failed exit", "custom name"} {
		shell := w.Spawn(app, shellHarness, w.Path("shop"))
		testworld.AwaitSession(app, shell, func(s protocol.Session) bool { return protocol.Deref(s.Title) == "shop" })
		app.TypeLine(shell, `printf '\033]0;saved shell name\007'`)
		testworld.AwaitSession(app, shell, func(s protocol.Session) bool { return protocol.Deref(s.Title) == "saved shell name" })
		want := "saved shell name"
		switch mode {
		case "normal exit":
			app.TypeLine(shell, "exit 0")
		case "failed exit":
			app.TypeLine(shell, "exit 7")
			testworld.AwaitSession(app, shell, func(s protocol.Session) bool { return s.TerminalExit != nil && s.TerminalExit.Code == 7 })
			if got := protocol.Deref(queriedSession(t, cli, shell).Title); got != want {
				t.Errorf("failed shell title = %q, want %q", got, want)
			}
			fallthrough
		case "app close":
			if result := closeFromApp(app, shell); !result.Accepted {
				t.Fatalf("%s refused: %+v", mode, result)
			}
		case "custom name":
			want = "my server"
			if err := cli.RenameSession(protocol.SessionID(shell), want); err != nil {
				t.Fatal(err)
			}
			fallthrough
		case "CLI close":
			if err := cli.Unregister(protocol.SessionID(shell)); err != nil {
				t.Fatal(err)
			}
		}
		if got := awaitClosed(app, shell).Label; got != want {
			t.Errorf("%s closed name = %q, want %q", mode, got, want)
		}
		if err := cli.Unregister(protocol.SessionID(shell)); err != nil {
			t.Fatal(err)
		}
		closedNames[shell] = want
	}
	w.restart()
	cli = w.Client()
	for id, want := range closedNames {
		if got := showSession(t, cli, id).Label; got != want {
			t.Errorf("closed shell %s after restart = %q, want %q", id, got, want)
		}
	}
}
