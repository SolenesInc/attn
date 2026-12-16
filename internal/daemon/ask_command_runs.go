package daemon

import (
	"context"
	"errors"
	"fmt"
	"os/exec"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"time"
	"unicode/utf8"

	"github.com/google/uuid"

	"github.com/victorarias/attn/internal/ask"
	"github.com/victorarias/attn/internal/inbox"
	"github.com/victorarias/attn/internal/prompts"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/pty"
	"github.com/victorarias/attn/internal/store"
	"github.com/victorarias/attn/internal/transcript"
)

const (
	// The first screens of gh, npm and docker sign-ins and of ssh-keygen (spike s-7qqgjf, 2026-12-07) hold at most
	// 8 lines and 311 bytes; a wrangler sign-in's OAuth link is one 377-byte line, so 20 such lines are 7.5 KiB.
	askCommandTailLines = 20
	askCommandTailBytes = 16 << 10
)

// askCommandOpen is a command block of an open ask that a spawn runs, as the block's machine checked it.
type askCommandOpen struct {
	stored    store.Ask
	command   ask.Command
	shell     string
	refused   string
	unpasted  bool
	openShell protocol.SessionID
}

func lastRunOf(runs []store.AskCommandRun, command int) *store.AskCommandRun {
	var last *store.AskCommandRun
	for i := range runs {
		if runs[i].Command == command && (last == nil || runs[i].Run > last.Run) {
			last = &runs[i]
		}
	}
	return last
}

// prepareAskCommand reads the block a spawn names with ask_command and places the spawn on the block's machine,
// in its folder, after that machine checked the block with its shell's parser.
func (d *Daemon) prepareAskCommand(msg *protocol.SpawnSessionMessage) (*askCommandOpen, error) {
	if msg.Placement == nil || msg.Placement.AskCommand == nil {
		return nil, nil
	}
	askID, index := strings.TrimSpace(protocol.Deref(msg.Placement.AskID)), *msg.Placement.AskCommand
	if askID == "" {
		return nil, protocol.Refuse(protocol.RefusalInvalidInput, "placement rule: ask_command names a block of the ask that ask_id names; name ask_id")
	}
	if protocol.Deref(msg.Host) != "" || msg.Cwd != "" {
		return nil, protocol.Refuse(protocol.RefusalInvalidInput, "placement rule: block %d of ask %s runs on its own machine, in its own folder; name no host or cwd beside ask_command", index, askID)
	}
	stored, err := d.store.GetOpenAsk(askID)
	if errors.Is(err, store.ErrAskNotOpen) {
		return nil, protocol.Refuse(protocol.RefusalWrongState, "placement rule: ask %s is not open, so its blocks do not run", askID)
	}
	if err != nil {
		return nil, err
	}
	shown, err := d.readAsk(stored)
	if err != nil {
		return nil, err
	}
	if !askShownIn(msg.ProfileID, shown.profileID) {
		return nil, protocol.Refuse(protocol.RefusalWrongState, "placement rule: ask %s is not open, so its blocks do not run", askID)
	}
	commands := ask.Commands(shown.wire)
	if index < 1 || int(index) > len(commands) {
		return nil, protocol.Refuse(protocol.RefusalInvalidInput, "placement rule: ask %s has %d command blocks, so it has no block %d", askID, len(commands), index)
	}
	command := commands[index-1]
	if typed := protocol.Deref(msg.Typed); typed != "" && typed != command.Text {
		return nil, protocol.Refuse(protocol.RefusalWrongState, "placement rule: block %d of ask %s does not read as the block you opened; show the ask again", index, askID)
	}
	msg.Typed = nil
	runs, err := d.store.AskCommandRuns(askID)
	if err != nil {
		return nil, err
	}
	if last := lastRunOf(runs, command.Index); last != nil && d.sessionLive(d.life.Context(), last.SessionID) {
		return &askCommandOpen{stored: stored, command: command, openShell: last.SessionID}, nil
	}
	open := &askCommandOpen{stored: stored, command: command}
	ctx, cancel := context.WithTimeout(d.life.Context(), askCommandCheckTripwire)
	defer cancel()
	check, err := Call[protocol.AskCommandCheckResult](ctx, d.router(), protocol.AskCommandCheckMessage{Cmd: protocol.CmdAskCommandCheck, Host: optionalText(command.Host), Shell: optionalText(command.Shell), Text: command.Text})
	if err != nil {
		d.tellAskCommandUnseen(stored, command, d.machineNamesByHost()[command.Host], "attn could not run it there: "+err.Error()+".")
		return nil, fmt.Errorf("block %d of ask %s: %w", index, askID, err)
	}
	open.refused = protocol.Deref(check.Refused)
	if command.Shell != "" {
		open.shell = check.Shell
	}
	msg.Host, msg.Cwd = optionalText(command.Host), command.Folder
	return open, nil
}

// bash 5.3, zsh 5.9 and fish 4.9 read a line in at most 2.9 ms on oma (10 runs each, 2026-12-08); on an outpost the
// check also waits for the bridge.
const askCommandCheckTripwire = 30 * time.Second

func (d *Daemon) checkAskCommand(ctx context.Context, msg protocol.AskCommandCheckMessage) (protocol.AskCommandCheckResult, error) {
	shell := pty.GetUserLoginShell()
	if named := protocol.Deref(msg.Shell); named != "" {
		path, err := d.findShell(ctx, named)
		if err != nil {
			return protocol.AskCommandCheckResult{}, err
		}
		shell = path
	}
	result := protocol.AskCommandCheckResult{Shell: shell}
	var args []string
	switch filepath.Base(shell) {
	case "fish":
		args = []string{"--no-execute", "-c", msg.Text}
	case "bash", "zsh":
		args = []string{"-n", "-c", msg.Text}
	default:
		return result, nil
	}
	out, err := exec.CommandContext(ctx, shell, args...).CombinedOutput()
	var exit *exec.ExitError
	if errors.As(err, &exit) {
		result.Refused = protocol.Ptr(strings.TrimSpace(string(out)))
		return result, nil
	}
	return result, err
}

func (d *Daemon) findShell(ctx context.Context, name string) (string, error) {
	if !slices.Contains(ask.Shells, name) {
		return "", fmt.Errorf("attn runs a block in bash, zsh or fish, not %s", name)
	}
	env, err := d.launchEnv(ctx)
	if err != nil {
		return "", err
	}
	for _, entry := range env {
		if path, ok := strings.CutPrefix(entry, "PATH="); ok {
			for _, dir := range filepath.SplitList(path) {
				if found, err := exec.LookPath(filepath.Join(dir, name)); err == nil {
					return found, nil
				}
			}
		}
	}
	return "", fmt.Errorf("%s is not installed on this machine", name)
}

// runAskCommand types the block into the shell a spawn opened for it and presses Enter, or types it and leaves it
// when its shell's parser refused it, then tells the asking agent how the typed line ended.
func (d *Daemon) runAskCommand(session protocol.SessionID, open askCommandOpen) {
	terminal := d.primaryTerminal(session)
	machine := d.machineNamesByHost()[open.command.Host]
	run, err := d.store.StartAskCommandRun(store.AskCommandRun{AskID: open.stored.ID, Command: open.command.Index, SessionID: session, Host: open.command.Host, StartedAt: time.Now()})
	if err != nil {
		d.logf("ask commands: block %d of ask %s not run: %v", open.command.Index, open.stored.ID, err)
		return
	}
	d.life.Go("run an ask's command block", func() {
		ctx := d.life.Context()
		var before protocol.TerminalText
		err := d.atFirstPrompt(ctx, terminal, session, func(ctx context.Context) error {
			readsPastes := d.shellReadsPastes(ctx, terminal)
			input := typedShellInput(open.command.Text, readsPastes)
			if open.refused == "" && !readsPastes && strings.Contains(open.command.Text, "\n") {
				open.refused, open.unpasted = "The shell there has no bracketed paste, so it would mark each line of the block as a command of its own and attn could not tell how the block ends; attn typed its lines without pressing Enter, and the user runs them. Write the block on one line, or name shell=zsh or shell=fish, to have it run and reported", true
			}
			if open.refused == "" {
				var err error
				if before, err = d.readTerminalScreen(ctx, terminal); err != nil {
					return err
				}
				input += "\r"
			}
			_, err := Call[struct{}](ctx, d.router(), protocol.TerminalWriteMessage{Cmd: protocol.CmdTerminalWrite, TerminalID: terminal, Data: input, Source: "agent"})
			return err
		})
		switch {
		case ctx.Err() != nil:
			return
		case open.refused != "":
			run.State, run.Why = protocol.AskCommandRunStateRefused, open.refused
			d.endAskCommandRun(open, run, machine, "")
			return
		case err != nil:
			run.State, run.Why = protocol.AskCommandRunStateNotEnded, err.Error()
			d.endAskCommandRun(open, run, machine, "")
			return
		}
		tail := 0
		if open.command.Tail {
			tail = askCommandTailLines
		}
		after := protocol.Deref(before.LastLineID)
		result, err := Call[protocol.TerminalWaitResult](ctx, d.router(), protocol.TerminalWaitBlockMessage{Cmd: protocol.CmdTerminalWaitBlock, TerminalID: terminal, Until: protocol.TerminalWaitUntilLine, AfterLineID: protocol.Ptr(after), PastPrompts: before.Prompts, TailLines: protocol.Ptr(tail)})
		output := ""
		switch {
		case ctx.Err() != nil:
			return
		case err != nil:
			run.State, run.Why = protocol.AskCommandRunStateNotEnded, err.Error()
		case protocol.Deref(result.Exited):
			run.State, run.Why = protocol.AskCommandRunStateNotEnded, "its shell ended before the line did"
		case protocol.Deref(result.Refused):
			run.State, run.Why = protocol.AskCommandRunStateNotEnded, "the shell drew its prompt again and marked no command start, so attn cannot tell whether the line ran"
		case result.Line != nil:
			run.State, run.DurationMs = protocol.AskCommandRunStateEnded, protocol.Ptr(result.Line.DurationMs)
			if result.Line.ID == after+1 {
				run.ExitCode = result.Line.ExitCode
			}
			output = protocol.Deref(result.Line.Output)
		}
		d.endAskCommandRun(open, run, machine, output)
	})
}

func (d *Daemon) endAskCommandRun(open askCommandOpen, run store.AskCommandRun, machine, output string) {
	notice := d.askCommandRunNotice(open, run, machine, output)
	if d.life.Context().Err() != nil {
		return
	}
	payload := map[string]any{"command": run.Command, "run": run.Run, "machine": machine, "state": run.State, "exit_code": run.ExitCode, "duration_ms": run.DurationMs}
	savedAt := time.Now()
	ended, err := d.store.EndAskCommandRun(run, notice, savedAt, busFactJSON(FactAskCommandEnded, run.AskID, payload))
	if err != nil {
		d.logf("ask commands: ending run %d of block %d of ask %s: %v", run.Run, run.Command, run.AskID, err)
		return
	}
	defer d.announceCommitted()
	if ended && notice != nil {
		d.deliverSavedInbox(notice.To, notice.ID, savedAt)
	}
}

// askCommandRunNotice is the notice that tells the asking agent how a run ended, or nil once the ask is no longer open.
func (d *Daemon) askCommandRunNotice(open askCommandOpen, run store.AskCommandRun, machine, output string) *inbox.Item {
	if _, err := d.store.GetOpenAsk(run.AskID); err != nil {
		return nil
	}
	values := prompts.Values{"subject": strconv.Quote(open.stored.Subject), "ask_id": open.stored.ID, "block": strconv.Itoa(run.Command), "machine": machine}
	event := "command-unseen"
	switch run.State {
	case protocol.AskCommandRunStateEnded:
		event = "command-ended"
		values["folder"], values["status"], values["duration"] = open.command.Folder, ask.RunStatus(run.ExitCode), ask.RunDuration(protocol.Deref(run.DurationMs))
		if run.Run > 1 {
			values["run"] = strconv.Itoa(run.Run)
		}
		if tail := strings.TrimRight(output, "\n "); tail != "" {
			redacted := transcript.RedactText(tail)
			if redacted != tail {
				values["redacted"] = "true"
			}
			values["tail"] = quoteLines(lastBytes(redacted, askCommandTailBytes))
		}
		if open.command.File != "" {
			values["path"] = open.command.File
			file, why := d.carryRunFile(open, run)
			if why != "" {
				values["file_missing"] = why
			} else {
				values["file"] = strings.TrimRight(inbox.FileLines([]protocol.Attachment{file}), "\n")
			}
		}
	case protocol.AskCommandRunStateRefused:
		event = "command-refused"
		values["why"] = run.Why + "."
		if !open.unpasted {
			values["why"] = shellName(open) + " refused it:\n\n" + quoteLines(run.Why)
		}
	default:
		values["why"] = "attn did not see it end: " + run.Why + "."
	}
	notice := askAgentNotice(open.stored, prompts.RenderText("ask", event, values))
	return &notice
}

func (d *Daemon) carryRunFile(open askCommandOpen, run store.AskCommandRun) (protocol.Attachment, string) {
	switch {
	case run.ExitCode == nil:
		return protocol.Attachment{}, "attn could not tell whether the line exited 0."
	case *run.ExitCode != 0:
		return protocol.Attachment{}, "the line did not exit 0."
	}
	shown, err := d.readAsk(open.stored)
	if err != nil {
		return protocol.Attachment{}, err.Error() + "."
	}
	file, err := d.carryAskCommandFile(d.life.Context(), open, shown.profileID)
	if err != nil {
		return protocol.Attachment{}, err.Error() + "."
	}
	return file, ""
}

func (d *Daemon) tellAskCommandUnseen(stored store.Ask, command ask.Command, machine, why string) {
	d.tellAskAgent(stored, prompts.RenderText("ask", "command-unseen", prompts.Values{"subject": strconv.Quote(stored.Subject), "ask_id": stored.ID, "block": strconv.Itoa(command.Index), "machine": machine, "why": why}))
}

func (d *Daemon) tellAskAgent(stored store.Ask, text string) {
	if _, err := d.sendToInbox(askAgentNotice(stored, text)); err != nil {
		d.logf("ask commands: telling %s about ask %s: %v", stored.To, stored.ID, err)
	}
}

func askAgentNotice(stored store.Ask, text string) inbox.Item {
	return inbox.Item{ID: uuid.NewString(), To: stored.To, Kind: inbox.Notice, Source: "ask-command/" + stored.ID, Text: text}
}

func lastBytes(text string, limit int) string {
	if len(text) <= limit {
		return text
	}
	cut := len(text) - limit
	for cut < len(text) && !utf8.RuneStart(text[cut]) {
		cut++
	}
	return "…" + text[cut:]
}

func shellName(open askCommandOpen) string {
	if open.command.Shell != "" {
		return open.command.Shell
	}
	if open.shell != "" {
		return filepath.Base(open.shell)
	}
	return "its shell"
}

func quoteLines(text string) string {
	lines := strings.Split(text, "\n")
	for i, line := range lines {
		lines[i] = strings.TrimRight("> "+line, " ")
	}
	return strings.Join(lines, "\n")
}

// wireAskCommands lists the ask's command blocks with their runs, for every client that shows the ask.
func (d *Daemon) wireAskCommands(wire protocol.Ask) []protocol.AskCommand {
	commands := ask.Commands(wire)
	if len(commands) == 0 {
		return nil
	}
	runs, err := d.store.AskCommandRuns(wire.ID)
	if err != nil {
		d.logf("ask commands: reading the runs of ask %s: %v", wire.ID, err)
	}
	names := map[string]string{}
	if len(runs) > 0 {
		names = d.machineNamesByHost()
	}
	out := make([]protocol.AskCommand, len(commands))
	for i, command := range commands {
		out[i] = protocol.AskCommand{Index: command.Index, Shell: optionalText(command.Shell), File: optionalText(command.File)}
		if command.Tail {
			out[i].Tail = protocol.Ptr(true)
		}
		for _, run := range runs {
			if run.Command != command.Index {
				continue
			}
			out[i].Runs = append(out[i].Runs, protocol.AskCommandRun{Run: run.Run, Machine: names[run.Host], State: run.State, ExitCode: run.ExitCode, DurationMs: run.DurationMs, Why: optionalText(run.Why)})
		}
	}
	return out
}
