package daemon

import (
	"encoding/json"
	"path/filepath"
	"slices"
	"strings"

	"github.com/victorarias/attn/internal/filetypes"
	"github.com/victorarias/attn/internal/layouttree"
	"github.com/victorarias/attn/internal/profiles"
)

type tileKindRules struct {
	kind            layouttree.TileKind
	params          func(d *Daemon, profileID, params string) (string, error)
	keepsContent    func(d *Daemon, tile layouttree.TileLeaf, requested string) (string, error)
	sameContent     func(d *Daemon, shown, wanted string) bool
	inProfile       func(d *Daemon, profileID, params string) error
	mayDropParams   bool
	hasTabs         bool
	opens           []string
	opensWhenChosen bool
	methods         tileMethodFamily
	browserPage     bool
	refusesPress    string
}

type tileMethodFamily struct {
	family    string
	filledArg string
}

const (
	tileKindTerminal layouttree.TileKind = "terminal"
	tileKindChat     layouttree.TileKind = "chat"
)

const pressCountsAsTheUsers = "a press in this tile would count as the user's own; {attn tile show} lists its methods, and {attn tile call} runs one"

var paneKinds = []tileKindRules{
	{
		kind: tileKindTerminal, methods: tileMethodFamily{family: "terminal", filledArg: "terminal"},
		refusesPress: "a terminal's keys go through {attn terminal send}, which checks who may type there",
	},
	{
		kind: tileKindChat, methods: tileMethodFamily{family: "agent", filledArg: "target"},
		refusesPress: "a press in a chat could answer a question that is for the user; message its agent with {attn agent msg}",
	},
}

var tileKinds = []tileKindRules{
	{
		kind: layouttree.TileKindMarkdown, params: (*Daemon).fileTileParams, keepsContent: (*Daemon).keptTileFile, sameContent: (*Daemon).sameTileFile, opens: filetypes.Markdown,
		methods:      tileMethodFamily{family: "doc", filledArg: "path"},
		refusesPress: pressCountsAsTheUsers,
	},
	{
		kind: layouttree.TileKindBrowser, params: (*Daemon).browserTileParams, mayDropParams: true, hasTabs: true, browserPage: true,
		methods:      tileMethodFamily{family: "browser", filledArg: "tile"},
		refusesPress: "a browser page takes its input through {attn browser click}, {attn browser type} and {attn browser press}, which take the tile too",
	},
	{
		kind: layouttree.TileKindSeed, params: (*Daemon).seedTileParams, inProfile: (*Daemon).seedTileInProfile,
		methods:      tileMethodFamily{family: "seed", filledArg: "seed"},
		refusesPress: pressCountsAsTheUsers,
	},
	{
		kind: layouttree.TileKindNotebook, params: (*Daemon).notebookTileParams, sameContent: (*Daemon).sameNotebookFile, mayDropParams: true, opens: slices.Concat(filetypes.Markdown, filetypes.Text), opensWhenChosen: true,
		methods:      tileMethodFamily{family: "doc", filledArg: "path"},
		refusesPress: pressCountsAsTheUsers,
	},
	{kind: layouttree.TileKindMachines, methods: tileMethodFamily{family: "machine"}, refusesPress: pressCountsAsTheUsers},
	{
		kind: layouttree.TileKindArtifact, params: (*Daemon).artifactTileParams, browserPage: true,
		methods:      tileMethodFamily{family: "artifact", filledArg: "artifact"},
		refusesPress: "an artifact's page takes no input from agents; ask the user to try it",
	},
	{kind: layouttree.TileKindModule, params: (*Daemon).newModuleTileParams, keepsContent: (*Daemon).keptModuleScreen, sameContent: (*Daemon).sameModuleScreen},
	{kind: layouttree.TileKindSurface, params: (*Daemon).surfaceTileParams, methods: tileMethodFamily{family: "surface", filledArg: "surface"}},
	{kind: layouttree.TileKindVideo, params: (*Daemon).fileTileParams, keepsContent: (*Daemon).keptTileFile, sameContent: (*Daemon).sameTileFile},
}

func rulesOfTileKind(kind string) (tileKindRules, bool) {
	at := slices.IndexFunc(tileKinds, func(rules tileKindRules) bool { return string(rules.kind) == kind })
	if at < 0 {
		return tileKindRules{}, false
	}
	return tileKinds[at], true
}

func tileKindNames() string {
	names := make([]string, 0, len(tileKinds))
	for _, rules := range tileKinds {
		names = append(names, string(rules.kind))
	}
	last := len(names) - 1
	return strings.Join(names[:last], ", ") + " or " + names[last]
}

func (d *Daemon) validatedNewTileParams(profileID, kind, params string) (string, error) {
	rules, known := rulesOfTileKind(kind)
	if !known {
		return "", profiles.Errorf(profiles.CodeInvalid, "tile kind %q is not one of %s", kind, tileKindNames())
	}
	if rules.params == nil {
		return "", nil
	}
	return rules.params(d, profileID, params)
}

func (d *Daemon) effectiveTileParams(profileID string, tile layouttree.TileLeaf, requested string) (string, error) {
	if requested == "" || requested == tile.TileParams {
		return tile.TileParams, nil
	}
	rules, _ := rulesOfTileKind(tile.TileKind)
	switch {
	case rules.keepsContent != nil:
		return rules.keepsContent(d, tile, requested)
	case rules.params != nil:
		return rules.params(d, profileID, requested)
	}
	return "", profiles.Errorf(profiles.CodeInvalid, "tile parameters cannot be updated for tile kind %q", tile.TileKind)
}

func (d *Daemon) requireTileParamsInProfile(profileID, kind, params string) error {
	if rules, _ := rulesOfTileKind(kind); rules.inProfile != nil {
		return rules.inProfile(d, profileID, params)
	}
	return nil
}

func (d *Daemon) fileTileParams(_, params string) (string, error) {
	document, err := d.fileTileDocument(params)
	if err != nil {
		return "", profiles.Errorf(profiles.CodeInvalid, "%v", err)
	}
	return d.storedTileParams(document), nil
}

func (d *Daemon) keptTileFile(tile layouttree.TileLeaf, requested string) (string, error) {
	shown, err := d.fileTileDocument(tile.TileParams)
	if err != nil || !d.sameTileFile(tile.TileParams, requested) {
		return "", profiles.Errorf(profiles.CodeInvalid, "%s tile %s keeps its file %s; dock a new tile for another file", tile.TileKind, tile.TileID, tile.TileParams)
	}
	return d.storedTileParams(shown), nil
}

func (d *Daemon) sameTileFile(shown, wanted string) bool {
	shownDocument, shownErr := d.fileTileDocument(shown)
	wantedDocument, wantedErr := d.fileTileDocument(wanted)
	return shownErr == nil && wantedErr == nil && shownDocument == wantedDocument
}

func (d *Daemon) browserTileParams(_, params string) (string, error) {
	if params == "" {
		return "", nil
	}
	url, err := validateBrowserURL(params)
	if err != nil {
		return "", profiles.Errorf(profiles.CodeInvalid, "%v", err)
	}
	return url, nil
}

func (d *Daemon) seedTileParams(_, params string) (string, error) {
	if _, _, err := d.readSeed(params); err != nil {
		return "", profiles.Errorf(profiles.CodeNotFound, "%v", err)
	}
	return params, nil
}

func (d *Daemon) seedTileInProfile(profileID, params string) error {
	return d.requireSeedInProfile(params, profileID, false)
}

func (d *Daemon) notebookTileParams(_, params string) (string, error) {
	shown := notebookFileOf(params)
	if shown.Host == "" {
		return params, nil
	}
	if !filepath.IsAbs(shown.Root) || shown.Path == "" {
		return "", profiles.Errorf(profiles.CodeInvalid, "an editor tile of another machine needs the absolute root and the path of its file, not %s", params)
	}
	return d.locatedNotebookParams(shown)
}

func (d *Daemon) locatedNotebookParams(shown notebookTile) (string, error) {
	shown.Host = d.machineFor(shown.Host).Outpost()
	encoded, err := json.Marshal(shown)
	return string(encoded), err
}

type notebookTile struct {
	Host string `json:"host,omitempty"`
	Root string `json:"root"`
	Path string `json:"path"`
}

func (d *Daemon) sameNotebookFile(shown, wanted string) bool {
	var shownTile, wantedTile notebookTile
	return json.Unmarshal([]byte(shown), &shownTile) == nil && json.Unmarshal([]byte(wanted), &wantedTile) == nil && shownTile == wantedTile
}

func (d *Daemon) sameModuleScreen(shown, wanted string) bool {
	shownParams, shownErr := d.moduleTileParams(shown)
	wantedParams, wantedErr := d.moduleTileParams(wanted)
	return shownErr == nil && wantedErr == nil && shownParams == wantedParams
}

func (d *Daemon) newModuleTileParams(_, params string) (string, error) {
	return d.moduleTileParams(params)
}

func (d *Daemon) keptModuleScreen(tile layouttree.TileLeaf, requested string) (string, error) {
	want, err := d.moduleTileParams(requested)
	if err != nil {
		return "", err
	}
	if shown, err := d.moduleTileParams(tile.TileParams); err == nil && shown == want {
		return shown, nil
	}
	return "", profiles.Errorf(profiles.CodeInvalid, "module tile %s keeps its screen %s; dock a new tile for another screen", tile.TileID, tile.TileParams)
}
