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
	"github.com/victorarias/attn/internal/plugins"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/views"
)

type pluginViewEntry struct {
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

func (d *Daemon) refreshDeclarativePlugins() (removedViews []string, activeViews []string) {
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
	d.declarativePlugins.views = nextViews
	d.declarativePlugins.skills = nextSkills
	d.declarativePlugins.mcpServers = nextMCP
	d.declarativePlugins.mu.Unlock()

	slices.Sort(removedViews)
	slices.Sort(activeViews)
	return removedViews, activeViews
}

func (d *Daemon) reconcileDeclarativePlugins() {
	removedViews, activeViews := d.refreshDeclarativePlugins()
	d.reconcilePluginViewFolders(removedViews, activeViews)
	d.ensurePluginSkills()
	if d.appServer != nil {
		d.appServer.ReconcilePluginMCP()
	}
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
		for _, name := range removedViews {
			_, kept, err := d.store.KeptView(profile.ID, name)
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
			d.dataSets.dirtyView(profile.ID, name)
		}
		for _, name := range activeViews {
			_, kept, err := d.store.KeptView(profile.ID, name)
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
				d.dataSets.dirtyView(profile.ID, name)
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
