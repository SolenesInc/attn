package daemon

import (
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"fmt"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"time"

	"github.com/google/uuid"

	"github.com/victorarias/attn/internal/filetypes"
	"github.com/victorarias/attn/internal/layouttree"
	"github.com/victorarias/attn/internal/modules"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/store"
)

const systemOpener = "system"

// fileOpeners is what opens one file type in a profile. Opener is empty while the type opens as it
// does without openers.
type fileOpeners struct {
	Opener  string   `json:"opener,omitempty"`
	Default string   `json:"default,omitempty"`
	Chosen  string   `json:"chosen,omitempty"`
	Options []string `json:"options"`
}

func (d *Daemon) fileOpenersOf(profileID string) map[string]fileOpeners {
	if profileID == "" || !d.on(setting.TileCallsEnabled) {
		return nil
	}
	declared := d.moduleScreensByFileType(profileID)
	chosen, err := parseFileOpeners(d.store.ProfileSetting(profileID, setting.FileOpeners.Key))
	if err != nil {
		d.logf("file openers of profile %s: %v", profileID, err)
	}
	openers := make(map[string]fileOpeners, len(declared)+len(chosen))
	for fileType, screens := range declared {
		openers[fileType] = openersOf(fileType, screens, chosen[fileType])
	}
	for fileType, choice := range chosen {
		openers[fileType] = openersOf(fileType, declared[fileType], choice)
	}
	return openers
}

func openersOf(fileType string, screens []string, chosen string) fileOpeners {
	of := fileOpeners{Chosen: chosen, Options: slices.Clone(screens)}
	for _, rules := range tileKinds {
		switch {
		case !slices.Contains(rules.opens, fileType):
		case rules.opensWhenChosen:
			of.Options = append(of.Options, string(rules.kind))
		default:
			of.Default = string(rules.kind)
		}
	}
	if filetypes.System(fileType) {
		of.Options = append(of.Options, systemOpener)
	}
	if of.Default == "" && len(screens) > 0 {
		of.Default = screens[0]
		of.Opener = screens[0]
	}
	switch {
	case !slices.Contains(of.Options, chosen):
	case chosen == systemOpener:
		of.Opener = ""
	default:
		of.Opener = chosen
	}
	return of
}

func (d *Daemon) moduleScreensByFileType(profileID string) map[string][]string {
	if !d.on(setting.ModulesEnabled) {
		return nil
	}
	sources, err := d.home.modules.Sources(profileID)
	if err != nil {
		d.logf("modules of profile %s: %v", profileID, err)
		return nil
	}
	byType := map[string][]string{}
	for _, source := range sources {
		for _, screen := range source.Manifest.Screens {
			if screen.Surface != "" && !d.on(setting.SurfacesEnabled) {
				continue
			}
			for _, fileType := range screenOpens(screen) {
				byType[fileType] = append(byType[fileType], source.Name+"/"+screen.Name)
			}
		}
	}
	for _, screens := range byType {
		slices.Sort(screens)
	}
	return byType
}

func screenOpens(modules.Screen) []string { return nil }

func parseFileOpeners(value string) (map[string]string, error) {
	if strings.TrimSpace(value) == "" {
		return nil, nil
	}
	var chosen map[string]string
	if err := json.Unmarshal([]byte(value), &chosen); err != nil {
		return nil, fmt.Errorf("%s is JSON from file type to opener, such as {\"csv\": \"tables/grid\"}: %w", setting.FileOpeners.Key, err)
	}
	return chosen, nil
}

func validateFileOpeners(value string) error {
	chosen, err := parseFileOpeners(value)
	if err != nil {
		return err
	}
	for fileType, opener := range chosen {
		if fileType == "" || filetypes.Of("file."+fileType) != fileType {
			return fmt.Errorf("a file type is a lower-case extension without its dot, such as csv, not %q", fileType)
		}
		if opener == systemOpener {
			if !filetypes.System(fileType) {
				return fmt.Errorf("attn does not hand .%s files to the system's app from a link", fileType)
			}
			continue
		}
		if rules, builtIn := rulesOfTileKind(opener); builtIn {
			if !slices.Contains(rules.opens, fileType) {
				return fmt.Errorf("a %s tile does not open .%s files", opener, fileType)
			}
			continue
		}
		if _, _, err := parseModuleScreen(opener); err != nil {
			return fmt.Errorf("%q does not open files: name %s, a tile kind or a module's screen as <module>/<screen>", opener, systemOpener)
		}
	}
	return nil
}

func (d *Daemon) fileOpenersSetting(profileID string) string {
	openers := d.fileOpenersOf(profileID)
	if len(openers) == 0 {
		return ""
	}
	encoded, err := json.Marshal(openers)
	if err != nil {
		d.logf("file openers of profile %s: %v", profileID, err)
		return ""
	}
	return string(encoded)
}

func (d *Daemon) openerOf(profileID, path string) string {
	return d.fileOpenersOf(profileID)[filetypes.Of(path)].Opener
}

func (d *Daemon) linkOpens(profileID, path string) bool {
	return filetypes.Linked(filetypes.Of(path)) || d.openerOf(profileID, path) != ""
}

func (d *Daemon) openInChosenTile(path string, callerSessionID protocol.SessionID, selectedProfile string) (opened bool, err error) {
	location, err := d.currentAgentInProfile(callerSessionID, selectedProfile)
	if err != nil {
		return false, err
	}
	path = filepath.Clean(path)
	opener := d.openerOf(location.profileID, path)
	if opener == "" {
		return false, nil
	}
	if info, err := os.Stat(path); err != nil || !info.Mode().IsRegular() {
		return false, nil
	}
	tile, err := d.fileTile(opener, path)
	if err != nil {
		return false, err
	}
	tile.sessionID = location.sessionID
	d.profileStore(location.profileID).RecordFileActivity(store.FileActivity{ProfileID: location.profileID, Host: d.machineFor("").ID(), Path: path, Source: store.FileActivitySourceOpened, SessionID: location.sessionID, At: time.Now()})
	d.openTileMu.Lock()
	defer d.openTileMu.Unlock()
	desktop, tileID, err := d.openAgentTile(location, tile, false)
	if err != nil {
		return false, err
	}
	d.logf("open: %s in %s as %s on desktop %s", path, opener, tileID, desktop.ID)
	return true, nil
}

func (d *Daemon) fileTile(opener, path string) (agentTile, error) {
	if opener == string(layouttree.TileKindNotebook) {
		params, err := json.Marshal(notebookTile{Root: filepath.Dir(path), Path: filepath.Base(path)})
		return agentTile{tileID: "notebook-tile-" + uuid.NewString(), tileKind: opener, params: string(params)}, err
	}
	module, screen, err := parseModuleScreen(opener)
	if err != nil {
		return agentTile{}, err
	}
	subject, err := json.Marshal(map[string]string{"path": path})
	if err != nil {
		return agentTile{}, err
	}
	requested, err := json.Marshal(moduleTile{Module: module, Screen: screen, Subject: subject})
	if err != nil {
		return agentTile{}, err
	}
	params, err := d.moduleTileParams(string(requested))
	if err != nil {
		return agentTile{}, err
	}
	sum := sha256.Sum256([]byte(params))
	return agentTile{tileID: "tile-module-" + hex.EncodeToString(sum[:8]), tileKind: string(layouttree.TileKindModule), params: params}, nil
}
