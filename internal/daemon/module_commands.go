package daemon

import (
	"context"
	"encoding/json"
	"fmt"
	"slices"

	"github.com/google/uuid"
	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/modules"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/store"
)

type runKey struct{ profile, runID string }

// commandRun is a run the home watches: claimed under its id before anything else happens, so a
// second caller with the same id waits for the first one's answer instead of running it again.
type commandRun struct {
	key     runKey
	process *programProcess
	ending  bool
	done    chan struct{}
	result  protocol.ModuleCommandRunResult
	err     error
}

type programCall struct {
	Run     string         `json:"run"`
	Command string         `json:"command"`
	Args    map[string]any `json:"args"`
}

const runEndedWithTheHome = "attn restarted while it ran"

func (d *Daemon) runModuleRun(ctx context.Context, c command.Caller, a command.ModuleRunArgs) (any, error) {
	profile, err := d.namedModule(c, a.Module)
	if err != nil {
		return nil, err
	}
	args := map[string]any{}
	if a.Args != "" {
		if err := json.Unmarshal([]byte(a.Args), &args); err != nil || args == nil {
			return nil, command.Refuse(modules.CodeBadValue, "the arguments are not one JSON object: %s", a.Args)
		}
	}
	return d.runModuleCommand(ctx, c, profile, a.Module, a.Command, args, a.Run)
}

func (d *Daemon) handleRunModuleCommand(client *wsClient, msg *protocol.RunModuleCommandMessage) {
	person := command.Caller{Profile: msg.ProfileID}
	event := protocol.RunModuleCommandResultEvent{Event: protocol.EventRunModuleCommandResult, RequestID: msg.RequestID}
	profile, err := d.modulesProfile(person)
	var result protocol.ModuleCommandRunResult
	if err == nil {
		result, err = d.runModuleCommand(d.life.Context(), person, profile, msg.Module, msg.Command, msg.Args, msg.RunID)
	}
	event.Success = err == nil
	if err != nil {
		event.Error = protocol.Ptr(err.Error())
	} else {
		event.Result = &result
	}
	d.sendToClient(client, event)
}

// runModuleCommand records a run's start, hands the call to the program that runs the command,
// and waits for the program's answer. A run id the home has run before is not run again: the
// caller gets the outcome recorded for it.
func (d *Daemon) runModuleCommand(ctx context.Context, c command.Caller, profile, module, name string, args map[string]any, runID string) (protocol.ModuleCommandRunResult, error) {
	if err := d.requireActiveHomeModule(); err != nil {
		return protocol.ModuleCommandRunResult{}, err
	}
	source, err := d.home.modules.Running(profile, module)
	if err != nil {
		return protocol.ModuleCommandRunResult{}, refusedModule(err)
	}
	declared, ok := source.Manifest.CommandNamed(name)
	if !ok || declared.Program == "" {
		return protocol.ModuleCommandRunResult{}, command.Refuse(modules.CodeNotDeclared, "%s declares no command %s that a program runs", module, name)
	}
	caller := callerKind(c)
	if !slices.Contains(declared.Allow, caller) {
		return protocol.ModuleCommandRunResult{}, command.Refuse(modules.CodeNotAllowed, "command %s of %s is run by %s, not by the %s", name, module, joinCallers(declared.Allow), caller)
	}
	if runID == "" {
		runID = uuid.NewString()
	}
	if args == nil {
		args = map[string]any{}
	}

	key := runKey{profile, runID}
	ps := d.modulePrograms()
	ps.mu.Lock()
	if run := ps.runs[key]; run != nil {
		ps.mu.Unlock()
		return awaitCommandRun(ctx, run)
	}
	run := &commandRun{key: key, done: make(chan struct{}), result: protocol.ModuleCommandRunResult{Module: module, Command: name, RunID: runID}}
	ps.runs[key] = run
	ps.mu.Unlock()

	recorded, found, err := d.profileStore(profile).ModuleCommandRun(runID)
	if err != nil {
		d.settleCommandRun(run, err)
		return awaitCommandRun(ctx, run)
	}
	if found && (recorded.Module != module || recorded.Command != name) {
		d.settleCommandRun(run, command.Refuse(modules.CodeBadValue, "run %s was a run of command %s of %s; give this run an id of its own", runID, recorded.Command, recorded.Module))
		return awaitCommandRun(ctx, run)
	}
	if found {
		run.result.Outcome, run.result.Reason = recorded.Outcome, optionalReason(recorded.Reason)
		if recorded.Outcome == "" {
			run.result.Outcome, run.result.Reason = protocol.ModuleCommandOutcomeUnknown, protocol.Ptr(runEndedWithTheHome)
		}
		d.settleCommandRun(run, nil)
		return awaitCommandRun(ctx, run)
	}
	program := programKey{profile, module, declared.Program}
	decl, _ := source.Manifest.ProgramNamed(declared.Program)
	if !d.takesCalls(program, decl) {
		d.settleCommandRun(run, command.Refuse(modules.CodeNotRunning, "program %s of %s, which runs command %s, is not running", declared.Program, module, name))
		return awaitCommandRun(ctx, run)
	}
	if err := d.store.StartModuleCommandRun(store.ModuleCommandRun{
		ProfileID: profile, RunID: runID, Module: module, Command: name, Program: declared.Program,
		Caller: string(caller), StartedAt: d.clock.Now(),
	}); err != nil {
		d.settleCommandRun(run, err)
		return awaitCommandRun(ctx, run)
	}
	unhanded := errCallProgramStopped
	if decl.When == modules.WhenOnCall {
		unhanded = d.callProcess(ctx, program, run)
	} else {
		ps.mu.Lock()
		if p := ps.processes[program]; p != nil && !p.stopped.Load() {
			run.process, unhanded = p, nil
		}
		ps.mu.Unlock()
	}
	if unhanded != nil && d.claimCommandEnd(run) {
		d.endCommandRun(run, protocol.ModuleCommandOutcomeRefused, unhanded.Error())
		return awaitCommandRun(ctx, run)
	}
	if err := run.process.say(programCall{Run: runID, Command: name, Args: args}); err != nil && d.claimCommandEnd(run) {
		d.endCommandRun(run, protocol.ModuleCommandOutcomeUnknown, fmt.Sprintf("attn could not hand the call to the program: %v", err))
	}
	return awaitCommandRun(ctx, run)
}

func (d *Daemon) takesCalls(key programKey, program modules.Program) bool {
	if program.When != modules.WhenOnCall {
		return d.runningProgram(key) != nil
	}
	ps := d.modulePrograms()
	ps.mu.Lock()
	defer ps.mu.Unlock()
	return ps.onCall[key] != nil
}

func (d *Daemon) runningProgram(key programKey) *programProcess {
	ps := d.modulePrograms()
	ps.mu.Lock()
	defer ps.mu.Unlock()
	if p := ps.processes[key]; p != nil && !p.stopped.Load() {
		return p
	}
	return nil
}

func awaitCommandRun(ctx context.Context, run *commandRun) (protocol.ModuleCommandRunResult, error) {
	select {
	case <-run.done:
		return run.result, run.err
	case <-ctx.Done():
		return protocol.ModuleCommandRunResult{}, ctx.Err()
	}
}

// claimCommandEnd lets one ending through: a program's answer, its exit, or a failed hand-over.
func (d *Daemon) claimCommandEnd(run *commandRun) bool {
	ps := d.modulePrograms()
	ps.mu.Lock()
	defer ps.mu.Unlock()
	if run.ending {
		return false
	}
	run.ending = true
	return true
}

// endCommandRun records how a claimed run ended and answers everyone waiting on it.
func (d *Daemon) endCommandRun(run *commandRun, outcome protocol.ModuleCommandOutcome, reason string) {
	if err := d.store.EndModuleCommandRun(run.key.profile, run.key.runID, outcome, reason, d.clock.Now()); err != nil {
		d.logf("module %s command %s: recording the end of run %s: %v", run.result.Module, run.result.Command, run.key.runID, err)
	}
	run.result.Outcome, run.result.Reason = outcome, optionalReason(reason)
	d.settleCommandRun(run, nil)
}

func (d *Daemon) settleCommandRun(run *commandRun, err error) {
	run.err = err
	ps := d.modulePrograms()
	ps.mu.Lock()
	delete(ps.runs, run.key)
	ps.mu.Unlock()
	if run.process != nil {
		d.endIdleCallProcess(run.process)
	}
	close(run.done)
}

// endUnansweredRuns makes each run the program never answered unknown, once its lines are all read.
func (d *Daemon) endUnansweredRuns(p *programProcess) {
	ps := d.modulePrograms()
	ps.mu.Lock()
	homeClosing := ps.closing
	var unanswered []*commandRun
	for _, run := range ps.runs {
		if run.process == p && !run.ending {
			run.ending = true
			unanswered = append(unanswered, run)
		}
	}
	ps.mu.Unlock()
	for _, run := range unanswered {
		if homeClosing {
			d.leaveRunToTheNextHome(run)
			continue
		}
		d.endCommandRun(run, protocol.ModuleCommandOutcomeUnknown, "the program ended before it answered")
	}
}

func (d *Daemon) leaveRunToTheNextHome(run *commandRun) {
	run.result.Outcome, run.result.Reason = protocol.ModuleCommandOutcomeUnknown, optionalReason(runEndedWithTheHome)
	d.settleCommandRun(run, nil)
}

func (p *programProcess) say(line any) error {
	encoded, err := json.Marshal(line)
	if err != nil {
		return err
	}
	p.writing.Lock()
	defer p.writing.Unlock()
	_, err = p.stdin.Write(append(encoded, '\n'))
	return err
}

func (d *Daemon) programAnswered(p *programProcess, runID, outcome, reason string) {
	ps := d.modulePrograms()
	ps.mu.Lock()
	run := ps.runs[runKey{p.key.profile, runID}]
	claimed := run != nil && run.process == p && !run.ending
	if claimed {
		run.ending = true
	}
	ps.mu.Unlock()
	if !claimed {
		p.complain("answer for run %s, which it was not given or already ended", runID)
		return
	}
	ended := protocol.ModuleCommandOutcome(outcome)
	switch ended {
	case protocol.ModuleCommandOutcomeOk, protocol.ModuleCommandOutcomeRefused:
	case protocol.ModuleCommandOutcomeUnknown:
		if reason == "" {
			reason = "the program could not tell whether it ran"
		}
	default:
		reason = fmt.Sprintf("the program answered with outcome %q, which is not ok, refused or unknown", outcome)
		ended = protocol.ModuleCommandOutcomeUnknown
	}
	d.endCommandRun(run, ended, reason)
}

func optionalReason(reason string) *string {
	if reason == "" {
		return nil
	}
	return &reason
}
