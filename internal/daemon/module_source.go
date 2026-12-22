package daemon

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"time"

	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/modules"
	"github.com/victorarias/attn/internal/profiles"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/surface"
)

// The checker compiles a module's scripts and starts each screen once, each start fenced at
// 150 ms by attn-tile. Sessions checks in 0.1 s on ai-sandbox (2026-12-19); this is a tripwire
// for a checker that hangs.
const moduleCheckWithin = 60 * time.Second

const moduleCheckerEnv = "ATTN_MODULE_CHECK_BIN"

func (d *Daemon) moduleCommands() map[string]command.Handler {
	return map[string]command.Handler{
		"module guide":       command.Typed(d.runModuleGuide),
		"module ls":          command.Typed(d.runModuleLs),
		"module show":        command.Typed(d.runModuleShow),
		"module new":         command.Typed(d.runModuleNew),
		"module edit":        command.Typed(d.runModuleEdit),
		"module apply":       command.Typed(d.runModuleApply),
		"module pull":        command.Typed(d.runModulePull),
		"module push":        command.Typed(d.runModulePush),
		"module open":        command.Typed(d.runModuleOpen),
		"module undo":        command.Typed(d.runModuleUndo),
		"module restore":     command.Typed(d.runModuleRestore),
		"module remove":      command.Typed(d.runModuleRemove),
		"module programs":    command.Typed(d.runModulePrograms),
		"module start":       command.Typed(d.runModuleStart),
		"module stop":        command.Typed(d.runModuleStop),
		"module run":         command.Typed(d.runModuleRun),
		"module files":       command.Typed(d.runModuleFiles),
		"module data get":    command.Typed(d.runModuleDataGet),
		"module data put":    command.Typed(d.runModuleDataPut),
		"module data remove": command.Typed(d.runModuleDataRemove),
	}
}

func (d *Daemon) modulesProfile(c command.Caller) (string, error) {
	if !d.on(setting.ModulesEnabled) {
		return "", setting.ModulesEnabled.Refusal()
	}
	profile, err := d.resolveGardenProfile(c.Session, c.Profile, "")
	return profile.ID, err
}

func (d *Daemon) requireActiveHomeModule() error {
	if refusal := d.home.Refusal("only the home runs modules"); refusal != "" {
		return command.Refuse(string(protocol.RefusalWrongState), "%s", refusal)
	}
	return nil
}

func refusedModule(err error) error {
	if refusal, ok := modules.AsRefusal(err); ok {
		return command.Refuse(refusal.Code, "%s", refusal.Message)
	}
	return err
}

func (d *Daemon) runModuleGuide(_ context.Context, _ command.Caller, a command.ModuleGuideArgs) (any, error) {
	if !d.on(setting.ModulesEnabled) {
		return nil, setting.ModulesEnabled.Refusal()
	}
	switch a.Part {
	case "":
		return command.Teaching(modules.Guide()), nil
	case "luau":
		return command.Teaching(modules.LuauGuide()), nil
	case "programs":
		return command.Teaching(modules.ProgramsGuide()), nil
	case "types":
		return command.Teaching(modules.Types()), nil
	case "surface":
		if !d.on(setting.SurfacesEnabled) {
			return nil, setting.SurfacesEnabled.Refusal()
		}
		return command.Teaching(modules.SurfaceGuide() + "\n" + surface.Reference()), nil
	default:
		return nil, command.Refuse(modules.CodeNotFound, "the module guide has no part %s, only luau, programs, types and surface", a.Part)
	}
}

func (d *Daemon) runModuleLs(_ context.Context, c command.Caller, _ command.ModuleLsArgs) (any, error) {
	profile, err := d.modulesProfile(c)
	if err != nil {
		return nil, err
	}
	listed, err := d.home.modules.List(profile)
	if err != nil {
		return nil, refusedModule(err)
	}
	result := protocol.ModuleListResult{Modules: []protocol.ModuleListing{}}
	for _, m := range listed {
		result.Modules = append(result.Modules, d.moduleListing(profile, m))
	}
	return result, nil
}

func (d *Daemon) runModuleShow(_ context.Context, c command.Caller, a command.ModuleShowArgs) (any, error) {
	profile, err := d.namedModule(c, a.Module)
	if err != nil {
		return nil, err
	}
	m, err := d.home.modules.Get(profile, a.Module)
	if err != nil {
		return nil, refusedModule(err)
	}
	result := protocol.ModuleShowResult{
		Module:   d.moduleListing(profile, m),
		Screens:  []protocol.ModuleScreenShown{},
		Data:     []protocol.ModuleData{},
		Programs: []protocol.ModuleProgram{},
		Commands: []protocol.ModuleCommand{},
	}
	if !m.Runs() {
		return result, nil
	}
	source, err := d.home.modules.Running(profile, a.Module)
	if err != nil {
		return nil, refusedModule(err)
	}
	for _, screen := range source.Manifest.Screens {
		declared := moduleScreen(screen)
		shown, problems, warnings := d.moduleScreenState(profile, moduleScreenRun{module: a.Module, screen: screen.Name, version: source.Version})
		result.Screens = append(result.Screens, protocol.ModuleScreenShown{Name: declared.Name, Title: declared.Title, Script: declared.Script, Surface: declared.Surface, Place: declared.Place, At: declared.At, Shown: shown, Problems: append([]protocol.ScreenProblem{}, problems...), Warnings: append([]string{}, warnings...)})
	}
	for _, data := range source.Manifest.Data {
		shown := protocol.ModuleData{Name: data.Name, Saved: data.Saved, Allow: []protocol.ModuleCaller{}}
		if data.In != modules.DataAtHome {
			shown.In = protocol.Ptr(protocol.ModuleDataIn(data.In))
		}
		for _, allow := range data.Allow {
			shown.Allow = append(shown.Allow, protocol.ModuleCaller(allow))
		}
		result.Data = append(result.Data, shown)
	}
	for _, program := range source.Manifest.Programs {
		shown := protocol.ModuleProgram{Name: program.Name, Run: program.Run, Always: program.When == modules.WhenAlways, OnCall: program.When == modules.WhenOnCall}
		if program.When != "" {
			shown.When = protocol.Ptr(protocol.ModuleProgramWhen(program.When))
		}
		if program.Every > 0 {
			shown.Every = protocol.Ptr(program.Every.String())
		}
		result.Programs = append(result.Programs, shown)
	}
	for _, cmd := range source.Manifest.Commands {
		shown := protocol.ModuleCommand{Name: cmd.Name, Title: optionalText(cmd.Title), Effect: protocol.ModuleEffect(cmd.Effect), Allow: []protocol.ModuleCaller{}}
		for _, allow := range cmd.Allow {
			shown.Allow = append(shown.Allow, protocol.ModuleCaller(allow))
		}
		if cmd.Program != "" {
			shown.Program = protocol.Ptr(cmd.Program)
		}
		if cmd.Args != nil {
			shown.Args = cmd.Args.Declared().(map[string]any)
		}
		if cmd.Result != nil {
			shown.Result = cmd.Result.Declared()
		}
		result.Commands = append(result.Commands, shown)
	}
	return result, nil
}

func (d *Daemon) runModuleNew(_ context.Context, c command.Caller, a command.ModuleNewArgs) (any, error) {
	key, leave, err := d.moduleTurn(c, a.Module)
	if err != nil {
		return nil, err
	}
	defer leave()
	if _, err := d.home.modules.New(key.profile, a.Module, starterModule(a.Module)); err != nil {
		return nil, refusedModule(err)
	}
	if _, err := d.takeModule(key, makerOf(c)); err != nil {
		d.logf("new module %s: %v", a.Module, err)
		return d.moduleResult(key)
	}
	made, err := d.moduleResult(key)
	if err != nil || callerKind(c) != modules.CallerPerson {
		return made, err
	}
	return d.openNewModule(key, made)
}

func (d *Daemon) openNewModule(key moduleKey, made protocol.ModuleResult) (any, error) {
	profile, err := d.store.GetProfile(key.profile)
	if err != nil {
		return nil, err
	}
	opened, err := d.openModuleScreen(key.profile, profile.CurrentDesktopID, key.module, "")
	if err != nil {
		return nil, err
	}
	made.Opened = &opened
	return made, nil
}

func starterModule(name string) modules.Files {
	script := name + ".luau"
	return modules.Files{
		modules.ManifestName: fmt.Appendf(nil, "name  = %q\ntitle = %q\n\n[screen.%s]\nscript = %q\nplace  = \"tile\"\n", name, name, name, script),
		script:               fmt.Appendf(nil, "local ui = require(\"@rune/ui\")\n\nreturn {\n\trender = function()\n\t\treturn ui.text(%q)\n\tend,\n}\n", name),
	}
}

func (d *Daemon) runModuleEdit(_ context.Context, c command.Caller, a command.ModuleEditArgs) (any, error) {
	key, leave, err := d.moduleTurn(c, a.Module)
	if err != nil {
		return nil, err
	}
	defer leave()
	if _, err := d.home.modules.Edit(key.profile, a.Module, time.Now()); err != nil {
		return nil, refusedModule(err)
	}
	d.settleModuleInTurn(key)
	return d.moduleResult(key)
}

func (d *Daemon) runModuleApply(_ context.Context, c command.Caller, a command.ModuleApplyArgs) (any, error) {
	key, leave, err := d.moduleTurn(c, a.Module)
	if err != nil {
		return nil, err
	}
	defer leave()
	taken, err := d.takeModule(key, makerOf(c))
	if err != nil {
		return nil, refusedModule(err)
	}
	return protocol.ModuleApplyResult{Module: d.moduleListing(key.profile, taken.Module), Applied: taken.Ran}, nil
}

func (d *Daemon) runModuleUndo(_ context.Context, c command.Caller, a command.ModuleUndoArgs) (any, error) {
	var to *int
	if a.To != nil {
		to = protocol.Ptr(int(*a.To))
	}
	return d.undoModule(c, a.Module, to)
}

func (d *Daemon) runModuleRestore(_ context.Context, c command.Caller, a command.ModuleRestoreArgs) (any, error) {
	return d.undoModule(c, a.Module, protocol.Ptr(0))
}

func (d *Daemon) undoModule(c command.Caller, module string, to *int) (any, error) {
	key, leave, err := d.moduleTurn(c, module)
	if err != nil {
		return nil, err
	}
	defer leave()
	d.settleModuleInTurn(key)
	undone, err := d.home.modules.Undo(key.profile, module, to, d.checkModuleScripts, time.Now())
	if undone.Ran {
		d.moduleVersionChanged(key.profile, module)
	}
	if undone.ProblemsChanged {
		d.toProfileClients(key.profile, d.moduleFolderEvent(key))
	}
	if err != nil {
		return nil, refusedModule(err)
	}
	d.settleModuleInTurn(key)
	m, err := d.home.modules.Get(key.profile, module)
	if err != nil {
		return nil, refusedModule(err)
	}
	result := protocol.ModuleUndoResult{Module: d.moduleListing(key.profile, m), Ran: undone.Ran}
	if undone.Kept > 0 {
		result.Kept = protocol.Ptr(undone.Kept)
	}
	return result, nil
}

func (d *Daemon) runModuleRemove(_ context.Context, c command.Caller, a command.ModuleRemoveArgs) (any, error) {
	key, leave, err := d.moduleTurn(c, a.Module)
	if err != nil {
		return nil, err
	}
	defer leave()
	if err := d.home.modules.Remove(key.profile, a.Module); err != nil {
		return nil, refusedModule(err)
	}
	d.home.moduleFolders.forget(func(k moduleKey) bool { return k == key })
	profile := key.profile
	d.syncModulePrograms(profile, a.Module)
	d.forgetModuleData(profile, a.Module)
	if err := d.forgetPastes(profile, protocol.AttachmentOwner{Kind: protocol.AttachmentOwnerKindModule, ID: a.Module}); err != nil {
		d.logf("module %s: removing its pasted pictures: %v", a.Module, err)
	}
	d.toProfileClients(profile, protocol.ModuleRemovedEvent{Event: protocol.EventModuleRemoved, ProfileID: profile, Module: a.Module})
	d.home.homeGateway.nudgeModules()
	d.sendFileOpeners()
	return protocol.ModuleRemoveResult{Module: a.Module}, nil
}

func (d *Daemon) moduleResult(key moduleKey) (protocol.ModuleResult, error) {
	m, err := d.home.modules.Get(key.profile, key.module)
	if err != nil {
		return protocol.ModuleResult{}, refusedModule(err)
	}
	return protocol.ModuleResult{Module: d.moduleListing(key.profile, m)}, nil
}

func (d *Daemon) moduleListing(profile string, m modules.Module) protocol.ModuleListing {
	listing := protocol.ModuleListing{Name: m.Name, BuiltIn: m.BuiltIn, Running: m.Running, StoredBytes: int(m.StoredBytes), Changed: m.Changed, Problems: moduleProblems(m.Problems), Versions: []protocol.ModuleVersion{}}
	if m.Plugin != "" {
		listing.Plugin = protocol.Ptr(m.Plugin)
	}
	if m.Folder != "" {
		listing.Folder = protocol.Ptr(m.Folder)
	}
	if m.Runs() {
		if source, err := d.home.modules.Running(profile, m.Name); err == nil {
			listing.Title = protocol.Ptr(source.Manifest.Title)
		} else {
			listing.Problems = append(listing.Problems, protocol.ModuleProblem{Text: fmt.Sprintf("version %d, which runs, does not load: %v", m.Running, err)})
		}
	}
	for _, v := range m.Versions {
		version := protocol.ModuleVersion{Version: v.Number, Ran: !v.NotRun, AppliedAt: v.AppliedAt.Format(time.RFC3339)}
		if v.MadeBy.Kind != "" {
			version.MadeBy = &protocol.ModuleVersionMaker{Kind: protocol.ModuleMakerKind(v.MadeBy.Kind)}
			if v.MadeBy.Session != "" {
				version.MadeBy.SessionID = protocol.Ptr(v.MadeBy.Session)
			}
		}
		listing.Versions = append(listing.Versions, version)
	}
	return listing
}

func (d *Daemon) checkModuleScripts(dir string, manifest modules.Manifest) ([]modules.Problem, error) {
	checker, err := moduleChecker()
	if err != nil {
		return nil, command.Refuse(modules.CodeNoChecker, "attn cannot check the module's scripts, so the running version stays: %v", err)
	}
	ctx, cancel := context.WithTimeout(d.life.Context(), moduleCheckWithin)
	defer cancel()
	out, err := exec.CommandContext(ctx, checker, append([]string{dir, manifest.Name}, manifest.Scripts()...)...).Output()
	if err == nil {
		return nil, nil
	}
	if ctx.Err() != nil {
		return nil, fmt.Errorf("checking the module's scripts: %w", ctx.Err())
	}
	var exit *exec.ExitError
	if !errors.As(err, &exit) || exit.ExitCode() != 1 {
		detail := ""
		if exit != nil {
			detail = strings.TrimSpace(string(exit.Stderr))
		}
		return nil, fmt.Errorf("checking the module's scripts: %w: %s", err, detail)
	}
	var problems []modules.Problem
	lines := json.NewDecoder(bytes.NewReader(out))
	for {
		var problem modules.Problem
		switch err := lines.Decode(&problem); {
		case errors.Is(err, io.EOF):
			return problems, nil
		case err != nil:
			return nil, fmt.Errorf("reading what %s found: %w", modules.CheckerName, err)
		}
		problems = append(problems, problem)
	}
}

func moduleChecker() (string, error) {
	if explicit := strings.TrimSpace(os.Getenv(moduleCheckerEnv)); explicit != "" {
		if !isExecutable(explicit) {
			return "", fmt.Errorf("%s names %s, which is not an executable file", moduleCheckerEnv, explicit)
		}
		return explicit, nil
	}
	executable, err := os.Executable()
	if err != nil {
		return "", err
	}
	beside := filepath.Join(filepath.Dir(executable), modules.CheckerName)
	if !isExecutable(beside) {
		return "", fmt.Errorf("%s is not installed beside %s", modules.CheckerName, filepath.Base(executable))
	}
	return beside, nil
}

func isExecutable(path string) bool {
	info, err := os.Stat(path)
	return err == nil && !info.IsDir() && info.Mode().Perm()&0o111 != 0
}

func (d *Daemon) moduleVersionChanged(profile, name string) {
	defer d.sendFileOpeners()
	source, err := d.home.modules.Running(profile, name)
	if err != nil {
		d.logf("module %s: reading the version that runs: %v", name, err)
		d.syncModulePrograms(profile, name)
		d.forgetModuleData(profile, name)
		d.toProfileClients(profile, protocol.ModuleRemovedEvent{Event: protocol.EventModuleRemoved, ProfileID: profile, Module: name})
		d.home.homeGateway.nudgeModules()
		return
	}
	d.toProfileClients(profile, moduleSourceEvent(profile, source))
	d.home.homeGateway.nudgeModules()
	d.reconcileModuleData(profile, source.Manifest)
	d.syncModulePrograms(profile, name)
}

func moduleSourceEvent(profile string, source modules.Source) protocol.ModuleSourceEvent {
	wire := moduleSource(source)
	return protocol.ModuleSourceEvent{Event: protocol.EventModuleSource, ProfileID: profile, Module: wire.Module, Title: wire.Title, Version: wire.Version, BuiltIn: wire.BuiltIn, Files: wire.Files, Screens: wire.Screens, LocalData: wire.LocalData, Commands: wire.Commands}
}

func moduleSource(source modules.Source) protocol.ModuleSource {
	files := protocol.RecordString{}
	for name, content := range source.Files.Wire() {
		files[name] = content
	}
	screens := []protocol.ModuleScreen{}
	for _, screen := range source.Manifest.Screens {
		screens = append(screens, moduleScreen(screen))
	}
	var builtIn *bool
	if source.Version == 0 && source.Plugin == "" && modules.BuiltIn(source.Name) {
		builtIn = protocol.Ptr(true)
	}
	local := []protocol.ModuleLocalData{}
	for _, data := range source.Manifest.Data {
		if data.In != modules.DataAtHome {
			local = append(local, protocol.ModuleLocalData{Name: data.Name, In: protocol.ModuleDataIn(data.In)})
		}
	}
	commands := []protocol.ModulePersonCommand{}
	for _, offered := range source.Manifest.CommandsForPerson() {
		commands = append(commands, protocol.ModulePersonCommand{Name: offered.Name, Title: offered.Title})
	}
	return protocol.ModuleSource{Module: source.Name, Title: source.Manifest.Title, Version: source.Version, BuiltIn: builtIn, Files: files, Screens: screens, LocalData: local, Commands: commands}
}

func (d *Daemon) sendModuleSources(client *wsClient) {
	d.sendSessionSurfaces(client)
	profile := client.selectedProfile()
	if profile == "" {
		return
	}
	var sources []modules.Source
	if d.on(setting.ModulesEnabled) {
		var err error
		if sources, err = d.home.modules.Sources(profile); err != nil {
			d.logf("modules of profile %s: %v", profile, err)
			return
		}
	}
	d.sendEveryModule(client, profile, sources)
	if !d.on(setting.ModulesEnabled) {
		return
	}
	listed, err := d.home.modules.List(profile)
	if err != nil {
		d.logf("modules of profile %s: %v", profile, err)
		return
	}
	for _, m := range listed {
		if m.Folder != "" {
			d.sendToClient(client, d.moduleFolderEvent(moduleKey{profile, m.Name}))
		}
	}
}

func (d *Daemon) builtInModuleChanged(name string) {
	if !d.on(setting.ModulesEnabled) {
		return
	}
	on := d.home.modules.BuiltInRefusal(name) == nil
	if !on {
		d.home.moduleFolders.forget(func(key moduleKey) bool { return key.module == name })
		d.stopModulePrograms(name)
	}
	d.wsHub.ForEachClient(func(client *wsClient) {
		profile := client.selectedProfile()
		if profile == "" {
			return
		}
		if !on {
			d.sendToClient(client, protocol.ModuleRemovedEvent{Event: protocol.EventModuleRemoved, ProfileID: profile, Module: name})
			return
		}
		source, err := d.home.modules.Running(profile, name)
		if err != nil {
			d.logf("module %s: reading the version that runs: %v", name, err)
			return
		}
		d.sendToClient(client, moduleSourceEvent(profile, source))
		d.sendModuleData(client, profile, source.Manifest)
		d.sendToClient(client, d.moduleProgramsEvent(profile, source))
	})
	if on {
		d.setUpModules()
	}
	d.home.homeGateway.nudgeModules()
}

func (d *Daemon) modulesTurnedOn() {
	d.wsHub.ForEachClient(d.sendModuleSources)
	d.setUpModules()
}

func (d *Daemon) modulesTurnedOff() {
	d.stopModules()
	d.wsHub.ForEachClient(d.sendModuleSources)
}

func (d *Daemon) surfacesRefusal() error {
	if !d.on(setting.SurfacesEnabled) {
		return setting.SurfacesEnabled.Refusal()
	}
	return nil
}

func (d *Daemon) syncSurfaceModules(on bool) {
	d.builtInModuleChanged("about")
	d.builtInModuleChanged("pull-requests")
	if !d.on(setting.ModulesEnabled) {
		return
	}
	pluginNames := d.home.modules.PluginModuleNames()
	if len(pluginNames) == 0 {
		return
	}
	if on {
		d.wsHub.ForEachClient(d.sendModuleSources)
		d.setUpAgain(pluginNames)
		d.home.homeGateway.nudgeModules()
		return
	}
	if d.store != nil {
		if allProfiles, err := d.store.ListProfiles(true); err != nil {
			d.logf("list profiles to sync surface modules: %v", err)
		} else {
			for _, profile := range allProfiles {
				for _, name := range pluginNames {
					d.syncModulePrograms(profile.ID, name)
				}
			}
		}
	}
	d.wsHub.ForEachClient(func(client *wsClient) {
		profile := client.selectedProfile()
		if profile == "" {
			return
		}
		for _, name := range pluginNames {
			if _, err := d.home.modules.Running(profile, name); err != nil {
				d.sendToClient(client, protocol.ModuleRemovedEvent{Event: protocol.EventModuleRemoved, ProfileID: profile, Module: name})
			}
		}
	})
	d.home.homeGateway.nudgeModules()
}

func (d *Daemon) toProfileClients(profile string, message any) {
	d.wsHub.ForEachClient(func(client *wsClient) {
		if client.selectedProfile() == profile {
			d.sendToClient(client, message)
		}
	})
}

// A module screen's subject is a small JSON identifier such as {"item":"a","kind":"page"}
// (~27 bytes); 4 KiB sits past real use as a tripwire against oversized tile parameters.
const moduleTileSubjectMaxBytes = 4 << 10

type moduleTile struct {
	Module  string          `json:"module"`
	Screen  string          `json:"screen"`
	Subject json.RawMessage `json:"subject,omitempty"`
}

func (tile moduleTile) fileName() string {
	var subject struct {
		Path string `json:"path"`
	}
	if json.Unmarshal(tile.Subject, &subject) != nil || subject.Path == "" {
		return ""
	}
	return filepath.Base(subject.Path)
}

func (d *Daemon) moduleTileParams(params string) (string, error) {
	if !d.on(setting.ModulesEnabled) {
		return "", profiles.Errorf(profiles.CodeInvalid, "a module tile needs the setting %s on", setting.ModulesEnabled.Key)
	}
	var tile moduleTile
	if err := json.Unmarshal([]byte(params), &tile); err != nil {
		return "", profiles.Errorf(profiles.CodeInvalid, "module tile_params %s are not {\"module\", \"screen\"}", params)
	}
	if _, _, err := parseModuleScreen(tile.Module + "/" + tile.Screen); err != nil {
		return "", profiles.Errorf(profiles.CodeInvalid, "%v", err)
	}
	subject, err := canonicalModuleSubject(tile.Subject)
	if err != nil {
		return "", profiles.Errorf(profiles.CodeInvalid, "%v", err)
	}
	tile.Subject = subject
	encoded, err := json.Marshal(tile)
	if err != nil {
		return "", profiles.Errorf(profiles.CodeInvalid, "%v", err)
	}
	return string(encoded), nil
}

func canonicalModuleSubject(raw json.RawMessage) (json.RawMessage, error) {
	trimmed := bytes.TrimSpace(raw)
	if len(trimmed) == 0 || bytes.Equal(trimmed, []byte("null")) {
		return nil, nil
	}
	if len(trimmed) > moduleTileSubjectMaxBytes {
		return nil, fmt.Errorf("module tile subject is %d bytes; at most %d are supported", len(trimmed), moduleTileSubjectMaxBytes)
	}
	dec := json.NewDecoder(bytes.NewReader(trimmed))
	dec.UseNumber()
	var value any
	if err := dec.Decode(&value); err != nil {
		return nil, fmt.Errorf("module tile subject is not valid JSON: %v", err)
	}
	canonical, err := json.Marshal(value)
	if err != nil {
		return nil, err
	}
	if len(canonical) > moduleTileSubjectMaxBytes {
		return nil, fmt.Errorf("module tile subject is %d bytes; at most %d are supported", len(canonical), moduleTileSubjectMaxBytes)
	}
	return canonical, nil
}

func parseModuleScreen(value string) (module, screen string, err error) {
	module, screen, _ = strings.Cut(strings.TrimSpace(value), "/")
	if !modules.ValidName(module) || !modules.ValidName(screen) {
		return "", "", fmt.Errorf("a module screen is <module>/<screen>, such as sessions/sessions, not %q", value)
	}
	return module, screen, nil
}

func moduleScreen(screen modules.Screen) protocol.ModuleScreen {
	shown := protocol.ModuleScreen{Name: screen.Name, Place: protocol.ModulePlace(screen.Place)}
	if screen.Script != "" {
		shown.Script = protocol.Ptr(screen.Script)
	}
	if screen.Surface != "" {
		shown.Surface = protocol.Ptr(screen.Surface)
	}
	if screen.Title != "" {
		shown.Title = protocol.Ptr(screen.Title)
	}
	if screen.At != "" {
		at := protocol.ModuleAt(screen.At)
		shown.At = &at
	}
	return shown
}
