package daemon

import (
	"cmp"
	"context"
	"encoding/base64"
	"encoding/json"
	"errors"
	"maps"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"time"

	"github.com/google/uuid"

	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/layouttree"
	"github.com/victorarias/attn/internal/modules"
	"github.com/victorarias/attn/internal/profiles"
	"github.com/victorarias/attn/internal/protocol"
)

func (d *Daemon) runModulePull(ctx context.Context, c command.Caller, a command.ModulePullArgs) (any, error) {
	pulled, err := d.pullModule(c, a.Module)
	if err != nil {
		return nil, err
	}
	to, _, err := d.callerPath(ctx, c, callerDestination("to", cmp.Or(a.To, a.Module)))
	if err != nil {
		return nil, err
	}
	folder, err := d.writeCallerModule(ctx, protocol.ModuleFolderWriteMessage{Folder: to, Files: wireModuleFiles(pulled), Pulled: protocol.ModulePulled(*pulled.Pulled)})
	if err != nil {
		return nil, err
	}
	return protocol.ModulePullResult{Module: a.Module, Folder: folder, Files: len(pulled.Files)}, nil
}

func (d *Daemon) pullModule(c command.Caller, module string) (modules.Copy, error) {
	key, leave, err := d.moduleTurn(c, module)
	if err != nil {
		return modules.Copy{}, err
	}
	defer leave()
	d.settleModuleInTurn(key)
	pulled, err := d.home.modules.Pull(key.profile, module)
	return pulled, refusedModule(err)
}

func (d *Daemon) runModulePush(ctx context.Context, c command.Caller, a command.ModulePushArgs) (any, error) {
	if _, err := d.modulesProfile(c); err != nil {
		return nil, err
	}
	folder, copied, err := d.readCallerModule(ctx, c, a.Folder)
	if err != nil {
		return nil, err
	}
	name, err := copied.ModuleName()
	if err != nil {
		return nil, refusedModule(err)
	}
	result, err := d.pushModule(c, name, copied)
	if err != nil {
		return nil, err
	}
	if copied.Pulled != nil {
		record := protocol.ModuleFolderWriteMessage{Folder: folder, Pulled: protocol.ModulePulled(copied.Record(name))}
		if _, err := d.writeCallerModule(ctx, record); err != nil {
			return nil, command.Refuse(command.CodeWriteFailed, "%s runs the pushed files as version %d, but attn could not record the push in %s: %v", name, result.Version, folder, err)
		}
	}
	return result, nil
}

func (d *Daemon) pushModule(c command.Caller, name string, copied modules.Copy) (protocol.ModulePushResult, error) {
	var none protocol.ModulePushResult
	key, leave, err := d.moduleTurn(c, name)
	if err != nil {
		return none, err
	}
	defer leave()
	d.settleModuleInTurn(key)
	_, noFolder := os.Stat(d.home.modules.Folder(key.profile, name))
	started := d.startedPrograms(key)
	pushed, err := d.home.modules.Push(key.profile, name, copied, makerOf(c), d.checkModuleScripts, time.Now())
	var restarted []string
	if pushed.Ran {
		if callerKind(c) == modules.CallerPerson {
			restarted = d.carryStarts(key, started)
		}
		d.moduleVersionChanged(key.profile, name)
	}
	if err != nil {
		return none, refusedModule(err)
	}
	d.settleModuleInTurn(key)
	if pushed.ProblemsChanged || noFolder != nil {
		d.toProfileClients(key.profile, d.moduleFolderEvent(key))
	}
	waiting, err := d.waitingPrograms(key)
	if err != nil {
		return none, refusedModule(err)
	}
	result := protocol.ModulePushResult{Module: name, Version: pushed.Module.Running, Made: pushed.Made, Ran: pushed.Ran, Started: append([]string{}, restarted...), Waiting: waiting}
	if pushed.Kept > 0 {
		result.Kept = protocol.Ptr(pushed.Kept)
	}
	return result, nil
}

// startedPrograms is the person's start of each program that the running version keeps.
func (d *Daemon) startedPrograms(key moduleKey) map[string]modules.Start {
	source, err := d.home.modules.Running(key.profile, key.module)
	if err != nil {
		return nil
	}
	starts, err := d.home.modules.Starts(key.profile, key.module)
	if err != nil {
		d.logf("module %s: reading its programs' starts: %v", key.module, err)
	}
	maps.DeleteFunc(starts, func(name string, start modules.Start) bool {
		program, declared := source.Manifest.ProgramNamed(name)
		return !declared || !source.Keeps(program, start)
	})
	return starts
}

// carryStarts moves the person's start of each program that the running version changed to that
// version, and ends its process, so the next sync starts it on the files that run now.
func (d *Daemon) carryStarts(key moduleKey, started map[string]modules.Start) []string {
	source, err := d.home.modules.Running(key.profile, key.module)
	if err != nil {
		return nil
	}
	var carried []string
	for _, name := range slices.Sorted(maps.Keys(started)) {
		program, declared := source.Manifest.ProgramNamed(name)
		if !declared || source.Keeps(program, started[name]) {
			continue
		}
		d.stopProgram(programKey{key.profile, key.module, name})
		start := source.StartOf(program)
		if err := d.home.modules.SetStart(key.profile, key.module, name, &start); err != nil {
			d.logf("module %s program %s: recording its start: %v", key.module, name, err)
			continue
		}
		carried = append(carried, name)
	}
	return carried
}

func (d *Daemon) waitingPrograms(key moduleKey) ([]string, error) {
	source, err := d.home.modules.Running(key.profile, key.module)
	if err != nil {
		return nil, err
	}
	waiting := []string{}
	for _, program := range d.moduleProgramsEvent(key.profile, source).Programs {
		if program.State != protocol.ModuleProgramStatusStarted {
			waiting = append(waiting, program.Program)
		}
	}
	return waiting, nil
}

func (d *Daemon) readCallerModule(ctx context.Context, c command.Caller, value string) (string, modules.Copy, error) {
	path, found, err := d.callerPath(ctx, c, callerFile("folder", value))
	if err != nil {
		return "", modules.Copy{}, err
	}
	read := protocol.ModuleFolderReadMessage{Cmd: protocol.CmdModuleFolderRead, Folder: path}
	host := callerHost(ctx)
	if host != "" {
		read.Host = protocol.Ptr(host)
	}
	answer, err := Call[protocol.ModuleFolderRead](ctx, d.router(), read)
	if err != nil {
		return "", modules.Copy{}, d.tileDocumentError(host, err)
	}
	if answer.Refused != nil {
		_, err := found.explain(nil, command.Refuse(answer.Refused.Code, "%s", answer.Refused.Message))
		return "", modules.Copy{}, err
	}
	copied, err := moduleCopy(answer.Files)
	if answer.Pulled != nil {
		copied.Pulled = protocol.Ptr(modules.Pulled(*answer.Pulled))
	}
	return answer.Folder, copied, refusedModule(err)
}

func (d *Daemon) writeCallerModule(ctx context.Context, write protocol.ModuleFolderWriteMessage) (string, error) {
	write.Cmd = protocol.CmdModuleFolderWrite
	host := callerHost(ctx)
	if host != "" {
		write.Host = protocol.Ptr(host)
	}
	written, err := Call[protocol.ModuleFolderWritten](ctx, d.router(), write)
	switch {
	case err != nil:
		return "", command.Refuse(command.CodeWriteFailed, "write %s: %v", write.Folder, d.tileDocumentError(host, err))
	case written.Refused != nil:
		return "", command.Refuse(written.Refused.Code, "%s", written.Refused.Message)
	}
	return written.Folder, nil
}

func (d *Daemon) readModuleFolder(_ context.Context, msg protocol.ModuleFolderReadMessage) (protocol.ModuleFolderRead, error) {
	answer := protocol.ModuleFolderRead{Folder: callerFolderPath(msg.Folder), Files: []protocol.ModuleFile{}}
	copied, err := modules.ReadCopy(answer.Folder)
	if err != nil {
		answer.Refused, err = wireModuleRefusal(err)
		return answer, err
	}
	answer.Files = wireModuleFiles(copied)
	if copied.Pulled != nil {
		answer.Pulled = protocol.Ptr(protocol.ModulePulled(*copied.Pulled))
	}
	return answer, nil
}

func (d *Daemon) writeModuleFolder(_ context.Context, msg protocol.ModuleFolderWriteMessage) (protocol.ModuleFolderWritten, error) {
	answer := protocol.ModuleFolderWritten{Folder: callerFolderPath(msg.Folder)}
	pulled := modules.Pulled(msg.Pulled)
	if len(msg.Files) == 0 {
		return answer, modules.RecordPull(answer.Folder, pulled)
	}
	copied, err := moduleCopy(msg.Files)
	if err != nil {
		return answer, err
	}
	copied.Pulled = &pulled
	answer.Refused, err = wireModuleRefusal(modules.WriteCopy(answer.Folder, copied))
	return answer, err
}

func callerFolderPath(path string) string {
	home, _ := os.UserHomeDir()
	return filepath.Clean(expandHome(path, home))
}

func wireModuleRefusal(err error) (*protocol.ModuleFolderRefusal, error) {
	if refusal, ok := modules.AsRefusal(err); ok {
		return &protocol.ModuleFolderRefusal{Code: refusal.Code, Message: refusal.Message}, nil
	}
	return nil, err
}

func wireModuleFiles(copied modules.Copy) []protocol.ModuleFile {
	files := make([]protocol.ModuleFile, 0, len(copied.Files))
	for _, name := range slices.Sorted(maps.Keys(copied.Files)) {
		files = append(files, protocol.ModuleFile{Path: name, Content: base64.StdEncoding.EncodeToString(copied.Files[name]), Executable: copied.Executables[name]})
	}
	return files
}

// moduleCopy reads files another machine sent. A path outside the folder, or one that is no part of
// a module, is refused before anything writes there.
func moduleCopy(files []protocol.ModuleFile) (modules.Copy, error) {
	copied := modules.Copy{Files: modules.Files{}, Executables: map[string]bool{}}
	for _, file := range files {
		if !filepath.IsLocal(file.Path) || !modules.PartOfModule(file.Path) {
			return modules.Copy{}, command.Refuse(modules.CodeBadFolder, "%s is no part of a module's folder", file.Path)
		}
		content, err := base64.StdEncoding.DecodeString(file.Content)
		if err != nil {
			return modules.Copy{}, err
		}
		copied.Files[file.Path] = content
		if file.Executable {
			copied.Executables[file.Path] = true
		}
	}
	return copied, nil
}

func (d *Daemon) runModuleOpen(_ context.Context, c command.Caller, a command.ModuleOpenArgs) (any, error) {
	profileID, err := d.namedModule(c, a.Module)
	if err != nil {
		return nil, err
	}
	profile, err := d.store.GetProfile(profileID)
	if err != nil {
		return nil, err
	}
	desktopID := profile.CurrentDesktopID
	if a.Desktop != "" {
		desktop, err := d.resolveDesktopRef(profile, a.Desktop)
		if profiles.IsNotFound(err) {
			return nil, command.Refuse(command.CodeNotFound, "%v", err)
		}
		if err != nil {
			return nil, err
		}
		desktopID = desktop.ID
	}
	opened, err := d.openModuleScreen(profileID, desktopID, a.Module, a.Screen)
	if err != nil {
		return nil, err
	}
	return opened, nil
}

// openModuleScreen shows a module's screen in a tile of the desktop, screen being the one that
// opens in a tile when it is empty.
func (d *Daemon) openModuleScreen(profileID, desktopID, module, screen string) (protocol.ModuleOpenResult, error) {
	var none protocol.ModuleOpenResult
	named, err := d.tileScreen(profileID, module, screen)
	if err != nil {
		return none, err
	}
	params, err := json.Marshal(moduleTile{Module: module, Screen: named})
	if err != nil {
		return none, err
	}
	tile := layouttree.Node{Type: "tile", TileID: "tile-module-" + module + "-" + named, TileKind: string(layouttree.TileKindModule), TileParams: string(params)}
	tileID, added, err := d.showTile(profileID, desktopID, tile, func(leaf layouttree.TileLeaf) bool {
		var shown moduleTile
		return leaf.TileKind == tile.TileKind && json.Unmarshal([]byte(leaf.TileParams), &shown) == nil &&
			shown.Module == module && shown.Screen == named && len(shown.Subject) == 0
	})
	return protocol.ModuleOpenResult{Screen: module + "/" + named, DesktopID: desktopID, TileID: tileID, Added: added}, err
}

// tileScreen is the module's screen named screen, or its one screen that opens in a tile.
func (d *Daemon) tileScreen(profileID, module, screen string) (string, error) {
	source, err := d.home.modules.Running(profileID, module)
	if err != nil {
		return "", refusedModule(err)
	}
	var opens []string
	for _, declared := range source.Manifest.Screens {
		if declared.OpensInATile() {
			opens = append(opens, declared.Name)
		}
	}
	switch {
	case screen != "" && slices.Contains(opens, screen):
		return screen, nil
	case screen != "":
		if _, err := d.moduleScreen(profileID, module+"/"+screen); err != nil {
			return "", err
		}
		return "", command.Refuse(modules.CodeNotAllowed, "%s/%s does not open in a tile; the screens of %s that do: %s", module, screen, module, cmp.Or(strings.Join(opens, ", "), "none"))
	case len(opens) == 0:
		return "", command.Refuse(command.CodeNoTarget, "no screen of %s opens in a tile", module)
	case len(opens) > 1:
		return "", command.Refuse(command.CodeNoTarget, "%s has several screens that open in a tile: %s", module, strings.Join(opens, ", "))
	}
	return opens[0], nil
}

var errTileShown = errors.New("a tile of the desktop shows it already")

// showTile puts a tile at the end of a desktop's row, unless a tile there already shows the same.
func (d *Daemon) showTile(profileID, desktopID string, tile layouttree.Node, shows func(layouttree.TileLeaf) bool) (tileID string, added bool, err error) {
	updated, err := d.profileStore(profileID).EditDesktopArrangement(desktopID, func(desktop profiles.Desktop) (profiles.Desktop, error) {
		for _, leaf := range layouttree.TileLeaves(desktop.Tree) {
			if shows(leaf) {
				tileID = leaf.TileID
				return desktop, errTileShown
			}
		}
		if layouttree.HasLeaf(desktop.Tree, tile.TileID) {
			tile.TileID += "-" + uuid.NewString()[:8]
		}
		tileID = tile.TileID
		desktop.Tree = layouttree.FromColumns(append(layouttree.Columns(desktop.Tree), tile), func() string { return "split-" + uuid.NewString() })
		return desktop, nil
	})
	if errors.Is(err, errTileShown) {
		return tileID, false, nil
	}
	if err != nil {
		return "", false, err
	}
	d.publishArrangementChanged(updated.ProfileID)
	return tileID, true, nil
}
