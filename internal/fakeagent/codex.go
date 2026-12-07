package fakeagent

import (
	"encoding/json"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"strings"
	"time"

	"github.com/google/uuid"
)

const codexBusyGlyph = "⠋ "

var codexComposer = composer{prompt: "› "}

var codexFlags = flagSpec{
	values: map[string]bool{"-c": true, "-C": true, "--cd": true, "--add-dir": true, "--model": true, "-m": true, "--remote": true},
}

type codex struct {
	cfg          config
	term         *terminal
	hooks        hookSet
	cwd          string
	conversation string
	transcript   string
	model        string
	serviceTier  string
	turnID       string
	lastThread   string
	approvals    CodexPermissions
}

var codexExecFlags = flagSpec{
	values: map[string]bool{
		"-c": true, "-m": true, "--model": true, "--sandbox": true, "--add-dir": true,
		"--output-last-message": true, "--output-schema": true,
	},
}

func runCodex(cfg config) int {
	if native := readVersionFile(filepath.Join(programDir(), codexNpmNativeFile), ""); native != "" {
		return runNpmShim(native)
	}
	if len(os.Args) > 1 && os.Args[1] == "--version" {
		return codexPrintVersion(cfg)
	}
	if len(os.Args) > 2 && os.Args[1] == "doctor" && os.Args[2] == "--json" {
		return codexDoctor(cfg)
	}
	if len(os.Args) == 2 && os.Args[1] == "update" {
		return codexUpdate(cfg)
	}
	if len(os.Args) > 1 && os.Args[1] == "app-server" {
		if codexServerFlags.parse(os.Args[2:]).value("--listen") != "" {
			return runCodexAppServer(cfg)
		}
		return codexModelDiscovery()
	}
	if args := codexFlags.parse(os.Args[1:]); args.value("--remote") != "" {
		if args.value("--add-dir") != "" {
			fmt.Fprintln(os.Stderr, "Error: --add-dir is not supported with --remote. Configure additional workspace roots on the server.")
			return 1
		}
		if len(args.positionals) > 1 && args.positionals[0] == "resume" && codexPermissionOverride(args) {
			fmt.Fprintln(os.Stderr, "Error: "+codexRemoteResumeRefusal)
			return 1
		}
		return serve(cfg, codexComposer, &codexRemote{cfg: cfg, version: installedCodexVersion()})
	}
	if len(os.Args) > 1 && os.Args[1] == "exec" {
		return codexExec(codexExecFlags.parse(os.Args[2:])).serve(cfg)
	}
	fmt.Fprintln(os.Stderr, "fake codex runs only as `app-server --listen`, a `--remote` TUI, `exec` or a version command: attn runs every Codex session on its app server")
	return 2
}

const codexRemoteResumeRefusal = "Permission overrides are not supported when resuming a remote task."

func codexPermissionOverride(args parsedArgs) bool {
	if args.has("--dangerously-bypass-approvals-and-sandbox") {
		return true
	}
	for _, override := range args.values["-c"] {
		key, _, _ := strings.Cut(override, "=")
		switch strings.TrimSpace(key) {
		case "approval_policy", "approvals_reviewer", "sandbox_mode", "default_permissions":
			return true
		}
	}
	return false
}

func codexExec(args parsedArgs) headlessRun {
	run := headlessRun{harness: Codex, model: args.value("-m", "--model")}
	instructions := ""
	for _, override := range args.values["-c"] {
		if effort, ok := strings.CutPrefix(override, "model_reasoning_effort="); ok {
			run.effort = strings.Trim(effort, `"`)
		}
		if quoted, ok := strings.CutPrefix(override, "model_instructions_file="); ok {
			var path string
			if err := json.Unmarshal([]byte(quoted), &path); err != nil {
				run.refusal = "codex exec with a model_instructions_file that is not a TOML string: " + quoted
				continue
			}
			var err error
			if instructions, err = readInstructionsFile(path); err != nil {
				run.refusal = "codex exec with an unreadable model_instructions_file: " + err.Error()
			}
		}
	}
	run.prompt = joinSystemPrompt(instructions, headlessPrompt(args.positionals))
	if servers, ok := codexToolServers(args.values["-c"]); ok {
		run.tools = servers
	} else {
		run.refusal = "codex exec with an MCP server that has no command"
	}
	if path := args.value("--output-schema"); path != "" {
		run.providerRefusal = codexSchemaRefusal(path)
	}
	thread := uuid.NewString()
	run.answer = func(text string) error {
		if path := args.value("--output-last-message"); path != "" {
			if err := os.WriteFile(path, []byte(text), 0o600); err != nil {
				return err
			}
		}
		return printJSONLines(
			map[string]any{"type": "thread.started", "thread_id": thread},
			map[string]any{"type": "turn.started"},
			map[string]any{"type": "item.completed", "item": map[string]any{"id": "item_0", "type": "agent_message", "text": text}},
			map[string]any{"type": "turn.completed", "usage": map[string]any{"input_tokens": FakeTokensIn, "cached_input_tokens": FakeCachedTokensIn, "output_tokens": FakeTokensOut}},
		)
	}
	run.fail = func(message string) {
		_ = printJSONLines(
			map[string]any{"type": "thread.started", "thread_id": thread},
			map[string]any{"type": "turn.started"},
			map[string]any{"type": "error", "message": message},
			map[string]any{"type": "turn.failed", "error": map[string]any{"message": message}},
		)
	}
	return run
}

func (c *codex) sessionsDir() string {
	return filepath.Join(c.cfg.CodexHome, "sessions")
}

func codexRolloutPath(sessions, conversation string, started time.Time) string {
	return filepath.Join(sessions, started.Format("2006/01/02"),
		"rollout-"+started.Format("2006-01-02T15-04-05")+"-"+conversation+".jsonl")
}

func codexSessionMeta(conversation, cwd, originator string, started time.Time) map[string]any {
	stamp := started.Format(time.RFC3339Nano)
	return map[string]any{
		"timestamp": stamp,
		"type":      "session_meta",
		"payload": map[string]any{
			"id":         conversation,
			"timestamp":  stamp,
			"cwd":        cwd,
			"originator": originator,
			"source":     "cli",
		},
	}
}

func (c *codex) restingTitle() string {
	return filepath.Base(c.cwd)
}

func (c *codex) hookInput(event string, extra map[string]any) map[string]any {
	input := map[string]any{
		"session_id":      c.conversation,
		"transcript_path": c.transcript,
		"cwd":             c.cwd,
		"hook_event_name": event,
		"model":           c.model,
		"permission_mode": "default",
	}
	if c.turnID != "" {
		input["turn_id"] = c.turnID
	}
	for key, value := range extra {
		input[key] = value
	}
	return input
}

func (c *codex) reply(text string, afterStop bool) error {
	if afterStop {
		return errors.New("the codex fake does not script a reply written after its Stop hook")
	}
	err := appendLines(c.transcript,
		codexEvent("agent_message", text),
		map[string]any{
			"timestamp": now(),
			"type":      "response_item",
			"payload": map[string]any{
				"type":    "message",
				"role":    "assistant",
				"content": []map[string]any{{"type": "output_text", "text": text}},
			},
		},
	)
	if err == nil {
		err = appendLines(c.transcript, c.usageLines(text)...)
	}
	if err != nil {
		return err
	}
	c.term.print(text)
	c.term.title(c.restingTitle())
	return c.hooks.run("Stop", "", c.hookInput("Stop", map[string]any{
		"stop_hook_active":       false,
		"last_assistant_message": text,
	}))
}

func (c *codex) halt() error {
	c.term.title(c.restingTitle())
	return appendLines(c.transcript, map[string]any{
		"timestamp": now(),
		"type":      "event_msg",
		"payload":   map[string]any{"type": "turn_aborted", "turn_id": c.turnID, "reason": "interrupted"},
	})
}

func codexEvent(kind, message string) map[string]any {
	return map[string]any{
		"timestamp": now(),
		"type":      "event_msg",
		"payload":   map[string]any{"type": kind, "message": message},
	}
}
