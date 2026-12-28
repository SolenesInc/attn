package prompts

import (
	"io/fs"
	"strings"
	"testing"
	"unicode/utf8"
)

const (
	// Measured 2026-12-27 with Garden, Asks and every hint setting on:
	// tools-mode launch = 11,826 chars; CLI-mode launch = 18,177 chars without its shell hints.
	// Tripwires catch unbudgeted launch growth paid on every session.
	maxLaunchToolsChars = 11900
	maxLaunchCLIChars   = 18250
)

func TestLaunchPromptFitsContextBudgetAndScopesTerminalGuidance(t *testing.T) {
	filePathsRaw, err := fs.ReadFile(Files(), "content/everyone/session/file-paths.md")
	if err != nil {
		t.Fatal(err)
	}
	filePathsText := strings.TrimSpace(string(filePathsRaw))
	if filePathsText == "" {
		t.Fatal("content/everyone/session/file-paths.md is empty")
	}

	base := Launch{
		Garden:   true,
		Asks:     true,
		Settings: HintSettings(),
	}
	tools := base
	tools.AgentTools = true
	toolsText := tools.Instructions()
	if n := utf8.RuneCountInString(strings.Replace(toolsText, tools.ShellHints(), "", 1)); n > maxLaunchToolsChars {
		t.Errorf("tools-mode session/launch without its shell hints is %d chars, over tripwire %d; cut launch text or update the measured receipt", n, maxLaunchToolsChars)
	}
	if !strings.Contains(toolsText, filePathsText) {
		t.Error("terminal tools-mode launch omits everyone/session/file-paths.md")
	}

	hints := base.ShellHints()
	fixed := strings.Replace(base.Instructions(), hints, "", 1)
	if n := utf8.RuneCountInString(fixed); n > maxLaunchCLIChars {
		t.Errorf("CLI-mode session/launch without its shell hints is %d chars, over tripwire %d; cut launch text or update the measured receipt", n, maxLaunchCLIChars)
	}

	chat := tools
	chat.Chat = true
	chatText := chat.Instructions()
	if strings.Contains(chatText, filePathsText) {
		t.Error("chat-session launch includes terminal-only everyone/session/file-paths.md")
	}
}
