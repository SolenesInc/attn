package main

import (
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net/http"
	"net/url"
	"os"
	"slices"
	"strings"
)

// federationVariables name the rule in the Claude Console that lets the accounts job in, and what it gives the job.
// The CLI reads them.
var federationVariables = []string{"ANTHROPIC_FEDERATION_RULE_ID", "ANTHROPIC_ORGANIZATION_ID", "ANTHROPIC_SERVICE_ACCOUNT_ID", "ANTHROPIC_WORKSPACE_ID"}

// githubSigner is where GitHub signs which job asks, for a job with the id-token permission.
type githubSigner struct{ url, token string }

// readFederation returns the job's signer and the variables that name the rule. Only the accounts job has them all.
func readFederation() (githubSigner, []string, error) {
	signer := githubSigner{url: os.Getenv("ACTIONS_ID_TOKEN_REQUEST_URL"), token: os.Getenv("ACTIONS_ID_TOKEN_REQUEST_TOKEN")}
	var rule, missing []string
	if signer.url == "" || signer.token == "" {
		missing = append(missing, "GitHub's id-token permission")
	}
	for _, name := range federationVariables {
		if value := os.Getenv(name); value != "" {
			rule = append(rule, name+"="+value)
		} else {
			missing = append(missing, name)
		}
	}
	if len(missing) > 0 {
		return signer, nil, fmt.Errorf("accounts runs only in the GitHub job sdk-parity-accounts.yml, which has %s", strings.Join(missing, ", "))
	}
	return signer, rule, nil
}

// identity asks GitHub for a new signed statement of which job this is. Claude Platform exchanges each one once, so
// each run gets its own; the CLI keeps the Claude token in the run's home for the run's later processes (CLI 2.1.353,
// 2026-12-23).
func (g githubSigner) identity() (string, error) {
	address, err := url.Parse(g.url)
	if err != nil {
		return "", errors.New("ACTIONS_ID_TOKEN_REQUEST_URL is not a URL")
	}
	query := address.Query()
	query.Set("audience", "https://api.anthropic.com")
	address.RawQuery = query.Encode()
	request, err := http.NewRequest(http.MethodGet, address.String(), nil)
	if err != nil {
		return "", err
	}
	request.Header.Set("Authorization", "Bearer "+g.token)
	client := http.Client{Timeout: firstRecordingTripwire}
	response, err := client.Do(request)
	if err != nil {
		return "", err
	}
	defer response.Body.Close()
	if response.StatusCode != http.StatusOK {
		refusal, _ := io.ReadAll(io.LimitReader(response.Body, 4096))
		return "", fmt.Errorf("GitHub did not sign which job this is: %s: %s", response.Status, refusal)
	}
	var signed struct {
		Value string `json:"value"`
	}
	if json.NewDecoder(response.Body).Decode(&signed) != nil || signed.Value == "" {
		return "", errors.New("GitHub's answer holds no signed statement of which job this is")
	}
	return signed.Value, nil
}

// accountsEnv is the base environment with what the CLI exchanges for a Claude token in place of the fake API's key, and
// without the fake API's URL, the refusing proxy and the switch that turns remote feature flags off, so the CLI reaches
// Anthropic as a user's does. DISABLE_AUTOUPDATER stays, so a run never replaces the pinned CLI.
func accountsEnv(base, rule []string, identityFile string) []string {
	left := []string{"ANTHROPIC_BASE_URL", "ANTHROPIC_API_KEY", "HTTPS_PROXY", "HTTP_PROXY", "https_proxy", "http_proxy", "NO_PROXY", "no_proxy", "CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC"}
	env := slices.DeleteFunc(slices.Clone(base), func(kv string) bool {
		name, _, _ := strings.Cut(kv, "=")
		return slices.Contains(left, name)
	})
	return append(append(env, rule...), "ANTHROPIC_IDENTITY_TOKEN_FILE="+identityFile)
}
