package daemon

import (
	"fmt"
	"sync"

	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/store"
)

// scriptReports holds, for each connected app, the last report of each
// scripted tile it runs, by the desktop and tile it runs at. A report lives
// while its app stays connected: an app that connects again reports its tiles
// again.
type scriptReports struct {
	mu       sync.Mutex
	byClient map[*wsClient]map[desktopTileKey]scriptReport
}

type scriptReport struct {
	profile string
	view    store.HostPath
	problem string
	line    int
}

func (d *Daemon) handleViewScriptReport(client *wsClient, msg *protocol.ViewScriptReportMessage) {
	reports := &d.scriptReports
	place := desktopTileKey{desktopID: msg.DesktopID, tileID: msg.TileID}
	if !msg.Runs {
		reports.mu.Lock()
		delete(reports.byClient[client], place)
		reports.mu.Unlock()
		return
	}
	profile := client.selectedProfile()
	tile, err := d.shownViewTile(client, profile, msg.DesktopID, msg.TileID)
	if err != nil {
		d.logf("view script report: %v", err)
		return
	}
	reports.mu.Lock()
	defer reports.mu.Unlock()
	if reports.byClient == nil {
		reports.byClient = map[*wsClient]map[desktopTileKey]scriptReport{}
	}
	if reports.byClient[client] == nil {
		reports.byClient[client] = map[desktopTileKey]scriptReport{}
	}
	reports.byClient[client][place] = scriptReport{profile: profile, view: d.viewAnswersKey(tile.document), problem: protocol.Deref(msg.Problem), line: protocol.Deref(msg.Line)}
}

func (d *Daemon) forgetScriptReports(client *wsClient) {
	d.scriptReports.mu.Lock()
	delete(d.scriptReports.byClient, client)
	d.scriptReports.mu.Unlock()
}

// scriptState says whether an app runs the script of a tile of profileID that
// shows document, and the problems the apps last reported for it, each once.
func (d *Daemon) scriptState(profileID string, document tileDocument, script string) (runs bool, problems []protocol.ViewProblem) {
	view := d.viewAnswersKey(document)
	reports := &d.scriptReports
	reports.mu.Lock()
	defer reports.mu.Unlock()
	seen := map[scriptReport]bool{}
	for _, tiles := range reports.byClient {
		for _, report := range tiles {
			if report.profile != profileID || report.view != view {
				continue
			}
			runs = true
			if report.problem == "" || seen[report] {
				continue
			}
			seen[report] = true
			problems = append(problems, protocol.ViewProblem{
				Line: report.line,
				Text: report.problem,
				Fix:  fmt.Sprintf("Fix %s and save it: the tile runs the new script at once, and this problem goes when it runs.", script),
			})
		}
	}
	return runs, problems
}
