package daemon

import (
	"fmt"
	"slices"
	"sync"

	"github.com/victorarias/attn/internal/protocol"
)

type moduleScreenReports struct {
	mu       sync.Mutex
	byClient map[*wsClient]map[desktopTileKey]moduleScreenReport
}

type moduleScreenReport struct {
	profile  string
	screen   moduleScreenRun
	problem  string
	line     int
	warnings []string
}

type moduleScreenRun struct {
	module  string
	screen  string
	version int
}

func (r *moduleScreenReports) keep(client *wsClient, place desktopTileKey, report moduleScreenReport) {
	r.mu.Lock()
	defer r.mu.Unlock()
	if r.byClient == nil {
		r.byClient = map[*wsClient]map[desktopTileKey]moduleScreenReport{}
	}
	if r.byClient[client] == nil {
		r.byClient[client] = map[desktopTileKey]moduleScreenReport{}
	}
	r.byClient[client][place] = report
}

func (r *moduleScreenReports) forget(client *wsClient, place desktopTileKey) {
	r.mu.Lock()
	delete(r.byClient[client], place)
	r.mu.Unlock()
}

// The desktop_ids of a report for a module's screen in the title bar and in its shelf.
const (
	moduleTitleBar = "module.title-bar"
	moduleShelf    = "module.shelf"
)

// showsModule says whether an app shows a screen of the module in a tile or in the sidebar. A
// screen in the title bar or its shelf shows whenever its window does, so it does not count.
func (r *moduleScreenReports) showsModule(profileID, module string) bool {
	r.mu.Lock()
	defer r.mu.Unlock()
	for _, places := range r.byClient {
		for place, report := range places {
			if place.desktopID != moduleTitleBar && place.desktopID != moduleShelf && report.profile == profileID && report.screen.module == module {
				return true
			}
		}
	}
	return false
}

func (r *moduleScreenReports) said(profileID string, run moduleScreenRun, fix string) (shown bool, problems []protocol.ScreenProblem, warnings []string) {
	r.mu.Lock()
	defer r.mu.Unlock()
	for _, places := range r.byClient {
		for _, report := range places {
			if report.profile != profileID || report.screen != run {
				continue
			}
			shown = true
			warnings = append(warnings, report.warnings...)
			problem := protocol.ScreenProblem{Line: report.line, Text: report.problem, Fix: fix}
			if report.problem != "" && !slices.Contains(problems, problem) {
				problems = append(problems, problem)
			}
		}
	}
	slices.Sort(warnings)
	return shown, problems, slices.Compact(warnings)
}

func (d *Daemon) handleModuleScreenReport(client *wsClient, msg *protocol.ModuleScreenReportMessage) {
	place := desktopTileKey{desktopID: msg.DesktopID, tileID: msg.TileID}
	if !msg.Runs {
		d.home.moduleScreenReports.forget(client, place)
		return
	}
	profile := client.selectedProfile()
	if m, err := d.home.modules.Get(profile, msg.Module); err != nil || !m.Runs() {
		d.logf("module screen report: no module %s runs in profile %s", msg.Module, profile)
		return
	}
	run := moduleScreenRun{module: msg.Module, screen: msg.Screen, version: msg.Version}
	d.home.moduleScreenReports.keep(client, place, moduleScreenReport{profile: profile, screen: run, problem: protocol.Deref(msg.Problem), line: protocol.Deref(msg.Line), warnings: msg.Warnings})
	d.moduleShows(profile, msg.Module)
}

func (d *Daemon) forgetModuleScreenReports(client *wsClient) {
	d.home.moduleScreenReports.mu.Lock()
	delete(d.home.moduleScreenReports.byClient, client)
	d.home.moduleScreenReports.mu.Unlock()
}

func (d *Daemon) moduleScreenState(profileID string, run moduleScreenRun) (shown bool, problems []protocol.ScreenProblem, warnings []string) {
	fix := fmt.Sprintf("Fix the script in a copy from attn module pull %s, then push the copy: each window runs the new version at once, and this problem goes once it runs well.", run.module)
	return d.home.moduleScreenReports.said(profileID, run, fix)
}
