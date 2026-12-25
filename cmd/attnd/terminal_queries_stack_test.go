package main_test

import (
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func queryingShell(t *testing.T) (*testworld.Peer, string) {
	t.Helper()
	s := testworld.NewStack(t)
	s.Vars = append(s.Vars, "SHELL=/bin/bash")
	s.UseSharedHostBinary(testworld.SharedHostBinary(t))
	s.Start()
	app := s.App()
	return app, s.Spawn(app, fakeagent.Harness(protocol.SessionAgentShell), s.Path("shop"))
}

func TestAProgramReadsOneAnswerToEachQueryAndNoneThatAViewMade(t *testing.T) {
	t.Parallel()
	app, shell := queryingShell(t)
	app.TypeLine(shell, `stty -echo -icanon; printf '\033[2J\033[Hab\033[6n\033[>c\033[?6n\033[5n\033[6n\033[c\n%s\n' as""ked; IFS= read -r -d '!' heard; echo "heard=${heard//$'\033'/^}="`)
	app.AwaitScreen(shell, "asked")
	app.Type(shell, "\x1b[>1;0;0c\x1b[0n", "response")
	app.Type(shell, "!", "keyboard")
	app.AwaitScreen(shell, "heard=^[1;3R^[>1;0;0c^[?1;3;1R^[0n^[1;3R^[?1;2c=")
}

func TestAProgramThatAskedForItHearsWhenTheThemeTurnsLight(t *testing.T) {
	t.Parallel()
	app, shell := queryingShell(t)
	app.TypeLine(shell, `stty -echo -icanon; printf '\033[?2031h%s\n' as""ked; IFS= read -r -d n heard; echo "heard=${heard//$'\033'/^}="`)
	app.AwaitScreen(shell, "asked")
	app.Send(protocol.SetTerminalThemeMessage{Cmd: protocol.CmdSetTerminalTheme, Foreground: "#101010", Background: "#ffffff", Cursor: "#101010", AnsiPalette: []string{}})
	app.AwaitScreen(shell, "heard=^[?997;2=")
}
