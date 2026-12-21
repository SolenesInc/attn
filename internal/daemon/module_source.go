package daemon

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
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
	profile, err := d.modulesProfile(c)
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
		shown, problems := d.moduleScreenState(profile, moduleScreenRun{module: a.Module, screen: screen.Name, version: source.Version})
		result.Screens = append(result.Screens, protocol.ModuleScreenShown{Name: declared.Name, Title: declared.Title, Script: declared.Script, Surface: declared.Surface, Place: declared.Place, At: declared.At, Shown: shown, Problems: append([]protocol.ViewProblem{}, problems...)})
	}
	for _, data := range source.Manifest.Data {
		shown := protocol.ModuleData{Name: data.Name, Saved: data.Saved, Allow: []protocol.ModuleCaller{}}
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
		shown := protocol.ModuleCommand{Name: cmd.Name, Effect: protocol.ModuleEffect(cmd.Effect), Allow: []protocol.ModuleCaller{}}
		for _, allow := range cmd.Allow {
			shown.Allow = append(shown.Allow, protocol.ModuleCaller(allow))
		}
		if cmd.Program != "" {
			shown.Program = protocol.Ptr(cmd.Program)
		}
		result.Commands = append(result.Commands, shown)
	}
	return result, nil
}

func (d *Daemon) runModuleNew(_ context.Context, c command.Caller, a command.ModuleNewArgs) (any, error) {
	if err := d.requireActiveHomeModule(); err != nil {
		return nil, err
	}
	profile, err := d.modulesProfile(c)
	if err != nil {
		return nil, err
	}
	m, err := d.home.modules.New(profile, a.Module, starterModule(a.Module))
	if err != nil {
		return nil, refusedModule(err)
	}
	return protocol.ModuleResult{Module: d.moduleListing(profile, m)}, nil
}

func starterModule(name string) modules.Files {
	script := name + ".luau"
	return modules.Files{
		modules.ManifestName: fmt.Appendf(nil, "name  = %q\ntitle = %q\n\n[screen.%s]\nscript = %q\nplace  = \"tile\"\n", name, name, name, script),
		script:               fmt.Appendf(nil, "local ui = require(\"@rune/ui\")\n\nreturn {\n\trender = function()\n\t\treturn ui.text(%q)\n\tend,\n}\n", name),
	}
}

func (d *Daemon) runModuleEdit(_ context.Context, c command.Caller, a command.ModuleEditArgs) (any, error) {
	if err := d.requireActiveHomeModule(); err != nil {
		return nil, err
	}
	profile, err := d.modulesProfile(c)
	if err != nil {
		return nil, err
	}
	m, err := d.home.modules.Edit(profile, a.Module)
	if err != nil {
		return nil, refusedModule(err)
	}
	return protocol.ModuleResult{Module: d.moduleListing(profile, m)}, nil
}

func (d *Daemon) runModuleApply(ctx context.Context, c command.Caller, a command.ModuleApplyArgs) (any, error) {
	if err := d.requireActiveHomeModule(); err != nil {
		return nil, err
	}
	profile, err := d.modulesProfile(c)
	if err != nil {
		return nil, err
	}
	m, applied, err := d.home.modules.Apply(profile, a.Module, d.checkModuleScripts(ctx), time.Now())
	if err != nil {
		return nil, refusedModule(err)
	}
	if applied {
		d.moduleVersionChanged(profile, a.Module)
	}
	return protocol.ModuleApplyResult{Module: d.moduleListing(profile, m), Applied: applied}, nil
}

func (d *Daemon) runModuleUndo(_ context.Context, c command.Caller, a command.ModuleUndoArgs) (any, error) {
	if err := d.requireActiveHomeModule(); err != nil {
		return nil, err
	}
	profile, err := d.modulesProfile(c)
	if err != nil {
		return nil, err
	}
	m, err := d.home.modules.Undo(profile, a.Module)
	if err != nil {
		return nil, refusedModule(err)
	}
	d.moduleVersionChanged(profile, a.Module)
	return protocol.ModuleResult{Module: d.moduleListing(profile, m)}, nil
}

func (d *Daemon) runModuleRestore(_ context.Context, c command.Caller, a command.ModuleRestoreArgs) (any, error) {
	if err := d.requireActiveHomeModule(); err != nil {
		return nil, err
	}
	profile, err := d.modulesProfile(c)
	if err != nil {
		return nil, err
	}
	m, err := d.home.modules.Restore(profile, a.Module)
	if err != nil {
		return nil, refusedModule(err)
	}
	d.moduleVersionChanged(profile, a.Module)
	return protocol.ModuleResult{Module: d.moduleListing(profile, m)}, nil
}

func (d *Daemon) runModuleRemove(_ context.Context, c command.Caller, a command.ModuleRemoveArgs) (any, error) {
	if err := d.requireActiveHomeModule(); err != nil {
		return nil, err
	}
	profile, err := d.modulesProfile(c)
	if err != nil {
		return nil, err
	}
	if err := d.home.modules.Remove(profile, a.Module); err != nil {
		return nil, refusedModule(err)
	}
	d.syncModulePrograms(profile, a.Module)
	d.forgetModuleData(profile, a.Module)
	if err := d.forgetModulePastes(profile, a.Module); err != nil {
		d.logf("module %s: removing its pasted pictures: %v", a.Module, err)
	}
	d.toProfileClients(profile, protocol.ModuleRemovedEvent{Event: protocol.EventModuleRemoved, ProfileID: profile, Module: a.Module})
	d.home.homeGateway.nudgeModules()
	return protocol.ModuleRemoveResult{Module: a.Module}, nil
}

func (d *Daemon) moduleListing(profile string, m modules.Module) protocol.ModuleListing {
	listing := protocol.ModuleListing{Name: m.Name, BuiltIn: m.BuiltIn, Running: m.Running, Changed: m.Changed, Versions: []protocol.ModuleVersion{}}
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
			listing.Problem = protocol.Ptr(err.Error())
		}
	}
	for _, v := range m.Versions {
		listing.Versions = append(listing.Versions, protocol.ModuleVersion{Version: v.Number, Previous: v.Previous, AppliedAt: v.AppliedAt.Format(time.RFC3339)})
	}
	return listing
}

func (d *Daemon) checkModuleScripts(ctx context.Context) modules.Check {
	return func(dir string, manifest modules.Manifest) error {
		checker, err := moduleChecker()
		if err != nil {
			return command.Refuse(modules.CodeNoChecker, "attn cannot check the module's scripts, so it applied nothing: %v", err)
		}
		ctx, cancel := context.WithTimeout(ctx, moduleCheckWithin)
		defer cancel()
		out, err := exec.CommandContext(ctx, checker, append([]string{dir, manifest.Name}, manifest.Scripts()...)...).CombinedOutput()
		var exit *exec.ExitError
		switch {
		case err == nil:
			return nil
		case errors.As(err, &exit) && exit.ExitCode() == 1:
			return command.Refuse(modules.CodeBadScript, "a script failed its check, so the running version stays:\n%s", strings.TrimSpace(string(out)))
		default:
			return fmt.Errorf("checking the module's scripts: %w: %s", err, strings.TrimSpace(string(out)))
		}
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
	return protocol.ModuleSourceEvent{Event: protocol.EventModuleSource, ProfileID: profile, Module: source.Name, Title: source.Manifest.Title, Version: source.Version, BuiltIn: builtIn, Files: files, Screens: screens}
}

func (d *Daemon) sendModuleSources(client *wsClient) {
	d.sendSessionSurfaces(client)
	profile := client.selectedProfile()
	if profile == "" || !d.on(setting.ModulesEnabled) {
		return
	}
	sources, err := d.home.modules.Sources(profile)
	if err != nil {
		d.logf("modules of profile %s: %v", profile, err)
		return
	}
	for _, source := range sources {
		d.sendToClient(client, moduleSourceEvent(profile, source))
		d.sendModuleData(client, profile, source.Manifest)
		d.sendToClient(client, d.moduleProgramsEvent(profile, source))
	}
}

func (d *Daemon) initBuiltInModules() {
	d.home.modules.SetSurfacesEnabled(d.on(setting.SurfacesEnabled))
}

func (d *Daemon) builtInModuleChanged(name string) {
	if !d.on(setting.ModulesEnabled) {
		return
	}
	on := d.home.modules.BuiltInRefusal(name) == nil
	if !on {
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
		d.startModulePrograms()
	}
	d.home.homeGateway.nudgeModules()
}

func (d *Daemon) modulesTurnedOn() {
	d.wsHub.ForEachClient(d.sendModuleSources)
	d.startModulePrograms()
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
		d.startModulePrograms()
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
