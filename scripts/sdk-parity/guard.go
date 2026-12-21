package main

import (
	"errors"
	"fmt"
	"os/exec"
	"strings"

	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/harness/builtinfacts"
	"github.com/victorarias/attn/internal/setting"
)

const claudeHarness = "claude"

// guardCommand prints the newest SDK release on npm and the version and path of the executable
// claude_chat_executable resolves to, so the release automation starts a run only when one of them moves, and checks
// the CLI chats run (F4). An executable it cannot run prints as unknown with the reason, so a new release still starts
// a run.
func guardCommand(args []string) error {
	if len(args) > 0 {
		return errors.New("usage: sdk-parity guard")
	}
	latest, err := packageMeta(sdkPackage, "latest")
	if err != nil {
		return err
	}
	fmt.Printf("sdk %s cli %s\n", latest.Version, chatCLI())
	return nil
}

func chatCLI() string {
	exe, err := chatExecutable()
	if err != nil {
		return "unknown: " + err.Error()
	}
	version, err := isolatedVersion(exe)
	if err != nil {
		return "unknown: " + err.Error()
	}
	return version + " " + exe
}

// chatExecutable asks attn for claude_chat_executable and resolves it in the daemon's order (machineExecutableOf):
// the setting, then the adapter's environment variable, then its default on PATH.
func chatExecutable() (string, error) {
	configured, err := exec.Command("attn", "settings", "get", setting.ChatExecutable.For(claudeHarness).Key).Output()
	if err != nil {
		return "", fmt.Errorf("attn settings get: %w", err)
	}
	facts, ok := builtinfacts.Adapter(claudeHarness, harness.Chat)
	if !ok {
		return "", errors.New("attn has no Claude chat adapter")
	}
	exe := facts.Executable
	return exec.LookPath(harness.ResolveExecutable(exe.Env, strings.TrimSpace(string(configured)), exe.Default))
}
