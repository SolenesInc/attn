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
	"time"

	"github.com/google/uuid"
)

// claudeChat serves claude started as attn starts a chat's, whose initialize, first, sends attn's MCP server: it answers each control request,
// answers each turn through the test as a headless task whose prompt is the turn's messages' text, and writes each
// turn as Claude Code 2.1.353 writes one (attn-chat/text): running and its init as it starts, then the assistant
// message, the result and idle, all under one session id, the one --resume names when it resumes. An interrupt ends the open turn as the CLI ends an
// interrupted one (attn-chat/interrupt-during-tool), an error_during_execution result. Each frame carries its own
// uuid, as the CLI's do.
func claudeChat(cfg config, args parsedArgs, input *bufio.Reader, initialize []byte) int {
	control, err := dialControl(cfg, nil)
	if err != nil {
		fmt.Fprintf(os.Stderr, "fake claude: %v\n", err)
		return 1
	}
	defer control.close()
	control.start()
	c := &chatClaude{control: control, model: args.value("--model"), effort: args.value("--effort"), session: args.value("--resume")}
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
				Subtype      string          `json:"subtype"`
				Model        string          `json:"model"`
				Instructions string          `json:"appendSystemPrompt"`
				Snapshot     *bool           `json:"systemPromptSnapshot"`
				McpServers   json.RawMessage `json:"mcpServers"`
				Settings     struct {
					Effort string `json:"effortLevel"`
				} `json:"settings"`
			} `json:"request"`
			Message struct {
				Content json.RawMessage `json:"content"`
			} `json:"message"`
			Priority       string `json:"priority"`
			ClientComposed bool   `json:"client_composed"`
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
				c.instructions, c.snapshot, c.mcpServers = message.Request.Instructions, message.Request.Snapshot, message.Request.McpServers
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
		case "control_response":
			c.answeredAsk(line)
		case "user":
			c.queue(queuedUser{prompt: claudeText(message.Message.Content), images: claudeImages(message.Message.Content), composed: message.ClientComposed, priority: message.Priority})
		}
		line = nil
	}
}

type chatClaude struct {
	control      *rpcPeer
	session      string
	instructions string
	snapshot     *bool
	mcpServers   json.RawMessage
	mu           sync.Mutex
	model        string
	effort       string
	open         *chatTurn
	queued       []queuedUser
	n            int
	asks         map[string]chan json.RawMessage
	asked        int
}

type queuedUser struct {
	prompt   string
	images   []string
	composed bool
	priority string
	steered  bool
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
func (c *chatClaude) queue(user queuedUser) {
	c.mu.Lock()
	if c.open != nil {
		user.steered = true
		c.queued = append(c.queued, user)
		c.mu.Unlock()
		return
	}
	c.mu.Unlock()
	c.turn(user)
}

func (c *chatClaude) next() {
	c.mu.Lock()
	queued := c.queued
	c.queued = nil
	c.mu.Unlock()
	if len(queued) > 0 {
		prompts := make([]string, len(queued))
		var batch queuedUser
		for i, q := range queued {
			prompts[i] = q.prompt
			batch.images = append(batch.images, q.images...)
			batch.composed = batch.composed || q.composed
			batch.priority = cmp.Or(batch.priority, q.priority)
			batch.steered = batch.steered || q.steered
		}
		batch.prompt = strings.Join(prompts, "\n")
		c.turn(batch)
	}
}

func (c *chatClaude) turn(user queuedUser) {
	c.mu.Lock()
	c.n++
	turn := &chatTurn{n: c.n}
	c.open = turn
	model, effort := c.model, c.effort
	c.mu.Unlock()
	init := map[string]any{"type": "system", "subtype": "init", "session_id": c.session, "model": cmp.Or(model, ClaudeDefaultModel), "tools": []string{}, "mcp_servers": []string{}}
	c.write(map[string]any{"type": "system", "subtype": "session_state_changed", "state": "running", "sdk_host_only": true}, init)
	go func() {
		dir, _ := os.Getwd()
		asked := headlessTask{Harness: Claude, Chat: true, Prompt: user.prompt, Images: user.images, Composed: user.composed, Priority: user.priority, Steered: user.steered, Instructions: c.instructions, Snapshot: c.snapshot, MCPServers: c.mcpServers, Session: c.session, Model: model, Effort: effort, launchedAs: launchedAs{Argv: os.Args, Env: os.Environ(), Dir: dir}}
		answer, err := c.headless(asked)
		if err != nil {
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
		c.answered(turn, model, answer)
		if answer.Idle {
			asked.Prompt = IdlePrompt
			idleAnswer, err := c.headless(asked)
			if err != nil {
				fmt.Fprintln(os.Stderr, "fake claude:", err)
			} else if idleAnswer.BackgroundTasks != nil {
				c.write(c.backgroundTasks(*idleAnswer.BackgroundTasks))
			}
		}
	}()
}

// headless runs asked and the headless tasks its answers lead to, writing the frames each asks for, and returns the
// answer that ends them.
func (c *chatClaude) headless(asked headlessTask) (headlessAnswer, error) {
	for {
		var answer headlessAnswer
		if err := c.control.call(context.Background(), methodHeadless, asked, &answer); err != nil {
			return answer, err
		}
		switch {
		case answer.Ask != nil:
			asked.Prompt = PermissionPrompt + string(c.askToUse(*answer.Ask))
		case answer.Compaction != nil:
			c.write(c.compaction(*answer.Compaction)...)
			asked.Prompt = CompactingPrompt
		default:
			return answer, nil
		}
	}
}

// compaction is the frames Claude Code 2.1.353 writes as it compacts (context/automatic-compact).
func (c *chatClaude) compaction(step claudeCompaction) []any {
	status := map[string]any{"type": "system", "subtype": "status", "status": nil, "session_id": c.session}
	if step.Result == "" {
		status["status"] = "compacting"
		return []any{status}
	}
	status["compact_result"] = "success"
	boundary := map[string]any{"type": "system", "subtype": "compact_boundary", "session_id": c.session, "compact_metadata": map[string]any{"trigger": "auto", "pre_tokens": step.Before, "post_tokens": step.After}}
	return []any{status, boundary}
}

// askToUse asks to make the call as the CLI asks in the default permission mode: the assistant's tool_use, then
// can_use_tool naming it, and returns the response attn writes.
func (c *chatClaude) askToUse(ask ToolAsk) json.RawMessage {
	c.mu.Lock()
	c.asked++
	n := strconv.Itoa(c.asked)
	id, toolUse := "ask-"+n, "toolu_fake_"+n
	reply := make(chan json.RawMessage, 1)
	if c.asks == nil {
		c.asks = map[string]chan json.RawMessage{}
	}
	c.asks[id] = reply
	c.mu.Unlock()
	use := map[string]any{"type": "tool_use", "id": toolUse, "name": ask.Name, "input": ask.Input}
	assistant := map[string]any{"type": "assistant", "session_id": c.session, "parent_tool_use_id": nil,
		"message": map[string]any{"id": "msg_fake_ask_" + n, "role": "assistant", "type": "message", "content": []any{use}}}
	asked := map[string]any{"subtype": "can_use_tool", "tool_name": ask.Name, "input": ask.Input, "tool_use_id": toolUse}
	if ask.Reason != "" {
		asked["decision_reason"] = ask.Reason
	}
	c.write(assistant, map[string]any{"type": "control_request", "request_id": id, "request": asked})
	return <-reply
}

// answeredAsk hands attn's response to the can_use_tool that waits on it. A response no ask waits on, such as a
// second answer to one, runs as a headless task of its own, which no test answers.
func (c *chatClaude) answeredAsk(line []byte) {
	var frame struct {
		Response struct {
			RequestID string          `json:"request_id"`
			Response  json.RawMessage `json:"response"`
		} `json:"response"`
	}
	if json.Unmarshal(line, &frame) != nil || !strings.HasPrefix(frame.Response.RequestID, "ask-") {
		return
	}
	c.mu.Lock()
	reply := c.asks[frame.Response.RequestID]
	delete(c.asks, frame.Response.RequestID)
	c.mu.Unlock()
	if reply != nil {
		reply <- frame.Response.Response
		return
	}
	go func() {
		var answer headlessAnswer
		_ = c.control.call(context.Background(), methodHeadless, headlessTask{Harness: Claude, Chat: true, Prompt: "a second " + PermissionPrompt + string(frame.Response.Response), Session: c.session}, &answer)
	}()
}

func (c *chatClaude) answered(turn *chatTurn, model string, answer headlessAnswer) {
	id := "msg_fake_" + strconv.Itoa(turn.n)
	assistant := map[string]any{"type": "assistant", "session_id": c.session, "parent_tool_use_id": nil,
		"message": map[string]any{"id": id, "role": "assistant", "type": "message", "model": model, "content": []any{map[string]any{"type": "text", "text": answer.Text}}}}
	result := c.result(false, answer.Text)
	if answer.Used == 0 {
		lines := []any{assistant}
		if answer.BackgroundTasks != nil {
			lines = append(lines, c.backgroundTasks(*answer.BackgroundTasks))
		}
		lines = append(lines, result, claudeIdle())
		c.write(lines...)
		return
	}
	usage := map[string]any{"input_tokens": answer.Used}
	if answer.CacheTTL > 0 {
		written := answer.Used - 2
		if written < 1 {
			written = answer.Used
		}
		creation := map[string]any{"ephemeral_5m_input_tokens": int64(0), "ephemeral_1h_input_tokens": int64(0)}
		if answer.CacheTTL == 5*time.Minute {
			creation["ephemeral_5m_input_tokens"] = written
		} else {
			creation["ephemeral_1h_input_tokens"] = written
		}
		usage = map[string]any{
			"input_tokens":                answer.Used - written,
			"cache_creation_input_tokens": written,
			"cache_read_input_tokens":     int64(0),
			"cache_creation":              creation,
		}
	}
	started := map[string]any{"type": "stream_event", "session_id": c.session, "parent_tool_use_id": nil,
		"event": map[string]any{"type": "message_start", "message": map[string]any{"id": id, "usage": usage}}}
	result["modelUsage"] = map[string]any{cmp.Or(model, ClaudeDefaultModel): map[string]any{"contextWindow": ClaudeContextWindow}}
	lines := []any{started, assistant}
	if answer.BackgroundTasks != nil {
		lines = append(lines, c.backgroundTasks(*answer.BackgroundTasks))
	}
	lines = append(lines, result, claudeIdle())
	c.write(lines...)
}

func (c *chatClaude) backgroundTasks(ids []string) map[string]any {
	tasks := make([]any, 0, len(ids))
	for _, id := range ids {
		tasks = append(tasks, map[string]any{"task_id": id, "task_type": "local_agent", "description": "background task"})
	}
	return map[string]any{"type": "system", "subtype": "background_tasks_changed", "session_id": c.session, "tasks": tasks}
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
