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
	"syscall"

	"github.com/victorarias/attn/internal/fakeagent"
)

// accountAnswersCommand records the account the pinned CLI answers initialize with, signed in through claude.ai and
// with no sign-in, into the fake claude's journals/claude.accounts.json. The claude.ai sign-in is the test account's
// token in the files claude auth login writes, with fakeagent.ClaudeAccount as its email.
func accountAnswersCommand(args []string) error {
	if len(args) != 0 {
		return errors.New("usage: sdk-parity account-answers")
	}
	testAccounts := os.Getenv("ATTN_TEST_ACCOUNTS")
	if testAccounts == "" {
		return errors.New("account-answers needs ATTN_TEST_ACCOUNTS, the command that signs a tool home in to the test accounts")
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
	root, err := os.MkdirTemp("", "attn-account-answers-")
	if err != nil {
		return err
	}
	defer os.RemoveAll(root)
	homes := map[string]string{
		fakeagent.SignedInThroughClaudeAI: filepath.Join(root, "signed-in"),
		fakeagent.SignedOutWithNoKey:      filepath.Join(root, "signed-out"),
	}
	if err := signInAsLoginDoes(testAccounts, homes[fakeagent.SignedInThroughClaudeAI]); err != nil {
		return err
	}
	if err := os.MkdirAll(homes[fakeagent.SignedOutWithNoKey], 0o700); err != nil {
		return err
	}
	recorded := fakeagent.ClaudeAccounts{CLI: p.CLI, Accounts: map[string]json.RawMessage{}}
	for name, home := range homes {
		if recorded.Accounts[name], err = answeredAccount(cli, home); err != nil {
			return fmt.Errorf("%s: %w", name, err)
		}
	}
	if err := checkLoginAnswer(recorded.Accounts[fakeagent.SignedInThroughClaudeAI]); err != nil {
		return err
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

// signInAsLoginDoes writes the test account's token into home's .claude/.credentials.json, with the account details
// claude auth login keeps in .claude.json. The token in CLAUDE_CODE_OAUTH_TOKEN, where test-accounts install puts it,
// makes the CLI answer a tokenSource and no email, even beside those details (CLI 2.1.353, ai-sandbox, 2026-12-22).
func signInAsLoginDoes(testAccounts, home string) error {
	printed, err := exec.Command(testAccounts, "token", "claude").Output()
	if err != nil {
		return fmt.Errorf("%s token claude: %w", testAccounts, err)
	}
	var token struct {
		AccessToken string `json:"access_token"`
		ExpiresAtMS int64  `json:"expires_at_ms"`
	}
	if err := json.Unmarshal(printed, &token); err != nil || token.AccessToken == "" {
		return fmt.Errorf("%s token claude printed no access_token", testAccounts)
	}
	files := map[string]any{
		filepath.Join(".claude", ".credentials.json"): map[string]any{"claudeAiOauth": map[string]any{
			"accessToken": token.AccessToken, "refreshToken": nil, "expiresAt": token.ExpiresAtMS,
			"scopes": []string{"user:inference"}, "subscriptionType": "max",
		}},
		".claude.json": map[string]any{"hasCompletedOnboarding": true, "oauthAccount": map[string]any{
			"accountUuid": "00000000-0000-4000-8000-000000000001", "emailAddress": fakeagent.ClaudeAccount,
			"organizationUuid": "00000000-0000-4000-8000-000000000002", "organizationName": fakeagent.ClaudeOrganization,
		}},
	}
	for name, content := range files {
		data, err := json.Marshal(content)
		if err != nil {
			return err
		}
		if err := os.MkdirAll(filepath.Dir(filepath.Join(home, name)), 0o700); err != nil {
			return err
		}
		if err := os.WriteFile(filepath.Join(home, name), data, 0o600); err != nil {
			return err
		}
	}
	return nil
}

func checkLoginAnswer(answer json.RawMessage) error {
	var account struct {
		Email            string `json:"email"`
		Organization     string `json:"organization"`
		SubscriptionType string `json:"subscriptionType"`
		TokenSource      string `json:"tokenSource"`
	}
	if err := json.Unmarshal(answer, &account); err != nil {
		return err
	}
	if account.Email != fakeagent.ClaudeAccount || account.Organization != fakeagent.ClaudeOrganization || account.SubscriptionType == "" || account.TokenSource != "" {
		return errors.New("the CLI no longer reads the test account's sign-in files as a claude.ai sign-in: its answer lacks the email, organization or plan they hold, or names a tokenSource; nothing was recorded")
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
