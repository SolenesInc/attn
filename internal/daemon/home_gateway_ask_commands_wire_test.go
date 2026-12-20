package daemon_test

import (
	"fmt"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/protocol/homegateway"
)

func (p *testPhone) runCommand(askID string, index, cols, rows int) homegateway.HomeGatewayAskCommandOpenResult {
	p.t.Helper()
	request := fmt.Sprintf("run-%s-%d-%d", askID, index, cols)
	p.send(homegateway.HomeGatewayAskCommandOpen{Cmd: "ask_command_open", RequestID: request, AskID: askID, Index: index, Cols: cols, Rows: rows})
	var result homegateway.HomeGatewayAskCommandOpenResult
	p.next("ask_command_open_result", &result)
	if result.RequestID != request || result.AskID != askID || result.Index != index {
		p.t.Fatalf("ask_command_open_result %+v does not answer request %s for block %d of ask %s", result, request, index, askID)
	}
	return result
}

func TestAPhoneRunsAnAsksBlockAtItsOwnSizeWhileTheAppShowsItsShellSeesHowItEndedAndRunningItAgainShowsTheSameShell(t *testing.T) {
	inProcess(t, needsPhoneStream)
	w := newWorld(t, fakeagent.Claude)
	app, cli := w.App(), w.Client()
	setSetting(t, app, "phone_access_enabled", "true")
	setSetting(t, app, "asks_enabled", "true")
	home := app.SelectedProfile()
	side := createProfile(app, "Side")
	asker := w.Spawn(app, fakeagent.Claude, w.Path("shop"))
	w.Launched(asker)
	asked, err := cli.AskOpen(protocol.SessionID(asker), "", fmt.Sprintf("Check the size.\n\n~~~sh home:%s shell=bash report=tail\necho \"size $(stty size)\"; sh -c 'exit 2'\n~~~\n", w.Path("shop")), "", w.Path("shop"))
	if err != nil {
		t.Fatalf("ask: %v", err)
	}

	phone := connectPhone(t, w, "phone", home)
	phone.welcomed()
	block := phone.showsAsks(func(asks []homegateway.HomeGatewayAsk) bool {
		return len(asks) == 1 && len(asks[0].CommandBlocks) == 1
	})[0].CommandBlocks[0]
	if block.Index != 1 || block.Machine == "" || block.Path != w.Path("shop") || protocol.Deref(block.Shell) != "bash" || !protocol.Deref(block.Tail) || len(block.Runs) != 0 {
		t.Fatalf("the phone shows block %+v; want block 1 in bash in the shop on this machine, reporting its last lines, not run yet", block)
	}

	opened := phone.runCommand(asked.ID, 1, 61, 19)
	if opened.Error != nil || protocol.Deref(opened.TerminalID) == "" || protocol.Deref(opened.Shown) || protocol.Deref(opened.Path) != w.Path("shop") || protocol.Deref(opened.Machine) != block.Machine {
		t.Fatalf("running block 1 answered %+v; want a new shell's terminal in the shop", opened)
	}
	terminal := protocol.Deref(opened.TerminalID)
	app.AwaitTerminalScreen(terminal, "")
	app.Send(protocol.PtyResizeMessage{Cmd: protocol.CmdPtyResize, ID: protocol.TerminalID(terminal), Cols: 90, Rows: 30})
	app.AwaitTerminalScreen(terminal, "size ")
	run := phone.showsAsks(func(asks []homegateway.HomeGatewayAsk) bool {
		runs := asks[0].CommandBlocks[0].Runs
		return len(runs) == 1 && runs[0].State != homegateway.HomeGatewayAskCommandRunStateRunning
	})[0].CommandBlocks[0].Runs[0]
	if run.Run != 1 || run.State != homegateway.HomeGatewayAskCommandRunStateEnded || protocol.Deref(run.ExitCode) != 2 || run.DurationMs == nil || run.Machine != block.Machine {
		t.Errorf("the phone shows run %+v; want run 1 ended with exit 2 and a duration", run)
	}

	again := phone.runCommand(asked.ID, 1, 61, 19)
	if !protocol.Deref(again.Shown) || protocol.Deref(again.TerminalID) != terminal {
		t.Errorf("running block 1 again while its shell is open answered %+v; want that shell's terminal %s, shown, and no run", again, terminal)
	}
	shell := phone.attach(terminal, 61, 19, 1<<20)
	if kind := shell.read(); kind != "screen" || shell.cols != 61 || shell.rows != 19 {
		t.Fatalf("the phone opened its block's shell and first got a %s of %d columns by %d rows; want a screen of the 61 by 19 it ran the block at, whatever size the app that also shows the shell asked for", kind, shell.cols, shell.rows)
	}
	shell.awaitShown("size 19 61")

	sidePhone := connectPhone(t, w, "side-phone", side.ID)
	sidePhone.welcomed()
	if refused := sidePhone.runCommand(asked.ID, 1, 61, 19); refused.Error == nil || refused.TerminalID != nil {
		t.Errorf("a phone of another profile ran block 1 and got %+v; want a refusal", refused)
	}
	if runs := phone.showsAsks(func([]homegateway.HomeGatewayAsk) bool { return true })[0].CommandBlocks[0].Runs; len(runs) != 1 {
		t.Errorf("the phone shows runs %+v after the shell was shown again and another profile was refused; want only run 1", runs)
	}
}
