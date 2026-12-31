package fakeagent

import (
	"cmp"
	"context"
	"encoding/json"
	"fmt"
	"io"
	"os"
	"strings"
	"testing"
	"time"
)

const (
	methodHeadless      = "headless"
	headlessTaskBacklog = 64
)

type headlessTask struct {
	Harness      Harness         `json:"harness"`
	Chat         bool            `json:"chat,omitempty"`
	Prompt       string          `json:"prompt"`
	Images       []string        `json:"images,omitempty"`
	Composed     bool            `json:"composed,omitempty"`
	Priority     string          `json:"priority,omitempty"`
	Steered      bool            `json:"steered,omitempty"`
	Model        string          `json:"model,omitempty"`
	Effort       string          `json:"effort,omitempty"`
	Refusal      string          `json:"refusal,omitempty"`
	Instructions string          `json:"instructions,omitempty"`
	Snapshot     *bool           `json:"snapshot,omitempty"`
	MCPServers   json.RawMessage `json:"mcp_servers,omitempty"`
	Session      string          `json:"session,omitempty"`
	Remembers    []string        `json:"remembers,omitempty"`
	Beside       bool            `json:"beside,omitempty"`
	launchedAs
}

type launchedAs struct {
	Argv []string `json:"argv"`
	Env  []string `json:"env"`
	Dir  string   `json:"dir"`
}

type headlessAnswer struct {
	Text    string          `json:"text"`
	Failure string          `json:"failure,omitempty"`
	Tool    json.RawMessage `json:"tool,omitempty"`
	Ask     *ToolAsk        `json:"ask,omitempty"`
	// Used is the tokens the turn's last call holds of ClaudeContextWindow.
	Used            int64             `json:"used,omitempty"`
	CacheTTL        time.Duration     `json:"cache_ttl,omitempty"`
	Compaction      *claudeCompaction `json:"compaction,omitempty"`
	BackgroundTasks *[]string         `json:"background_tasks,omitempty"`
	Idle            bool              `json:"idle,omitempty"`
	OwnRun          *ToolAsk          `json:"own_run,omitempty"`
	// LimitResets is when the usage limit that fails the turn resets, in Unix seconds.
	LimitResets int64 `json:"limit_resets,omitempty"`
	Dies        bool  `json:"dies,omitempty"`
	// GoesOverTo is the model that a stand-in claude chat runs from its next turn on, though nobody asked it to.
	GoesOverTo string `json:"goes_over_to,omitempty"`
	// WeeklyLimit is what a Claude chat says of its account's week before it answers.
	WeeklyLimit *WeeklyLimit `json:"weekly_limit,omitempty"`
}

type claudeCompaction struct {
	Result string `json:"result,omitempty"`
	Before int64  `json:"before,omitempty"`
	After  int64  `json:"after,omitempty"`
}

// ClaudeContextWindow is the context window a stand-in claude chat reports in a result's modelUsage, Claude Code
// 2.1.353's on a 1M-context model.
const ClaudeContextWindow = 1_000_000

// CompactingPrompt is the prompt of the headless task a stand-in claude chat runs after it wrote a compaction's
// frames: the task's answer goes on with the turn.
const CompactingPrompt = "compacting"

// IdlePrompt is the prompt of the headless task a stand-in claude chat runs after a turn AnswerThenIdle ended, with
// no turn open.
const IdlePrompt = "idle"

// OwnRunPrompt is the prompt of the headless task a stand-in claude chat runs once it wrote the first output of a run
// that it started by itself: the task's answer ends that run.
const OwnRunPrompt = "own run"

// ToolAsk is a call a stand-in claude chat asks to make, through can_use_tool, before it answers its turn.
type ToolAsk struct {
	Name  string         `json:"name"`
	Input map[string]any `json:"input"`
	// Reason is the decision_reason the CLI sends with the request, as auto mode does when it leaves a call to the user.
	Reason string `json:"reason,omitempty"`
	// Says is what the agent writes before the call, a frame of its own as in the recording
	// background/agent-restarts-after-its-command.
	Says string `json:"says,omitempty"`
}

// PermissionPrompt starts the prompt of the headless task a stand-in claude chat runs once attn answered its
// can_use_tool: the rest is the answer's response, and the task's answer ends the turn.
const PermissionPrompt = "permission: "

type HeadlessTask struct {
	Harness Harness
	Prompt  string
	// Images is the base64 data of the images a stand-in claude chat's user message carried.
	Images       []string
	Composed     bool
	Priority     string
	Steered      bool
	Instructions string
	// Snapshot is the systemPromptSnapshot a stand-in claude chat's initialize asked for: nil when it asked for none.
	Snapshot *bool
	// MCPServers is the mcpServers JSON a stand-in claude chat's initialize received.
	MCPServers json.RawMessage
	Session    string
	// Remembers is what a stand-in claude chat's session holds from before the prompt, each "user: " or "assistant: "
	// and its words, oldest first.
	Remembers []string
	// Beside says that the prompt is a side_question, which opens no turn. An empty answer is what the CLI writes itself
	// when the model gives none.
	Beside bool
	Model  string
	Effort string
	Argv   []string
	Env    []string
	Dir    string
	answer chan headlessAnswer
	exited <-chan struct{}
	t      testing.TB
}

// JudgesATurn reports whether the task asks the turn classifier how an agent's turn ended.
func (task *HeadlessTask) JudgesATurn() bool {
	return strings.Contains(task.Prompt, "Classify how the agent's turn ended")
}

func (task *HeadlessTask) Answer(text string) {
	task.answer <- headlessAnswer{Text: text}
}

// AskToUse makes the turn ask to use a tool before it answers: the next headless task carries attn's answer.
func (task *HeadlessTask) AskToUse(ask ToolAsk) {
	task.answer <- headlessAnswer{Ask: &ask}
}

// AnswerWithContext answers, with the turn's last call holding used tokens of ClaudeContextWindow, as Claude Code
// reports them in the call's message_start and the result's modelUsage.
func (task *HeadlessTask) AnswerWithContext(text string, used int64) {
	task.answer <- headlessAnswer{Text: text, Used: used}
}

// AnswerWithCache answers, with the turn's last call holding used tokens of ClaudeContextWindow and writing a prompt
// cache of ttl (time.Hour for 1h, 5*time.Minute for 5m), as Claude Code reports cache_creation in message_start.
func (task *HeadlessTask) AnswerWithCache(text string, used int64, ttl time.Duration) {
	task.answer <- headlessAnswer{Text: text, Used: used, CacheTTL: ttl}
}

// AnswerWithCacheThenIdle answers with used tokens and a cache of ttl, optionally reporting running background tasks
// before the result, and then runs one IdlePrompt task with no turn open.
func (task *HeadlessTask) AnswerWithCacheThenIdle(text string, used int64, ttl time.Duration, backgroundTasks ...string) {
	ans := headlessAnswer{Text: text, Used: used, CacheTTL: ttl, Idle: true}
	if len(backgroundTasks) > 0 {
		ids := append([]string(nil), backgroundTasks...)
		ans.BackgroundTasks = &ids
	}
	task.answer <- ans
}

// SetBackgroundTasks writes Claude Code's system/background_tasks_changed frame with ids (empty to clear all running
// background tasks) and ends an IdlePrompt task.
func (task *HeadlessTask) SetBackgroundTasks(ids ...string) {
	list := append([]string{}, ids...)
	task.answer <- headlessAnswer{BackgroundTasks: &list}
}

// StartsRun ends an IdlePrompt task with a run that Claude Code starts by itself, as it does when a command it left in
// the background ends (attn-chat/background-command). The run's first output is call, which the CLI makes
// without asking. The next headless task, OwnRunPrompt, comes once that output is written.
func (task *HeadlessTask) StartsRun(call ToolAsk) {
	task.answer <- headlessAnswer{OwnRun: &call}
}

// AnswerThenIdle answers, and once the turn has ended runs one more headless task, IdlePrompt, with no turn open.
func (task *HeadlessTask) AnswerThenIdle(text string) {
	task.answer <- headlessAnswer{Text: text, Idle: true}
}

// StartCompacting writes Claude Code's system/status compacting, then runs the next headless task, CompactingPrompt.
func (task *HeadlessTask) StartCompacting() {
	task.answer <- headlessAnswer{Compaction: &claudeCompaction{}}
}

// Compacted writes the status Claude Code ends a compaction with, compact_result success, and its compact_boundary
// with trigger auto and the sizes before and after, then runs the next headless task, CompactingPrompt.
func (task *HeadlessTask) Compacted(before, after int64) {
	task.answer <- headlessAnswer{Compaction: &claudeCompaction{Result: "success", Before: before, After: after}}
}

func (task *HeadlessTask) Fail(message string) {
	task.answer <- headlessAnswer{Failure: message}
}

// FailAtUsageLimit fails the turn as Claude Code did in internal/sdkparity/corpus/recordings/errors/rate-limit-event:
// a rejected five-hour limit that resets at resets, then a failed result.
func (task *HeadlessTask) FailAtUsageLimit(resets time.Time) {
	task.answer <- headlessAnswer{Failure: "Usage limit reached", LimitResets: resets.Unix()}
}

// Die ends a stand-in claude chat's process in the middle of its turn, as a crash of the CLI does.
func (task *HeadlessTask) Die() {
	task.answer <- headlessAnswer{Dies: true}
}

// AwaitExited waits until the process running this task has exited.
func (task *HeadlessTask) AwaitExited() {
	task.t.Helper()
	select {
	case <-task.exited:
	case <-time.After(HangGuard):
		task.t.Fatalf("the headless %s task still runs %s after it should have exited", task.Harness, HangGuard)
	}
}

func (k *Kit) HeadlessTask() *HeadlessTask {
	k.t.Helper()
	select {
	case task := <-k.headless:
		return task
	case <-time.After(HangGuard):
		k.t.Fatalf("the daemon ran no headless task within %s%s", HangGuard, k.failureSummary())
		return nil
	}
}

func (k *Kit) receiveHeadlessTask(f *fake, params json.RawMessage) (headlessAnswer, error) {
	var asked headlessTask
	if err := json.Unmarshal(params, &asked); err != nil {
		return headlessAnswer{}, err
	}
	if asked.Refusal != "" {
		k.fail(fmt.Sprintf("fake %s cannot script this headless task: %s", asked.Harness, asked.Refusal))
		return headlessAnswer{Failure: asked.Refusal}, nil
	}
	if asked.Chat && lastLine(asked.Prompt) == ModelPrompt {
		return headlessAnswer{Text: "on " + cmp.Or(asked.Model, "default") + " at " + cmp.Or(asked.Effort, "default")}, nil
	}
	task := &HeadlessTask{Harness: asked.Harness, Prompt: asked.Prompt, Images: asked.Images, Composed: asked.Composed, Priority: asked.Priority, Steered: asked.Steered, Instructions: asked.Instructions, Snapshot: asked.Snapshot, MCPServers: asked.MCPServers, Session: asked.Session, Remembers: asked.Remembers, Beside: asked.Beside, Model: asked.Model, Effort: asked.Effort,
		Argv: asked.Argv, Env: asked.Env, Dir: asked.Dir, answer: make(chan headlessAnswer, 1), exited: f.peer.done, t: k.t}
	if answerer := k.headlessAnswerer(); answerer != nil {
		answerer(task)
		return <-task.answer, nil
	}
	select {
	case k.headless <- task:
	case <-f.peer.done:
		return headlessAnswer{}, errPeerClosed
	}
	select {
	case answer := <-task.answer:
		return answer, nil
	case <-f.peer.done:
		return headlessAnswer{}, errPeerClosed
	}
}

// ModelPrompt is the line the kit answers for a stand-in claude chat's turn, with "on <model> at <effort>" of what
// the turn runs on, as the scripted ACP agent's model script answers.
const ModelPrompt = "model"

func lastLine(prompt string) string {
	lines := strings.Split(strings.TrimSpace(prompt), "\n")
	return strings.TrimSpace(lines[len(lines)-1])
}

func (k *Kit) failUnansweredHeadlessTasks() {
	for {
		select {
		case task := <-k.headless:
			k.fail(fmt.Sprintf("the daemon ran a headless %s task the test never answered: %q", task.Harness, task.Prompt))
			task.Fail("the test never answered this task")
		default:
			return
		}
	}
}

type headlessRun struct {
	harness         Harness
	prompt          string
	model           string
	effort          string
	refusal         string
	providerRefusal string
	tools           map[string]*toolServer
	answer          func(text string) error
	fail            func(message string)
}

func (run headlessRun) serve(cfg config) int {
	if run.providerRefusal != "" {
		run.fail(run.providerRefusal)
		return 1
	}
	control, err := dialControl(cfg, nil)
	if err != nil {
		fmt.Fprintf(os.Stderr, "fake %s: %v\n", run.harness, err)
		return 1
	}
	defer control.close()
	var answer headlessAnswer
	dir, _ := os.Getwd()
	asked := headlessTask{Harness: run.harness, Prompt: run.prompt, Model: run.model, Effort: run.effort, Refusal: run.refusal,
		launchedAs: launchedAs{Argv: os.Args, Env: os.Environ(), Dir: dir}}
	if err := control.start().call(context.Background(), methodHeadless, asked, &answer); err != nil {
		fmt.Fprintf(os.Stderr, "fake %s: %v\n", run.harness, err)
		return 1
	}
	if answer.Tool != nil {
		if err := callTool(run.tools, answer.Tool); err != nil {
			fmt.Fprintf(os.Stderr, "fake %s: %v\n", run.harness, err)
			return 1
		}
	}
	if answer.Failure != "" {
		run.fail(answer.Failure)
		return 1
	}
	if err := run.answer(answer.Text); err != nil {
		fmt.Fprintf(os.Stderr, "fake %s: %v\n", run.harness, err)
		return 1
	}
	return 0
}

func headlessPrompt(positionals []string) string {
	if n := len(positionals); n > 0 && positionals[n-1] != "-" {
		return positionals[n-1]
	}
	prompt, _ := io.ReadAll(os.Stdin)
	return string(prompt)
}

func readInstructionsFile(path string) (string, error) {
	if path == "" {
		return "", nil
	}
	raw, err := os.ReadFile(path)
	return string(raw), err
}

func joinSystemPrompt(system, prompt string) string {
	if system = strings.TrimSpace(system); system == "" {
		return prompt
	}
	return system + "\n\n" + prompt
}

func printJSONLines(lines ...any) error {
	for _, line := range lines {
		data, err := json.Marshal(line)
		if err != nil {
			return err
		}
		if _, err := fmt.Fprintln(os.Stdout, string(data)); err != nil {
			return err
		}
	}
	return nil
}
