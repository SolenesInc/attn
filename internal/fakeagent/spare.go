package fakeagent

import (
	"bufio"
	"context"
	"encoding/json"
	"fmt"
	"os"
	"testing"
	"time"

	"github.com/google/uuid"
)

const (
	methodSpare = "spare"
	// FakeModelMs is the model time the stand-in spare reports for every answer.
	FakeModelMs = 1234
)

// What every stand-in harness reports a headless answer used: FakeTokensIn
// counts FakeCachedTokensIn read from the prompt cache. Claude also reports
// FakeCostUSD; Codex reports no cost.
const (
	FakeTokensIn       = 661
	FakeCachedTokensIn = 600
	FakeTokensOut      = 12
	FakeCostUSD        = 0.0042
)

// SpareEndsAtClaim is a system instruction that ends a spare with exit 3 when a claim brings it, before it answers the
// claim. A cold claude takes it as any other instruction.
const SpareEndsAtClaim = "End the spare at its claim."

// SpareRefusesClaim is a system instruction whose claim a spare refuses, as claude refuses an environment variable it
// does not take: it fails the input that follows, and exits 1 once its stdin ends. A cold claude takes it as any other
// instruction.
const SpareRefusesClaim = "Refuse the spare's claim."

// Spare is a stand-in claude started ahead of a model call, waiting on stdin.
type Spare struct {
	Argv   []string
	exited <-chan struct{}
	t      testing.TB
}

func (s *Spare) Exited() bool {
	select {
	case <-s.exited:
		return true
	default:
		return false
	}
}

// AwaitExited waits until the spare's process has exited.
func (s *Spare) AwaitExited() {
	s.t.Helper()
	select {
	case <-s.exited:
	case <-time.After(HangGuard):
		s.t.Fatalf("the spare claude still runs %s after it should have exited", HangGuard)
	}
}

func (k *Kit) Spare() *Spare {
	k.t.Helper()
	select {
	case spare := <-k.spares:
		return spare
	case <-time.After(HangGuard):
		k.t.Fatalf("the daemon started no spare claude within %s%s", HangGuard, k.failureSummary())
		return nil
	}
}

func (k *Kit) receiveSpare(f *fake, params json.RawMessage) (any, error) {
	var started launchedAs
	if err := json.Unmarshal(params, &started); err != nil {
		return nil, err
	}
	k.spares <- &Spare{Argv: started.Argv, exited: f.peer.done, t: k.t}
	return struct{}{}, nil
}

// claudeSpare serves claude prewarmed with --await-claim: it answers initialize parked, takes the call's folder,
// instructions and model from the claim, then answers the one user message through the test as a headless task.
func claudeSpare(cfg config) int {
	control, err := dialControl(cfg, nil)
	if err != nil {
		fmt.Fprintf(os.Stderr, "fake claude spare: %v\n", err)
		return 1
	}
	defer control.close()
	dir, _ := os.Getwd()
	started := launchedAs{Argv: os.Args, Env: os.Environ(), Dir: dir}
	control.start()
	if err := control.call(context.Background(), methodSpare, started, &struct{}{}); err != nil {
		fmt.Fprintf(os.Stderr, "fake claude spare: %v\n", err)
		return 1
	}
	asked := headlessTask{Harness: Claude, launchedAs: started}
	claimed, refused := false, false
	input := bufio.NewReader(os.Stdin)
	for {
		line, err := input.ReadBytes('\n')
		if err != nil {
			if refused {
				return 1
			}
			return 0
		}
		var message struct {
			Type      string `json:"type"`
			RequestID string `json:"request_id"`
			Request   struct {
				Subtype            string `json:"subtype"`
				Cwd                string `json:"cwd"`
				AppendSystemPrompt string `json:"append_system_prompt"`
				Model              string `json:"model"`
			} `json:"request"`
			Message struct {
				Content json.RawMessage `json:"content"`
			} `json:"message"`
		}
		if err := json.Unmarshal(line, &message); err != nil {
			fmt.Fprintf(os.Stderr, "fake claude spare: %q is not JSON\n", line)
			return 1
		}
		switch message.Type {
		case "control_request":
			response := map[string]any{"subtype": "success", "request_id": message.RequestID}
			answer := map[string]any{}
			switch message.Request.Subtype {
			case "initialize":
				answer = map[string]any{"models": ClaudeModels, "claude_code_version": ClaudeVersion}
			case "claim_session":
				if message.Request.AppendSystemPrompt == SpareEndsAtClaim {
					return 3
				}
				if message.Request.AppendSystemPrompt == SpareRefusesClaim {
					refused = true
					response["subtype"], response["error"] = "error", "env_key_not_claimable: ATTN_FAKE"
					break
				}
				claimed = true
				asked.Dir = message.Request.Cwd
				asked.Prompt = message.Request.AppendSystemPrompt
				answer = map[string]any{"status": "claimed", "cwd": message.Request.Cwd, "session_id": uuid.NewString(), "sdk_mcp_settled": true}
			case "set_model":
				asked.Model = message.Request.Model
			}
			if !refused {
				response["response"] = answer
			}
			if err := printJSONLines(map[string]any{"type": "control_response", "response": response}); err != nil {
				return 1
			}
		case "user":
			if refused {
				if err := printJSONLines(claudeResult(true, "the claim was refused")); err != nil {
					return 1
				}
				continue
			}
			if !claimed {
				asked.Refusal = "a spare claude got its input before its claim"
			}
			asked.Prompt = joinSystemPrompt(asked.Prompt, claudeText(message.Message.Content))
			var answer headlessAnswer
			if err := control.call(context.Background(), methodHeadless, asked, &answer); err != nil {
				fmt.Fprintf(os.Stderr, "fake claude spare: %v\n", err)
				return 1
			}
			result := claudeResult(answer.Failure != "", answer.Text+answer.Failure)
			result["duration_api_ms"] = FakeModelMs
			if err := printJSONLines(claudeInit(asked.Model), result, claudeIdle()); err != nil {
				return 1
			}
		}
	}
}
