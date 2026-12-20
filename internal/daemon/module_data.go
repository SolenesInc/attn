package daemon

import (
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
	if tree, ok := d.moduleData.trees[key]; ok {
		return tree, nil
	}
	tree, err := d.modules.LoadSaved(profile, manifest)
	if err != nil {
		return nil, err
	}
	if d.moduleData.trees == nil {
		d.moduleData.trees = map[moduleKey]modules.Tree{}
	}
	d.moduleData.trees[key] = tree
	return tree, nil
}

// changeModuleData is the one way a module's data changes: it applies the change at the home, saves
// a kept name's file whole, and sends the change to the profile's apps.
func (d *Daemon) changeModuleData(profile string, manifest modules.Manifest, change modules.Change) (bool, error) {
	declared, err := manifest.CheckChange(change)
	if err != nil {
		return false, err
	}
	d.moduleData.mu.Lock()
	defer d.moduleData.mu.Unlock()
	tree, err := d.moduleTreeLocked(profile, manifest)
	if err != nil {
		return false, err
	}
	if !tree.Apply(change) {
		return false, nil
	}
	if declared.Keep {
		if err := d.modules.Save(profile, manifest.Name, tree, declared.Name); err != nil {
			d.logf("module %s: saving data %s: %v", manifest.Name, declared.Name, err)
		}
	}
	d.toProfileClients(profile, protocol.ModuleDataChangedEvent{
		Event: protocol.EventModuleDataChanged, ProfileID: profile, Module: manifest.Name,
		Changes: []protocol.ModuleDataChange{{Path: change.Path, Value: change.Value}},
	})
	return true, nil
}

func (d *Daemon) sendModuleData(client *wsClient, profile string, manifest modules.Manifest) {
	d.moduleData.mu.Lock()
	defer d.moduleData.mu.Unlock()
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
// no longer declared goes, and a kept name newly declared comes back from its file.
func (d *Daemon) reconcileModuleData(profile string, manifest modules.Manifest) {
	d.moduleData.mu.Lock()
	defer d.moduleData.mu.Unlock()
	tree, ok := d.moduleData.trees[moduleKey{profile, manifest.Name}]
	if !ok {
		return
	}
	saved, err := d.modules.LoadSaved(profile, manifest)
	if err != nil {
		d.logf("module %s: reading its saved data: %v", manifest.Name, err)
	}
	event := protocol.ModuleDataChangedEvent{Event: protocol.EventModuleDataChanged, ProfileID: profile, Module: manifest.Name}
	for _, name := range slices.Sorted(maps.Keys(tree)) {
		if _, declared := manifest.DataNamed(name); !declared {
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
	d.moduleData.mu.Lock()
	defer d.moduleData.mu.Unlock()
	delete(d.moduleData.trees, moduleKey{profile, module})
}

func dataPath(path string) []string {
	return strings.Split(strings.Trim(path, "/"), "/")
}

func (d *Daemon) moduleDataTarget(c command.Caller, module string, path []string) (string, modules.Manifest, modules.Change, modules.Data, error) {
	profile, err := d.modulesProfile(c)
	if err != nil {
		return "", modules.Manifest{}, modules.Change{}, modules.Data{}, err
	}
	source, err := d.modules.Running(profile, module)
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

func (d *Daemon) runModuleDataGet(_ context.Context, c command.Caller, a command.ModuleDataGetArgs) (any, error) {
	profile, manifest, change, _, err := d.moduleDataTarget(c, a.Module, dataPath(a.Path))
	if err != nil {
		return nil, err
	}
	d.moduleData.mu.Lock()
	defer d.moduleData.mu.Unlock()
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
	value, err := modules.DecodeValue([]byte(a.Value))
	if err != nil {
		return nil, refusedModule(err)
	}
	return d.writeModuleData(c, a.Module, dataPath(a.Path), value)
}

func (d *Daemon) runModuleDataRemove(_ context.Context, c command.Caller, a command.ModuleDataRemoveArgs) (any, error) {
	return d.writeModuleData(c, a.Module, dataPath(a.Path), nil)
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
	profile, manifest, change, declared, err := d.moduleDataTarget(c, module, path)
	if err != nil {
		return nil, err
	}
	if caller := callerKind(c); !slices.Contains(declared.By, caller) {
		return nil, command.Refuse(modules.CodeNotAllowed, "%s's data %s may be written by %s, and this caller is the %s", module, declared.Name, joinCallers(declared.By), caller)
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
