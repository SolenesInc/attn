//go:build realclaude

package main_test

import (
	"bufio"
	"encoding/json"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/fsnotify/fsnotify"
	"github.com/google/uuid"

	"github.com/victorarias/attn/internal/claudemod"
	"github.com/victorarias/attn/internal/daemon"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/fakeclaudeapi"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestAgentMessageReachesRealClaudeThroughTheMod(t *testing.T) {
	t.Parallel()
	claude, err := exec.LookPath("claude")
	if err != nil {
		t.Skip("claude is not on PATH")
	}
	model := fakeclaudeapi.Start(t)
	s := testworld.NewStack(t, testworld.WithRealClaude(claude))
	work := s.Path("shop")
	configDir := filepath.Join(s.Dir, "toolhome", ".claude")
	writeClaudeConfig(t, claude, configDir, work)
	s.Vars = append(s.Vars,
		"CLAUDE_CONFIG_DIR="+configDir,
		"ANTHROPIC_BASE_URL="+model.URL,
		"ANTHROPIC_API_KEY="+fakeclaudeapi.APIKey,
		"CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC=1",
		"DISABLE_AUTOUPDATER=1",
	)
	s.Start()
	const reviewer = "rev-1111-2222"
	register(t, s, reviewer, "reviewer")

	app := s.App()
	recipient := s.Spawn(app, fakeagent.Claude, work)
	t.Cleanup(func() {
		if t.Failed() {
			t.Logf("recipient screen:\n%s", s.Attn("agent", "peek", recipient).Stdout)
		}
	})
	s.AwaitTimer(claudemod.PollHoldTimer)

	mark := len(app.Log())
	if sent := s.Run(testworld.Invocation{Args: []string{"agent", "msg", recipient, "the discount is applied after tax"}, Session: reviewer}); sent.Code != 0 {
		t.Fatalf("attn agent msg exited %d: %s%s", sent.Code, sent.Stdout, sent.Stderr)
	}
	const ring = "unread items in your attn inbox"
	model.AwaitPrompt(t, ring)
	working := testworld.AwaitSessionSince(app, mark, recipient, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })
	testworld.AwaitStateAfter(app, working, func(s protocol.Session) bool { return s.State != protocol.SessionStateWorking })

	if row := awaitClaudeRow(t, configDir, claudeUserRows, ring); row.Origin.Kind != "plugin" || row.Origin.Name != "attn" {
		t.Fatalf("Claude recorded the ring with origin %+v, want the attn plugin's; it was typed, not handed to the mod", row.Origin)
	}
}

func TestRealClaudesFirstTurnOnItsBriefHasAttnsTools(t *testing.T) {
	t.Parallel()
	claude, err := exec.LookPath("claude")
	if err != nil {
		t.Skip("claude is not on PATH")
	}
	model := fakeclaudeapi.Start(t)
	s := testworld.NewStack(t, testworld.WithRealClaude(claude))
	work := s.Path("shop")
	configDir := filepath.Join(s.Dir, "toolhome", ".claude")
	writeClaudeConfig(t, claude, configDir, work)
	s.Vars = append(s.Vars,
		"CLAUDE_CONFIG_DIR="+configDir,
		"ANTHROPIC_BASE_URL="+model.URL,
		"ANTHROPIC_API_KEY="+fakeclaudeapi.APIKey,
		"CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC=1",
		"DISABLE_AUTOUPDATER=1",
	)
	s.Start()

	const brief = "write the migration guide"
	app := s.App()
	delegate := s.Spawn(app, fakeagent.Claude, work, func(m *protocol.SpawnSessionMessage) { m.InitialPrompt = protocol.Ptr(brief) })
	t.Cleanup(func() {
		if t.Failed() {
			t.Logf("delegate screen:\n%s", s.Attn("agent", "peek", delegate).Stdout)
		}
	})

	if offered := model.AwaitToolsOffered(t, brief); !slices.Contains(offered, "mcp__attn__attn_do") {
		t.Fatalf("the first request offered %q, want attn's tools among them", offered)
	}
}

func TestRefusingAPermissionQuestionLeavesRealClaudeFreeToTakeMessages(t *testing.T) {
	for _, tc := range []struct {
		name string
		key  string
	}{
		{"with No", "2"},
		{"with Esc", "\x1b"},
	} {
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			claude, err := exec.LookPath("claude")
			if err != nil {
				t.Skip("claude is not on PATH")
			}
			model := fakeclaudeapi.Start(t)
			s := testworld.NewStack(t, testworld.WithRealClaude(claude))
			work := s.Path("shop")
			configDir := filepath.Join(s.Dir, "toolhome", ".claude")
			writeClaudeConfig(t, claude, configDir, work)
			settings := fmt.Sprintf(`{"permissions":{"ask":["Bash"]},"hooks":{"Notification":[{"matcher":"permission_prompt","hooks":[{"type":"command","command":"curl -s %s%s"}]}]}}`, model.URL, fakeclaudeapi.QuestionWaitingPath)
			if err := os.WriteFile(filepath.Join(configDir, "settings.json"), []byte(settings), 0o600); err != nil {
				t.Fatal(err)
			}
			s.Vars = append(s.Vars,
				"CLAUDE_CONFIG_DIR="+configDir,
				"ANTHROPIC_BASE_URL="+model.URL,
				"ANTHROPIC_API_KEY="+fakeclaudeapi.APIKey,
				"CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC=1",
				"DISABLE_AUTOUPDATER=1",
			)
			s.Start()
			const reviewer = "rev-1111-2222"
			register(t, s, reviewer, "reviewer")

			app := s.App()
			recipient := s.Spawn(app, fakeagent.Claude, work)
			t.Cleanup(func() {
				if t.Failed() {
					t.Logf("recipient screen:\n%s", s.Attn("agent", "peek", recipient).Stdout)
				}
			})
			s.AwaitTimer(claudemod.PollHoldTimer)

			app.TypeLine(recipient, fakeclaudeapi.ToolPrompt)
			testworld.AwaitSession(app, recipient, func(s protocol.Session) bool { return s.State == protocol.SessionStatePendingApproval })
			const held = "held through the question"
			app.Send(protocol.SessionAnnotationsSubmitMessage{Cmd: protocol.CmdSessionAnnotationsSubmit, RequestID: "held", SessionID: protocol.SessionID(recipient), Text: held})
			if taken := testworld.Await(app, protocol.EventSessionAnnotationsSubmitResult, func(r protocol.SessionAnnotationsSubmitResultMessage) bool {
				return r.RequestID == "held"
			}); taken.Status != "delivered" {
				t.Fatalf("the annotation was answered %+v, want it taken during the question", taken)
			}
			model.AwaitPrompt(t, fakeclaudeapi.QuestionWaitingPath)
			app.Send(protocol.PtyInputMessage{Cmd: protocol.CmdPtyInput, ID: protocol.TerminalID(app.Terminal(recipient)), Data: tc.key})
			model.AwaitPrompt(t, held)

			const later = "the discount is applied after tax"
			if sent := s.Run(testworld.Invocation{Args: []string{"agent", "msg", recipient, later}, Session: reviewer}); sent.Code != 0 {
				t.Fatalf("attn agent msg exited %d: %s%s", sent.Code, sent.Stdout, sent.Stderr)
			}
			model.AwaitPrompt(t, "unread items in your attn inbox")
		})
	}
}

type claudeUserRow struct {
	Text   string
	Origin struct {
		Kind string `json:"kind"`
		Name string `json:"name"`
	}
}

func claudeUserRows(t *testing.T, configDir string) []claudeUserRow {
	t.Helper()
	var rows []claudeUserRow
	for _, line := range claudeTranscriptLines(t, configDir) {
		var entry struct {
			Type    string          `json:"type"`
			Origin  json.RawMessage `json:"origin"`
			Message struct {
				Content json.RawMessage `json:"content"`
			} `json:"message"`
		}
		if json.Unmarshal(line, &entry) != nil || entry.Type != "user" {
			continue
		}
		var row claudeUserRow
		row.Text = fakeclaudeapi.ContentText(entry.Message.Content)
		if len(entry.Origin) > 0 {
			_ = json.Unmarshal(entry.Origin, &row.Origin)
		}
		rows = append(rows, row)
	}
	return rows
}

// awaitClaudeRow returns the row that holds every text, of those read reads from Claude's transcript
// (claudeUserRows or claudeMidTurnRows), waiting for Claude to write it: Claude writes a row some time after it
// takes the input, and a short turn can end first.
func awaitClaudeRow(t *testing.T, configDir string, read func(*testing.T, string) []claudeUserRow, texts ...string) claudeUserRow {
	t.Helper()
	conversations, err := filepath.Glob(filepath.Join(configDir, "projects", "*"))
	if err != nil || len(conversations) == 0 {
		t.Fatalf("find Claude's transcript under %s: %v (found %d)", configDir, err, len(conversations))
	}
	watcher, err := fsnotify.NewWatcher()
	if err != nil {
		t.Fatal(err)
	}
	defer watcher.Close()
	for _, dir := range conversations {
		if err := watcher.Add(dir); err != nil {
			t.Fatal(err)
		}
	}
	hung := time.After(fakeagent.HangGuard)
	for {
		rows := read(t, configDir)
		if i := slices.IndexFunc(rows, func(r claudeUserRow) bool {
			return !slices.ContainsFunc(texts, func(text string) bool { return !strings.Contains(r.Text, text) })
		}); i >= 0 {
			return rows[i]
		}
		select {
		case <-watcher.Events:
		case err := <-watcher.Errors:
			t.Fatalf("watch Claude's transcript: %v", err)
		case <-hung:
			t.Fatalf("Claude's transcript has no row with %q after %s; rows: %+v", texts, fakeagent.HangGuard, rows)
		}
	}
}

// claudeMidTurnRows reads the input Claude took into a running turn: what was typed, and what a plugin submitted
// without waiting for the turn to end.
func claudeMidTurnRows(t *testing.T, configDir string) []claudeUserRow {
	t.Helper()
	var rows []claudeUserRow
	for _, line := range claudeTranscriptLines(t, configDir) {
		var entry struct {
			Type       string `json:"type"`
			Attachment struct {
				Type   string          `json:"type"`
				Prompt json.RawMessage `json:"prompt"`
				Origin json.RawMessage `json:"origin"`
			} `json:"attachment"`
		}
		if json.Unmarshal(line, &entry) != nil || entry.Type != "attachment" || entry.Attachment.Type != "queued_command" {
			continue
		}
		var row claudeUserRow
		row.Text = fakeclaudeapi.ContentText(entry.Attachment.Prompt)
		if len(entry.Attachment.Origin) > 0 {
			_ = json.Unmarshal(entry.Attachment.Origin, &row.Origin)
		}
		rows = append(rows, row)
	}
	return rows
}

func claudeTranscriptLines(t *testing.T, configDir string) [][]byte {
	t.Helper()
	files, err := filepath.Glob(filepath.Join(configDir, "projects", "*", "*.jsonl"))
	if err != nil || len(files) == 0 {
		t.Fatalf("find Claude's transcript under %s: %v (found %d)", configDir, err, len(files))
	}
	var lines [][]byte
	for _, file := range files {
		f, err := os.Open(file)
		if err != nil {
			t.Fatal(err)
		}
		scanner := bufio.NewScanner(f)
		scanner.Buffer(nil, 16<<20)
		for scanner.Scan() {
			lines = append(lines, slices.Clone(scanner.Bytes()))
		}
		f.Close()
	}
	return lines
}

const enablePromptSuggestions = "CLAUDE_CODE_ENABLE_PROMPT_SUGGESTION=true"

func TestAgentPeekLabelsARealClaudeSuggestionAndNotATypedDraft(t *testing.T) {
	t.Parallel()
	s, app, session, model, _ := realModdedClaude(t, enablePromptSuggestions)
	requirePeekLabelsOnlyTheSuggestion(t, s, app, session, model)
}

func requirePeekLabelsOnlyTheSuggestion(t *testing.T, s *testworld.Stack, app *testworld.Peer, session string, model *fakeclaudeapi.Model) {
	t.Helper()
	app.Watch(session)

	release := model.HoldSuggestion("keep the gate, harvest-it")
	defer release()
	for _, prompt := range []string{"land-the-checkout-fix", "what-is-left-now"} {
		mark := len(app.Log())
		modelMark := model.Mark()
		app.Type(session, prompt, "keyboard")
		app.AwaitScreen(session, prompt)
		app.Type(session, "\r", "keyboard")
		model.AwaitPromptSince(t, modelMark, prompt)
		working := testworld.AwaitSessionSince(app, mark, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })
		testworld.AwaitStateAfter(app, working, func(s protocol.Session) bool { return s.State != protocol.SessionStateWorking })
	}
	model.AwaitPrompt(t, fakeclaudeapi.SuggestionPrompt)
	release()
	app.AwaitScreen(session, "harvest-it")
	if !peekSaysSuggestion(t, s, session) {
		t.Errorf("peek does not label Claude's suggestion:\n%s", s.Attn("agent", "peek", session).Stdout)
	}

	const draft = "discount-field-first"
	app.Type(session, draft, "keyboard")
	app.AwaitScreen(session, draft)
	if peekSaysSuggestion(t, s, session) {
		t.Errorf("peek labels a typed draft as a suggestion:\n%s", s.Attn("agent", "peek", session).Stdout)
	}
}

func writeClaudeConfig(t *testing.T, claude, configDir, work string) {
	t.Helper()
	if err := fakeclaudeapi.WriteClaudeConfig(claude, configDir, work); err != nil {
		t.Fatal(err)
	}
}

func realClaudeRunningATool(t *testing.T) (*testworld.Stack, *testworld.Peer, *fakeclaudeapi.Model, string, *os.File) {
	t.Helper()
	return realClaudeRunningAToolTypedBy(t, (*testworld.Peer).TypeLine)
}

func realClaudeRunningAToolTypedBy(t *testing.T, typeLine func(app *testworld.Peer, session, line string)) (*testworld.Stack, *testworld.Peer, *fakeclaudeapi.Model, string, *os.File) {
	t.Helper()
	s, app, model, recipient, work := realClaudeThatRunsBash(t)
	const longTask = "run the long task"
	fifo := makeFifo(t, filepath.Join(work, "tool.fifo"))
	model.RunBashAfter(longTask, "cat "+fifo)
	typeLine(app, recipient, longTask)
	return s, app, model, recipient, toolReading(t, fifo)
}

// realClaudeThatRunsBash starts real Claude with attn's mod, allowed to run `cat`, and returns once the mod polls.
func realClaudeThatRunsBash(t *testing.T) (*testworld.Stack, *testworld.Peer, *fakeclaudeapi.Model, string, string) {
	t.Helper()
	return realClaudeThatRunsBashLaunched(t, false)
}

// realClaudeThatRunsBashLaunched starts real Claude as realClaudeThatRunsBash does. With beforeItsModReportedStops it
// starts as an attn from before the mod reported stops launched it: with the command Stop hook in its settings, and
// without the variable that has the mod report them.
func realClaudeThatRunsBashLaunched(t *testing.T, beforeItsModReportedStops bool) (*testworld.Stack, *testworld.Peer, *fakeclaudeapi.Model, string, string) {
	t.Helper()
	claude, err := exec.LookPath("claude")
	if err != nil {
		t.Skip("claude is not on PATH")
	}
	launched := claude
	if beforeItsModReportedStops {
		launched = filepath.Join(t.TempDir(), "claude")
		if err := os.WriteFile(launched, []byte("#!/bin/sh\nunset ATTN_CLAUDE_MOD_REPORTS_STOPS\nexec "+claude+" \"$@\"\n"), 0o700); err != nil {
			t.Fatal(err)
		}
	}
	model := fakeclaudeapi.Start(t)
	s := testworld.NewStack(t, testworld.WithRealClaude(launched))
	work := s.Path("shop")
	configDir := filepath.Join(s.Dir, "toolhome", ".claude")
	writeClaudeConfig(t, claude, configDir, work)
	settings := map[string]any{"permissions": map[string]any{"allow": []string{"Bash(cat:*)"}}}
	if beforeItsModReportedStops {
		stop := "ATTN_SOCKET_PATH=" + s.Socket + " " + testworld.AttnBinary(t) + ` _hook-stop "$ATTN_TERMINAL_ID"`
		settings["hooks"] = map[string]any{"Stop": []any{map[string]any{"matcher": "*", "hooks": []any{map[string]string{"type": "command", "command": stop}}}}}
	}
	encoded, err := json.Marshal(settings)
	if err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(configDir, "settings.json"), encoded, 0o600); err != nil {
		t.Fatal(err)
	}
	s.Vars = append(s.Vars,
		"CLAUDE_CONFIG_DIR="+configDir,
		"ANTHROPIC_BASE_URL="+model.URL,
		"ANTHROPIC_API_KEY="+fakeclaudeapi.APIKey,
		"CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC=1",
		"DISABLE_AUTOUPDATER=1",
	)
	s.Start()
	app := s.TrustedApp()
	recipient := s.Spawn(app, fakeagent.Claude, work)
	t.Cleanup(func() {
		if t.Failed() {
			t.Logf("recipient screen:\n%s", s.Attn("agent", "peek", recipient).Stdout)
		}
	})
	s.AwaitTimer(claudemod.PollHoldTimer)
	return s, app, model, recipient, work
}

// toolReading waits until Claude's tool opens fifo, and returns its writing end: closing it ends the tool.
func toolReading(t *testing.T, fifo string) *os.File {
	t.Helper()
	opened := make(chan *os.File, 1)
	go func() {
		toolRunning, err := os.OpenFile(fifo, os.O_WRONLY, 0)
		if err == nil {
			opened <- toolRunning
		}
	}()
	select {
	case toolRunning := <-opened:
		return toolRunning
	case <-time.After(fakeagent.HangGuard):
		t.Fatalf("Claude did not start the tool within %s", fakeagent.HangGuard)
		return nil
	}
}

func quickCapture(t *testing.T, app *testworld.Peer, recipient, words string) string {
	t.Helper()
	capture := uuid.NewString()
	if _, err := app.QuickCapture(protocol.QuickCaptureSendMessage{
		Cmd: protocol.CmdQuickCaptureSend, CaptureID: capture, Content: words, AttachmentIds: []string{},
		Mailbox: protocol.QuickCaptureMailbox{Kind: protocol.QuickCaptureMailboxKindSession, SessionID: protocol.Ptr(protocol.SessionID(recipient))},
	}); err != nil {
		t.Fatal(err)
	}
	testworld.Await(app, protocol.EventQuickCaptureRead, func(m protocol.QuickCaptureReadMessage) bool { return m.CaptureID == capture })
	return capture
}

func TestAQuickCaptureRealClaudesModHoldsThroughADaemonRestartComesBackUnreadAtEsc(t *testing.T) {
	t.Parallel()
	s, app, model, recipient, toolRunning := realClaudeRunningATool(t)
	defer toolRunning.Close()

	const words = "check the rounding"
	capture := quickCapture(t, app, recipient, words)

	s.Stop()
	s.Start()
	app = s.TrustedApp()
	s.AwaitTimer(claudemod.PollHoldTimer)

	app.Send(protocol.PtyInputMessage{Cmd: protocol.CmdPtyInput, ID: protocol.TerminalID(app.Terminal(recipient)), Data: "\x1b"})
	testworld.Await(app, protocol.EventQuickCaptureUnread, func(m protocol.QuickCaptureUnreadMessage) bool { return m.CaptureID == capture })

	mark := model.Mark()
	app.TypeLine(recipient, "carry on")
	model.AwaitPromptSince(t, mark, words)
}

// advanceWhileTheModPolls moves the stepped clock by d once Claude's mod holds a poll open, so the daemon does not take
// the jump for a mod that fell silent.
func advanceWhileTheModPolls(s *testworld.Stack, d time.Duration) {
	s.T.Helper()
	s.AwaitArmed(claudemod.PollHoldTimer)
	s.Advance(d)
}

func typedByAnAgent(app *testworld.Peer, session, line string) {
	app.Type(session, line+"\r", "agent")
}

func TestMailToRealClaudeStoppedAfterAQueuedPromptIsTypedWhenTheStopHoldEndsAndLaterMailGoesThroughTheMod(t *testing.T) {
	t.Parallel()
	s, app, model, recipient, toolRunning := realClaudeRunningAToolTypedBy(t, typedByAnAgent)
	defer toolRunning.Close()
	const reviewer = "rev-1111-2222"
	register(t, s, reviewer, "reviewer")
	configDir := filepath.Join(s.Dir, "toolhome", ".claude")

	const queued = "frame this so we can set a new goal"
	typedByAnAgent(app, recipient, queued)
	app.AwaitScreen(recipient, queued)
	mark := model.Mark()
	app.Type(recipient, "\x1b", "agent")
	model.AwaitPromptSince(t, mark, queued)
	app.AwaitScreen(recipient, "Noted.")
	testworld.AwaitSession(app, recipient, func(s protocol.Session) bool {
		return s.State != protocol.SessionStateWorking && protocol.Deref(s.StateReason) != "turn_aborted"
	})

	mark = model.Mark()
	const ring = "unread items in your attn inbox"
	if sent := s.Run(testworld.Invocation{Args: []string{"agent", "msg", recipient, "the discount is applied after tax"}, Session: reviewer}); sent.Code != 0 {
		t.Fatalf("attn agent msg exited %d: %s%s", sent.Code, sent.Stdout, sent.Stderr)
	}
	app.AwaitScreen(recipient, fmt.Sprintf("Waiting in attn — sent after your next prompt, or %d min after you stopped", int(harness.StopHold.Minutes())))
	if prompts := model.Prompts()[mark:]; slices.ContainsFunc(prompts, func(p string) bool { return strings.Contains(p, ring) }) {
		t.Fatalf("the ring reached the model during the stop hold: %q", prompts)
	}

	turnAfter := func(logMark int) {
		t.Helper()
		working := testworld.AwaitSessionSince(app, logMark, recipient, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })
		testworld.AwaitStateAfter(app, working, func(s protocol.Session) bool { return s.State != protocol.SessionStateWorking })
	}
	recorded := func(text string) claudeUserRow {
		t.Helper()
		return awaitClaudeRow(t, configDir, claudeUserRows, text)
	}

	logMark := len(app.Log())
	s.AwaitTimer(daemon.StopHoldTimer)
	advanceWhileTheModPolls(s, harness.StopHold)
	model.AwaitPromptSince(t, mark, ring)
	turnAfter(logMark)
	if row := recorded(ring); row.Origin.Kind == "plugin" {
		t.Fatalf("Claude recorded the ring with origin %+v once the stop hold ended, want it typed into the terminal", row.Origin)
	}

	const words = "check the rounding"
	mark, logMark = model.Mark(), len(app.Log())
	quickCapture(t, app, recipient, words)
	model.AwaitPromptSince(t, mark, words)
	turnAfter(logMark)
	if row := recorded(words); row.Origin.Kind != "plugin" || row.Origin.Name != "attn" {
		t.Fatalf("Claude recorded the capture after the typed ring with origin %+v, want the attn plugin's: Claude still refused the mod", row.Origin)
	}
}

func TestAMultiLineMessageRealClaudesModHoldsReachesItAsAPromptAfterTheTurn(t *testing.T) {
	t.Parallel()
	s, app, model, recipient, toolRunning := realClaudeRunningATool(t)
	defer toolRunning.Close()

	quickCapture(t, app, recipient, "check the rounding\n\nthen the totals")

	if err := toolRunning.Close(); err != nil {
		t.Fatal(err)
	}
	model.AwaitPrompt(t, "check the rounding\n\nthen the totals")
	app.AwaitScreen(recipient, "then the totals")

	screen := s.Attn("agent", "peek", recipient).Stdout
	if strings.Contains(screen, "\uFFFD") {
		t.Errorf("the screen shows U+FFFD for the message's line breaks:\n%s", screen)
	}
	turnEnd, prompt := strings.Index(screen, "Noted."), strings.Index(screen, "check the rounding")
	if turnEnd < 0 || prompt < turnEnd {
		t.Errorf("the message does not follow the end of the running turn as a prompt of its own:\n%s", screen)
	}
	if strings.Contains(screen, "check the rounding then the totals") || !strings.Contains(screen, "then the totals") {
		t.Errorf("the screen does not show the message's lines as the user wrote them:\n%s", screen)
	}
}

func TestTheUsersWordsReachRealClaudeAsTypedOnlyWhileItsGoalKeepsTheTurnGoing(t *testing.T) {
	t.Parallel()
	s, app, model, recipient, work := realClaudeThatRunsBash(t)
	configDir := filepath.Join(s.Dir, "toolhome", ".claude")
	const reviewer = "rev-1111-2222"
	register(t, s, reviewer, "reviewer")

	const condition, ring = "the totals are checked", "unread items in your attn inbox"
	beforeTheCheck := makeFifo(t, filepath.Join(work, "before-the-check.fifo"))
	afterTheCheck := makeFifo(t, filepath.Join(work, "after-the-check.fifo"))
	afterTheGoal := makeFifo(t, filepath.Join(work, "after-the-goal.fifo"))
	model.RunBashAfter(condition, "cat "+beforeTheCheck)
	model.RunBashAfter(fakeclaudeapi.GoalUnmetReason, "cat "+afterTheCheck)
	model.RunBashAfter(ring, "cat "+afterTheGoal)
	const wordsAfterTheGoal = "and attach the receipts"
	afterTheWords := makeFifo(t, filepath.Join(work, "after-the-words.fifo"))
	model.RunBashAfter(wordsAfterTheGoal, "cat "+afterTheWords)
	logMark := len(app.Log())
	typedByAnAgent(app, recipient, "/goal "+condition)
	firstTool := toolReading(t, beforeTheCheck)
	defer firstTool.Close()
	goalTurn := testworld.AwaitSessionSince(app, logMark, recipient, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })

	const heldWords, laterWords = "check the rounding", "then the totals"
	app.Send(protocol.SessionAnnotationsSubmitMessage{Cmd: protocol.CmdSessionAnnotationsSubmit, RequestID: "held", SessionID: protocol.SessionID(recipient), Text: heldWords})
	if taken := testworld.Await(app, protocol.EventSessionAnnotationsSubmitResult, func(r protocol.SessionAnnotationsSubmitResultMessage) bool {
		return r.RequestID == "held"
	}); taken.Status != "delivered" {
		t.Fatalf("the annotation was answered %+v, want the mod to hold it", taken)
	}

	mark := model.Mark()
	if err := firstTool.Close(); err != nil {
		t.Fatal(err)
	}
	secondTool := toolReading(t, afterTheCheck)
	defer secondTool.Close()
	app.AwaitScreen(recipient, heldWords)
	quickCapture(t, app, recipient, laterWords)
	if sent := s.Run(testworld.Invocation{Args: []string{"agent", "msg", recipient, "the discount is applied after tax"}, Session: reviewer}); sent.Code != 0 {
		t.Fatalf("attn agent msg exited %d: %s%s", sent.Code, sent.Stdout, sent.Stderr)
	}
	model.MeetGoal()
	if err := secondTool.Close(); err != nil {
		t.Fatal(err)
	}
	for _, words := range []string{heldWords, laterWords} {
		model.AwaitPromptSince(t, mark, words)
	}
	testworld.AwaitStateAfter(app, goalTurn, func(s protocol.Session) bool { return s.State != protocol.SessionStateWorking })

	for _, words := range []string{heldWords, laterWords} {
		if row := awaitClaudeRow(t, configDir, claudeMidTurnRows, words); row.Origin.Kind != "human" {
			t.Errorf("Claude took %q into the goal's turn with origin %+v, want it typed, as the user's", words, row.Origin)
		}
	}

	nextTool := toolReading(t, afterTheGoal)
	defer nextTool.Close()
	quickCapture(t, app, recipient, wordsAfterTheGoal)
	app.AwaitScreen(recipient, "attn sends this when the turn ends")
	if err := nextTool.Close(); err != nil {
		t.Fatal(err)
	}
	lastTool := toolReading(t, afterTheWords)
	defer lastTool.Close()
	logMark = len(app.Log())
	if err := lastTool.Close(); err != nil {
		t.Fatal(err)
	}
	testworld.AwaitSessionSince(app, logMark, recipient, func(s protocol.Session) bool { return s.State != protocol.SessionStateWorking })
	for _, text := range []string{ring, wordsAfterTheGoal} {
		if row := awaitClaudeRow(t, configDir, claudeUserRows, text); row.Origin.Kind != "plugin" || row.Origin.Name != "attn" {
			t.Errorf("Claude recorded %q with origin %+v, want the attn plugin's", text, row.Origin)
		}
	}
}
