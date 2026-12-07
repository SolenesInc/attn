//go:build realclaude

package main_test

import (
	"os"
	"os/exec"
	"path/filepath"
	"slices"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/claudemod"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/fakeclaudeapi"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

const outpostCompactAsked = "wrap up the checkout fix"

type realOutpostClaude struct {
	home, outpost *testworld.Stack
	pair          *testworld.OutpostPair
	model         *fakeclaudeapi.Model
	onOutpost     *testworld.Peer
	ptyExit       *testworld.Pause
	configDir     string
	session       string
	terminal      string
}

func newRealOutpostClaude(t *testing.T, willClose bool, vars ...string) *realOutpostClaude {
	t.Helper()
	claude, err := exec.LookPath("claude")
	if err != nil {
		t.Skip("claude is not on PATH")
	}
	model := fakeclaudeapi.Start(t)
	var configDir, work string
	var ptyExit *testworld.Pause
	home, outpost, pair := newOutpostModPair(t, func(_, outpost *testworld.Stack) {
		if willClose {
			ptyExit = outpost.PauseAt(pausepoint.PtyExitHandled)
		}
		work = outpost.Path("shop")
		configDir = filepath.Join(outpost.Dir, "toolhome", ".claude")
		writeClaudeConfig(t, claude, configDir, work)
		if err := os.WriteFile(filepath.Join(configDir, "settings.json"), []byte(`{"permissions":{"allow":["Bash(attn agent inbox)","Bash(attn agent close:*)","Bash(attn seed wait:*)"]}}`), 0o600); err != nil {
			t.Fatal(err)
		}
		outpost.Vars = append(outpost.Vars,
			"CLAUDE_CONFIG_DIR="+configDir,
			"ANTHROPIC_BASE_URL="+model.URL,
			"ANTHROPIC_API_KEY="+fakeclaudeapi.APIKey,
			"CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC=1",
			"DISABLE_AUTOUPDATER=1",
		)
		outpost.Vars = append(outpost.Vars, vars...)
	}, testworld.WithRealClaude(claude))
	c := &realOutpostClaude{home: home, outpost: outpost, pair: pair, model: model, onOutpost: outpost.App(), ptyExit: ptyExit, configDir: configDir}
	c.session = home.Spawn(pair.App, fakeagent.Claude, work, func(msg *protocol.SpawnSessionMessage) { msg.Host = &pair.Host })
	c.terminal = pair.App.Terminal(c.session)
	t.Cleanup(func() {
		if t.Failed() {
			t.Logf("worker screen:\n%s", home.Attn("agent", "peek", c.session).Stdout)
		}
	})
	outpost.AwaitTimer(claudemod.PollHoldTimer)
	return c
}

func (c *realOutpostClaude) mail(t *testing.T, to, text string) {
	t.Helper()
	if sent := c.home.Run(testworld.Invocation{Args: []string{"agent", "msg", to, text}, Session: outpostModSender}); sent.Code != 0 {
		t.Fatalf("attn agent msg exited %d: %s%s", sent.Code, sent.Stdout, sent.Stderr)
	}
}

func (c *realOutpostClaude) closesWith(t *testing.T, app *testworld.Peer, reason string) {
	t.Helper()
	closed := testworld.Await(app, protocol.EventSessionClosed, func(e protocol.WebSocketEvent) bool {
		return e.SessionLedgerEntry != nil && string(e.SessionLedgerEntry.ID) == c.session
	})
	if got := protocol.Deref(closed.SessionLedgerEntry.CloseReason); got != reason {
		t.Errorf("the session closed with reason %q, want %q", got, reason)
	}
}

func (c *realOutpostClaude) compactedAfter(t *testing.T, resultOf string) {
	t.Helper()
	c.ptyExit.Await()
	c.ptyExit.Release()
	terminal := protocol.TerminalID(c.terminal)
	gone := testworld.Request(c.onOutpost, protocol.AttachSessionMessage{Cmd: protocol.CmdAttachSession, ID: terminal}, protocol.EventAttachResult, func(r protocol.AttachResultMessage) bool { return r.ID == terminal })
	if gone.Success && protocol.Deref(gone.Running) {
		t.Fatalf("Claude's PTY still runs on the outpost after its close: %+v", gone)
	}
	entries := claudeTranscript(t, c.configDir)
	asked := slices.IndexFunc(entries, func(e claudeEntry) bool { return e.Type == "user" && strings.Contains(e.Text, resultOf) })
	if asked < 0 {
		t.Fatalf("Claude's transcript has no result with %q; entries: %+v", resultOf, entries)
	}
	boundary := slices.IndexFunc(entries, func(e claudeEntry) bool { return e.Type == "system" && e.Subtype == "compact_boundary" })
	if boundary < 0 || !entries[boundary].Timestamp.After(entries[asked].Timestamp) {
		t.Fatalf("Claude's transcript has no compact boundary after the close was asked at %s; entries: %+v", entries[asked].Timestamp, entries)
	}
}

func TestARealWaitingClaudeOnAnOutpostCompactsClosesAndResumesOnSeedMailWithItsConversation(t *testing.T) {
	t.Parallel()
	c := newRealOutpostClaude(t, true)
	app := c.pair.App
	var seed protocol.Seed
	c.outpost.Run(testworld.Invocation{Args: []string{"seed", "plant", "Merge the discount field", "--json"}, Terminal: c.terminal}).JSON(t, &seed)
	if tend := c.outpost.Run(testworld.Invocation{Args: []string{"seed", "tend", seed.ID}, Terminal: c.terminal}); tend.Code != 0 {
		t.Fatalf("seed tend exited %d: %s", tend.Code, tend.Stderr)
	}
	const note = "On approval: merge the pull request."
	const deadline = "2099-01-01T00:00:00Z"
	c.model.RunBashAfter(outpostCompactRing, "attn agent inbox")
	c.model.RunBashAfter(outpostCompactAsked, `attn seed wait `+seed.ID+` -m "`+note+`" --at `+deadline)

	c.mail(t, c.session, outpostCompactAsked)
	c.closesWith(t, app, "Waiting on "+seed.ID+" until "+deadline+": "+note)
	c.compactedAfter(t, seed.ID)
	if shown := showSeed(t, c.home, outpostModSender, seed.ID); !waitOpen(shown.Seed) {
		t.Fatalf("%s ended its wait when its tender closed", seed.ID)
	}

	mark, appMark := c.model.Mark(), len(app.Log())
	c.model.RunBashAfter(note, "attn agent inbox")
	c.mail(t, seed.ID, "the pull request is approved")
	if opening := c.model.AwaitPromptSince(t, mark, note); !strings.Contains(opening, fakeclaudeapi.CompactSummary) {
		t.Fatalf("the woken conversation's first request opens with %q, want Claude's compact summary", opening)
	}
	testworld.AwaitSince(app, appMark, protocol.EventGardenSeedsChanged, func(changed protocol.GardenSeedsChangedMessage) bool {
		return slices.ContainsFunc(changed.Seeds, func(s protocol.Seed) bool { return s.ID == seed.ID && waitEnded(s) })
	})
}
