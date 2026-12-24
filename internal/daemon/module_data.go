package daemon

import (
	"bytes"
	"context"
	"encoding/json"
	"maps"
	"slices"
	"strings"
	"sync"

	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/modules"
	"github.com/victorarias/attn/internal/protocol"
)

type moduleKey struct{ profile, module string }

type moduleData struct {
	mu    sync.Mutex
	trees map[moduleKey]modules.Tree
}

func (d *Daemon) moduleTreeLocked(profile string, manifest modules.Manifest) (modules.Tree, error) {
	key := moduleKey{profile, manifest.Name}
	if tree, ok := d.home.moduleData.trees[key]; ok {
		return tree, nil
	}
	tree, err := d.home.modules.LoadSaved(profile, manifest)
	if err != nil {
		return nil, err
	}
	if d.home.moduleData.trees == nil {
		d.home.moduleData.trees = map[moduleKey]modules.Tree{}
	}
	d.home.moduleData.trees[key] = tree
	return tree, nil
}

// changeModuleData changes one path of a module's data, as changeModuleDataWith does.
func (d *Daemon) changeModuleData(profile string, manifest modules.Manifest, change modules.Change) (bool, error) {
	return d.changeModuleDataWith(profile, manifest, func(modules.Tree) ([]modules.Change, error) {
		return []modules.Change{change}, nil
	})
}

// changeModuleDataWith is the one way a module's data changes. Under one lock it reads the
// module's data, asks frame for the changes to make, applies them all or none, saves each saved
// name it changed once, and sends what changed to the profile's apps as one event.
func (d *Daemon) changeModuleDataWith(profile string, manifest modules.Manifest, frame func(modules.Tree) ([]modules.Change, error)) (bool, error) {
	if err := d.requireActiveHomeModule(); err != nil {
		return false, err
	}
	d.home.moduleData.mu.Lock()
	defer d.home.moduleData.mu.Unlock()
	tree, err := d.moduleTreeLocked(profile, manifest)
	if err != nil {
		return false, err
	}
	changes, err := frame(tree)
	if err != nil {
		return false, err
	}
	saved := map[string]bool{}
	for _, change := range changes {
		declared, err := manifest.CheckChange(change)
		if err != nil {
			return false, err
		}
		saved[declared.Name] = declared.Saved
	}
	event := protocol.ModuleDataChangedEvent{Event: protocol.EventModuleDataChanged, ProfileID: profile, Module: manifest.Name}
	saves := map[string]bool{}
	for _, change := range changes {
		if tree.Apply(change) {
			event.Changes = append(event.Changes, protocol.ModuleDataChange{Path: change.Path, Value: change.Value})
			saves[change.Path[0]] = saved[change.Path[0]]
		}
	}
	if len(event.Changes) == 0 {
		return false, nil
	}
	for _, name := range slices.Sorted(maps.Keys(saves)) {
		if !saves[name] {
			continue
		}
		if err := d.home.modules.Save(profile, manifest.Name, tree, name); err != nil {
			d.logf("module %s: saving data %s: %v", manifest.Name, name, err)
		}
	}
	d.toProfileClients(profile, event)
	d.cardModuleChanged(manifest.Name)
	return true, nil
}

// sendEveryModule replaces every module a client holds, with the data and programs of each. The data's
// lock is held until the event is queued, so no later change to the data reaches the client before it.
func (d *Daemon) sendEveryModule(client *wsClient, profile string, sources []modules.Source) {
	event := protocol.ModuleSourcesEvent{Event: protocol.EventModuleSources, ProfileID: profile, Modules: []protocol.ModuleLoaded{}}
	for _, source := range sources {
		wire := moduleSource(source)
		event.Modules = append(event.Modules, protocol.ModuleLoaded{
			Module: wire.Module, Title: wire.Title, Version: wire.Version, BuiltIn: wire.BuiltIn, Files: wire.Files, Screens: wire.Screens, LocalData: wire.LocalData, Commands: wire.Commands,
			Data: protocol.RecordUnknown{}, Programs: d.moduleProgramsEvent(profile, source).Programs,
		})
	}
	d.home.moduleData.mu.Lock()
	defer d.home.moduleData.mu.Unlock()
	for i, source := range sources {
		tree, err := d.moduleTreeLocked(profile, source.Manifest)
		if err != nil {
			d.logf("module %s: reading its data: %v", source.Name, err)
			continue
		}
		for name, value := range tree {
			event.Modules[i].Data[name] = value
		}
	}
	d.sendToClient(client, event)
}

func (d *Daemon) sendModuleData(client *wsClient, profile string, manifest modules.Manifest) {
	d.home.moduleData.mu.Lock()
	defer d.home.moduleData.mu.Unlock()
	tree, err := d.moduleTreeLocked(profile, manifest)
	if err != nil {
		d.logf("module %s: reading its data: %v", manifest.Name, err)
		return
	}
	if len(tree) == 0 {
		return
	}
	event := protocol.ModuleDataChangedEvent{Event: protocol.EventModuleDataChanged, ProfileID: profile, Module: manifest.Name}
	for _, name := range slices.Sorted(maps.Keys(tree)) {
		event.Changes = append(event.Changes, protocol.ModuleDataChange{Path: []string{name}, Value: tree[name]})
	}
	d.sendToClient(client, event)
}

// reconcileModuleData fits the data the home holds to a version that declares other names: a name
// no longer declared, or no longer at the home, goes, and a saved name newly declared (or loaded for
// the first time after a broken version is fixed) comes back from its file.
func (d *Daemon) reconcileModuleData(profile string, manifest modules.Manifest) {
	d.home.moduleData.mu.Lock()
	defer d.home.moduleData.mu.Unlock()
	tree, ok := d.home.moduleData.trees[moduleKey{profile, manifest.Name}]
	if !ok {
		loaded, err := d.moduleTreeLocked(profile, manifest)
		if err != nil {
			d.logf("module %s: reading its saved data: %v", manifest.Name, err)
			return
		}
		if len(loaded) == 0 {
			return
		}
		event := protocol.ModuleDataChangedEvent{Event: protocol.EventModuleDataChanged, ProfileID: profile, Module: manifest.Name}
		for _, name := range slices.Sorted(maps.Keys(loaded)) {
			event.Changes = append(event.Changes, protocol.ModuleDataChange{Path: []string{name}, Value: loaded[name]})
		}
		d.toProfileClients(profile, event)
		return
	}
	saved, err := d.home.modules.LoadSaved(profile, manifest)
	if err != nil {
		d.logf("module %s: reading its saved data: %v", manifest.Name, err)
	}
	event := protocol.ModuleDataChangedEvent{Event: protocol.EventModuleDataChanged, ProfileID: profile, Module: manifest.Name}
	for _, name := range slices.Sorted(maps.Keys(tree)) {
		if _, atHome := manifest.HomeData(name); !atHome {
			delete(tree, name)
			event.Changes = append(event.Changes, protocol.ModuleDataChange{Path: []string{name}})
		}
	}
	for _, name := range slices.Sorted(maps.Keys(saved)) {
		if _, held := tree[name]; !held {
			tree[name] = saved[name]
			event.Changes = append(event.Changes, protocol.ModuleDataChange{Path: []string{name}, Value: saved[name]})
		}
	}
	if len(event.Changes) > 0 {
		d.toProfileClients(profile, event)
	}
}

func (d *Daemon) forgetModuleData(profile, module string) {
	d.home.moduleData.mu.Lock()
	defer d.home.moduleData.mu.Unlock()
	delete(d.home.moduleData.trees, moduleKey{profile, module})
}

func (d *Daemon) dropProfileModuleData(profileID string) {
	d.home.moduleData.mu.Lock()
	defer d.home.moduleData.mu.Unlock()
	for key := range d.home.moduleData.trees {
		if key.profile == profileID {
			delete(d.home.moduleData.trees, key)
		}
	}
}

func parseDataPath(raw json.RawMessage) ([]string, error) {
	trimmed := bytes.TrimSpace(raw)
	if len(trimmed) == 0 || trimmed[0] != '[' {
		return nil, command.Refuse(modules.CodeBadPath, "the path must be a JSON list of text, such as [\"todo\",\"milk\"]")
	}
	var out []string
	if err := json.Unmarshal(trimmed, &out); err != nil {
		return nil, command.Refuse(modules.CodeBadPath, "the path must be a JSON list of text, such as [\"todo\",\"milk\"]")
	}
	if len(out) == 0 {
		return nil, command.Refuse(modules.CodeBadPath, "a path starts with one of the module's data names")
	}
	if slices.Contains(out, "") {
		return nil, command.Refuse(modules.CodeBadPath, "the path %s has an empty key", modules.FormatPath(out))
	}
	return out, nil
}

func (d *Daemon) moduleDataTarget(c command.Caller, module string, path []string) (string, modules.Manifest, modules.Change, modules.Data, error) {
	profile, err := d.modulesProfile(c)
	if err != nil {
		return "", modules.Manifest{}, modules.Change{}, modules.Data{}, err
	}
	source, err := d.home.modules.Running(profile, module)
	if err != nil {
		return "", modules.Manifest{}, modules.Change{}, modules.Data{}, refusedModule(err)
	}
	change := modules.Change{Path: path}
	declared, err := source.Manifest.CheckChange(change)
	if err != nil {
		return "", modules.Manifest{}, modules.Change{}, modules.Data{}, refusedModule(err)
	}
	return profile, source.Manifest, change, declared, nil
}

// refuseSurfaceWrite refuses a plain put or remove of a surface's data, which changes only
// through its program's surface lines, so every node passes the catalog's check.
func refuseSurfaceWrite(manifest modules.Manifest, path []string) error {
	if len(path) > 0 && manifest.Surface(path[0]) {
		return command.Refuse(modules.CodeNotAllowed, "%s's data %s is a surface, which changes only through its program's surface lines", manifest.Name, path[0])
	}
	return nil
}

func (d *Daemon) runModuleDataGet(_ context.Context, c command.Caller, a command.ModuleDataGetArgs) (any, error) {
	if _, err := d.namedModule(c, a.Module); err != nil {
		return nil, err
	}
	path, err := parseDataPath(a.Path)
	if err != nil {
		return nil, err
	}
	profile, manifest, change, _, err := d.moduleDataTarget(c, a.Module, path)
	if err != nil {
		return nil, err
	}
	d.home.moduleData.mu.Lock()
	defer d.home.moduleData.mu.Unlock()
	tree, err := d.moduleTreeLocked(profile, manifest)
	if err != nil {
		return nil, err
	}
	result := protocol.ModuleDataResult{Module: a.Module, Path: change.Path}
	if value, ok := tree.Get(change.Path); ok {
		encoded, err := json.Marshal(value)
		if err != nil {
			return nil, err
		}
		result.Value = json.RawMessage(encoded)
	}
	return result, nil
}

func (d *Daemon) runModuleDataPut(_ context.Context, c command.Caller, a command.ModuleDataPutArgs) (any, error) {
	if _, err := d.namedModule(c, a.Module); err != nil {
		return nil, err
	}
	path, err := parseDataPath(a.Path)
	if err != nil {
		return nil, err
	}
	value, err := modules.DecodeValue([]byte(a.Value))
	if err != nil {
		return nil, refusedModule(err)
	}
	return d.writeModuleData(c, a.Module, path, value)
}

func (d *Daemon) runModuleDataRemove(_ context.Context, c command.Caller, a command.ModuleDataRemoveArgs) (any, error) {
	if _, err := d.namedModule(c, a.Module); err != nil {
		return nil, err
	}
	path, err := parseDataPath(a.Path)
	if err != nil {
		return nil, err
	}
	return d.writeModuleData(c, a.Module, path, nil)
}

// handleChangeModuleData changes a module's data for the person pressing in an app, under the same
// check as the CLI's put and remove.
func (d *Daemon) handleChangeModuleData(client *wsClient, msg *protocol.ChangeModuleDataMessage) {
	event := protocol.ChangeModuleDataResultEvent{Event: protocol.EventChangeModuleDataResult, RequestID: msg.RequestID}
	var value any
	if msg.Value != nil {
		encoded, err := json.Marshal(msg.Value)
		decoded := any(nil)
		if err == nil {
			decoded, err = modules.DecodeValue(encoded)
		}
		if err != nil {
			event.Error = protocol.Ptr(err.Error())
			d.sendToClient(client, event)
			return
		}
		value = decoded
	}
	result, err := d.writeModuleData(command.Caller{Profile: msg.ProfileID}, msg.Module, msg.Path, value)
	event.Success = err == nil
	if err != nil {
		event.Error = protocol.Ptr(err.Error())
	} else {
		changed := result.(protocol.ModuleDataChangeResult)
		event.Result = &changed
	}
	d.sendToClient(client, event)
}

func (d *Daemon) writeModuleData(c command.Caller, module string, path []string, value any) (any, error) {
	if err := d.requireActiveHomeModule(); err != nil {
		return nil, err
	}
	profile, manifest, change, declared, err := d.moduleDataTarget(c, module, path)
	if err != nil {
		return nil, err
	}
	if err := refuseSurfaceWrite(manifest, path); err != nil {
		return nil, err
	}
	if caller := callerKind(c); !slices.Contains(declared.Allow, caller) {
		return nil, command.Refuse(modules.CodeNotAllowed, "%s's data %s may be written by %s, and this caller is the %s", module, declared.Name, joinCallers(declared.Allow), caller)
	}
	change.Value = value
	changed, err := d.changeModuleData(profile, manifest, change)
	if err != nil {
		return nil, refusedModule(err)
	}
	return protocol.ModuleDataChangeResult{Module: module, Path: change.Path, Changed: changed}, nil
}

func joinCallers(callers []modules.Caller) string {
	names := make([]string, len(callers))
	for i, caller := range callers {
		names[i] = string(caller)
	}
	return strings.Join(names, " and ")
}
