package prompts

import (
	"io/fs"
	"strings"
	"testing"
	"unicode/utf8"
)

const (
	// Measured 2026-12-29 with Garden, Asks and every hint setting on:
	// terminal tools-mode = 11,825 chars, CLI-mode = 18,176 chars without shell hints;
	// chat tools-mode = 11,608 chars, CLI-mode = 17,969 chars without shell hints.
	// Tripwires catch unbudgeted launch growth paid on every session.
	maxLaunchToolsChars = 11900
	maxLaunchCLIChars   = 18250
)

func mustReadPromptPrefix(t *testing.T, path string) string {
	t.Helper()
	raw, err := fs.ReadFile(Files(), path)
	if err != nil {
		t.Fatal(err)
	}
	prefix, _, _ := strings.Cut(string(raw), "{{")
	text := strings.TrimSpace(prefix)
	if text == "" {
		t.Fatalf("%s is empty", path)
	}
	return text
}

func TestLaunchPromptFitsContextBudgetAndScopesTerminalGuidance(t *testing.T) {
	filePathsText := mustReadPromptPrefix(t, "content/everyone/session/file-paths.md")
	presentationText := mustReadPromptPrefix(t, "content/agents/chat/presentation.md")
	askVisualsChatText := mustReadPromptPrefix(t, "content/agents/ask/visuals-chat.md")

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
	for _, forbidden := range []string{presentationText, askVisualsChatText, "attn chat place", "chat_place"} {
		if strings.Contains(toolsText, forbidden) {
			t.Errorf("terminal tools-mode launch includes chat-only text %q", forbidden)
		}
	}

	hints := base.ShellHints()
	if strings.Contains(hints, "attn chat place") {
		t.Errorf("terminal CLI shell hints include chat-only attn chat place:\n%s", hints)
	}
	fixed := strings.Replace(base.Instructions(), hints, "", 1)
	if n := utf8.RuneCountInString(fixed); n > maxLaunchCLIChars {
		t.Errorf("CLI-mode session/launch without its shell hints is %d chars, over tripwire %d; cut launch text or update the measured receipt", n, maxLaunchCLIChars)
	}
	if strings.Contains(fixed, presentationText) || strings.Contains(fixed, askVisualsChatText) {
		t.Error("terminal CLI-mode launch includes chat-only guidance")
	}

	chat := tools
	chat.Chat = true
	chatText := chat.Instructions()
	if n := utf8.RuneCountInString(strings.Replace(chatText, chat.ShellHints(), "", 1)); n > maxLaunchToolsChars {
		t.Errorf("chat tools-mode session/launch without its shell hints is %d chars, over tripwire %d; cut launch text or update the measured receipt", n, maxLaunchToolsChars)
	}
	if strings.Contains(chatText, filePathsText) {
		t.Error("chat-session launch includes terminal-only everyone/session/file-paths.md")
	}
	if !strings.Contains(chatText, presentationText) || !strings.Contains(chatText, askVisualsChatText) {
		t.Error("chat tools-mode launch omits chat presentation or chat ask visuals")
	}

	chatCLI := base
	chatCLI.Chat = true
	chatCLIHints := chatCLI.ShellHints()
	chatCLIFixed := strings.Replace(chatCLI.Instructions(), chatCLIHints, "", 1)
	if n := utf8.RuneCountInString(chatCLIFixed); n > maxLaunchCLIChars {
		t.Errorf("chat CLI-mode session/launch without its shell hints is %d chars, over tripwire %d; cut launch text or update the measured receipt", n, maxLaunchCLIChars)
	}
	if !strings.Contains(chatCLIHints, "`attn chat place`") {
		t.Errorf("chat CLI shell hints with modules_enabled on omit attn chat place:\n%s", chatCLIHints)
	}
}
