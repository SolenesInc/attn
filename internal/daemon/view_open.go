package daemon

import (
	"os"
	"os/exec"
	"path/filepath"
	"slices"

	"github.com/victorarias/attn/internal/profiles"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/viewlang"
)

func (d *Daemon) storedViewTileParams(profileID, view string) (string, error) {
	if !d.on(setting.SurfacesEnabled) {
		return "", profiles.Errorf(profiles.CodeInvalid, "a tile shows the view %q only while the experimental setting surfaces_enabled is on", view)
	}
	if !slices.Contains(profiles.BuiltInViews, view) && !d.hasPluginView(view) {
		if _, kept, err := d.store.KeptView(profileID, view); err != nil || !kept {
			return "", profiles.Errorf(profiles.CodeInvalid, "tile_params name the view %q; attn's views are attn, sessions and pull-requests, and this profile keeps no view %q", view, view)
		}
	}
	return profiles.ViewParams(view), nil
}

func (d *Daemon) readView(path, content string, scripted bool) *protocol.ViewDocument {
	checked := viewlang.Check(content, viewFolder(filepath.Dir(path), scripted))
	commands := viewCommands(checked.Parts)
	sources, values := d.viewSources(path, checked.Parts, commands)
	return &protocol.ViewDocument{Language: checked.Language, Parts: checked.Parts, Problems: checked.Problems, Sources: sources, Values: values, Commands: d.viewRunCommands(path, commands)}
}

func viewFiles(path, content string, scripted bool) []string {
	folder := filepath.Dir(path)
	return viewDataFiles(folder, viewlang.Check(content, viewFolder(folder, scripted)))
}

func viewFolder(folder string, scripted bool) viewlang.Folder {
	seen := viewlang.Folder{Stranded: func(program string) bool {
		info, err := os.Stat(filepath.Join(folder, program))
		if err != nil || !info.Mode().IsRegular() {
			return false
		}
		_, err = exec.LookPath(program)
		return err != nil
	}}
	if scripted {
		seen.Scripts = func(file string) ([]byte, error) {
			return readBounded(filepath.Join(folder, file), viewlang.MaxScriptBytes)
		}
	}
	return seen
}

func openProblems(view *protocol.ViewDocument) []protocol.ReviewProblem {
	problems := make([]protocol.ReviewProblem, 0, len(view.Problems))
	for _, problem := range view.Problems {
		problems = append(problems, protocol.ReviewProblem{Line: problem.Line, Message: problem.Text + " " + problem.Fix})
	}
	return problems
}
