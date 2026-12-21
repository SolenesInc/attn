package prompts

import (
	"io/fs"
	"strings"
	"testing"
	"unicode/utf8"
)

const (
	// Measured 2026-12-21 with Garden, Asks, Modules, Surfaces, Artifacts on:
	// tools-mode launch = 11,487 chars; CLI-mode launch = 20,485 chars.
	// Tripwires catch unbudgeted launch growth paid on every session.
	maxLaunchToolsChars = 11500
	maxLaunchCLIChars   = 20500
)

func TestLaunchPromptFitsContextBudgetAndScopesTerminalGuidance(t *testing.T) {
	filePathsRaw, err := fs.ReadFile(Files(), "content/session/file-paths.md")
	if err != nil {
		t.Fatal(err)
	}
	filePathsText := strings.TrimSpace(string(filePathsRaw))
	if filePathsText == "" {
		t.Fatal("content/session/file-paths.md is empty")
	}

	base := Launch{
		Garden:    true,
		Asks:      true,
		Surfaces:  true,
		Modules:   true,
		Artifacts: true,
	}
	tools := base
	tools.AgentTools = true
	toolsText := tools.Instructions()
	if n := utf8.RuneCountInString(toolsText); n > maxLaunchToolsChars {
		t.Errorf("tools-mode session/launch is %d chars, over tripwire %d; cut launch text or update the measured receipt", n, maxLaunchToolsChars)
	}
	if !strings.Contains(toolsText, filePathsText) {
		t.Error("terminal tools-mode launch omits session/file-paths.md")
	}

	cliText := base.Instructions()
	if n := utf8.RuneCountInString(cliText); n > maxLaunchCLIChars {
		t.Errorf("CLI-mode session/launch is %d chars, over tripwire %d; cut launch text or update the measured receipt", n, maxLaunchCLIChars)
	}

	chat := tools
	chat.Chat = true
	chatText := chat.Instructions()
	if strings.Contains(chatText, filePathsText) {
		t.Error("chat-session launch includes terminal-only session/file-paths.md")
	}
}
