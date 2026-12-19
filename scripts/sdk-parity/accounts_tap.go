package main

import (
	"bufio"
	"bytes"
	"encoding/json"
	"fmt"
	"io"
	"os"
	"path/filepath"
	"reflect"
	"strings"
	"sync"
	"syscall"

	"github.com/victorarias/attn/internal/sdkparity"
)

// accountsTap is a test-account run's part of tap.json: the tap holds every stdin line but the initialize request
// until the CLI's initialize answer shows the test account, and stops the CLI once the run's tokens pass the tripwire.
type accountsTap struct {
	TokenTripwire int `json:"tokenTripwire"`
}

// testAccountInfo is the accountInfo a CLI answers when it signed in with the token test-accounts installs as
// CLAUDE_CODE_OAUTH_TOKEN (CLI 2.1.353, 2026-12-19). Any other sign-in names another tokenSource, an apiKeySource or
// an email.
var testAccountInfo = map[string]any{"tokenSource": "CLAUDE_CODE_OAUTH_TOKEN", "apiProvider": "firstParty"}

const accountsFile = "accounts.json"

// processAccount is what the tap writes to accounts.json beside a CLI process's log.
type processAccount struct {
	Account json.RawMessage `json:"account,omitempty"`
	Refused string          `json:"refused,omitempty"`
	Tokens  int             `json:"tokens"`
	Tripped bool            `json:"tripped,omitempty"`
}

type accountGate struct {
	config  accountsTap
	pgid    int
	dir     string
	out     string
	decided chan struct{}
	refused string
	once    sync.Once
	mu      sync.Mutex
	state   processAccount
}

func newAccountGate(config *accountsTap, pgid int, log *sdkparity.ProcessLog, out string) *accountGate {
	if config == nil {
		return nil
	}
	return &accountGate{config: *config, pgid: pgid, dir: log.Dir, out: out, decided: make(chan struct{})}
}

// copyStdin forwards the initialize request at once and every other line only once the account passed; it stops at
// the first line after a refusal, so no prompt reaches the CLI.
func (g *accountGate) copyStdin(from io.Reader, to io.Writer, seen func(line []byte, terminated bool)) {
	reader := bufio.NewReaderSize(from, 1<<20)
	for {
		line, err := reader.ReadBytes('\n')
		if len(line) > 0 {
			frame, terminated := bytes.CutSuffix(line, []byte("\n"))
			if sdkparity.FrameKind(frame) != "control_request/initialize" {
				<-g.decided
				if g.refused != "" {
					return
				}
			}
			seen(frame, terminated)
			_, _ = to.Write(line)
		}
		if err != nil {
			return
		}
	}
}

// sawStdout reads the CLI's first control_response as its initialize answer, and each result's token count.
func (g *accountGate) sawStdout(line []byte) {
	switch kind := sdkparity.FrameKind(line); {
	case !g.isDecided() && (kind == "control_response/success" || kind == "control_response/error"):
		g.decide(initializeAccount(line))
	case kind == "result" || strings.HasPrefix(kind, "result/"):
		g.counted(line)
	}
}

// stdoutEnded refuses a CLI that ended before it answered initialize.
func (g *accountGate) stdoutEnded() {
	g.decide(nil, "the CLI ended before it answered initialize")
}

func (g *accountGate) isDecided() bool {
	select {
	case <-g.decided:
		return true
	default:
		return false
	}
}

func (g *accountGate) decide(account json.RawMessage, refused string) {
	g.once.Do(func() {
		g.mu.Lock()
		g.state.Account, g.state.Refused = account, refused
		g.mu.Unlock()
		g.refused = refused
		g.write()
		if refused != "" {
			_ = syscall.Kill(-g.pgid, syscall.SIGKILL)
		}
		close(g.decided)
	})
}

func initializeAccount(line []byte) (json.RawMessage, string) {
	var frame struct {
		Response struct {
			Subtype  string `json:"subtype"`
			Response struct {
				Account json.RawMessage `json:"account"`
			} `json:"response"`
		} `json:"response"`
	}
	if err := json.Unmarshal(line, &frame); err != nil || frame.Response.Subtype != "success" {
		return nil, "the CLI did not answer initialize with success: " + string(line)
	}
	account := frame.Response.Response.Account
	var got map[string]any
	if json.Unmarshal(account, &got) != nil || !reflect.DeepEqual(got, testAccountInfo) {
		want, _ := json.Marshal(testAccountInfo)
		return account, fmt.Sprintf("the CLI signed in as %s, not as the test account (%s)", account, want)
	}
	return account, ""
}

// counted takes a result's modelUsage as the process's tokens: it counts every model the process used since it
// started, each turn added to the last (two one-word turns on Haiku, CLI 2.1.353: 6 tokens, then 55, where the
// second result's usage alone counts 49).
func (g *accountGate) counted(line []byte) {
	var result struct {
		ModelUsage map[string]struct {
			InputTokens              int `json:"inputTokens"`
			OutputTokens             int `json:"outputTokens"`
			CacheCreationInputTokens int `json:"cacheCreationInputTokens"`
		} `json:"modelUsage"`
	}
	if json.Unmarshal(line, &result) != nil {
		return
	}
	tokens := 0
	for _, u := range result.ModelUsage {
		tokens += u.InputTokens + u.OutputTokens + u.CacheCreationInputTokens
	}
	g.mu.Lock()
	g.state.Tokens = tokens
	g.mu.Unlock()
	g.write()
	if runTokens(g.out) > g.config.TokenTripwire {
		g.mu.Lock()
		g.state.Tripped = true
		g.mu.Unlock()
		g.write()
		_ = syscall.Kill(-g.pgid, syscall.SIGKILL)
	}
}

func (g *accountGate) write() {
	g.mu.Lock()
	defer g.mu.Unlock()
	_ = writeJSON(filepath.Join(g.dir, accountsFile), g.state)
}

// runAccounts reads every CLI process's accounts.json in a run's tap folder.
func runAccounts(out string) []processAccount {
	paths, _ := filepath.Glob(filepath.Join(out, "*", accountsFile))
	var accounts []processAccount
	for _, path := range paths {
		data, err := os.ReadFile(path)
		if err != nil {
			continue
		}
		var a processAccount
		if json.Unmarshal(data, &a) == nil {
			accounts = append(accounts, a)
		}
	}
	return accounts
}

func runTokens(out string) int {
	total := 0
	for _, a := range runAccounts(out) {
		total += a.Tokens
	}
	return total
}
