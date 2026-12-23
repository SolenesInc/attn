package daemon

import (
	"cmp"
	"encoding/json"
	"path/filepath"
	"strings"

	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/layouttree"
	"github.com/victorarias/attn/internal/protocol"
)

const (
	codeShowsNothing = "shows_nothing"
	codeOtherMachine = "other_machine"
)

func (d *Daemon) tileSubject(c command.Caller, tile placedTile) (string, error) {
	switch layouttree.TileKind(tile.kind) {
	case tileKindTerminal:
		if tile.pane.RuntimeID == "" {
			return "", command.Refuse(codeShowsNothing, "%s shows no terminal yet", tile.name)
		}
		return string(tile.pane.RuntimeID), nil
	case tileKindChat:
		return string(tile.pane.SessionID), nil
	case layouttree.TileKindBrowser:
		return tile.name, nil
	case layouttree.TileKindSeed:
		return tile.params, nil
	case layouttree.TileKindArtifact:
		return artifactOfLink(tile.params), nil
	case layouttree.TileKindSurface:
		shown, err := parseSurfaceTileParams(tile.params)
		return shown.Surface, err
	case layouttree.TileKindMarkdown:
		return d.shownDocument(c, tile)
	case layouttree.TileKindNotebook:
		return d.shownNotebookFile(c, tile)
	}
	return "", command.Refuse(codeShowsNothing, "%s shows nothing that a command can name", tile.name)
}

func (d *Daemon) tileTitle(tile placedTile) string {
	switch layouttree.TileKind(tile.kind) {
	case tileKindTerminal, tileKindChat:
		if session := d.profileStore(tile.profileID).GetSession(tile.pane.SessionID); session != nil {
			return sessionDisplayName(session)
		}
		return tile.pane.Title
	case layouttree.TileKindSeed:
		if seed, _, err := d.readSeed(tile.params); err == nil {
			return seed.Title
		}
	case layouttree.TileKindArtifact:
		if artifact, err := d.profileStore(tile.profileID).Artifact(artifactOfLink(tile.params)); err == nil {
			return artifact.Name
		}
	case layouttree.TileKindSurface:
		if shown, err := parseSurfaceTileParams(tile.params); err == nil {
			return shown.Title
		}
	case layouttree.TileKindModule:
		var shown moduleTile
		if json.Unmarshal([]byte(tile.params), &shown) == nil {
			return strings.TrimSpace(shown.Module + "/" + shown.Screen + " " + shown.fileName())
		}
	case layouttree.TileKindMarkdown, layouttree.TileKindVideo:
		if document, err := d.fileTileDocument(tile.params); err == nil {
			return filepath.Base(document.path)
		}
	case layouttree.TileKindNotebook:
		return cmp.Or(notebookFileOf(tile.params).Path, "Notebook")
	case layouttree.TileKindMachines:
		return "Machines"
	}
	return tile.params
}

func artifactOfLink(link string) string {
	id, _, _ := strings.Cut(strings.TrimPrefix(link, artifactAddressStart), "#")
	return id
}

func (d *Daemon) shownDocument(c command.Caller, tile placedTile) (string, error) {
	document, err := d.fileTileDocument(tile.params)
	if err != nil {
		return "", err
	}
	return document.path, d.requireOnCallersMachine(c, tile, document.host)
}

func (d *Daemon) shownNotebookFile(c command.Caller, tile placedTile) (string, error) {
	shown := notebookFileOf(tile.params)
	if shown.Path == "" {
		return "", command.Refuse(codeShowsNothing, "%s shows no file yet", tile.name)
	}
	if shown.Root == "" {
		root, err := d.notebookRoot(tile.profileID)
		if err != nil {
			return "", err
		}
		shown.Root = root
	}
	return filepath.Join(shown.Root, filepath.FromSlash(shown.Path)), d.requireOnCallersMachine(c, tile, d.machineFor(shown.Host).Outpost())
}

func notebookFileOf(params string) notebookTile {
	var shown notebookTile
	if json.Unmarshal([]byte(params), &shown) != nil {
		return notebookTile{Path: params}
	}
	return shown
}

func (d *Daemon) requireOnCallersMachine(c command.Caller, tile placedTile, host string) error {
	callers := ""
	if row := d.profileStore(tile.profileID).GetSession(protocol.TrimID(c.Session)); row != nil {
		callers = d.machineFor(protocol.Deref(row.Host)).Outpost()
	}
	if callers == host {
		return nil
	}
	return command.Refuse(codeOtherMachine, "%s shows a file of another machine, and the {attn doc} commands read and write only files of the machine you run on", tile.name)
}
