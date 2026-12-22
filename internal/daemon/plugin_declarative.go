package daemon

import (
	"encoding/json"
	"maps"
	"os"
	"path/filepath"
	"slices"
	"sort"
	"strings"
	"sync"

	"github.com/victorarias/attn/internal/attnskill"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/modules"
	"github.com/victorarias/attn/internal/plugins"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/views"
)

type pluginViewEntry struct {
	name     string
	plugin   string
	manifest plugins.Manifest
}

type pluginModuleEntry struct {
	name     string
	plugin   string
	manifest plugins.Manifest
}

type pluginViewListing struct {
	name   string
	plugin string
}

type declarativePluginState struct {
	mu         sync.RWMutex
	views      map[string]pluginViewEntry
	modules    map[string]pluginModuleEntry
	skills     []attnskill.PluginSkill
	mcpServers []harness.MCPServer
}

func (d *Daemon) disabledPlugins() map[string]bool {
	raw := strings.TrimSpace(d.setting(setting.DisabledPlugins))
	if raw == "" {
		return map[string]bool{}
	}
	var names []string
	if err := json.Unmarshal([]byte(raw), &names); err != nil {
		d.logf("failed to decode disabled plugins: %v", err)
		return map[string]bool{}
	}
	disabled := make(map[string]bool, len(names))
	for _, name := range names {
		if trimmed := strings.TrimSpace(name); trimmed != "" {
			disabled[trimmed] = true
		}
	}
	return disabled
}

func (d *Daemon) isPluginDisabled(name string) bool {
	return d.disabledPlugins()[strings.TrimSpace(name)]
}

func (d *Daemon) setPluginDisabled(name string, disabled bool) error {
	name = strings.TrimSpace(name)
	current := d.disabledPlugins()
	if disabled {
		current[name] = true
	} else {
		delete(current, name)
	}
	if len(current) == 0 {
		d.store.SetSetting(setting.DisabledPlugins.Key, "")
		return nil
	}
	names := slices.Sorted(maps.Keys(current))
	encoded, err := json.Marshal(names)
	if err != nil {
		return err
	}
	d.store.SetSetting(setting.DisabledPlugins.Key, string(encoded))
	return nil
}

func (d *Daemon) refreshDeclarativePlugins() (removedViews, activeViews, removedModules, activeModules []string) {
	catalog, _ := discoverPluginManifests(d.pluginDir)
	priorities := d.pluginPriorities()
	disabled := d.disabledPlugins()

	enabled := make([]plugins.Manifest, 0, len(catalog))
	for _, manifest := range catalog {
		if disabled[manifest.Name] {
			continue
		}
		if err := plugins.CheckNoPendingSwap(d.pluginDir, manifest.Name); err != nil {
			continue
		}
		enabled = append(enabled, manifest)
	}
	sort.Slice(enabled, func(i, j int) bool {
		pi, pj := priorities[enabled[i].Name], priorities[enabled[j].Name]
		if pi != pj {
			return pi > pj
		}
		return enabled[i].Name < enabled[j].Name
	})

	nextViews := map[string]pluginViewEntry{}
	nextModules := map[string]pluginModuleEntry{}
	var nextSkills []attnskill.PluginSkill
	seenSkill := map[string]bool{}
	var nextMCP []harness.MCPServer
	seenMCP := map[string]bool{}

	for _, manifest := range enabled {
		for _, v := range manifest.Views {
			if views.BuiltIn(v.Name) {
				continue
			}
			if _, exists := nextViews[v.Name]; !exists {
				nextViews[v.Name] = pluginViewEntry{
					name:     v.Name,
					plugin:   manifest.Name,
					manifest: manifest,
				}
			}
		}
		for _, m := range manifest.Modules {
			if modules.BuiltIn(m.Name) {
				continue
			}
			if _, exists := nextModules[m.Name]; !exists {
				nextModules[m.Name] = pluginModuleEntry{
					name:     m.Name,
					plugin:   manifest.Name,
					manifest: manifest,
				}
			}
		}
		if len(manifest.Skills) > 0 {
			bundled, err := manifest.BundledSkills()
			if err != nil {
				d.logf("plugin %s skills: %v", manifest.Name, err)
			} else {
				for _, skill := range bundled {
					if seenSkill[skill.Name] {
						continue
					}
					seenSkill[skill.Name] = true
					nextSkills = append(nextSkills, attnskill.PluginSkill{
						Plugin: manifest.Name,
						Name:   skill.Name,
						Dir:    skill.Dir,
					})
				}
			}
		}
		for _, srv := range manifest.MCPServers {
			lower := strings.ToLower(srv.Name)
			if lower == "" || lower == "attn" || seenMCP[lower] {
				continue
			}
			seenMCP[lower] = true
			nextMCP = append(nextMCP, harness.MCPServer{
				Name:        srv.Name,
				Description: srv.Description,
				URL:         srv.URL,
				Headers:     maps.Clone(srv.Headers),
				Command:     manifest.ResolvedMCPCommand(srv),
				Args:        slices.Clone(srv.Args),
				Env:         maps.Clone(srv.Env),
			})
		}
	}

	d.declarativePlugins.mu.Lock()
	for name := range d.declarativePlugins.views {
		if _, exists := nextViews[name]; !exists {
			removedViews = append(removedViews, name)
		}
	}
	for name := range nextViews {
		activeViews = append(activeViews, name)
	}
	for name := range d.declarativePlugins.modules {
		if _, exists := nextModules[name]; !exists {
			removedModules = append(removedModules, name)
		}
	}
	for name := range nextModules {
		activeModules = append(activeModules, name)
	}
	d.declarativePlugins.views = nextViews
	d.declarativePlugins.modules = nextModules
	d.declarativePlugins.skills = nextSkills
	d.declarativePlugins.mcpServers = nextMCP
	d.declarativePlugins.mu.Unlock()

	slices.Sort(removedViews)
	slices.Sort(activeViews)
	slices.Sort(removedModules)
	slices.Sort(activeModules)
	d.syncPluginModuleStore(activeModules)
	return removedViews, activeViews, removedModules, activeModules
}

func (d *Daemon) syncPluginModuleStore(activeModules []string) {
	if d.home.modules == nil {
		return
	}
	d.declarativePlugins.mu.RLock()
	entries := make([]pluginModuleEntry, 0, len(activeModules))
	for _, name := range activeModules {
		if entry, ok := d.declarativePlugins.modules[name]; ok {
			entries = append(entries, entry)
		}
	}
	d.declarativePlugins.mu.RUnlock()

	provided := make(map[string]modules.PluginModule, len(entries))
	for _, entry := range entries {
		source, err := entry.manifest.ModuleSource(entry.name)
		if err != nil {
			d.logf("plugin %s module %s: %v", entry.plugin, entry.name, err)
			continue
		}
		provided[entry.name] = source
	}
	d.home.modules.SetPluginModules(provided)
}

func (d *Daemon) reconcileDeclarativePlugins() {
	removedViews, activeViews, removedModules, activeModules := d.refreshDeclarativePlugins()
	d.reconcilePluginViewFolders(removedViews, activeViews)
	d.reconcilePluginModules(removedModules, activeModules)
	d.ensurePluginSkills()
}

func (d *Daemon) reconcilePluginModules(removedModules, activeModules []string) {
	if d.home.modules == nil || (len(removedModules) == 0 && len(activeModules) == 0) {
		return
	}
	if d.store != nil {
		if allProfiles, err := d.store.ListProfiles(true); err != nil {
			d.logf("list profiles to reconcile plugin modules: %v", err)
		} else {
			for _, profile := range allProfiles {
				for _, name := range removedModules {
					if _, err := d.home.modules.Running(profile.ID, name); err != nil {
						d.forgetModuleData(profile.ID, name)
					}
					d.syncModulePrograms(profile.ID, name)
				}
				for _, name := range activeModules {
					if source, err := d.home.modules.Running(profile.ID, name); err == nil {
						d.reconcileModuleData(profile.ID, source.Manifest)
					}
					d.syncModulePrograms(profile.ID, name)
				}
			}
		}
	}
	d.setUpAgain(activeModules)
	if !d.on(setting.ModulesEnabled) || !d.on(setting.SurfacesEnabled) {
		return
	}
	d.wsHub.ForEachClient(func(client *wsClient) {
		profile := client.selectedProfile()
		if profile == "" {
			return
		}
		for _, name := range removedModules {
			if _, err := d.home.modules.Running(profile, name); err != nil {
				d.sendToClient(client, protocol.ModuleRemovedEvent{Event: protocol.EventModuleRemoved, ProfileID: profile, Module: name})
			}
		}
		for _, name := range activeModules {
			source, err := d.home.modules.Running(profile, name)
			if err != nil {
				continue
			}
			d.sendToClient(client, moduleSourceEvent(profile, source))
			d.sendModuleData(client, profile, source.Manifest)
			d.sendToClient(client, d.moduleProgramsEvent(profile, source))
		}
	})
	d.home.homeGateway.nudgeModules()
	d.sendFileOpeners()
}

func (d *Daemon) reconcilePluginViewFolders(removedViews, activeViews []string) {
	if d.store == nil || (len(removedViews) == 0 && len(activeViews) == 0) {
		return
	}
	allProfiles, err := d.store.ListProfiles(true)
	if err != nil {
		d.logf("list profiles to reconcile plugin views: %v", err)
		return
	}
	var bumpedPaths []string
	for _, profile := range allProfiles {
		ps := d.profileStore(profile.ID)
		for _, name := range removedViews {
			_, kept, err := ps.KeptView(name)
			if err != nil || kept {
				continue
			}
			folder, err := keptViewFolder(profile.ID, name)
			if err != nil {
				continue
			}
			if _, statErr := os.Stat(folder); statErr == nil {
				if err := os.RemoveAll(folder); err != nil {
					d.logf("remove plugin view folder %s: %v", folder, err)
					continue
				}
				bumpedPaths = append(bumpedPaths, filepath.Join(folder, views.ViewFile))
			}
			d.home.dataSets.dirtyView(profile.ID, name)
		}
		for _, name := range activeViews {
			_, kept, err := ps.KeptView(name)
			if err != nil || kept {
				continue
			}
			folder, err := keptViewFolder(profile.ID, name)
			if err != nil {
				continue
			}
			if _, statErr := os.Stat(folder); statErr == nil {
				if err := d.shipPluginView(profile.ID, name); err != nil {
					d.logf("refresh plugin view %s: %v", name, err)
				}
				d.home.dataSets.dirtyView(profile.ID, name)
			}
		}
	}
	if len(bumpedPaths) > 0 {
		d.tileDocuments.bump(bumpedPaths)
	}
	d.noteViewsChanged()
	d.nudgeDesktopTileContent()
}

func (d *Daemon) hasPluginView(name string) bool {
	d.declarativePlugins.mu.RLock()
	defer d.declarativePlugins.mu.RUnlock()
	_, ok := d.declarativePlugins.views[name]
	return ok
}

func (d *Daemon) pluginViewOwner(name string) (string, bool) {
	d.declarativePlugins.mu.RLock()
	defer d.declarativePlugins.mu.RUnlock()
	entry, ok := d.declarativePlugins.views[name]
	return entry.plugin, ok
}

func (d *Daemon) pluginViewListings() []pluginViewListing {
	d.declarativePlugins.mu.RLock()
	listings := make([]pluginViewListing, 0, len(d.declarativePlugins.views))
	for _, entry := range d.declarativePlugins.views {
		listings = append(listings, pluginViewListing{name: entry.name, plugin: entry.plugin})
	}
	d.declarativePlugins.mu.RUnlock()
	sort.Slice(listings, func(i, j int) bool {
		return listings[i].name < listings[j].name
	})
	return listings
}

func (d *Daemon) pluginViewFiles(name string) (views.Files, error) {
	d.declarativePlugins.mu.RLock()
	entry, ok := d.declarativePlugins.views[name]
	d.declarativePlugins.mu.RUnlock()
	if !ok {
		return nil, notKept(name)
	}
	return entry.manifest.ViewFiles(name)
}

func (d *Daemon) enabledPluginSkills() []attnskill.PluginSkill {
	d.declarativePlugins.mu.RLock()
	defer d.declarativePlugins.mu.RUnlock()
	return slices.Clone(d.declarativePlugins.skills)
}

func (d *Daemon) enabledPluginMCPServers() []harness.MCPServer {
	d.declarativePlugins.mu.RLock()
	defer d.declarativePlugins.mu.RUnlock()
	out := make([]harness.MCPServer, len(d.declarativePlugins.mcpServers))
	for i, srv := range d.declarativePlugins.mcpServers {
		out[i] = harness.MCPServer{
			Name:        srv.Name,
			Description: srv.Description,
			URL:         srv.URL,
			Headers:     maps.Clone(srv.Headers),
			Command:     srv.Command,
			Args:        slices.Clone(srv.Args),
			Env:         maps.Clone(srv.Env),
		}
	}
	return out
}
