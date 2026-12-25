package daemon

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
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
	mu   sync.Mutex
	held map[moduleKey]*heldModuleData
}

// heldModuleData is a module's data. saved has each name the running version saves, and says whether
// the name's file holds what the tree does.
type heldModuleData struct {
	tree  modules.Tree
	saved map[string]bool
}

func (d *Daemon) moduleTreeLocked(profile string, manifest modules.Manifest) (modules.Tree, error) {
	held, err := d.heldModuleDataLocked(profile, manifest)
	if err != nil {
		return nil, err
	}
	return held.tree, nil
}

func (d *Daemon) heldModuleDataLocked(profile string, manifest modules.Manifest) (*heldModuleData, error) {
	key := moduleKey{profile, manifest.Name}
	if held, ok := d.home.moduleData.held[key]; ok {
		return held, nil
	}
	tree, err := d.home.modules.LoadSaved(profile, manifest)
	if err != nil {
		return nil, err
	}
	held := &heldModuleData{tree: tree, saved: map[string]bool{}}
	for _, data := range manifest.Data {
		if data.Saved {
			held.saved[data.Name] = true
		}
	}
	if d.home.moduleData.held == nil {
		d.home.moduleData.held = map[moduleKey]*heldModuleData{}
	}
	d.home.moduleData.held[key] = held
	return held, nil
}

// changeModuleData changes one path of a module's data, as changeModuleDataWith does.
func (d *Daemon) changeModuleData(profile string, manifest modules.Manifest, change modules.Change) (bool, error) {
	return d.changeModuleDataWith(profile, manifest, func(modules.Tree) ([]modules.Change, error) {
		return []modules.Change{change}, nil
	})
}

// changeModuleDataWith is the one way a module's data changes. Under one lock it reads the
// module's data, asks frame for the changes to make, applies and saves them all or none, and sends
// what changed to the profile's apps as one event.
func (d *Daemon) changeModuleDataWith(profile string, manifest modules.Manifest, frame func(modules.Tree) ([]modules.Change, error)) (bool, error) {
	if err := d.requireActiveHomeModule(); err != nil {
		return false, err
	}
	d.home.moduleData.mu.Lock()
	defer d.home.moduleData.mu.Unlock()
	held, err := d.heldModuleDataLocked(profile, manifest)
	if err != nil {
		return false, err
	}
	changes, err := frame(held.tree)
	if err != nil {
		return false, err
	}
	names := map[string]bool{}
	saves := false
	for _, change := range changes {
		if _, err := manifest.CheckChange(change); err != nil {
			return false, err
		}
		_, saved := held.saved[change.Path[0]]
		names[change.Path[0]] = true
		saves = saves || saved
	}
	tree := held.tree
	if saves {
		tree = held.tree.Draft(slices.Collect(maps.Keys(names)))
	}
	event := protocol.ModuleDataChangedEvent{Event: protocol.EventModuleDataChanged, ProfileID: profile, Module: manifest.Name}
	unsaved := map[string]bool{}
	for _, change := range changes {
		name := change.Path[0]
		changed := tree.Apply(change)
		if changed {
			event.Changes = append(event.Changes, protocol.ModuleDataChange{Path: change.Path, Value: change.Value})
		}
		if inFile, saved := held.saved[name]; saved && (changed || !inFile) {
			unsaved[name] = true
		}
	}
	files := slices.Sorted(maps.Keys(unsaved))
	if err := d.home.modules.Save(profile, manifest.Name, tree, files...); err != nil {
		return false, d.moduleNotSaved(held, manifest, err, func(name string) string {
			if len(names) > 1 {
				return "No value in this change was updated."
			}
			if _, had := held.tree[name]; had {
				return "The previous value is unchanged."
			}
			return "It still has no value."
		})
	}
	held.tree = tree
	held.inFiles(files)
	if len(event.Changes) == 0 {
		return false, nil
	}
	d.toProfileClients(profile, event)
	d.cardModuleChanged(manifest.Name)
	return true, nil
}

func (h *heldModuleData) inFiles(names []string) {
	for _, name := range names {
		h.saved[name] = true
	}
}

// moduleNotSaved is what the caller of a failed save hears, where holds says what is so instead.
func (d *Daemon) moduleNotSaved(held *heldModuleData, manifest modules.Manifest, err error, holds func(name string) string) error {
	var failed *modules.SaveError
	if !errors.As(err, &failed) {
		return err
	}
	d.logf("module %s: saving data %s: %v", manifest.Name, failed.Name, err)
	if failed.Unrestored {
		for name := range held.saved {
			held.saved[name] = false
		}
	}
	return failed.Refusal(manifest.Title, holds(failed.Name))
}

// switchModuleData has another version of a module run once the files hold each value that the
// version saves and the one before did not, so the switch loses none. A value that cannot be saved
// refuses the version.
func (d *Daemon) switchModuleData(profile string, to modules.Manifest, run func() bool) error {
	d.home.moduleData.mu.Lock()
	defer d.home.moduleData.mu.Unlock()
	held, ok := d.home.moduleData.held[moduleKey{profile, to.Name}]
	if !ok {
		run()
		return nil
	}
	names := held.newlySaved(to)
	ran := false
	err := d.home.modules.SaveAnd(profile, to.Name, held.tree, names, func() bool {
		ran = run()
		return ran
	})
	if err != nil {
		return d.moduleNotSaved(held, to, err, func(string) string { return "The running version stays." })
	}
	if ran {
		held.inFiles(names)
	}
	return nil
}

// newlySaved is each name with a value that the version saves and that no file holds yet.
func (h *heldModuleData) newlySaved(manifest modules.Manifest) []string {
	var names []string
	for _, data := range manifest.Data {
		if _, has := h.tree[data.Name]; has && data.Saved && !h.saved[data.Name] {
			names = append(names, data.Name)
		}
	}
	return names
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
// the first time after a broken version is fixed) comes back from its file unless it has a value.
func (d *Daemon) reconcileModuleData(profile string, manifest modules.Manifest) {
	d.home.moduleData.mu.Lock()
	defer d.home.moduleData.mu.Unlock()
	key := moduleKey{profile, manifest.Name}
	saved, err := d.home.modules.LoadSaved(profile, manifest)
	if err != nil {
		d.logf("module %s: reading its saved data: %v", manifest.Name, err)
	}
	held, ok := d.home.moduleData.held[key]
	if !ok {
		if err != nil {
			return
		}
		held = &heldModuleData{tree: modules.Tree{}, saved: map[string]bool{}}
		if d.home.moduleData.held == nil {
			d.home.moduleData.held = map[moduleKey]*heldModuleData{}
		}
		d.home.moduleData.held[key] = held
	}
	event := protocol.ModuleDataChangedEvent{Event: protocol.EventModuleDataChanged, ProfileID: profile, Module: manifest.Name}
	for _, name := range slices.Sorted(maps.Keys(held.tree)) {
		if _, atHome := manifest.HomeData(name); !atHome {
			delete(held.tree, name)
			event.Changes = append(event.Changes, protocol.ModuleDataChange{Path: []string{name}})
		}
	}
	unsaved := held.newlySaved(manifest)
	before := held.saved
	held.saved = map[string]bool{}
	for _, data := range manifest.Data {
		if !data.Saved {
			continue
		}
		_, wasSaved := before[data.Name]
		value, inFile := saved[data.Name]
		if _, has := held.tree[data.Name]; !has && !wasSaved && inFile {
			held.tree[data.Name] = value
			event.Changes = append(event.Changes, protocol.ModuleDataChange{Path: []string{data.Name}, Value: value})
		}
		held.saved[data.Name] = !slices.Contains(unsaved, data.Name)
	}
	if err := d.home.modules.Save(profile, manifest.Name, held.tree, unsaved...); err != nil {
		d.logf("module %s: saving its data: %v", manifest.Name, err)
	} else {
		held.inFiles(unsaved)
	}
	if len(event.Changes) > 0 {
		d.toProfileClients(profile, event)
	}
}

func (d *Daemon) forgetModuleData(profile, module string) {
	d.home.moduleData.mu.Lock()
	defer d.home.moduleData.mu.Unlock()
	delete(d.home.moduleData.held, moduleKey{profile, module})
}

func (d *Daemon) dropProfileModuleData(profileID string) {
	d.home.moduleData.mu.Lock()
	defer d.home.moduleData.mu.Unlock()
	for key := range d.home.moduleData.held {
		if key.profile == profileID {
			delete(d.home.moduleData.held, key)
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
