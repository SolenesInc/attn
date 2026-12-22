package daemon

import (
	"fmt"
	"slices"
	"sync"

	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/store"
)

type scriptReports struct {
	mu       sync.Mutex
	byClient map[*wsClient]map[desktopTileKey]scriptReport
}

type scriptReport struct {
	profile  string
	view     store.HostPath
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

func (r *scriptReports) keep(client *wsClient, place desktopTileKey, report scriptReport) {
	r.mu.Lock()
	defer r.mu.Unlock()
	if r.byClient == nil {
		r.byClient = map[*wsClient]map[desktopTileKey]scriptReport{}
	}
	if r.byClient[client] == nil {
		r.byClient[client] = map[desktopTileKey]scriptReport{}
	}
	r.byClient[client][place] = report
}

func (r *scriptReports) forget(client *wsClient, place desktopTileKey) {
	r.mu.Lock()
	delete(r.byClient[client], place)
	r.mu.Unlock()
}

// moduleTitleBar is the desktop_id of a report for a module's screen in the title bar.
const moduleTitleBar = "module.title-bar"

// showsModule says whether an app shows a screen of the module in a tile or in the sidebar. A title
// bar's screen shows whenever its window does, so it does not count.
func (r *scriptReports) showsModule(profileID, module string) bool {
	r.mu.Lock()
	defer r.mu.Unlock()
	for _, places := range r.byClient {
		for place, report := range places {
			if place.desktopID != moduleTitleBar && report.profile == profileID && report.screen.module == module {
				return true
			}
		}
	}
	return false
}

func (r *scriptReports) said(profileID string, matches func(scriptReport) bool, fix string) (runs bool, problems []protocol.ViewProblem, warnings []string) {
	r.mu.Lock()
	defer r.mu.Unlock()
	for _, places := range r.byClient {
		for _, report := range places {
			if report.profile != profileID || !matches(report) {
				continue
			}
			runs = true
			warnings = append(warnings, report.warnings...)
			problem := protocol.ViewProblem{Line: report.line, Text: report.problem, Fix: fix}
			if report.problem != "" && !slices.Contains(problems, problem) {
				problems = append(problems, problem)
			}
		}
	}
	slices.Sort(warnings)
	return runs, problems, slices.Compact(warnings)
}

func (d *Daemon) handleViewScriptReport(client *wsClient, msg *protocol.ViewScriptReportMessage) {
	place := desktopTileKey{desktopID: msg.DesktopID, tileID: msg.TileID}
	if !msg.Runs {
		d.home.scriptReports.forget(client, place)
		return
	}
	profile := client.selectedProfile()
	tile, err := d.shownViewTile(client, profile, msg.DesktopID, msg.TileID)
	if err != nil {
		d.logf("view script report: %v", err)
		return
	}
	d.home.scriptReports.keep(client, place, scriptReport{profile: profile, view: d.viewAnswersKey(tile.document), problem: protocol.Deref(msg.Problem), line: protocol.Deref(msg.Line)})
}

func (d *Daemon) handleModuleScreenReport(client *wsClient, msg *protocol.ModuleScreenReportMessage) {
	place := desktopTileKey{desktopID: msg.DesktopID, tileID: msg.TileID}
	if !msg.Runs {
		d.home.scriptReports.forget(client, place)
		return
	}
	profile := client.selectedProfile()
	if m, err := d.home.modules.Get(profile, msg.Module); err != nil || !m.Runs() {
		d.logf("module screen report: no module %s runs in profile %s", msg.Module, profile)
		return
	}
	run := moduleScreenRun{module: msg.Module, screen: msg.Screen, version: msg.Version}
	d.home.scriptReports.keep(client, place, scriptReport{profile: profile, screen: run, problem: protocol.Deref(msg.Problem), line: protocol.Deref(msg.Line), warnings: msg.Warnings})
	d.moduleShows(profile, msg.Module)
}

func (d *Daemon) forgetScriptReports(client *wsClient) {
	d.home.scriptReports.mu.Lock()
	delete(d.home.scriptReports.byClient, client)
	d.home.scriptReports.mu.Unlock()
}

func (d *Daemon) scriptState(profileID string, document tileDocument, script string) (runs bool, problems []protocol.ViewProblem) {
	view := d.viewAnswersKey(document)
	fix := fmt.Sprintf("Fix %s and save it: the tile runs the new script at once, and this problem goes when it runs.", script)
	runs, problems, _ = d.home.scriptReports.said(profileID, func(r scriptReport) bool { return r.view == view }, fix)
	return runs, problems
}

func (d *Daemon) moduleScreenState(profileID string, run moduleScreenRun) (shown bool, problems []protocol.ViewProblem, warnings []string) {
	fix := fmt.Sprintf("Fix the script in the module's folder and save it: each window runs the new version at once, and this problem goes once it runs well. attn module show %s says when a save has a problem and does not run.", run.module)
	return d.home.scriptReports.said(profileID, func(r scriptReport) bool { return r.screen == run }, fix)
}
