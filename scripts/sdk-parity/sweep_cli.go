package main

import (
	"bufio"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"maps"
	"os"
	"path/filepath"
	"time"

	"github.com/victorarias/attn/internal/sdkparity"
)

type sweepCLIConfig struct {
	Out     string `json:"out"`
	Version string `json:"version"`
}

// sweepCapabilities are the capability fields of the pinned CLI's initialize answer, as
// recordings/spawn/startup-entry shows them; the SDK refuses hooks with onFailure from a CLI that does not claim them.
var sweepCapabilities = map[string]any{"hook_on_failure_supported": true, "hooks_when_unanswered_kept": 0, "other_hook_ask_outranks_host": true}

// sweepConfirmations are the initialize fields the CLI confirms it applied, by the flag its answer sets.
var sweepConfirmations = map[string]string{"mcpServers": "mcp_servers_applied", "settings": "settings_applied", "plugins": "plugins_applied"}

// sweepCLI is the CLI the sweep's SDK starts: it logs how it was started and every stdin line up to and with the
// first user line, answers initialize with the pinned CLI's version, every other control request with success, and
// the user line with a result, and exits when stdin closes.
func sweepCLI() int {
	start := time.Now()
	data, err := os.ReadFile(filepath.Join(filepath.Dir(os.Args[0]), "sweep-cli.json"))
	if err != nil {
		fmt.Fprintln(os.Stderr, "sdk-parity sweep cli:", err)
		return 2
	}
	var config sweepCLIConfig
	if err := json.Unmarshal(data, &config); err != nil {
		fmt.Fprintln(os.Stderr, "sdk-parity sweep cli:", err)
		return 2
	}
	log, err := sdkparity.ClaimProcessLog(config.Out, start)
	if err != nil {
		fmt.Fprintln(os.Stderr, "sdk-parity sweep cli:", err)
		return 2
	}
	defer log.Close()
	cwd, _ := os.Getwd()
	if err := log.Spawned(sdkparity.ProcessSpawn{Argv: os.Args, Env: os.Environ(), Cwd: cwd}); err != nil {
		fmt.Fprintln(os.Stderr, "sdk-parity sweep cli:", err)
		return 2
	}
	if err := answerSweep(config, log, bufio.NewReader(os.Stdin), os.Stdout); err != nil {
		fmt.Fprintln(os.Stderr, "sdk-parity sweep cli:", err)
		return 2
	}
	return 0
}

func answerSweep(config sweepCLIConfig, log *sdkparity.ProcessLog, in *bufio.Reader, out io.Writer) error {
	logging := true
	for {
		text, err := in.ReadBytes('\n')
		if len(text) > 0 && logging {
			line := text[:len(text)-1]
			if err != nil {
				line = text
			}
			log.Record(sdkparity.LineEvent(sdkparity.DirIn, line))
			reply, user, replyErr := sweepReply(config, line)
			if replyErr != nil {
				return replyErr
			}
			if reply != nil {
				if _, werr := out.Write(append(reply, '\n')); werr != nil {
					return werr
				}
			}
			logging = !user
		}
		if errors.Is(err, io.EOF) {
			return nil
		}
		if err != nil {
			return err
		}
	}
}

func sweepReply(config sweepCLIConfig, line []byte) ([]byte, bool, error) {
	var msg struct {
		Type      string         `json:"type"`
		RequestID string         `json:"request_id"`
		Request   map[string]any `json:"request"`
	}
	if err := json.Unmarshal(line, &msg); err != nil {
		return nil, false, fmt.Errorf("stdin line is not JSON: %s", line)
	}
	switch msg.Type {
	case "control_request":
		response := map[string]any{}
		if msg.Request["subtype"] == "initialize" {
			response["claude_code_version"] = config.Version
			response["capabilities"] = []any{}
			maps.Copy(response, sweepCapabilities)
			for field, flag := range sweepConfirmations {
				if _, ok := msg.Request[field]; ok {
					response[flag] = true
				}
			}
		}
		reply, err := json.Marshal(map[string]any{"type": "control_response", "response": map[string]any{"subtype": "success", "request_id": msg.RequestID, "response": response}})
		return reply, false, err
	case "user":
		reply, err := json.Marshal(map[string]any{
			"type": "result", "subtype": "success", "is_error": false, "result": "ok", "session_id": "00000000-0000-4000-8000-000000000001",
			"uuid": "00000000-0000-4000-8000-000000000002", "duration_ms": 1, "duration_api_ms": 1, "num_turns": 1, "total_cost_usd": 0,
			"usage": map[string]any{}, "modelUsage": map[string]any{}, "permission_denials": []any{}, "stop_reason": nil,
		})
		return reply, true, err
	}
	return nil, false, nil
}
