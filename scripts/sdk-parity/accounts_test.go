package main

import (
	"bufio"
	"cmp"
	"encoding/json"
	"errors"
	"fmt"
	"net/http"
	"net/http/httptest"
	"os"
	"os/exec"
	"path/filepath"
	"slices"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/sdkparity"
)

func TestMain(m *testing.M) {
	switch filepath.Base(os.Args[0]) {
	case "claude":
		os.Exit(tap(os.Args[1:]))
	case "signed-in-cli":
		os.Exit(signedInCLI())
	}
	os.Exit(m.Run())
}

func TestAnAccountsRunStopsBeforeThePromptUnlessTheCLISignedInWithTheJobsTokenAlone(t *testing.T) {
	for name, answer := range map[string]string{
		"a claude.ai sign-in":  `{"subtype":"success","response":{"account":` + string(fakeagent.RecordedClaudeAccounts().Accounts[fakeagent.SignedInThroughClaudeAI]) + `}}`,
		"a subscription token": `{"subtype":"success","response":{"account":{"tokenSource":"CLAUDE_CODE_OAUTH_TOKEN","apiProvider":"firstParty"}}}`,
		"no sign-in":           `{"subtype":"success","response":{"account":{"tokenSource":"none","apiProvider":"firstParty"}}}`,
		"an API key":           `{"subtype":"success","response":{"account":{"tokenSource":"none","apiKeySource":"ANTHROPIC_API_KEY","apiProvider":"firstParty"}}}`,
		"an error answer":      `{"subtype":"error","error":"initialize failed"}`,
	} {
		t.Run(name, func(t *testing.T) {
			cli := startSignedInCLI(t, signedInCLIConfig{Initialize: json.RawMessage(answer)})
			yielded, err := cli.query(t, "say ok")
			if err == nil {
				t.Fatalf("the query ended without an error after yielding %v", yielded)
			}
			if got := cli.received(t); !slices.Equal(got, []string{"control_request/initialize"}) {
				t.Fatalf("the CLI received %v, want only the initialize request", got)
			}
			if _, err := accountsOutcome(cli.out, cli.config.Tripwire, strings.Clone); !errors.As(err, new(notFederated)) {
				t.Fatalf("the run ended with %v, want it stopped as not signed in with the job's token alone", err)
			}
		})
	}
}

func TestTheAccountsJobProvesWhichJobItIsToClaudePlatform(t *testing.T) {
	github := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.Header.Get("Authorization") != "Bearer job-secret" || r.URL.Query().Get("audience") != "https://api.anthropic.com" || r.URL.Query().Get("api-version") != "2.0" {
			http.Error(w, "not this job", http.StatusForbidden)
			return
		}
		_, _ = w.Write([]byte(`{"value":"signed-identity"}`))
	}))
	defer github.Close()
	signer := githubSigner{url: github.URL + "/sign?api-version=2.0", token: "job-secret"}
	if identity, err := signer.identity(); err != nil || identity != "signed-identity" {
		t.Fatalf("identity = %q, %v, want signed-identity", identity, err)
	}
	signer.token = "another-job"
	if identity, err := signer.identity(); err == nil || identity != "" {
		t.Fatalf("identity = %q, %v after GitHub refused, want an error", identity, err)
	}
}

func TestAnAccountsRunFailsWithTheErrorATurnEndedIn(t *testing.T) {
	cli := startSignedInCLI(t, signedInCLIConfig{
		Initialize: json.RawMessage(`{"subtype":"success","response":{"account":{"apiProvider":"firstParty"}}}`),
		ModelUsage: json.RawMessage(`{}`),
		Error:      "API Error: Token exchange failed with status 401",
	})
	_, _ = cli.query(t, "say ok")
	if _, err := accountsOutcome(cli.out, cli.config.Tripwire, strings.Clone); err == nil || !strings.Contains(err.Error(), "Token exchange failed with status 401") {
		t.Fatalf("the run ended with %v, want the error the turn ended in", err)
	}
	if exit := cli.exit(t); exit.Signal != "SIGKILL" {
		t.Fatalf("the CLI ended with %+v, want SIGKILL", exit)
	}
}

func TestAnAccountsRunStopsTheCLIOncePastItsTokenTripwire(t *testing.T) {
	withToken := json.RawMessage(`{"subtype":"success","response":{"account":{"apiProvider":"firstParty"}}}`)
	for name, run := range map[string]struct {
		config signedInCLIConfig
		tokens int
	}{
		"a turn whose result passes it": {
			config: signedInCLIConfig{
				Initialize: withToken,
				ModelUsage: json.RawMessage(`{"claude-haiku-5-5":{"inputTokens":2,"outputTokens":4,"cacheCreationInputTokens":15512,"cacheReadInputTokens":90000},"claude-sonnet-5-5":{"inputTokens":10,"outputTokens":20,"cacheCreationInputTokens":30}}`),
				Tripwire:   15000,
			},
			tokens: 15578,
		},
		"a turn that never ends": {
			config: signedInCLIConfig{
				Initialize: withToken,
				Streamed: []json.RawMessage{
					json.RawMessage(`{"input_tokens":2,"output_tokens":3,"cache_creation_input_tokens":8681,"cache_read_input_tokens":28258}`),
					json.RawMessage(`{"input_tokens":2,"output_tokens":3,"cache_creation_input_tokens":8681,"cache_read_input_tokens":28258}`),
				},
				Tripwire: 15000,
			},
			tokens: 17372,
		},
	} {
		t.Run(name, func(t *testing.T) {
			cli := startSignedInCLI(t, run.config)
			_, _ = cli.query(t, "say ok")
			if got := cli.received(t); !slices.Equal(got, []string{"control_request/initialize", "user"}) {
				t.Fatalf("the CLI received %v, want the initialize request and the prompt", got)
			}
			if tokens, err := accountsOutcome(cli.out, cli.config.Tripwire, strings.Clone); err == nil || tokens != run.tokens {
				t.Fatalf("the run ended with %d tokens and %v, want it failed past the tripwire at %d tokens", tokens, err, run.tokens)
			}
			if exit := cli.exit(t); exit.Signal != "SIGKILL" {
				t.Fatalf("the CLI ended with %+v, want SIGKILL", exit)
			}
		})
	}
}

// signedInCLIConfig is the CLI behind the tap: it answers initialize with Initialize and each prompt with an
// assistant message for each usage in Streamed, its usage repeated on two content blocks as the CLI does, then a
// result carrying ModelUsage, and Error when there is one, or no result without ModelUsage. It appends the kind of each stdin line it reads to
// Received.
type signedInCLIConfig struct {
	Initialize json.RawMessage   `json:"initialize"`
	Streamed   []json.RawMessage `json:"streamed,omitempty"`
	ModelUsage json.RawMessage   `json:"modelUsage,omitempty"`
	Error      string            `json:"error,omitempty"`
	Received   string            `json:"received"`
	Tripwire   int               `json:"-"`
}

type signedInCLIRun struct {
	claude string
	work   string
	out    string
	config signedInCLIConfig
}

func startSignedInCLI(t *testing.T, config signedInCLIConfig) signedInCLIRun {
	t.Helper()
	root := t.TempDir()
	self, err := os.Executable()
	if err != nil {
		t.Fatal(err)
	}
	run := signedInCLIRun{claude: filepath.Join(root, "bin", "claude"), work: filepath.Join(root, "work"), out: filepath.Join(root, "tap")}
	config.Received = filepath.Join(root, "received")
	if config.Tripwire == 0 {
		config.Tripwire = 1 << 30
	}
	run.config = config
	cli := filepath.Join(root, "cli", "signed-in-cli")
	for _, dir := range []string{filepath.Dir(run.claude), filepath.Dir(cli), run.work, run.out} {
		if err := os.MkdirAll(dir, 0o755); err != nil {
			t.Fatal(err)
		}
	}
	for _, link := range []string{run.claude, cli} {
		if err := os.Symlink(self, link); err != nil {
			t.Fatal(err)
		}
	}
	if err := writeJSON(filepath.Join(filepath.Dir(cli), "signed-in-cli.json"), config); err != nil {
		t.Fatal(err)
	}
	if err := writeJSON(filepath.Join(filepath.Dir(run.claude), "tap.json"), tapConfig{CLI: cli, Out: run.out, Accounts: &accountsTap{TokenTripwire: config.Tripwire}}); err != nil {
		t.Fatal(err)
	}
	return run
}

// query sends the CLI one prompt as the SDK does: the prompt follows a good answer to initialize, and stdin ends at the
// result. It returns the kinds of the frames that the CLI wrote after that answer.
func (r signedInCLIRun) query(t *testing.T, prompt string) ([]string, error) {
	t.Helper()
	cmd := exec.Command(r.claude, "--output-format", "stream-json", "--verbose", "--input-format", "stream-json")
	cmd.Dir = r.work
	stdin, err := cmd.StdinPipe()
	if err != nil {
		t.Fatal(err)
	}
	stdout, err := cmd.StdoutPipe()
	if err != nil {
		t.Fatal(err)
	}
	if err := cmd.Start(); err != nil {
		t.Fatal(err)
	}
	in := json.NewEncoder(stdin)
	_ = in.Encode(map[string]any{"type": "control_request", "request_id": "1", "request": map[string]any{"subtype": "initialize"}})
	var yielded []string
	lines := bufio.NewScanner(stdout)
	for lines.Scan() {
		switch kind := sdkparity.FrameKind(lines.Bytes()); {
		case strings.HasPrefix(kind, "control_response"):
			_ = in.Encode(map[string]any{"type": "user", "message": map[string]any{"role": "user", "content": prompt}, "parent_tool_use_id": nil, "session_id": ""})
		default:
			yielded = append(yielded, kind)
			if strings.HasPrefix(kind, "result") {
				_ = stdin.Close()
			}
		}
	}
	return yielded, errors.Join(lines.Err(), cmd.Wait())
}

func (r signedInCLIRun) received(t *testing.T) []string {
	t.Helper()
	lines, err := readLines(r.config.Received)
	if err != nil {
		t.Fatal(err)
	}
	return lines
}

func (r signedInCLIRun) exit(t *testing.T) sdkparity.WireEvent {
	t.Helper()
	_, wires, err := sdkparity.ReadProcessLogs(r.out)
	if err != nil || len(wires) != 1 {
		t.Fatalf("read the tap's process logs: %d processes, %v", len(wires), err)
	}
	for _, e := range wires[0] {
		if e.Dir == sdkparity.DirExit {
			return e
		}
	}
	t.Fatal("the tap recorded no exit")
	return sdkparity.WireEvent{}
}

func signedInCLI() int {
	var config signedInCLIConfig
	if err := readJSON(filepath.Join(filepath.Dir(os.Args[0]), "signed-in-cli.json"), &config); err != nil {
		return 2
	}
	received, err := os.Create(config.Received)
	if err != nil {
		return 2
	}
	defer received.Close()
	out := json.NewEncoder(os.Stdout)
	scanner := bufio.NewScanner(os.Stdin)
	for scanner.Scan() {
		line := scanner.Bytes()
		kind := sdkparity.FrameKind(line)
		if _, err := received.WriteString(kind + "\n"); err != nil {
			return 2
		}
		switch kind {
		case "control_request/initialize":
			var request struct {
				RequestID string `json:"request_id"`
			}
			_ = json.Unmarshal(line, &request)
			var response map[string]any
			_ = json.Unmarshal(config.Initialize, &response)
			response["request_id"] = request.RequestID
			_ = out.Encode(map[string]any{"type": "control_response", "response": response})
		case "user":
			for i, usage := range config.Streamed {
				message := map[string]any{"id": fmt.Sprintf("msg_%d", i), "type": "message", "role": "assistant", "model": "claude-haiku-5-5", "usage": usage}
				for _, block := range []map[string]any{{"type": "thinking", "thinking": ""}, {"type": "text", "text": "ok"}} {
					message["content"] = []any{block}
					_ = out.Encode(map[string]any{"type": "assistant", "message": message, "parent_tool_use_id": nil, "session_id": "00000000-0000-4000-8000-000000000001"})
				}
			}
			if config.ModelUsage == nil {
				continue
			}
			_ = out.Encode(map[string]any{
				"type": "result", "subtype": "success", "is_error": config.Error != "", "num_turns": 1, "result": cmp.Or(config.Error, "ok"),
				"session_id": "00000000-0000-4000-8000-000000000001", "uuid": "00000000-0000-4000-8000-000000000002",
				"duration_ms": 1, "duration_api_ms": 1, "total_cost_usd": 0, "stop_reason": "end_turn",
				"permission_denials": []any{}, "usage": map[string]any{"input_tokens": 1, "output_tokens": 1},
				"modelUsage": config.ModelUsage,
			})
		}
	}
	return 0
}
