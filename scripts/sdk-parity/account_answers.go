package main

import (
	"bufio"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"syscall"

	"github.com/victorarias/attn/internal/fakeagent"
)

// accountAnswersCommand records the account the pinned CLI answers initialize with, signed in as the person who runs
// it and with no sign-in, into the fake claude's journals/claude.accounts.json, redacted to fakeagent.ClaudeAccount.
// It runs the CLI on a copy of that person's sign-in, so the CLI never writes to their own home.
func accountAnswersCommand(args []string) error {
	if len(args) != 0 {
		return errors.New("usage: sdk-parity account-answers")
	}
	p, err := readPin()
	if err != nil {
		return err
	}
	_, versionDir, err := requireFetched(p)
	if err != nil {
		return err
	}
	cli := filepath.Join(versionDir, "cli", "claude")
	own, err := os.UserHomeDir()
	if err != nil {
		return err
	}
	root, err := os.MkdirTemp("", "attn-account-answers-")
	if err != nil {
		return err
	}
	defer os.RemoveAll(root)
	homes := map[string]string{
		fakeagent.SignedInThroughClaudeAI: filepath.Join(root, "signed-in"),
		fakeagent.SignedOutWithNoKey:      filepath.Join(root, "signed-out"),
	}
	if err := copySignIn(own, homes[fakeagent.SignedInThroughClaudeAI]); err != nil {
		return err
	}
	if err := os.MkdirAll(homes[fakeagent.SignedOutWithNoKey], 0o700); err != nil {
		return err
	}
	recorded := fakeagent.ClaudeAccounts{CLI: p.CLI, Accounts: map[string]json.RawMessage{}}
	for name, home := range homes {
		account, err := answeredAccount(cli, home)
		if err != nil {
			return fmt.Errorf("%s: %w", name, err)
		}
		if recorded.Accounts[name], err = redactAccount(account); err != nil {
			return fmt.Errorf("%s: %w", name, err)
		}
	}
	data, err := json.MarshalIndent(recorded, "", " ")
	if err != nil {
		return err
	}
	out := filepath.Join(repoRoot(), "internal", "fakeagent", "journals", "claude.accounts.json")
	if err := os.WriteFile(out, append(data, '\n'), 0o644); err != nil {
		return err
	}
	fmt.Printf("CLI %s: recorded %d accounts to %s\n", p.CLI, len(recorded.Accounts), out)
	return nil
}

func copySignIn(from, to string) error {
	for _, name := range []string{".claude.json", filepath.Join(".claude", ".credentials.json")} {
		data, err := os.ReadFile(filepath.Join(from, name))
		if err != nil {
			return fmt.Errorf("no claude.ai sign-in to copy (sign in with claude auth login; on macOS the sign-in is in the Keychain, so record on Linux): %w", err)
		}
		if err := os.MkdirAll(filepath.Dir(filepath.Join(to, name)), 0o700); err != nil {
			return err
		}
		if err := os.WriteFile(filepath.Join(to, name), data, 0o600); err != nil {
			return err
		}
	}
	return nil
}

func answeredAccount(cli, home string) (json.RawMessage, error) {
	cmd := exec.Command(cli, "--output-format", "stream-json", "--input-format", "stream-json", "--verbose")
	cmd.Dir = home
	cmd.Env = []string{"HOME=" + home, "PATH=" + os.Getenv("PATH"), "DISABLE_AUTOUPDATER=1"}
	cmd.SysProcAttr = &syscall.SysProcAttr{Setpgid: true}
	stdin, err := cmd.StdinPipe()
	if err != nil {
		return nil, err
	}
	stdout, err := cmd.StdoutPipe()
	if err != nil {
		return nil, err
	}
	if err := cmd.Start(); err != nil {
		return nil, err
	}
	defer func() {
		_ = stdin.Close()
		_ = endGroup(cmd.Process.Pid)
		_ = cmd.Wait()
	}()
	if _, err := io.WriteString(stdin, `{"type":"control_request","request_id":"account","request":{"subtype":"initialize"}}`+"\n"); err != nil {
		return nil, err
	}
	lines := bufio.NewScanner(stdout)
	lines.Buffer(nil, 64<<20)
	for lines.Scan() {
		var frame struct {
			Type     string `json:"type"`
			Response struct {
				Subtype   string `json:"subtype"`
				RequestID string `json:"request_id"`
				Error     string `json:"error"`
				Response  struct {
					Account json.RawMessage `json:"account"`
				} `json:"response"`
			} `json:"response"`
		}
		if json.Unmarshal(lines.Bytes(), &frame) != nil || frame.Type != "control_response" || frame.Response.RequestID != "account" {
			continue
		}
		if frame.Response.Subtype != "success" || frame.Response.Response.Account == nil {
			return nil, fmt.Errorf("initialize answered %s with no account: %s", frame.Response.Subtype, frame.Response.Error)
		}
		return frame.Response.Response.Account, nil
	}
	return nil, fmt.Errorf("the CLI ended before it answered initialize: %v", lines.Err())
}

func redactAccount(account json.RawMessage) (json.RawMessage, error) {
	var fields map[string]any
	if err := json.Unmarshal(account, &fields); err != nil {
		return nil, err
	}
	for key, value := range fields {
		switch key {
		case "email":
			fields[key] = fakeagent.ClaudeAccount
		case "organization":
			fields[key] = fakeagent.ClaudeOrganization
		default:
			if text, ok := value.(string); ok && strings.Contains(text, "@") {
				return nil, fmt.Errorf("the account's %s holds an address; redact it in redactAccount", key)
			}
		}
	}
	return json.Marshal(fields)
}
