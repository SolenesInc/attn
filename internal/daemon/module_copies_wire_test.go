package daemon_test

import (
	"bytes"
	"encoding/base64"
	"fmt"
	"image"
	"image/png"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/protocol"
)

func pullModule(t *testing.T, cli *client.Client, name, to string) string {
	t.Helper()
	pulled := runModule[protocol.ModulePullResult](t, cli, "module pull", command.ModulePullArgs{Module: name, To: to})
	if pulled.Folder != to {
		t.Fatalf("module pull %s wrote %s, want %s", name, pulled.Folder, to)
	}
	return pulled.Folder
}

func pushModule(t *testing.T, cli *client.Client, folder string) protocol.ModulePushResult {
	t.Helper()
	return runModule[protocol.ModulePushResult](t, cli, "module push", command.ModulePushArgs{Folder: folder})
}

// copyShippedModule gives the profile a folder of its own for a module that a plugin ships, with the
// files the plugin ships.
func copyShippedModule(t *testing.T, w *world, cli *client.Client, name string) (folder string) {
	t.Helper()
	folder = pullModule(t, cli, name, w.Path("copies", name))
	pushModule(t, cli, folder)
	trackModuleFolder(t, name, folder)
	return folder
}

func TestAPushNamesTheProgramsItStartedAndThoseThatStayStopped(t *testing.T) {
	w := newWorld(t)
	app, cli := w.App(), w.Client()
	placeSessions(t, w, app, cli, "s1")
	setSetting(t, app, "modules_enabled", "true")
	ctl := w.Path("adapter-control")
	folder := w.Path("feed")
	if err := os.MkdirAll(ctl, 0o755); err != nil {
		t.Fatal(err)
	}
	save := func(note string) {
		t.Helper()
		writeModuleFiles(t, folder, map[string]string{
			"module.toml": feedManifest + "\n[program.sweeper]\nrun  = [\"./adapter\"]\nwhen = \"always\"\n",
			"adapter":     fmt.Sprintf(feedAdapter, ctl) + "# " + note + "\n",
		})
	}
	save("one")
	if first := pushModule(t, cli, folder); !slices.Equal(first.Started, []string{"adapter", "sweeper"}) || len(first.Waiting) != 0 {
		t.Fatalf("the first push = %s, want both programs started", jsonOf(t, first))
	}
	runModule[protocol.ModuleProgramsResult](t, cli, "module stop", command.ModuleStopArgs{Module: "feed", Program: "sweeper"})

	save("two")
	if next := pushModule(t, cli, folder); !slices.Equal(next.Started, []string{"adapter"}) || !slices.Equal(next.Waiting, []string{"sweeper"}) {
		t.Fatalf("a push with sweeper stopped = %s, want adapter started again and sweeper still stopped", jsonOf(t, next))
	}
}

func TestModulesOpenAScreenOnTheCurrentDesktopOnce(t *testing.T) {
	inWorld(t, func(t *testing.T, w *world) {
		app, cli := w.TrustedApp(), w.Client()
		placeSessions(t, w, app, cli, "s1")
		here, _ := placedPane(t, w, "s1")
		setSetting(t, app, "modules_enabled", "true")
		screen := func(name, place string) string {
			return fmt.Sprintf("\n[screen.%s]\nsurface = \"shown\"\nplace = %q\n", name, place)
		}
		one, two := w.Path("one"), w.Path("two")
		writeModuleFiles(t, one, map[string]string{"module.toml": "name = \"one\"\ntitle = \"One\"\n[data.shown]\n" + screen("list", "sidebar") + screen("bar", "title-bar")})
		writeModuleFiles(t, two, map[string]string{"module.toml": "name = \"two\"\ntitle = \"Two\"\n[data.shown]\n" + screen("left", "tile") + screen("right", "tile")})
		pushModule(t, cli, one)
		pushModule(t, cli, two)

		open := func(args command.ModuleOpenArgs) protocol.ModuleOpenResult {
			t.Helper()
			return runModule[protocol.ModuleOpenResult](t, cli, "module open", args)
		}
		first := open(command.ModuleOpenArgs{Module: "one"})
		if !first.Added || first.Screen != "one/list" || first.DesktopID != here.ID {
			t.Fatalf("module open one = %+v, want one/list on the current desktop %s", first, here.ID)
		}
		arranged := currentDesktop(t, w)
		if arranged.ID != here.ID || arranged.ActivePaneID != here.ActivePaneID {
			t.Fatalf("module open moved the user from pane %s to %s", here.ActivePaneID, arranged.ActivePaneID)
		}
		if again := open(command.ModuleOpenArgs{Module: "one", Screen: "list"}); again.Added || again.TileID != first.TileID {
			t.Fatalf("module open one again = %+v, want the tile %s", again, first.TileID)
		}
		if now := currentDesktop(t, w); jsonOf(t, now) != jsonOf(t, arranged) {
			t.Fatalf("a second open changed the desktop from %s to %s", jsonOf(t, arranged), jsonOf(t, now))
		}

		for _, refused := range []struct {
			args command.ModuleOpenArgs
			code string
			said []string
		}{
			{command.ModuleOpenArgs{Module: "two"}, "no_target", []string{"left", "right"}},
			{command.ModuleOpenArgs{Module: "one", Screen: "bar"}, "not_allowed", []string{"one/bar", "list"}},
			{command.ModuleOpenArgs{Module: "one", Screen: "gone"}, "not_found", []string{"gone", "list"}},
			{command.ModuleOpenArgs{Module: "gone"}, "not_found", []string{"gone"}},
		} {
			code, message := refusedModule(t, cli, "module open", refused.args)
			if code != refused.code || slices.ContainsFunc(refused.said, func(want string) bool { return !strings.Contains(message, want) }) {
				t.Fatalf("module open %+v: %s %q, want %s saying %q", refused.args, code, message, refused.code, refused.said)
			}
		}

		elsewhere := createDesktop(app, app.SelectedProfile())
		switchDesktop(app, app.SelectedProfile(), here.ID)
		away := open(command.ModuleOpenArgs{Module: "two", Screen: "left", Desktop: elsewhere.ID})
		if !away.Added || away.DesktopID != elsewhere.ID || currentDesktop(t, w).ID != here.ID {
			t.Fatalf("module open two left on another desktop = %+v, want it on %s with %s still current", away, elsewhere.ID, here.ID)
		}

		ours, other := app.SelectedProfile(), createProfile(app, "Other")
		selectProfile(app, other.ID)
		theirs := createDesktop(app, other.ID)
		selectProfile(app, ours)
		if _, message := refusedModule(t, cli, "module open", command.ModuleOpenArgs{Module: "two", Screen: "left", Desktop: theirs.ID}); !strings.Contains(message, `belongs to profile "Other"`) {
			t.Fatalf("module open on a desktop of another profile: %q, want it refused with that profile's name", message)
		}

		var encoded bytes.Buffer
		if err := png.Encode(&encoded, image.NewRGBA(image.Rect(0, 0, 3, 2))); err != nil {
			t.Fatal(err)
		}
		windows := appShowingTile(app, base64.StdEncoding.EncodeToString(encoded.Bytes()), nil)
		done := make(chan error, 1)
		go func() {
			done <- w.Client().RunCommand("surface shot", "s1", command.SurfaceShotArgs{Surface: first.Screen, To: filepath.Join(t.TempDir(), "one.png")}, &protocol.SurfaceShotResult{})
		}()
		windows(first.TileID, 1)
		if err := <-done; err != nil {
			t.Fatalf("surface shot %s: %v", first.Screen, err)
		}
	})
}
