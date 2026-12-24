package daemon

import (
	"bufio"
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"maps"
	"os"
	"os/exec"
	"path/filepath"
	"slices"
	"sync"
	"sync/atomic"
	"syscall"
	"time"

	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/modules"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/procreap"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/stepclock"
	"github.com/victorarias/attn/internal/store"
	"github.com/victorarias/attn/internal/supervise"
)

// A stopped program gets this long to exit after its stdin closes before attn ends its process
// group. It is the grace the plugin reaper gives a plugin (plugins.runtimeTerminationGrace); the test
// adapter exits within milliseconds of its stdin closing.
const moduleProgramStopGrace = 3 * time.Second

// A program's stdout line is at most this long; attn ends a program that writes a longer one, as a
// broken program. Glance's telegram program writes the longest lines, its first put of every chat it
// shows: 4.3 KB on its fake's four chats, and 2.0 MB on ten chats of fifteen messages each at its own
// limits (300 four-byte characters, five 2 KB links and six reactions a message).
const moduleProgramLineMax = 16 << 20

const (
	moduleProgramStopTimer  stepclock.Name = "module-program-stop"
	moduleProgramEveryTimer stepclock.Name = "module-program-every"
)

type programKey struct{ profile, module, program string }

func (k programKey) child() string { return k.profile + "." + k.module + "." + k.program }

type modulePrograms struct {
	mu        sync.Mutex
	sup       *supervise.Supervisor
	closing   bool
	keys      map[string]programKey
	processes map[programKey]*programProcess
	every     map[programKey]*everyProgram
	onCall    map[programKey]*onCallProgram
	runs      map[runKey]*commandRun
	live      sync.WaitGroup
}

type onCallProgram struct {
	source   modules.Source
	program  modules.Program
	stopped  bool
	process  *programProcess
	starting chan struct{}
}

type everyProgram struct {
	source   modules.Source
	program  modules.Program
	stopped  bool
	starting bool
	process  *programProcess
	timer    stepclock.Timer
	next     time.Time
	lastExit *supervise.Exit
}

type superviseClock struct{ clock *stepclock.Clock }

func (c superviseClock) Now() time.Time { return c.clock.Now() }

func (c superviseClock) AfterFunc(kind supervise.TimerKind, delay time.Duration, fn func()) supervise.Timer {
	return c.clock.AfterFunc(stepclock.Name(kind), delay, fn)
}

func (d *Daemon) modulePrograms() *modulePrograms {
	d.home.programsOnce.Do(func() {
		d.home.programs = &modulePrograms{
			keys:      map[string]programKey{},
			processes: map[programKey]*programProcess{},
			every:     map[programKey]*everyProgram{},
			onCall:    map[programKey]*onCallProgram{},
			runs:      map[runKey]*commandRun{},
		}
		d.home.programs.sup = supervise.New(supervise.Options{
			Clock:            superviseClock{d.clock},
			OnGiveUp:         d.notifyProgramParked,
			Logf:             d.logf,
			ConnectedOnStart: true,
		})
	})
	return d.home.programs
}

type programProcess struct {
	d                *Daemon
	key              programKey
	source           modules.Source
	cmd              *exec.Cmd
	started          time.Time
	log              *os.File
	record           string
	writing          sync.Mutex
	stopped          atomic.Bool
	stdin            io.WriteCloser
	read             chan struct{}
	exited           chan struct{}
	loggedUndeclared map[string]bool
}

func (d *Daemon) launchProgram(key programKey, source modules.Source, program modules.Program) (*programProcess, error) {
	log := d.openProgramLog(key)
	cmd := exec.Command(program.Run[0], program.Run[1:]...)
	dir, err := d.home.modules.RunFolder(key.profile, key.program, source)
	if err != nil {
		closeLog(log)
		return nil, err
	}
	cmd.Dir = dir
	files := d.home.modules.FilesFolder(key.profile, key.module)
	if err := os.MkdirAll(files, 0o700); err != nil {
		closeLog(log)
		return nil, err
	}
	cmd.Env = d.pluginCommandEnv("ATTN_MODULE="+key.module, "ATTN_MODULE_PROGRAM="+key.program, "ATTN_MODULE_FILES="+files)
	cmd.SysProcAttr = &syscall.SysProcAttr{Setpgid: true}
	if log != nil {
		cmd.Stderr = log
	}
	stdin, err := cmd.StdinPipe()
	if err != nil {
		closeLog(log)
		return nil, err
	}
	out, in, err := os.Pipe()
	if err != nil {
		closeLog(log)
		return nil, err
	}
	cmd.Stdout = in
	err = cmd.Start()
	in.Close()
	if err != nil {
		out.Close()
		closeLog(log)
		return nil, err
	}
	p := &programProcess{d: d, key: key, source: source, cmd: cmd, started: d.clock.Now(), log: log, stdin: stdin, read: make(chan struct{}), exited: make(chan struct{}), loggedUndeclared: map[string]bool{}}
	pid := cmd.Process.Pid
	p.record = filepath.Join(d.home.modules.ProcessRecords(), fmt.Sprintf("%s-%d.json", key.child(), pid))
	if err := procreap.WriteEntry(p.record, procreap.NewEntry(key.child(), pid, pid, cmd.Args)); err != nil {
		d.logf("module %s program %s: recording process %d: %v", key.module, key.program, pid, err)
	}
	pausepoint.At(pausepoint.ModuleProgramLaunched)
	ps := d.modulePrograms()
	ps.mu.Lock()
	ps.processes[key] = p
	ps.live.Add(1)
	ps.mu.Unlock()
	goTransport(func() { p.readLines(out) })
	return p, nil
}

func (d *Daemon) openProgramLog(key programKey) *os.File {
	dir := d.home.modules.ProgramLogs()
	if err := os.MkdirAll(dir, 0o700); err != nil {
		d.logf("module program log %s: %v", dir, err)
		return nil
	}
	log, err := os.OpenFile(programLogPath(d.home.modules, key), os.O_CREATE|os.O_WRONLY|os.O_APPEND, 0o600)
	if err != nil {
		d.logf("module program log: %v", err)
		return nil
	}
	fmt.Fprintf(log, "\n=== %s starting %s of %s ===\n", d.clock.Now().Format(time.RFC3339), key.program, key.module)
	return log
}

func programLogPath(m *modules.Store, key programKey) string {
	return filepath.Join(m.ProgramLogs(), key.child()+".log")
}

func closeLog(log *os.File) {
	if log != nil {
		_ = log.Close()
	}
}

func (p *programProcess) Wait() supervise.Exit {
	exit := supervise.ExitOf(p.cmd, p.cmd.Wait())
	_ = syscall.Kill(-p.cmd.Process.Pid, syscall.SIGKILL)
	<-p.read
	if err := procreap.RemoveEntry(p.record); err != nil {
		p.d.logf("module %s program %s: removing its process record: %v", p.key.module, p.key.program, err)
	}
	if p.log != nil {
		fmt.Fprintf(p.log, "=== %s ended: %s ===\n", p.d.clock.Now().Format(time.RFC3339), exit.String())
		closeLog(p.log)
	}
	ps := p.d.modulePrograms()
	ps.mu.Lock()
	if ps.processes[p.key] == p {
		delete(ps.processes, p.key)
	}
	ps.mu.Unlock()
	p.d.endUnansweredRuns(p)
	pausepoint.At(pausepoint.ModuleProgramEnded)
	close(p.exited)
	ps.live.Done()
	return exit
}

func (p *programProcess) Kill() error {
	ps := p.d.modulePrograms()
	ps.mu.Lock()
	closing := ps.closing
	ps.mu.Unlock()
	p.end(closing)
	return nil
}

func (p *programProcess) end(closing bool) {
	p.stopped.Store(true)
	p.closeStdin()
	if closing {
		return
	}
	pid := p.cmd.Process.Pid
	p.d.clock.AfterFunc(moduleProgramStopTimer, moduleProgramStopGrace, func() {
		select {
		case <-p.exited:
		default:
			_ = syscall.Kill(-pid, syscall.SIGKILL)
		}
	})
}

func (p *programProcess) closeStdin() {
	_ = p.stdin.Close()
}

func (p *programProcess) readLines(out *os.File) {
	defer close(p.read)
	defer out.Close()
	reader := bufio.NewReader(out)
	var line []byte
	for {
		chunk, err := reader.ReadSlice('\n')
		line = append(line, chunk...)
		if len(line) > moduleProgramLineMax {
			p.complain("a line longer than %d bytes, so attn ends the program", moduleProgramLineMax)
			p.end(false)
			return
		}
		if errors.Is(err, bufio.ErrBufferFull) {
			continue
		}
		if trimmed := bytes.TrimSpace(line); len(trimmed) > 0 {
			p.d.programSaid(p, trimmed)
		}
		line = nil
		if err != nil {
			return
		}
	}
}

type programChange struct {
	Put    []string        `json:"put"`
	Remove []string        `json:"remove"`
	Value  json.RawMessage `json:"value"`
}

func (c programChange) change() (modules.Change, error) {
	switch {
	case c.Put != nil && c.Remove == nil:
		value, err := modules.DecodeValue(c.Value)
		if err != nil {
			return modules.Change{}, fmt.Errorf("put %s: %w", modules.FormatPath(c.Put), err)
		}
		return modules.Change{Path: c.Put, Value: value}, nil
	case c.Remove != nil && c.Put == nil:
		return modules.Change{Path: c.Remove}, nil
	}
	return modules.Change{}, errors.New("a change gives one put or one remove")
}

type programLine struct {
	programChange
	Changes []programChange   `json:"changes"`
	Run     string            `json:"run"`
	Outcome string            `json:"outcome"`
	Reason  string            `json:"reason"`
	Result  json.RawMessage   `json:"result"`
	Get     []string          `json:"get"`
	Hello   json.RawMessage   `json:"hello"`
	Surface string            `json:"surface"`
	Ops     []json.RawMessage `json:"ops"`
	Nodes   json.RawMessage   `json:"nodes"`
	Event   string            `json:"event"`
	Tile    string            `json:"tile"`
}

func (d *Daemon) programSaid(p *programProcess, raw []byte) {
	var line programLine
	if err := json.Unmarshal(raw, &line); err != nil {
		p.complain("a line that is not a JSON object: %v", err)
		return
	}
	if line.Run != "" {
		d.programAnswered(p, line.Run, line.Outcome, line.Reason, line.Result)
		return
	}
	if line.Get != nil {
		d.programGet(p, line.Get)
		return
	}
	if line.Hello != nil {
		d.programHello(p)
		return
	}
	if line.Surface != "" {
		d.programSurface(p, line.Surface, line.Ops, line.Nodes)
		return
	}
	if line.Event != "" {
		d.programEvent(p, line.Event, line.Value, line.Tile)
		return
	}
	if line.Changes != nil {
		changes := make([]modules.Change, 0, len(line.Changes))
		for i, entry := range line.Changes {
			change, err := entry.change()
			if err != nil {
				p.complain("changes: change %d: %v", i, err)
				return
			}
			changes = append(changes, change)
		}
		d.programChanges(p, "changes", changes)
		return
	}
	if line.Put == nil && line.Remove == nil {
		p.complain("a line with no one put, remove, changes, event or run: %s", raw)
		return
	}
	change, err := line.change()
	if err != nil {
		p.complain("%v", err)
		return
	}
	d.programChanges(p, modules.FormatPath(change.Path), []modules.Change{change})
}

// programChanges writes a program's changes to its module's data as one: all apply, with one
// save for each data name and one event, or none does and the program's log says why.
func (d *Daemon) programChanges(p *programProcess, what string, changes []modules.Change) {
	d.programWrites(p, func(manifest modules.Manifest) {
		for _, change := range changes {
			if err := refuseSurfaceWrite(manifest, change.Path); err != nil {
				p.complain("%s: %v", what, err)
				return
			}
		}
		_, err := d.changeModuleDataWith(p.key.profile, manifest, func(modules.Tree) ([]modules.Change, error) {
			return changes, nil
		})
		if err != nil {
			p.complain("%s: %v", what, err)
		}
	})
}

// programWrites runs write with the manifest a program's lines write under while the program is
// the module's own: the version it started from, or the running one once it was stopped.
func (d *Daemon) programWrites(p *programProcess, write func(modules.Manifest)) {
	ps := d.modulePrograms()
	ps.mu.Lock()
	defer ps.mu.Unlock()
	if ps.processes[p.key] != p {
		return
	}
	manifest := p.source.Manifest
	if p.stopped.Load() {
		source, err := d.home.modules.Running(p.key.profile, p.key.module)
		if err != nil {
			return
		}
		manifest = source.Manifest
	}
	write(manifest)
}

func (p *programProcess) complain(format string, args ...any) {
	message := fmt.Sprintf(format, args...)
	p.d.logf("module %s program %s: %s", p.key.module, p.key.program, message)
	if p.log != nil {
		fmt.Fprintf(p.log, "attn: %s\n", message)
	}
}

func (d *Daemon) runProgram(key programKey, source modules.Source, program modules.Program, revive bool) {
	ps := d.modulePrograms()
	ps.mu.Lock()
	ps.keys[key.child()] = key
	if p := ps.processes[key]; p != nil {
		p.source = source
	}
	ps.mu.Unlock()
	if program.Every > 0 {
		d.runEvery(key, source, program)
		return
	}
	if program.When == modules.WhenOnCall {
		d.runOnCall(key, source, program)
		return
	}
	start := func(req supervise.StartRequest) (supervise.Process, error) {
		return d.launchProgram(key, source, program)
	}
	ensure := ps.sup.EnsureUnlessParked
	if revive {
		ensure = ps.sup.Ensure
	}
	if err := ensure(key.child(), start); err != nil && err != supervise.ErrParked {
		d.logf("module %s program %s: %v", key.module, key.program, err)
	}
}

func (d *Daemon) runEvery(key programKey, source modules.Source, program modules.Program) {
	ps := d.modulePrograms()
	ps.mu.Lock()
	e := ps.every[key]
	if e == nil {
		e = &everyProgram{}
		ps.every[key] = e
	}
	e.source, e.program = source, program
	ps.mu.Unlock()
	d.everyRun(key, e)
}

// moduleShows starts a run of each timed program of the module that was due while no screen of the
// module was shown.
func (d *Daemon) moduleShows(profile, module string) {
	ps := d.modulePrograms()
	ps.mu.Lock()
	timed := map[programKey]*everyProgram{}
	for key, e := range ps.every {
		if key.profile == profile && key.module == module {
			timed[key] = e
		}
	}
	ps.mu.Unlock()
	for key, e := range timed {
		d.everyRun(key, e)
	}
}

func (d *Daemon) runOnCall(key programKey, source modules.Source, program modules.Program) {
	ps := d.modulePrograms()
	ps.mu.Lock()
	defer ps.mu.Unlock()
	o := ps.onCall[key]
	if o == nil {
		o = &onCallProgram{}
		ps.onCall[key] = o
	}
	o.source, o.program = source, program
}

var errCallProgramStopped = errors.New("the program stopped before it received the call")

func (d *Daemon) callProcess(ctx context.Context, key programKey, run *commandRun) error {
	ps := d.modulePrograms()
	for {
		ps.mu.Lock()
		o := ps.onCall[key]
		if o == nil || ps.closing {
			ps.mu.Unlock()
			return errCallProgramStopped
		}
		if ps.processes[key] != o.process {
			o.process = nil
		}
		var wait <-chan struct{}
		switch {
		case o.process != nil && !o.process.stopped.Load():
			run.process = o.process
			ps.mu.Unlock()
			return nil
		case o.process != nil:
			wait = o.process.exited
		case o.starting != nil:
			wait = o.starting
		case ps.processes[key] != nil:
			wait = ps.processes[key].exited
		}
		if wait != nil {
			ps.mu.Unlock()
			pausepoint.At(pausepoint.ModuleCallAwaitsEnd)
			select {
			case <-wait:
				continue
			case <-ctx.Done():
				return ctx.Err()
			}
		}
		starting := make(chan struct{})
		o.starting = starting
		source, program := o.source, o.program
		ps.mu.Unlock()
		p, err := d.launchProgram(key, source, program)
		ps.mu.Lock()
		o.starting = nil
		close(starting)
		if err != nil {
			ps.mu.Unlock()
			return fmt.Errorf("attn could not start the program: %w", err)
		}
		if o.stopped || ps.closing {
			closing := ps.closing
			ps.mu.Unlock()
			p.end(closing)
			goTransport(func() { p.Wait() })
			return errCallProgramStopped
		}
		o.process, run.process = p, p
		ps.mu.Unlock()
		goTransport(func() { p.Wait() })
		return nil
	}
}

func (d *Daemon) endIdleCallProcess(p *programProcess) {
	ps := d.modulePrograms()
	ps.mu.Lock()
	o := ps.onCall[p.key]
	idle := o != nil && o.process == p && !ps.closing && !p.stopped.Load()
	for _, run := range ps.runs {
		idle = idle && run.process != p
	}
	if idle {
		p.stopped.Store(true)
	}
	ps.mu.Unlock()
	if idle {
		p.end(false)
	}
}

// everyRun starts a run of a timed program unless one is going or its timer is set. A program that
// runs only while its module is shown stays due, with neither, until moduleShows.
func (d *Daemon) everyRun(key programKey, e *everyProgram) {
	ps := d.modulePrograms()
	ps.mu.Lock()
	source, program := e.source, e.program
	busy := e.starting || e.process != nil || e.timer != nil
	unseen := program.When == modules.WhenShown && !d.home.moduleScreenReports.showsModule(key.profile, key.module)
	if e.stopped || ps.closing || busy || unseen {
		ps.mu.Unlock()
		return
	}
	e.starting = true
	ps.mu.Unlock()
	p, err := d.launchProgram(key, source, program)
	ps.mu.Lock()
	defer ps.mu.Unlock()
	e.starting = false
	if err != nil {
		d.logf("module %s program %s: %v", key.module, key.program, err)
		e.lastExit = &supervise.Exit{At: d.clock.Now(), Error: err.Error()}
		d.scheduleEveryLocked(key, e)
		return
	}
	if e.stopped || ps.closing {
		p.end(ps.closing)
		goTransport(func() { p.Wait() })
		return
	}
	e.process = p
	goTransport(func() {
		exit := p.Wait()
		ps.mu.Lock()
		defer ps.mu.Unlock()
		exit.At = d.clock.Now()
		e.process, e.lastExit = nil, &exit
		if !e.stopped && !ps.closing {
			d.scheduleEveryLocked(key, e)
		}
	})
}

func (d *Daemon) scheduleEveryLocked(key programKey, e *everyProgram) {
	e.next = d.clock.Now().Add(e.program.Every)
	e.timer = d.clock.AfterFunc(moduleProgramEveryTimer, e.program.Every, func() {
		ps := d.modulePrograms()
		ps.mu.Lock()
		e.timer, e.next = nil, time.Time{}
		ps.mu.Unlock()
		d.everyRun(key, e)
	})
}

func (d *Daemon) stopProgram(key programKey) {
	ps := d.modulePrograms()
	ps.sup.Stop(key.child())
	ps.mu.Lock()
	e := ps.every[key]
	delete(ps.every, key)
	var running []*programProcess
	if e != nil {
		e.stopped = true
		if e.timer != nil {
			e.timer.Stop()
			e.timer = nil
		}
		running = append(running, e.process)
	}
	if o := ps.onCall[key]; o != nil {
		delete(ps.onCall, key)
		o.stopped = true
		running = append(running, o.process)
	}
	ps.mu.Unlock()
	for _, p := range running {
		if p != nil {
			_ = p.Kill()
		}
	}
}

// syncModulePrograms runs each program the person started on what it runs from now, and stops the
// others of the module.
func (d *Daemon) syncModulePrograms(profile, module string) {
	ps := d.modulePrograms()
	wanted := map[programKey]bool{}
	source, err := d.home.modules.Running(profile, module)
	if err == nil && d.home.Active() && d.on(setting.ModulesEnabled) && d.home.moduleFolders.isSetUp(moduleKey{profile, module}) {
		starts, err := d.home.modules.Starts(profile, module)
		if err != nil {
			d.logf("module %s: reading its programs' starts: %v", module, err)
		}
		for _, program := range source.Manifest.Programs {
			key := programKey{profile, module, program.Name}
			if start, ok := starts[program.Name]; ok && source.Keeps(program, start) && (source.Version > 0 || source.Plugin != "") {
				wanted[key] = true
				d.runProgram(key, source, program, false)
			}
		}
	}
	ps.mu.Lock()
	var others []programKey
	for _, key := range ps.keys {
		if key.profile == profile && key.module == module && !wanted[key] {
			others = append(others, key)
		}
	}
	ps.mu.Unlock()
	for _, key := range others {
		d.stopProgram(key)
	}
	d.sendModulePrograms(profile, module)
}

// startModulePrograms starts what the person had started, once the module is set up.
func (d *Daemon) startModulePrograms(key moduleKey) {
	starts, err := d.home.modules.Starts(key.profile, key.module)
	if err != nil {
		d.logf("module %s: reading its programs' starts: %v", key.module, err)
	}
	if len(starts) > 0 {
		d.syncModulePrograms(key.profile, key.module)
	}
}

func (d *Daemon) stopModules() {
	d.stopModuleFolders()
	ps := d.modulePrograms()
	ps.mu.Lock()
	keys := slices.Collect(maps.Values(ps.keys))
	ps.mu.Unlock()
	for _, key := range keys {
		d.stopProgram(key)
	}
	d.recheckTileWaits()
}

func (d *Daemon) stopModulePrograms(module string) {
	ps := d.modulePrograms()
	ps.mu.Lock()
	keys := slices.Collect(maps.Values(ps.keys))
	ps.mu.Unlock()
	for _, key := range keys {
		if key.module == module {
			d.stopProgram(key)
		}
	}
}

func (d *Daemon) stopProfileModulePrograms(profileID string) {
	ps := d.modulePrograms()
	ps.mu.Lock()
	keys := slices.Collect(maps.Values(ps.keys))
	ps.mu.Unlock()
	for _, key := range keys {
		if key.profile == profileID {
			d.stopProgram(key)
		}
	}
}

// restartSurfacePrograms starts each running program of a module that draws a surface again, so
// it says hello and draws under the surfaces setting it now has.
func (d *Daemon) restartSurfacePrograms() {
	ps := d.modulePrograms()
	ps.mu.Lock()
	keys := slices.Collect(maps.Values(ps.keys))
	ps.mu.Unlock()
	restarted := map[[2]string]bool{}
	for _, key := range keys {
		source, err := d.home.modules.Running(key.profile, key.module)
		if err != nil || !slices.ContainsFunc(source.Manifest.Screens, func(s modules.Screen) bool { return s.Surface != "" }) {
			continue
		}
		d.stopProgram(key)
		restarted[[2]string{key.profile, key.module}] = true
	}
	for module := range restarted {
		d.syncModulePrograms(module[0], module[1])
	}
}

// leaveModulePrograms is the home closing: each program's stdin closes, as when the home's process
// ends, and the next home ends any process that outlives it.
func (d *Daemon) leaveModulePrograms() {
	ps := d.modulePrograms()
	ps.mu.Lock()
	ps.closing = true
	var running []*programProcess
	for _, e := range ps.every {
		if e.timer != nil {
			e.timer.Stop()
		}
		if e.process != nil {
			running = append(running, e.process)
		}
	}
	for _, o := range ps.onCall {
		if o.process != nil {
			running = append(running, o.process)
		}
	}
	ps.mu.Unlock()
	ps.sup.Shutdown()
	for _, p := range running {
		p.closeStdin()
	}
}

func (d *Daemon) reapModulePrograms() {
	results := procreap.ReapDir(nil, d.home.modules.ProcessRecords(), moduleProgramStopGrace)
	counts := map[procreap.ReapOutcome]int{}
	for _, result := range results {
		counts[result.Outcome]++
		if result.Outcome == procreap.ReapSurvived || result.Path == "" {
			continue
		}
		if err := procreap.RemoveEntry(result.Path); err != nil {
			d.logf("module program reap: retire %s: %v", result.Path, err)
		}
	}
	if len(results) > 0 {
		d.logf("module program reap: entries=%d terminated=%d killed=%d already_gone=%d unidentified=%d survived=%d unreadable=%d",
			len(results), counts[procreap.ReapTerminated], counts[procreap.ReapKilled], counts[procreap.ReapAlreadyGone],
			counts[procreap.ReapUnidentified], counts[procreap.ReapSurvived], counts[procreap.ReapUnreadable])
	}
}

const notificationKindModuleProgramParked = "module_program_parked"

func (d *Daemon) notifyProgramParked(child string, snapshot supervise.Snapshot) {
	ps := d.modulePrograms()
	ps.mu.Lock()
	key := ps.keys[child]
	ps.mu.Unlock()
	detail := ""
	if snapshot.LastExit != nil {
		detail = snapshot.LastExit.String()
	}
	d.logf("module %s program %s parked after %d restarts: %s", key.module, key.program, snapshot.RestartAttempt, detail)
	d.sendModulePrograms(key.profile, key.module)
	if d.store == nil {
		return
	}
	_, err := d.store.AddNotification(store.NotificationRecord{
		Kind:       notificationKindModuleProgramParked,
		Severity:   store.NotificationCritical,
		Title:      fmt.Sprintf("Program stopped: %s of %s", key.program, key.module),
		Body:       fmt.Sprintf("attn restarted it %d times without it ever staying up, and has stopped trying. Fix it, then start it again with attn module start %s %s.", snapshot.RestartAttempt, key.module, key.program),
		Detail:     detail,
		SourceKind: "module_program",
		SourceID:   child,
	}, time.Now(), FactNotificationCreated)
	if err != nil {
		d.logf("notifications: add module-program-parked notification for %s: %v", child, err)
		return
	}
	d.announceCommitted()
}

func (d *Daemon) programProcessRoots(roots map[int]*protocol.MachineProcessOwner, profileID string, fallback *protocol.MachineProcessOwner) {
	ps := d.modulePrograms()
	ps.mu.Lock()
	defer ps.mu.Unlock()
	for key, p := range ps.processes {
		if profileID != "" && key.profile != profileID {
			roots[p.cmd.Process.Pid] = fallback
			continue
		}
		roots[p.cmd.Process.Pid] = &protocol.MachineProcessOwner{
			Kind: protocol.MachineProcessOwnerKindProgram,
			ID:   protocol.Ptr(key.module + "/" + key.program),
			Name: key.program + " of " + key.module,
		}
	}
}

func callerKind(c command.Caller) modules.Caller {
	if c.Session == "" {
		return modules.CallerPerson
	}
	return modules.CallerAgent
}

func (d *Daemon) runModulePrograms(_ context.Context, c command.Caller, a command.ModuleProgramsArgs) (any, error) {
	profile, err := d.namedModule(c, a.Module)
	if err != nil {
		return nil, err
	}
	var sources []modules.Source
	if a.Module != "" {
		source, err := d.home.modules.Running(profile, a.Module)
		if err != nil {
			return nil, refusedModule(err)
		}
		sources = []modules.Source{source}
	} else if sources, err = d.home.modules.Sources(profile); err != nil {
		return nil, refusedModule(err)
	}
	result := protocol.ModuleProgramsResult{Programs: []protocol.ModuleProgramListing{}}
	for _, source := range sources {
		starts, err := d.home.modules.Starts(profile, source.Name)
		if err != nil {
			return nil, err
		}
		for _, program := range source.Manifest.Programs {
			result.Programs = append(result.Programs, d.programListing(profile, source, program, starts[program.Name]))
		}
	}
	return result, nil
}

func (d *Daemon) runModuleFiles(_ context.Context, c command.Caller, a command.ModuleFilesArgs) (any, error) {
	profile, err := d.namedModule(c, a.Module)
	if err != nil {
		return nil, err
	}
	if _, err := d.home.modules.Get(profile, a.Module); err != nil {
		return nil, refusedModule(err)
	}
	return protocol.ModuleFilesResult{Path: d.home.modules.FilesFolder(profile, a.Module)}, nil
}

func (d *Daemon) programListing(profile string, source modules.Source, program modules.Program, started modules.Start) protocol.ModuleProgramListing {
	key := programKey{profile, source.Name, program.Name}
	listing := protocol.ModuleProgramListing{
		Module: key.module, Program: key.program, Run: program.Run, OnCall: program.When == modules.WhenOnCall, State: protocol.ModuleProgramStateStopped,
		Log: programLogPath(d.home.modules, key),
	}
	if program.Every > 0 {
		listing.Every = protocol.Ptr(program.Every.String())
	}
	if program.When != "" {
		listing.When = protocol.Ptr(protocol.ModuleProgramWhen(program.When))
	}
	ps := d.modulePrograms()
	snapshot, _ := ps.sup.Snapshot(key.child())
	ps.mu.Lock()
	defer ps.mu.Unlock()
	if p := ps.processes[key]; p != nil {
		listing.Pid = protocol.Ptr(p.cmd.Process.Pid)
		listing.StartedAt = protocol.Ptr(p.started.UTC().Format(time.RFC3339))
	}
	var lastExit *supervise.Exit
	var next time.Time
	switch {
	case started.Hash == "":
	case !source.Keeps(program, started):
		listing.State = protocol.ModuleProgramStateChanged
	case program.When == modules.WhenOnCall:
		listing.State = protocol.ModuleProgramStateWaiting
		if o := ps.onCall[key]; o != nil && o.process != nil && ps.processes[key] == o.process {
			listing.State = protocol.ModuleProgramStateRunning
		}
	case program.Every > 0:
		listing.State = protocol.ModuleProgramStateWaiting
		if e := ps.every[key]; e != nil {
			if e.process != nil {
				listing.State = protocol.ModuleProgramStateRunning
			}
			lastExit, next = e.lastExit, e.next
		}
	default:
		listing.State = map[supervise.Phase]protocol.ModuleProgramState{
			supervise.PhaseStarting:  protocol.ModuleProgramStateStarting,
			supervise.PhaseConnected: protocol.ModuleProgramStateRunning,
			supervise.PhaseBackoff:   protocol.ModuleProgramStateBackoff,
			supervise.PhaseParked:    protocol.ModuleProgramStateCrashed,
			supervise.PhaseStopped:   protocol.ModuleProgramStateStopped,
		}[snapshot.Phase]
		if listing.State == "" {
			listing.State = protocol.ModuleProgramStateStopped
		}
		listing.Restarts = snapshot.RestartAttempt
		lastExit, next = snapshot.LastExit, snapshot.NextRestartAt
	}
	if lastExit != nil {
		listing.LastExit = protocol.Ptr(lastExit.String())
	}
	if !next.IsZero() {
		listing.NextStartAt = protocol.Ptr(next.UTC().Format(time.RFC3339))
	}
	return listing
}

var screenProgramStatus = map[protocol.ModuleProgramState]protocol.ModuleProgramStatus{
	protocol.ModuleProgramStateStopped: protocol.ModuleProgramStatusStopped,
	protocol.ModuleProgramStateChanged: protocol.ModuleProgramStatusChanged,
	protocol.ModuleProgramStateCrashed: protocol.ModuleProgramStatusCrashed,
}

func (d *Daemon) moduleProgramsEvent(profile string, source modules.Source) protocol.ModuleProgramsEvent {
	starts, err := d.home.modules.Starts(profile, source.Name)
	if err != nil {
		d.logf("module %s: reading its programs' starts: %v", source.Name, err)
	}
	event := protocol.ModuleProgramsEvent{Event: protocol.EventModulePrograms, ProfileID: profile, Module: source.Name, Programs: []protocol.ModuleScreenProgram{}}
	for _, program := range source.Manifest.Programs {
		state, ok := screenProgramStatus[d.programListing(profile, source, program, starts[program.Name]).State]
		if !ok {
			state = protocol.ModuleProgramStatusStarted
		}
		event.Programs = append(event.Programs, protocol.ModuleScreenProgram{Program: program.Name, State: state})
	}
	return event
}

func (d *Daemon) sendModulePrograms(profile, module string) {
	d.recheckTileWaits()
	if !d.on(setting.ModulesEnabled) {
		return
	}
	source, err := d.home.modules.Running(profile, module)
	if err != nil {
		return
	}
	d.toProfileClients(profile, d.moduleProgramsEvent(profile, source))
	d.cardModuleChanged(modules.ReservedName)
}

func (d *Daemon) runModuleStart(_ context.Context, c command.Caller, a command.ModuleStartArgs) (any, error) {
	key, leave, err := d.moduleTurn(c, a.Module)
	if err != nil {
		return nil, err
	}
	defer leave()
	d.settleModuleInTurn(key)
	profile, source, programs, err := d.namedPrograms(c, a.Module, a.Program)
	if err != nil {
		return nil, err
	}
	if callerKind(c) != modules.CallerPerson {
		return nil, command.Refuse("person_only", "only the person starts a program; an agent session asked to start %s", programsLabel(a.Module, a.Program))
	}
	if source.Version == 0 && source.Plugin == "" {
		return nil, command.Refuse(modules.CodeBuiltIn, "%s runs as attn ships it, and a program runs only from a version of the profile's own", a.Module)
	}
	result := protocol.ModuleProgramsResult{Programs: []protocol.ModuleProgramListing{}}
	for _, program := range programs {
		start := source.StartOf(program)
		if err := d.home.modules.SetStart(profile, a.Module, program.Name, &start); err != nil {
			return nil, refusedModule(err)
		}
		d.runProgram(programKey{profile, a.Module, program.Name}, source, program, true)
		result.Programs = append(result.Programs, d.programListing(profile, source, program, start))
	}
	d.sendModulePrograms(profile, a.Module)
	return result, nil
}

func (d *Daemon) runModuleStop(_ context.Context, c command.Caller, a command.ModuleStopArgs) (any, error) {
	key, leave, err := d.moduleTurn(c, a.Module)
	if err != nil {
		return nil, err
	}
	defer leave()
	d.settleModuleInTurn(key)
	profile, source, programs, err := d.namedPrograms(c, a.Module, a.Program)
	if err != nil {
		return nil, err
	}
	result := protocol.ModuleProgramsResult{Programs: []protocol.ModuleProgramListing{}}
	for _, program := range programs {
		if err := d.home.modules.SetStart(profile, a.Module, program.Name, nil); err != nil {
			return nil, refusedModule(err)
		}
		d.stopProgram(programKey{profile, a.Module, program.Name})
		result.Programs = append(result.Programs, d.programListing(profile, source, program, modules.Start{}))
	}
	d.sendModulePrograms(profile, a.Module)
	return result, nil
}

func (d *Daemon) handleModuleProgramSet(client *wsClient, msg *protocol.ModuleProgramSetMessage) {
	person := command.Caller{Profile: client.selectedProfile()}
	var result any
	var err error
	if msg.Running {
		result, err = d.runModuleStart(d.life.Context(), person, command.ModuleStartArgs{Module: msg.Module, Program: msg.Program})
	} else {
		result, err = d.runModuleStop(d.life.Context(), person, command.ModuleStopArgs{Module: msg.Module, Program: msg.Program})
	}
	event := protocol.ModuleProgramSetResultEvent{Event: protocol.EventModuleProgramSetResult, RequestID: msg.RequestID, Success: err == nil}
	if err != nil {
		event.Error = protocol.Ptr(err.Error())
	} else if listed := result.(protocol.ModuleProgramsResult).Programs; len(listed) > 0 {
		event.Program = protocol.Ptr(listed[0])
	}
	d.sendToClient(client, event)
}

// namedPrograms is the program the running version of the module declares under name, or every
// program it declares when name is empty.
func (d *Daemon) namedPrograms(c command.Caller, module, name string) (string, modules.Source, []modules.Program, error) {
	profile, err := d.modulesProfile(c)
	if err != nil {
		return "", modules.Source{}, nil, err
	}
	source, err := d.home.modules.Running(profile, module)
	if err != nil {
		return "", modules.Source{}, nil, refusedModule(err)
	}
	if name == "" {
		if len(source.Manifest.Programs) == 0 {
			return "", modules.Source{}, nil, command.Refuse(modules.CodeNotDeclared, "the running version of %s declares no program", module)
		}
		return profile, source, source.Manifest.Programs, nil
	}
	program, ok := source.Manifest.ProgramNamed(name)
	if !ok {
		return "", modules.Source{}, nil, command.Refuse(modules.CodeNotDeclared, "the running version of %s declares no program %s", module, name)
	}
	return profile, source, []modules.Program{program}, nil
}

func programsLabel(module, program string) string {
	if program == "" {
		return "every program of " + module
	}
	return program + " of " + module
}
