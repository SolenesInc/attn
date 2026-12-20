package fakeagent

import (
	"bufio"
	"cmp"
	"context"
	"encoding/json"
	"fmt"
	"os"
	"strconv"
	"strings"
	"sync"

	"github.com/google/uuid"
)

// claudeChat serves claude started as attn starts a chat's, whose initialize, first, sends attn's MCP server: it answers each control request,
// answers each turn through the test as a headless task whose prompt is the turn's messages' text, and writes each
// turn as Claude Code 2.1.353 writes one (attn-chat/text): running and its init as it starts, then the assistant
// message, the result and idle, all under one session id, the one --resume names when it resumes. An interrupt ends the open turn as the CLI ends an
// interrupted one (attn-chat/interrupt-during-tool), an error_during_execution result. Each frame carries its own
// uuid, as the CLI's do.
func claudeChat(cfg config, args parsedArgs, input *bufio.Reader, initialize []byte) int {
	c := &chatClaude{cfg: cfg, model: args.value("--model"), effort: args.value("--effort"), session: args.value("--resume")}
	if c.session == "" {
		c.session = "fake-claude-" + strconv.Itoa(os.Getpid())
	}
	for line := initialize; ; {
		if line == nil {
			read, err := input.ReadBytes('\n')
			if err != nil {
				return 0
			}
			line = read
		}
		var message struct {
			Type      string `json:"type"`
			RequestID string `json:"request_id"`
			Request   struct {
				Subtype      string `json:"subtype"`
				Model        string `json:"model"`
				Instructions string `json:"appendSystemPrompt"`
				Settings     struct {
					Effort string `json:"effortLevel"`
				} `json:"settings"`
			} `json:"request"`
			Message struct {
				Content json.RawMessage `json:"content"`
			} `json:"message"`
		}
		if err := json.Unmarshal(line, &message); err != nil {
			fmt.Fprintf(os.Stderr, "fake claude: %q is not JSON\n", line)
			return 1
		}
		switch message.Type {
		case "control_request":
			answer := map[string]any{}
			switch message.Request.Subtype {
			case "initialize":
				c.instructions = message.Request.Instructions
				answer = map[string]any{"models": ClaudeModels, "claude_code_version": ClaudeVersion, "account": claudeAccount(cfg), "mcp_servers_applied": true}
			case "set_model":
				c.mu.Lock()
				c.model = message.Request.Model
				c.mu.Unlock()
			case "apply_flag_settings":
				c.mu.Lock()
				c.effort = cmp.Or(message.Request.Settings.Effort, c.effort)
				c.mu.Unlock()
			case "interrupt":
				answer = map[string]any{"still_queued": []any{}}
			}
			c.write(map[string]any{"type": "control_response", "response": map[string]any{"subtype": "success", "request_id": message.RequestID, "response": answer}})
			if message.Request.Subtype == "interrupt" {
				c.interrupt()
			}
		case "user":
			c.queue(claudeText(message.Message.Content))
		}
		line = nil
	}
}

type chatClaude struct {
	cfg          config
	session      string
	instructions string
	mu           sync.Mutex
	model        string
	effort       string
	open         *chatTurn
	queued       []string
	n            int
}

type chatTurn struct {
	n           int
	interrupted bool
}

func (c *chatClaude) write(lines ...any) {
	c.mu.Lock()
	defer c.mu.Unlock()
	for _, l := range lines {
		if frame, ok := l.(map[string]any); ok && frame["type"] != "control_response" {
			frame["uuid"] = uuid.NewString()
		}
	}
	_ = printJSONLines(lines...)
}

// queue takes a user message as the CLI does: the next turn when none is open, else one more message for the turn
// after the open one, which takes every message queued by then (attn-chat/two-runs-one-batch).
func (c *chatClaude) queue(prompt string) {
	c.mu.Lock()
	if c.open != nil {
		c.queued = append(c.queued, prompt)
		c.mu.Unlock()
		return
	}
	c.mu.Unlock()
	c.turn(prompt)
}

func (c *chatClaude) next() {
	c.mu.Lock()
	queued := c.queued
	c.queued = nil
	c.mu.Unlock()
	if len(queued) > 0 {
		c.turn(strings.Join(queued, "\n"))
	}
}

func (c *chatClaude) turn(prompt string) {
	c.mu.Lock()
	c.n++
	turn := &chatTurn{n: c.n}
	c.open = turn
	model, effort := c.model, c.effort
	c.mu.Unlock()
	init := map[string]any{"type": "system", "subtype": "init", "session_id": c.session, "model": cmp.Or(model, ClaudeDefaultModel), "tools": []string{}, "mcp_servers": []string{}}
	c.write(map[string]any{"type": "system", "subtype": "session_state_changed", "state": "running", "sdk_host_only": true}, init)
	go func() {
		control, err := dialControl(c.cfg, nil)
		if err != nil {
			fmt.Fprintln(os.Stderr, "fake claude:", err)
			return
		}
		defer control.close()
		dir, _ := os.Getwd()
		var answer headlessAnswer
		asked := headlessTask{Harness: Claude, Chat: true, Prompt: prompt, Instructions: c.instructions, Session: c.session, Model: model, Effort: effort, launchedAs: launchedAs{Argv: os.Args, Env: os.Environ(), Dir: dir}}
		if err := control.start().call(context.Background(), methodHeadless, asked, &answer); err != nil {
			fmt.Fprintln(os.Stderr, "fake claude:", err)
			return
		}
		c.mu.Lock()
		ended := turn.interrupted
		if c.open == turn {
			c.open = nil
		}
		c.mu.Unlock()
		if ended {
			return
		}
		defer c.next()
		if answer.Failure != "" {
			c.write(c.result(true, answer.Failure), claudeIdle())
			return
		}
		c.answered(turn, model, answer.Text)
	}()
}

func (c *chatClaude) answered(turn *chatTurn, model, text string) {
	assistant := map[string]any{"type": "assistant", "session_id": c.session, "parent_tool_use_id": nil,
		"message": map[string]any{"id": "msg_fake_" + strconv.Itoa(turn.n), "role": "assistant", "type": "message", "model": model, "content": []any{map[string]any{"type": "text", "text": text}}}}
	c.write(assistant, c.result(false, text), claudeIdle())
}

func (c *chatClaude) interrupt() {
	c.mu.Lock()
	turn := c.open
	if turn != nil {
		turn.interrupted = true
		c.open = nil
	}
	c.queued = nil
	c.mu.Unlock()
	if turn != nil {
		result := c.result(true, "")
		result["terminal_reason"] = "aborted_tools"
		c.write(result, claudeIdle())
	}
}

func (c *chatClaude) result(failed bool, text string) map[string]any {
	result := claudeResult(failed, text)
	result["session_id"] = c.session
	return result
}
