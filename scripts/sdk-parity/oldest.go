package main

import (
	"encoding/json"
	"errors"
	"flag"
	"fmt"
	"os/exec"
	"path/filepath"
	"strings"
	"time"

	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/harness/builtinfacts"
	"github.com/victorarias/attn/internal/sdkparity"
	"github.com/victorarias/attn/internal/setting"
	"golang.org/x/mod/semver"
)

const claudeHarness = "claude"

// oldestSDKCommand asks a CLI for the oldest SDK it serves, with get_binary_version, which the SDK never sends, and
// fails when the pin is below it.
func oldestSDKCommand(args []string) error {
	flags := flag.NewFlagSet("oldest-sdk", flag.ContinueOnError)
	cliPath := flags.String("cli", "", "ask this claude in place of the pinned CLI")
	if err := flags.Parse(args); err != nil {
		return err
	}
	if flags.NArg() > 0 {
		return errors.New("usage: sdk-parity oldest-sdk [--cli path]")
	}
	p, err := readPin()
	if err != nil {
		return err
	}
	var f fetched
	var versionDir string
	cli := ""
	if *cliPath != "" {
		v, err := isolatedVersion(*cliPath)
		if err != nil {
			return err
		}
		f = fetched{CLI: v}
		cli = "CLI " + f.CLI + " at " + *cliPath
	} else {
		f, versionDir, err = requireFetched(p)
		if err != nil {
			return err
		}
		cli = "CLI " + f.CLI
	}
	answer, err := binaryVersion(f, versionDir, *cliPath)
	if err != nil {
		return err
	}
	if answer.OldestDesktopSDK == "" {
		return fmt.Errorf("%s answered get_binary_version with no oldestDesktopSdk", cli)
	}
	if semver.Compare("v"+p.SDK, "v"+answer.OldestDesktopSDK) < 0 {
		return fmt.Errorf("%s serves SDKs from %s, and the pin, SDK %s, is below it", cli, answer.OldestDesktopSDK, p.SDK)
	}
	fmt.Printf("%s serves SDKs from %s; the pin, SDK %s, is not below it\n", cli, answer.OldestDesktopSDK, p.SDK)
	return nil
}

type installedCLIVersion struct {
	Path             string
	CLI              string
	OldestDesktopSDK string
}

// installedOldestSDK asks the machine's installed Claude Code (resolved in attn's order: claude_chat_executable
// setting, ATTN_CLAUDE_CHAT_EXECUTABLE, or PATH) for get_binary_version without downloading a cached CLI.
func installedOldestSDK() (installedCLIVersion, error) {
	exe, err := chatExecutable()
	if err != nil {
		return installedCLIVersion{}, err
	}
	v, err := isolatedVersion(exe)
	if err != nil {
		return installedCLIVersion{}, fmt.Errorf("%s: %w", exe, err)
	}
	answer, err := binaryVersion(fetched{CLI: v}, "", exe)
	if err != nil {
		return installedCLIVersion{}, fmt.Errorf("%s (%s): %w", exe, v, err)
	}
	if answer.OldestDesktopSDK == "" {
		return installedCLIVersion{}, fmt.Errorf("CLI %s at %s answered get_binary_version with no oldestDesktopSdk", v, exe)
	}
	return installedCLIVersion{Path: exe, CLI: v, OldestDesktopSDK: answer.OldestDesktopSDK}, nil
}

// chatExecutable resolves claude_chat_executable in the daemon's order: the attn setting (when attn is reachable),
// then ATTN_CLAUDE_CHAT_EXECUTABLE, then the chat adapter's default on PATH.
func chatExecutable() (string, error) {
	configured := ""
	if out, err := exec.Command("attn", "settings", "get", setting.ChatExecutable.For(claudeHarness).Key).Output(); err == nil {
		configured = strings.TrimSpace(string(out))
	}
	facts, ok := builtinfacts.Adapter(claudeHarness, harness.Chat)
	if !ok {
		return "", errors.New("attn has no Claude chat adapter")
	}
	exe := facts.Executable
	return exec.LookPath(harness.ResolveExecutable(exe.Env, configured, exe.Default))
}

type binaryVersionAnswer struct {
	Version          string `json:"version"`
	OldestDesktopSDK string `json:"oldestDesktopSdk"`
}

const binaryVersionRequest = "oldest-sdk-1"

func binaryVersion(f fetched, versionDir, cli string) (binaryVersionAnswer, error) {
	spec := fixtureSpec{Send: []json.RawMessage{json.RawMessage(`{"type":"control_request","request_id":"` + binaryVersionRequest + `","request":{"subtype":"get_binary_version"}}`)}}
	spawn := sdkparity.Spawn{Argv: []string{"--output-format", "stream-json", "--verbose", "--input-format", "stream-json"}, Cwd: "<root>/work"}
	initialize := json.RawMessage(`{"request_id":"oldest-sdk-0","type":"control_request","request":{"subtype":"initialize"}}`)
	root := filepath.Join(runsDir(), "oldest-sdk-"+time.Now().Format("20060102-150405"))
	rec, _, refused, err := runFixture(spec, spawn, initialize, f, versionDir, cli, root)
	if err != nil {
		return binaryVersionAnswer{}, err
	}
	if len(refused) > 0 {
		return binaryVersionAnswer{}, fmt.Errorf("the CLI tried to reach %v; see %s", refused, filepath.Join(root, "refused-hosts.log"))
	}
	for _, line := range rec.Lines(sdkparity.DirOut) {
		var frame struct {
			Response struct {
				RequestID string              `json:"request_id"`
				Response  binaryVersionAnswer `json:"response"`
			} `json:"response"`
		}
		if sdkparity.FrameKind(line) == "control_response/success" && json.Unmarshal(line, &frame) == nil && frame.Response.RequestID == binaryVersionRequest {
			return frame.Response.Response, nil
		}
	}
	return binaryVersionAnswer{}, fmt.Errorf("the CLI never answered get_binary_version; see %s", root)
}
