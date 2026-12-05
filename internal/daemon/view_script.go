package daemon

import (
	"fmt"
	"sync"

	"github.com/victorarias/attn/internal/layouttree"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/store"
)

// scriptReports holds, for each connected app, the last report of each
// scripted tile it runs, by the profile whose desktop holds the tile and the
// tile. A report lives while its app stays connected: an app that connects
// again reports its tiles again.
type scriptReports struct {
	mu       sync.Mutex
	byClient map[*wsClient]map[scriptTile]scriptReport
}

type scriptTile struct {
	profile string
	tile    string
}

type scriptReport struct {
	view    store.HostPath
	problem string
	line    int
}

func (d *Daemon) handleViewScriptReport(client *wsClient, msg *protocol.ViewScriptReportMessage) {
	reports := &d.scriptReports
	if !msg.Runs {
		reports.mu.Lock()
		for key := range reports.byClient[client] {
			if key.tile == msg.TileID {
				delete(reports.byClient[client], key)
			}
		}
		reports.mu.Unlock()
		return
	}
	profile := client.selectedProfile()
	document, err := d.scriptedTileDocument(profile, msg.TileID)
	if err != nil {
		d.logf("view script report: %v", err)
		return
	}
	reports.mu.Lock()
	defer reports.mu.Unlock()
	if reports.byClient == nil {
		reports.byClient = map[*wsClient]map[scriptTile]scriptReport{}
	}
	if reports.byClient[client] == nil {
		reports.byClient[client] = map[scriptTile]scriptReport{}
	}
	reports.byClient[client][scriptTile{profile: profile, tile: msg.TileID}] = scriptReport{view: d.viewAnswersKey(document), problem: protocol.Deref(msg.Problem), line: protocol.Deref(msg.Line)}
}

// scriptedTileDocument is the view file the tile tileID of profileID shows,
// on whichever of the profile's desktops holds it.
func (d *Daemon) scriptedTileDocument(profileID, tileID string) (tileDocument, error) {
	_, desktops, err := d.store.ProfileArrangement(profileID)
	if err != nil {
		return tileDocument{}, err
	}
	for _, desktop := range desktops {
		if leaf, found := tileLeafByID(desktop.Tree, tileID); found && leaf.TileKind == string(layouttree.TileKindMarkdown) {
			return d.tileDocumentOf(profileID, leaf.TileParams)
		}
	}
	return tileDocument{}, fmt.Errorf("no view tile %s in profile %s", tileID, profileID)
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
		for key, report := range tiles {
			if key.profile != profileID || report.view != view {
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
