package daemon

import (
	"errors"
	"io/fs"
	"os"
	"slices"
	"sync"
	"time"

	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/modules"
	"github.com/victorarias/attn/internal/notebook"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/stepclock"
)

// moduleFolders is the home's watch on each module's folder. Whatever changes a module waits for
// its turn, one at a time for that module, so none meets a take halfway. A module is set up once its
// folder's first take has ended, and no program of it runs before.
type moduleFolders struct {
	mu      sync.Mutex
	turns   map[moduleKey]chan struct{}
	saved   map[moduleKey]bool
	setUp   map[moduleKey]bool
	watches map[moduleKey]*moduleWatch
}

// moduleWatch holds the watched folder open, so a folder made again in its place is never the same
// file, and a watch left on a deleted folder shows. Taken says that a take of the folder has ended
// since the watch began.
type moduleWatch struct {
	watcher *notebook.Watcher
	folder  *os.File
	taken   bool
}

func newModuleFolders() moduleFolders {
	return moduleFolders{
		turns:   map[moduleKey]chan struct{}{},
		saved:   map[moduleKey]bool{},
		setUp:   map[moduleKey]bool{},
		watches: map[moduleKey]*moduleWatch{},
	}
}

func openModuleFolderWatch(clock *stepclock.Clock, folder string, changed func()) (*notebook.Watcher, error) {
	return notebook.NewWatcher(clock, folder, modules.WatchedPath, func([]string) { changed() })
}

func (w *moduleWatch) on(folder string) bool {
	if w == nil || w.watcher.Ended() {
		return false
	}
	now, err := os.Stat(folder)
	if err != nil {
		return false
	}
	watched, err := w.folder.Stat()
	return err == nil && os.SameFile(now, watched)
}

func (w *moduleWatch) close() {
	if w != nil {
		_ = w.watcher.Close()
		_ = w.folder.Close()
	}
}

// queue takes the module's next turn: wait returns once the turns taken before it have ended.
func (f *moduleFolders) queue(key moduleKey) (wait, leave func()) {
	f.mu.Lock()
	defer f.mu.Unlock()
	before, mine := f.turns[key], make(chan struct{})
	f.turns[key] = mine
	wait = func() {
		if before != nil {
			pausepoint.At(pausepoint.ModuleAwaitsTurn)
			<-before
		}
	}
	leave = func() {
		f.mu.Lock()
		if f.turns[key] == mine {
			delete(f.turns, key)
		}
		f.mu.Unlock()
		close(mine)
	}
	return wait, leave
}

func (f *moduleFolders) enter(key moduleKey) (leave func()) {
	wait, leave := f.queue(key)
	wait()
	return leave
}

func (f *moduleFolders) isSetUp(key moduleKey) bool {
	f.mu.Lock()
	defer f.mu.Unlock()
	return f.setUp[key]
}

func (f *moduleFolders) forget(which func(moduleKey) bool) {
	f.mu.Lock()
	var ended []*moduleWatch
	for key, watch := range f.watches {
		if which(key) {
			delete(f.watches, key)
			ended = append(ended, watch)
		}
	}
	for key := range f.setUp {
		if which(key) {
			delete(f.setUp, key)
		}
	}
	f.mu.Unlock()
	for _, watch := range ended {
		watch.close()
	}
}

func (d *Daemon) stopModuleFolders() {
	d.home.moduleFolders.forget(func(moduleKey) bool { return true })
}

func (d *Daemon) takesModuleFolders() bool {
	return !d.life.Ended() && d.home.modules != nil && d.home.Active() && d.on(setting.ModulesEnabled)
}

// setUpModules sets up every module of every profile that is not set up yet, without holding up
// its caller.
func (d *Daemon) setUpModules() {
	if d.store == nil {
		return
	}
	all, err := d.store.ListProfiles(false)
	if err != nil {
		d.logf("list profiles to set up their modules: %v", err)
		return
	}
	profiles := make([]string, len(all))
	for i, profile := range all {
		profiles[i] = profile.ID
	}
	d.setUpModulesOf(profiles...)
}

// setUpAgain sets up modules whose shipped files may have changed, so a folder that still holds the
// ones before follows them.
func (d *Daemon) setUpAgain(names []string) {
	d.home.moduleFolders.forget(func(key moduleKey) bool { return slices.Contains(names, key.module) })
	d.setUpModules()
}

func (d *Daemon) setUpModulesOf(profiles ...string) {
	if !d.takesModuleFolders() {
		return
	}
	for _, profile := range profiles {
		listed, err := d.home.modules.List(profile)
		if err != nil {
			d.logf("modules of profile %s: %v", profile, err)
			continue
		}
		for _, m := range listed {
			d.life.Go("setUpModule", func() { d.settleModule(moduleKey{profile, m.Name}) })
		}
	}
}

// moduleSettled says whether the home has nothing to do for a command that names the module: it took
// the folder and watches it now, or there is none.
func (d *Daemon) moduleSettled(key moduleKey) bool {
	if !d.takesModuleFolders() || d.home.modules.Access(key.module) != nil {
		return true
	}
	folders := &d.home.moduleFolders
	folder := d.home.modules.Folder(key.profile, key.module)
	folders.mu.Lock()
	defer folders.mu.Unlock()
	if !folders.setUp[key] {
		return false
	}
	if _, err := os.Stat(folder); errors.Is(err, fs.ErrNotExist) {
		return true
	}
	watch := folders.watches[key]
	return watch.on(folder) && watch.taken
}

// settleModule takes a folder the home does not watch, such as one copied in by hand, before it
// returns.
func (d *Daemon) settleModule(key moduleKey) {
	if d.moduleSettled(key) {
		return
	}
	defer d.home.moduleFolders.enter(key)()
	d.settleModuleInTurn(key)
}

func (d *Daemon) settleModuleInTurn(key moduleKey) {
	if !d.moduleSettled(key) {
		d.takeModuleLogged(key)
	}
}

func (d *Daemon) takeModuleLogged(key moduleKey) {
	_, err := d.takeModule(key, modules.Maker{Kind: modules.MadeByFolder})
	if refusal, ok := modules.AsRefusal(err); err != nil && (!ok || refusal.Code != modules.CodeNotFound) {
		d.logf("module %s of profile %s: %v", key.module, key.profile, err)
	}
}

// takeModule takes the module's folder in the caller's turn, and has the home watch it. The watch
// comes first, so a save during the take is seen.
func (d *Daemon) takeModule(key moduleKey, by modules.Maker) (modules.Taken, error) {
	if err := d.home.modules.Access(key.module); err != nil {
		return modules.Taken{}, err
	}
	folders := &d.home.moduleFolders
	first := !folders.isSetUp(key)
	if first {
		if err := d.home.modules.SetUp(key.profile, key.module, time.Now()); err != nil {
			d.logf("module %s of profile %s: writing its folder: %v", key.module, key.profile, err)
		}
	}
	d.watchModule(key)
	taken, err := d.home.modules.Take(key.profile, key.module, by, d.checkModuleScripts, time.Now())
	folders.mu.Lock()
	if d.takesModuleFolders() {
		folders.setUp[key] = true
	}
	if watch := folders.watches[key]; watch != nil {
		watch.taken = true
	}
	folders.mu.Unlock()
	switch {
	case taken.Ran:
		d.moduleVersionChanged(key.profile, key.module)
	case first:
		d.startModulePrograms(key)
	}
	if first && err == nil || taken.ProblemsChanged {
		d.toProfileClients(key.profile, d.moduleFolderEvent(key))
	}
	return taken, err
}

func (d *Daemon) moduleFolderEvent(key moduleKey) protocol.ModuleFolderEvent {
	return protocol.ModuleFolderEvent{
		Event: protocol.EventModuleFolder, ProfileID: key.profile, Module: key.module,
		Folder:   d.home.modules.Folder(key.profile, key.module),
		Problems: moduleProblems(d.home.modules.Problems(key.profile, key.module)),
	}
}

func moduleProblems(problems []modules.Problem) []protocol.ModuleProblem {
	out := make([]protocol.ModuleProblem, len(problems))
	for i, problem := range problems {
		out[i].Text = problem.Text
		if problem.File != "" {
			out[i].File = protocol.Ptr(problem.File)
		}
		if problem.Line > 0 {
			out[i].Line = protocol.Ptr(problem.Line)
		}
	}
	return out
}

func (d *Daemon) watchModule(key moduleKey) {
	folders := &d.home.moduleFolders
	path := d.home.modules.Folder(key.profile, key.module)
	folders.mu.Lock()
	watch := folders.watches[key]
	if watch.on(path) {
		folders.mu.Unlock()
		return
	}
	delete(folders.watches, key)
	folders.mu.Unlock()
	watch.close()

	folder, err := os.Open(path)
	if err != nil {
		if !errors.Is(err, fs.ErrNotExist) {
			d.logf("module %s: watching %s: %v", key.module, path, err)
		}
		return
	}
	watcher, err := openModuleFolderWatch(d.clock, path, func() { d.moduleSaved(key) })
	if err != nil {
		_ = folder.Close()
		d.logf("module %s: watching %s: %v", key.module, path, err)
		return
	}
	watch = &moduleWatch{watcher: watcher, folder: folder}
	folders.mu.Lock()
	wanted := d.takesModuleFolders()
	if wanted {
		folders.watches[key] = watch
	}
	folders.mu.Unlock()
	if !wanted {
		watch.close()
	}
}

// moduleSaved runs one more take of the folder after the turns taken before it. Changes that come
// before that take starts are part of it.
func (d *Daemon) moduleSaved(key moduleKey) {
	folders := &d.home.moduleFolders
	folders.mu.Lock()
	waits := folders.saved[key]
	folders.saved[key] = true
	folders.mu.Unlock()
	if waits {
		return
	}
	began := func() {
		folders.mu.Lock()
		delete(folders.saved, key)
		folders.mu.Unlock()
	}
	wait, leave := folders.queue(key)
	if !d.life.Go("takeSavedModule", func() {
		defer leave()
		wait()
		began()
		if d.takesModuleFolders() {
			d.takeModuleLogged(key)
		}
	}) {
		began()
		leave()
	}
}

func makerOf(c command.Caller) modules.Maker {
	if callerKind(c) == modules.CallerPerson {
		return modules.Maker{Kind: modules.MadeByPerson}
	}
	return modules.Maker{Kind: modules.MadeByAgent, Session: string(c.Session)}
}

// namedModule is the caller's profile, once the folder of the module the caller names is taken.
func (d *Daemon) namedModule(c command.Caller, module string) (string, error) {
	profile, err := d.modulesProfile(c)
	if err != nil {
		return "", err
	}
	d.settleModule(moduleKey{profile, module})
	return profile, nil
}

// moduleTurn is the caller's turn to change the module it names.
func (d *Daemon) moduleTurn(c command.Caller, module string) (key moduleKey, leave func(), err error) {
	if key, err = d.changedModule(c, module); err != nil {
		return moduleKey{}, nil, err
	}
	leave = d.home.moduleFolders.enter(key)
	if _, err := d.changedModule(c, module); err != nil {
		leave()
		return moduleKey{}, nil, err
	}
	return key, leave, nil
}

// changedModule is the module the caller may change now, or why it may not: modules may be turned
// off, or the home held, while the caller waits for its turn.
func (d *Daemon) changedModule(c command.Caller, module string) (moduleKey, error) {
	if err := d.requireActiveHomeModule(); err != nil {
		return moduleKey{}, err
	}
	profile, err := d.modulesProfile(c)
	return moduleKey{profile, module}, err
}
