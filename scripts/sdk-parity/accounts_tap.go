package main

import (
	"bufio"
	"bytes"
	"cmp"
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

// accountsTap is an accounts run's part of tap.json: the tap holds every stdin line but the initialize request
// until the CLI's initialize answer shows the job's token, and stops the CLI once the run's tokens pass the tripwire or a turn ends in an error.
type accountsTap struct {
	TokenTripwire int `json:"tokenTripwire"`
}

// tokenInfo is the accountInfo a CLI answers when it exchanges the job's identity for a token (CLI 2.1.353,
// 2026-12-23). A subscription sign-in adds a tokenSource or an email, an API key an apiKeySource, and a CLI with no
// sign-in answers tokenSource none.
var tokenInfo = map[string]any{"apiProvider": "firstParty"}

const accountsFile = "accounts.json"

// processAccount is what the tap writes to accounts.json beside a CLI process's log.
type processAccount struct {
	Account json.RawMessage `json:"account,omitempty"`
	Refused string          `json:"refused,omitempty"`
	Tokens  int             `json:"tokens"`
	Tripped bool            `json:"tripped,omitempty"`
	Failed  string          `json:"failed,omitempty"`
}

type accountGate struct {
	config    accountsTap
	pgid      int
	dir       string
	out       string
	decided   chan struct{}
	refused   string
	once      sync.Once
	mu        sync.Mutex
	state     processAccount
	settled   int
	streaming map[string]int
}

func newAccountGate(config *accountsTap, pgid int, log *sdkparity.ProcessLog, out string) *accountGate {
	if config == nil {
		return nil
	}
	return &accountGate{config: *config, pgid: pgid, dir: log.Dir, out: out, decided: make(chan struct{}), streaming: map[string]int{}}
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

// sawStdout reads the CLI's first control_response as its initialize answer, and the tokens of each assistant
// message and result.
func (g *accountGate) sawStdout(line []byte) {
	switch kind := sdkparity.FrameKind(line); {
	case !g.isDecided() && (kind == "control_response/success" || kind == "control_response/error"):
		g.decide(initializeAccount(line))
	case kind == "assistant":
		g.streamed(line)
	case kind == "result" || strings.HasPrefix(kind, "result/"):
		g.counted(line)
		g.stopOnError(line)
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
	if json.Unmarshal(account, &got) != nil || !reflect.DeepEqual(got, tokenInfo) {
		want, _ := json.Marshal(tokenInfo)
		return account, fmt.Sprintf("the CLI signed in as %s, not with the job's token alone (%s)", account, want)
	}
	return account, ""
}

// streamed counts an assistant message's usage as it arrives, so a turn that runs on is stopped before its result.
// The CLI repeats a message's usage on each of its content blocks (CLI 2.1.353), so each message id counts once.
func (g *accountGate) streamed(line []byte) {
	var frame struct {
		Message struct {
			ID    string `json:"id"`
			Usage struct {
				InputTokens              int `json:"input_tokens"`
				OutputTokens             int `json:"output_tokens"`
				CacheCreationInputTokens int `json:"cache_creation_input_tokens"`
			} `json:"usage"`
		} `json:"message"`
	}
	if json.Unmarshal(line, &frame) != nil {
		return
	}
	u := frame.Message.Usage
	g.streaming[frame.Message.ID] = u.InputTokens + u.OutputTokens + u.CacheCreationInputTokens
	g.tally()
}

// counted takes a result's modelUsage as the process's tokens up to that result, in place of what streamed before
// it: it counts every model the process used since it started, each turn added to the last (two one-word turns on
// Haiku, CLI 2.1.353: 6 tokens, then 55, where the second result's usage alone counts 49), and the side requests no
// assistant message shows.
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
	g.settled = 0
	for _, u := range result.ModelUsage {
		g.settled += u.InputTokens + u.OutputTokens + u.CacheCreationInputTokens
	}
	clear(g.streaming)
	g.tally()
}

// stopOnError stops the CLI at a result that carries an error. A CLI whose token exchange was refused still answers
// initialize with tokenInfo, and shows the refusal only there (CLI 2.1.353, 2026-12-23). The reference and the port
// would both yield it, and match.
func (g *accountGate) stopOnError(line []byte) {
	var result struct {
		IsError bool     `json:"is_error"`
		Result  string   `json:"result"`
		Errors  []string `json:"errors"`
	}
	if json.Unmarshal(line, &result) != nil || !result.IsError {
		return
	}
	g.mu.Lock()
	g.state.Failed = cmp.Or(result.Result, strings.Join(result.Errors, "; "), string(line))
	g.mu.Unlock()
	g.write()
	_ = syscall.Kill(-g.pgid, syscall.SIGKILL)
}

// tally writes the process's tokens, its last result's and those streamed since, and stops the CLI once the run's
// processes pass the tripwire.
func (g *accountGate) tally() {
	tokens := g.settled
	for _, t := range g.streaming {
		tokens += t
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
