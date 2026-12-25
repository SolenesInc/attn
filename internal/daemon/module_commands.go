package daemon

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"slices"

	"github.com/google/uuid"
	"github.com/victorarias/attn/internal/catalog"
	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/layouttree"
	"github.com/victorarias/attn/internal/modules"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/store"
)

type runKey struct{ profile, runID string }

// commandRun is a run the home watches: claimed under its id before anything else happens, so a
// second caller with the same id waits for the first one's answer instead of running it again.
type commandRun struct {
	key     runKey
	command modules.Command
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
	Tile    *programTile   `json:"tile,omitempty"`
}

type programTile struct {
	ID      string          `json:"id"`
	Subject json.RawMessage `json:"subject,omitempty"`
}

type moduleCall struct {
	module, command, runID string
	args                   map[string]any
	tile                   *protocol.ModuleRunTile
	unprompted             bool
}

const runEndedWithTheHome = "attn restarted while it ran"

func (d *Daemon) runModuleRun(ctx context.Context, c command.Caller, a command.ModuleRunArgs) (any, error) {
	profile, err := d.namedModule(c, a.Module)
	if err != nil {
		return nil, err
	}
	args, err := argumentObject([]byte(a.Args))
	if err != nil {
		return nil, err
	}
	return d.runModuleCommand(ctx, c, profile, moduleCall{module: a.Module, command: a.Command, runID: a.Run, args: args})
}

func argumentObject(raw []byte) (map[string]any, error) {
	if len(raw) == 0 {
		return map[string]any{}, nil
	}
	value, err := modules.DecodeValue(raw)
	given, isObject := value.(map[string]any)
	if err != nil || !isObject {
		return nil, command.Refuse(modules.CodeBadValue, "the arguments are not one JSON object: %s", raw)
	}
	return given, nil
}

func (d *Daemon) registerModuleCommands(commands *commandRegistry) {
	onSocketCall(commands, protocol.CmdSurfaceStream, servedInRecovery, d.handleSurfaceStream)
	onApp(commands, protocol.CmdModuleProgramSet, besideClient, servedInRecovery, d.handleModuleProgramSet)
	onApp(commands, protocol.CmdRunModuleCommand, besideClient, servedInRecovery, d.handleRunModuleCommand)
	onApp(commands, protocol.CmdChangeModuleData, holdsClient, servedInRecovery, d.handleChangeModuleData)
	onApp(commands, protocol.CmdModuleScreenReport, holdsClient, servedInRecovery, d.handleModuleScreenReport).quiet()
	onApp(commands, protocol.CmdSurfaceAction, besideClient, servedInRecovery, d.handleSurfaceAction)
}

func (d *Daemon) handleRunModuleCommand(client *wsClient, msg *protocol.RunModuleCommandMessage) {
	person := command.Caller{Profile: msg.ProfileID}
	event := protocol.RunModuleCommandResultEvent{Event: protocol.EventRunModuleCommandResult, RequestID: msg.RequestID}
	profile, err := d.modulesProfile(person)
	var result protocol.ModuleCommandRunResult
	if err == nil {
		result, err = d.runModuleCommand(d.life.Context(), person, profile, moduleCall{
			module: msg.Module, command: msg.Command, runID: msg.RunID, args: msg.Args,
			tile: msg.Tile, unprompted: protocol.Deref(msg.Unprompted),
		})
	}
	event.Success = err == nil
	if err != nil {
		event.Error = protocol.Ptr(err.Error())
	} else {
		event.Result = &result
	}
	d.sendToClient(client, event)
}

// runModuleCommand hands a call to the program that runs the command and waits for the program's
// answer. It records the run of a command that does more than read, and does not run a recorded run
// id again: the caller gets the outcome and result recorded for it.
func (d *Daemon) runModuleCommand(ctx context.Context, c command.Caller, profile string, call moduleCall) (protocol.ModuleCommandRunResult, error) {
	module, name, args, runID := call.module, call.command, call.args, call.runID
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
	if err := refuseUnlessItReads(c, catalog.Effect(declared.Effect), fmt.Sprintf("command %s of %s", name, module)); err != nil {
		return protocol.ModuleCommandRunResult{}, err
	}
	if call.unprompted && declared.Effect != modules.EffectRead {
		return protocol.ModuleCommandRunResult{}, command.Refuse(modules.CodeNotAllowed, "command %s of %s has effect %s, and a screen runs it only from the person's press or key", name, module, declared.Effect)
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
	run := &commandRun{key: key, command: declared, done: make(chan struct{}), result: protocol.ModuleCommandRunResult{Module: module, Command: name, RunID: runID}}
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
		if recorded.Result != nil {
			run.result.Result = recorded.Result
		}
		if recorded.Outcome == "" {
			run.result.Outcome, run.result.Reason = protocol.ModuleCommandOutcomeUnknown, protocol.Ptr(runEndedWithTheHome)
		}
		d.settleCommandRun(run, nil)
		return awaitCommandRun(ctx, run)
	}
	if declared.Args != nil {
		declared.Args.WithLuauEmptyLists(args)
		if err := declared.Args.Check("args", args); err != nil {
			d.settleCommandRun(run, refusedModule(err))
			return awaitCommandRun(ctx, run)
		}
	}
	program := programKey{profile, module, declared.Program}
	decl, _ := source.Manifest.ProgramNamed(declared.Program)
	started, takesCalls := d.takesCalls(program, decl)
	if !takesCalls {
		d.settleCommandRun(run, command.Refuse(modules.CodeNotRunning, "program %s of %s, which runs command %s, is not running", declared.Program, module, name))
		return awaitCommandRun(ctx, run)
	}
	if !started.Manifest.Labels(declared.Program).Cover(declared) {
		d.settleCommandRun(run, command.Refuse(modules.CodeNotRunning, "command %s of %s changed its effect or allow since the person started program %s, which runs it", name, module, declared.Program))
		return awaitCommandRun(ctx, run)
	}
	if run.recorded() {
		if err := d.store.StartModuleCommandRun(store.ModuleCommandRun{
			ProfileID: profile, RunID: runID, Module: module, Command: name, Program: declared.Program,
			Caller: string(caller), StartedAt: d.clock.Now(),
		}); err != nil {
			d.settleCommandRun(run, err)
			return awaitCommandRun(ctx, run)
		}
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
		d.endCommandRun(run, protocol.ModuleCommandOutcomeRefused, unhanded.Error(), nil)
		return awaitCommandRun(ctx, run)
	}
	if err := run.process.say(programCall{Run: runID, Command: name, Args: args, Tile: d.runTile(profile, module, call.tile)}); err != nil && d.claimCommandEnd(run) {
		d.endCommandRun(run, protocol.ModuleCommandOutcomeUnknown, fmt.Sprintf("attn could not hand the call to the program: %v", err), nil)
	}
	return awaitCommandRun(ctx, run)
}

func (run *commandRun) recorded() bool { return run.command.Effect != modules.EffectRead }

func (d *Daemon) runTile(profile, module string, from *protocol.ModuleRunTile) *programTile {
	if from == nil {
		return nil
	}
	if from.Subject != nil {
		subject, err := json.Marshal(from.Subject)
		if err != nil {
			return nil
		}
		key := desktopTileKey{desktopID: from.DesktopID, tileID: from.TileID}
		return &programTile{ID: key.fullName(), Subject: subject}
	}
	desktop, err := d.profileStore(profile).GetDesktop(from.DesktopID)
	if err != nil {
		return nil
	}
	leaf, ok := tileLeafByID(desktop.Tree, from.TileID)
	var shown moduleTile
	if !ok || leaf.TileKind != string(layouttree.TileKindModule) || json.Unmarshal([]byte(leaf.TileParams), &shown) != nil || shown.Module != module {
		return nil
	}
	key := desktopTileKey{desktopID: from.DesktopID, tileID: leaf.TileID}
	return &programTile{ID: key.fullName(), Subject: shown.Subject}
}

func (d *Daemon) takesCalls(key programKey, program modules.Program) (started modules.Source, takes bool) {
	ps := d.modulePrograms()
	ps.mu.Lock()
	defer ps.mu.Unlock()
	if program.When == modules.WhenOnCall {
		o := ps.onCall[key]
		if o == nil {
			return modules.Source{}, false
		}
		return o.source, true
	}
	p := ps.processes[key]
	if p == nil || p.stopped.Load() {
		return modules.Source{}, false
	}
	return p.source, true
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
func (d *Daemon) endCommandRun(run *commandRun, outcome protocol.ModuleCommandOutcome, reason string, result json.RawMessage) {
	if run.recorded() {
		if err := d.store.EndModuleCommandRun(run.key.profile, run.key.runID, outcome, reason, result, d.clock.Now()); err != nil {
			d.logf("module %s command %s: recording the end of run %s: %v", run.result.Module, run.result.Command, run.key.runID, err)
		}
	}
	run.result.Outcome, run.result.Reason = outcome, optionalReason(reason)
	if result != nil {
		run.result.Result = result
	}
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
		d.endCommandRun(run, protocol.ModuleCommandOutcomeUnknown, "the program ended before it answered", nil)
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

func (d *Daemon) programAnswered(p *programProcess, runID, outcome, reason string, result json.RawMessage) {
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
	case protocol.ModuleCommandOutcomeOk:
		if err := p.checkResult(run.command, result); err != nil {
			ended, reason = protocol.ModuleCommandOutcomeUnknown, fmt.Sprintf("the program answered ok with a result that %s does not declare: %v", run.command.Name, err)
		}
	case protocol.ModuleCommandOutcomeRefused:
	case protocol.ModuleCommandOutcomeUnknown:
		if reason == "" {
			reason = "the program could not tell whether it ran"
		}
	default:
		reason = fmt.Sprintf("the program answered with outcome %q, which is not ok, refused or unknown", outcome)
		ended = protocol.ModuleCommandOutcomeUnknown
	}
	if ended != protocol.ModuleCommandOutcomeOk || run.command.Result == nil {
		result = nil
	}
	d.endCommandRun(run, ended, reason, result)
}

// moduleProgramLineMax bounds a result, and so what is saved of a run.
func (p *programProcess) checkResult(declared modules.Command, result json.RawMessage) error {
	if declared.Result == nil {
		if result != nil && !p.loggedUndeclared[declared.Name] {
			p.loggedUndeclared[declared.Name] = true
			p.complain("command %s answers with a result that module.toml does not declare, so attn drops it; declare its type as result under [command.%s]", declared.Name, declared.Name)
		}
		return nil
	}
	if result == nil {
		return errors.New("the answer has no result")
	}
	return declared.Result.CheckJSON("result", result)
}

func optionalReason(reason string) *string {
	if reason == "" {
		return nil
	}
	return &reason
}
