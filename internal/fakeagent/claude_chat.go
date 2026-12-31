package fakeagent

import (
	"bufio"
	"cmp"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"os"
	"slices"
	"strconv"
	"strings"
	"sync"
	"time"

	"github.com/google/uuid"
)

// claudeChat serves claude started as attn starts a chat's, which keeps its session on disk, unlike a one-shot's: it answers each control request,
// answers each turn through the test as a headless task whose prompt is the turn's messages' text, and writes each
// turn as Claude Code 2.1.353 writes one (attn-chat/text): running and its init as it starts, then the assistant
// message, the result and idle, all under one session id, the one --resume names when it resumes. An interrupt ends the open turn as the CLI ends an
// interrupted one (attn-chat/interrupt-during-tool), an error_during_execution result. Each frame carries its own
// uuid, as the CLI's do. It says what became of each user message sent with a uuid (command_lifecycle): one sent at
// priority next while a turn runs starts when the turn's words end, in the same run (turns/priority-next-during-text).
// A message whose uuid it has read before it drops without a word, as 2.1.353 and 2.1.354 did in probes on 2026-12-22.
func claudeChat(cfg config, args parsedArgs, input *bufio.Reader, initialize []byte) int {
	control, err := dialControl(cfg, nil)
	if err != nil {
		fmt.Fprintf(os.Stderr, "fake claude: %v\n", err)
		return 1
	}
	defer control.close()
	control.start()
	c := &chatClaude{control: control, unnamed: modelClaudeRunsUnasked(cfg), model: args.value("--model"), effort: args.value("--effort"), session: args.value("--resume")}
	resumed := c.session
	if c.session == "" || args.has("--fork-session") {
		c.session = "fake-claude-" + strconv.Itoa(os.Getpid())
	}
	if c.memory, err = openClaudeSession(cfg, c.session, resumed, args.value("--resume-session-at")); err != nil {
		var gone noClaudeMessage
		if !errors.As(err, &gone) {
			fmt.Fprintln(os.Stderr, "fake claude:", err)
			return 1
		}
		failed := c.result(true, "")
		failed["errors"] = []string{"No message found with message.uuid of: " + string(gone)}
		c.write(failed)
		return 1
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
				CancelQueued bool            `json:"cancel_queued"`
				Question     string          `json:"question"`
				Settings     struct {
					Effort string `json:"effortLevel"`
				} `json:"settings"`
			} `json:"request"`
			Message struct {
				Content json.RawMessage `json:"content"`
			} `json:"message"`
			UUID           string `json:"uuid"`
			Priority       string `json:"priority"`
			ClientComposed bool   `json:"client_composed"`
		}
		if err := json.Unmarshal(line, &message); err != nil {
			fmt.Fprintf(os.Stderr, "fake claude: %q is not JSON\n", line)
			return 1
		}
		switch message.Type {
		case "control_request":
			if message.Request.Subtype == "side_question" {
				go c.answerBeside(message.RequestID, message.Request.Question)
				break
			}
			answer := map[string]any{}
			switch message.Request.Subtype {
			case "initialize":
				c.instructions, c.snapshot, c.mcpServers = message.Request.Instructions, message.Request.Snapshot, message.Request.McpServers
				models, err := claudeModels(cfg)
				if err != nil {
					models = ClaudeModels
				}
				answer = map[string]any{
					"models":              models,
					"claude_code_version": ClaudeVersion,
					"account":             claudeAccount(cfg),
					"commands":            claudeInitCommands,
				}
				if len(c.mcpServers) > 0 {
					answer["mcp_servers_applied"] = true
				}
			case "set_model":
				c.mu.Lock()
				c.model = message.Request.Model
				c.mu.Unlock()
			case "apply_flag_settings":
				c.mu.Lock()
				c.effort = cmp.Or(message.Request.Settings.Effort, c.effort)
				c.mu.Unlock()
			case "interrupt":
				if message.Request.CancelQueued {
					answer = map[string]any{"still_queued": []any{}, "cancelled": c.cancelQueued()}
				} else {
					answer = map[string]any{"still_queued": c.stillQueued()}
				}
			}
			c.write(map[string]any{"type": "control_response", "response": map[string]any{"subtype": "success", "request_id": message.RequestID, "response": answer}})
			if message.Request.Subtype == "interrupt" {
				c.interrupt()
			}
		case "control_response":
			c.answeredAsk(line)
		case "user":
			if message.UUID != "" && slices.Contains(c.read, message.UUID) {
				break
			}
			c.read = append(c.read, message.UUID)
			c.queue(queuedUser{prompt: claudeText(message.Message.Content), images: claudeImages(message.Message.Content), uuid: message.UUID, composed: message.ClientComposed, priority: message.Priority})
		}
		line = nil
	}
}

// answerBeside answers a side_question as Claude Code 2.1.358 did in probes on 2026-12-27 (seed s-qf5c4n): from what the
// session holds, with no frame of a turn, and with nothing of it kept. synthetic marks words of the CLI's own.
func (c *chatClaude) answerBeside(request, question string) {
	c.mu.Lock()
	model := c.model
	c.mu.Unlock()
	dir, _ := os.Getwd()
	answer, err := c.headless(headlessTask{Harness: Claude, Chat: true, Beside: true, Prompt: question, Session: c.session, Remembers: c.memory.remembers(), Model: model, launchedAs: launchedAs{Argv: os.Args, Env: os.Environ(), Dir: dir}})
	if err != nil {
		fmt.Fprintln(os.Stderr, "fake claude:", err)
		return
	}
	if answer.Dies {
		os.Exit(1)
	}
	said := map[string]any{"response": answer.Text, "synthetic": false}
	if answer.Text == "" {
		said = map[string]any{"response": "(No answer available for this side question. Try again, or ask in the main conversation.)", "synthetic": true}
	}
	c.write(map[string]any{"type": "control_response", "response": map[string]any{"subtype": "success", "request_id": request, "response": said}})
}

type chatClaude struct {
	control      *rpcPeer
	session      string
	instructions string
	snapshot     *bool
	mcpServers   json.RawMessage
	unnamed      string // the model it runs while nobody has named one
	mu           sync.Mutex
	model        string
	effort       string
	open         *chatTurn
	queued       []queuedUser
	n            int
	asks         map[string]chan json.RawMessage
	asked        int
	read         []string
	memory       *claudeSession
}

// claudeWaiting is the method of the ACPRead each user message a stand-in claude keeps while its turn runs makes.
const claudeWaiting = "claude waiting"

var claudeInitCommands = []map[string]any{
	{"name": "compact", "builtin": true, "argumentHint": "<optional custom summarization instructions>", "description": "Free up context by summarizing the conversation so far"},
	{"name": "clear", "builtin": true, "argumentHint": "[name]", "description": "Start a new session with empty context"},
	{"name": "effort", "builtin": true, "argumentHint": "<low|medium|high|max>", "description": "Set the model's effort level"},
	{"name": "model", "builtin": true, "argumentHint": "<model>", "description": "Set the AI model for Claude Code"},
}

type queuedUser struct {
	prompt   string
	images   []string
	uuid     string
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
			id := uuid.NewString()
			frame["uuid"] = id
			if frame["type"] == "assistant" {
				c.remember(id, "assistant: "+claudeSaid(frame))
			}
		}
	}
	_ = printJSONLines(lines...)
}

func (c *chatClaude) remember(id, said string) {
	if err := c.memory.hear(id, said); err != nil {
		fmt.Fprintln(os.Stderr, "fake claude:", err)
	}
}

func claudeSaid(assistant map[string]any) string {
	message, _ := json.Marshal(assistant["message"])
	var said struct {
		Content json.RawMessage `json:"content"`
	}
	_ = json.Unmarshal(message, &said)
	return claudeText(said.Content)
}

// queue takes a user message as the CLI does: the next turn when none is open, else one more message for the turn
// after the open one, which takes every message queued by then (attn-chat/two-runs-one-batch).
func (c *chatClaude) queue(message queuedUser) {
	c.lifecycle("queued", message)
	c.mu.Lock()
	if c.open != nil {
		message.steered = true
		c.queued = append(c.queued, message)
		c.mu.Unlock()
		_ = c.control.call(context.Background(), methodACPRead, ACPRead{Method: claudeWaiting, Text: message.prompt}, nil)
		return
	}
	c.mu.Unlock()
	c.turn(message)
}

// recall returns what the session holds before messages, and adds them to it.
func (c *chatClaude) recall(messages []queuedUser) []string {
	remembers := c.memory.remembers()
	for _, m := range messages {
		c.remember(m.uuid, "user: "+m.prompt)
	}
	return remembers
}

func (c *chatClaude) next() {
	c.mu.Lock()
	queued := c.queued
	c.queued = nil
	c.mu.Unlock()
	if len(queued) > 0 {
		c.turn(queued...)
	}
}

// batch is messages as the one the CLI makes of them.
func batch(messages []queuedUser) queuedUser {
	prompts := make([]string, len(messages))
	var one queuedUser
	for i, m := range messages {
		prompts[i] = m.prompt
		one.images = append(one.images, m.images...)
		one.composed = one.composed || m.composed
		one.priority = cmp.Or(one.priority, m.priority)
		one.steered = one.steered || m.steered
	}
	one.prompt = strings.Join(prompts, "\n")
	return one
}

// lifecycle writes what became of each of messages sent with a uuid.
func (c *chatClaude) lifecycle(state string, messages ...queuedUser) {
	for _, m := range messages {
		if m.uuid != "" {
			c.write(map[string]any{"type": "command_lifecycle", "command_uuid": m.uuid, "state": state, "session_id": c.session})
		}
	}
}

// cancelQueued drops the queued messages an interrupt cancels and returns their uuids.
func (c *chatClaude) cancelQueued() []string {
	c.mu.Lock()
	queued := c.queued
	c.queued = nil
	c.mu.Unlock()
	c.lifecycle("cancelled", queued...)
	return uuidsOf(queued)
}

func (c *chatClaude) stillQueued() []string {
	c.mu.Lock()
	defer c.mu.Unlock()
	return uuidsOf(c.queued)
}

func uuidsOf(messages []queuedUser) []string {
	uuids := []string{}
	for _, m := range messages {
		if m.uuid != "" {
			uuids = append(uuids, m.uuid)
		}
	}
	return uuids
}

// ended closes turn, unless messages at priority next wait for its words to end: those it returns, and turn goes on.
func (c *chatClaude) ended(turn *chatTurn) (steers []queuedUser, interrupted bool) {
	c.mu.Lock()
	defer c.mu.Unlock()
	if turn.interrupted {
		return nil, true
	}
	var rest []queuedUser
	for _, m := range c.queued {
		if m.priority == "next" {
			steers = append(steers, m)
		} else {
			rest = append(rest, m)
		}
	}
	c.queued = rest
	if len(steers) == 0 {
		c.open = nil
	}
	return steers, false
}

func (c *chatClaude) turn(messages ...queuedUser) {
	first := batch(messages)
	c.mu.Lock()
	c.n++
	turn := &chatTurn{n: c.n}
	c.open = turn
	model, effort := c.model, c.effort
	c.mu.Unlock()
	c.write(c.running(model)...)
	c.lifecycle("started", messages...)
	go func() {
		dir, _ := os.Getwd()
		asked := headlessTask{Harness: Claude, Chat: true, Prompt: first.prompt, Images: first.images, Composed: first.composed, Priority: first.priority, Steered: first.steered, Instructions: c.instructions, Snapshot: c.snapshot, MCPServers: c.mcpServers, Session: c.session, Remembers: c.recall(messages), Model: model, Effort: effort, launchedAs: launchedAs{Argv: os.Args, Env: os.Environ(), Dir: dir}}
		answer, err := c.headless(asked)
		if err != nil {
			fmt.Fprintln(os.Stderr, "fake claude:", err)
			return
		}
		steers, interrupted := c.ended(turn)
		for len(steers) > 0 {
			c.write(c.said(turn, model, answer)...)
			c.lifecycle("completed", messages...)
			c.lifecycle("started", steers...)
			messages = steers
			steer := batch(steers)
			asked.Remembers = c.recall(steers)
			asked.Prompt, asked.Images, asked.Composed, asked.Priority, asked.Steered = steer.prompt, steer.images, steer.composed, steer.priority, true
			if answer, err = c.headless(asked); err != nil {
				fmt.Fprintln(os.Stderr, "fake claude:", err)
				return
			}
			steers, interrupted = c.ended(turn)
		}
		if interrupted {
			return
		}
		defer c.next()
		if answer.Dies {
			os.Exit(1)
		}
		if answer.GoesOverTo != "" {
			c.mu.Lock()
			c.model = answer.GoesOverTo
			c.mu.Unlock()
		}
		if answer.LimitResets != 0 {
			c.write(map[string]any{"type": "rate_limit_event", "session_id": c.session, "rate_limit_info": map[string]any{"status": "rejected", "resetsAt": answer.LimitResets, "rateLimitType": "five_hour", "utilization": 1, "isUsingOverage": false}})
		}
		if answer.Failure != "" {
			c.write(c.result(true, answer.Failure), claudeIdle())
			return
		}
		c.write(c.said(turn, model, answer)...)
		c.lifecycle("completed", messages...)
		c.write(claudeIdle())
		if answer.Idle {
			asked.Prompt = IdlePrompt
			idleAnswer, err := c.headless(asked)
			if err != nil {
				fmt.Fprintln(os.Stderr, "fake claude:", err)
			} else if idleAnswer.OwnRun != nil {
				c.ownRun(asked, *idleAnswer.OwnRun)
			} else if idleAnswer.BackgroundTasks != nil {
				c.write(c.backgroundTasks(*idleAnswer.BackgroundTasks))
			}
		}
	}()
}

// running is the frames a turn starts with.
func (c *chatClaude) running(model string) []any {
	return []any{
		map[string]any{"type": "system", "subtype": "session_state_changed", "state": "running", "sdk_host_only": true},
		map[string]any{"type": "system", "subtype": "init", "session_id": c.session, "model": reportedByClaude(cmp.Or(model, c.unnamed)), "tools": []string{}, "mcp_servers": []string{}},
	}
}

// ownRun is a turn that no user message started, whose first output is call.
func (c *chatClaude) ownRun(asked headlessTask, call ToolAsk) {
	c.mu.Lock()
	c.n++
	turn := &chatTurn{n: c.n}
	c.open = turn
	c.mu.Unlock()
	n := strconv.Itoa(turn.n)
	message := func(kind string, message map[string]any) map[string]any {
		return map[string]any{"type": kind, "session_id": c.session, "parent_tool_use_id": nil, "message": message}
	}
	use := map[string]any{"type": "tool_use", "id": "toolu_fake_own_" + n, "name": call.Name, "input": call.Input}
	c.write(append(c.running(asked.Model), message("assistant", map[string]any{"id": "msg_fake_own_" + n, "role": "assistant", "type": "message", "content": []any{use}}))...)
	asked.Prompt = OwnRunPrompt
	answer, err := c.headless(asked)
	if err != nil {
		fmt.Fprintln(os.Stderr, "fake claude:", err)
		return
	}
	if _, interrupted := c.ended(turn); interrupted {
		return
	}
	result := map[string]any{"type": "tool_result", "tool_use_id": use["id"], "content": "done"}
	c.write(message("user", map[string]any{"role": "user", "content": []any{result}}))
	c.write(append(c.said(turn, asked.Model, answer), claudeIdle())...)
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
	assistant := func(message string, content map[string]any) map[string]any {
		return map[string]any{"type": "assistant", "session_id": c.session, "parent_tool_use_id": nil,
			"message": map[string]any{"id": message + n, "role": "assistant", "type": "message", "content": []any{content}}}
	}
	if ask.Says != "" {
		c.write(assistant("msg_fake_says_", map[string]any{"type": "text", "text": ask.Says}))
	}
	asked := map[string]any{"subtype": "can_use_tool", "tool_name": ask.Name, "input": ask.Input, "tool_use_id": toolUse}
	if ask.Reason != "" {
		asked["decision_reason"] = ask.Reason
	}
	use := map[string]any{"type": "tool_use", "id": toolUse, "name": ask.Name, "input": ask.Input}
	c.write(assistant("msg_fake_ask_", use), map[string]any{"type": "control_request", "request_id": id, "request": asked})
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

// said is the frames of the turn's words and its result.
func (c *chatClaude) said(turn *chatTurn, model string, answer headlessAnswer) []any {
	id := "msg_fake_" + strconv.Itoa(turn.n)
	assistant := map[string]any{"type": "assistant", "session_id": c.session, "parent_tool_use_id": nil,
		"message": map[string]any{"id": id, "role": "assistant", "type": "message", "model": model, "content": []any{map[string]any{"type": "text", "text": answer.Text}}}}
	result := c.result(false, answer.Text)
	var limit []any
	if answer.WeeklyLimit != nil {
		limit = append(limit, c.weeklyLimit(*answer.WeeklyLimit))
	}
	if answer.Used == 0 {
		lines := append(limit, assistant)
		if answer.BackgroundTasks != nil {
			lines = append(lines, c.backgroundTasks(*answer.BackgroundTasks))
		}
		return append(lines, result)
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
	result["modelUsage"] = map[string]any{reportedByClaude(cmp.Or(model, c.unnamed)): map[string]any{"contextWindow": ClaudeContextWindow}}
	lines := append(limit, started, assistant)
	if answer.BackgroundTasks != nil {
		lines = append(lines, c.backgroundTasks(*answer.BackgroundTasks))
	}
	return append(lines, result)
}

// WeeklyLimit is how much of its week an account used, from 0 to 1, and when the week ends, in seconds since the epoch.
type WeeklyLimit struct {
	Utilization float64 `json:"utilization"`
	ResetsAt    int64   `json:"resets_at"`
}

// weeklyLimit is the frame Claude Code 2.1.358 sends on a subscription far from its limits: the limit it names is the
// five-hour one, and only unifiedWindows says how much is used.
func (c *chatClaude) weeklyLimit(week WeeklyLimit) map[string]any {
	fiveHours := map[string]any{"utilization": 0.02, "resetsAt": week.ResetsAt, "status": "allowed"}
	return map[string]any{"type": "rate_limit_event", "session_id": c.session, "rate_limit_info": map[string]any{
		"status": "allowed", "resetsAt": week.ResetsAt, "rateLimitType": "five_hour", "overageStatus": "rejected", "isUsingOverage": false,
		"unifiedWindows": map[string]any{
			"five_hour": fiveHours,
			"seven_day": map[string]any{"utilization": week.Utilization, "resetsAt": week.ResetsAt, "status": "allowed"},
		},
	}}
}

// BackgroundStart is when a stand-in claude chat's first background command started, in ms since the epoch. Each
// later one in the list started 1 ms after the one before it.
const BackgroundStart = 1797899052379

func (c *chatClaude) backgroundTasks(ids []string) map[string]any {
	tasks := make([]any, 0, len(ids))
	for i, id := range ids {
		tasks = append(tasks, map[string]any{"task_id": id, "task_type": "local_bash", "description": "Run " + id, "start_time": BackgroundStart + int64(i)})
	}
	return map[string]any{"type": "system", "subtype": "background_tasks_changed", "session_id": c.session, "tasks": tasks}
}

// interrupt ends the open turn, and a message still queued then runs as the next one (interrupt/with-queued-message).
func (c *chatClaude) interrupt() {
	c.mu.Lock()
	turn := c.open
	if turn != nil {
		turn.interrupted = true
		c.open = nil
	}
	c.mu.Unlock()
	if turn != nil {
		result := c.result(true, "")
		result["terminal_reason"] = "aborted_tools"
		c.write(result, claudeIdle())
		c.next()
	}
}

func (c *chatClaude) result(failed bool, text string) map[string]any {
	result := claudeResult(failed, text)
	result["session_id"] = c.session
	return result
}
