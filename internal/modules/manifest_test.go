package modules_test

import (
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/modules"
)

func TestManifestsAreReadOrRefusedWithEveryProblem(t *testing.T) {
	const head = "name = \"board\"\ntitle = \"Board\"\n"
	cases := []struct {
		name     string
		manifest string
		problems []string
	}{
		{"a full manifest", head + `
[screen.board]
script = "board.luau"
place = "tile"

[screen.view]
surface = "cards"
place = "tile"

[data.cards]
saved = true
allow = ["person", "agent"]

[program.sync]
run = ["./sync.sh"]
when = "always"

[program.poll]
run = ["./poll.sh", "--quiet"]
every = "5m"

[program.watch]
run = ["./watch.sh"]
every = "10s"
when = "shown"

[program.send]
run = ["./send.sh"]
when = "on-call"

[command.archive]
effect = "act"
allow = ["person", "agent"]
program = "sync"

[command.reply]
effect = "act"
allow = ["person"]
program = "send"
`, nil},
		{"the folder's name differs", "name = \"other\"\ntitle = \"Board\"\n", []string{`name is "other", but the folder is "board"`}},
		{"no title", "name = \"board\"\n", []string{"title is required"}},
		{"the name of attn's own data", "name = \"attn\"\ntitle = \"Board\"\n", []string{`name "attn" is where screens read attn's own data`}},
		{"an unknown key", head + "colour = \"red\"\n", []string{"colour is not a key module.toml takes"}},
		{"a screen without a script or a known place", head + "[screen.board]\nplace = \"window\"\n", []string{
			"screen.board: script or surface is required", `screen.board: place "window" is not tile, sidebar, title-bar, shelf or chat`}},
		{"a screen with both script and surface, or an undeclared surface", head + "[data.cards]\n[screen.a]\nscript = \"board.luau\"\nsurface = \"cards\"\nplace = \"tile\"\n[screen.b]\nsurface = \"missing\"\nplace = \"tile\"\n", []string{
			"screen.a: give script or surface, not both", `screen.b: surface "missing" is not a [data] the module declares`}},
		{"a screen's script is missing or not Luau", head + "[screen.a]\nscript = \"gone.luau\"\nplace = \"tile\"\n[screen.b]\nscript = \"b.lua\"\nplace = \"tile\"\n", []string{
			`screen.a: script "gone.luau" is not in the module's folder`, `screen.b: script "b.lua" is not a .luau file`}},
		{"a name that is not lowercase", head + "[data.Cards]\n", []string{`data.Cards: "Cards" is not a name of lowercase letters, digits and dashes`}},
		{"a program both always and periodic", head + "[program.sync]\nrun = [\"x\"]\nwhen = \"always\"\nevery = \"1m\"\n", []string{`program.sync: give when = "always" or every, not both`}},
		{"a program shown without every", head + "[program.sync]\nrun = [\"x\"]\nwhen = \"shown\"\n", []string{`program.sync: when = "shown" needs every, such as every = "1m"`}},
		{"a program with neither when nor every", head + "[program.sync]\nrun = [\"x\"]\n", []string{"program.sync: give when = \"always\", when = \"on-call\" or every"}},
		{"an unknown when", head + "[program.sync]\nrun = [\"x\"]\nwhen = \"lazy\"\n", []string{`program.sync: when "lazy" is not always, on-call or shown`}},
		{"a program with no run and a bad every", head + "[program.sync]\nevery = \"often\"\n", []string{
			"program.sync: run is required", `program.sync: every "often" is not a duration such as 1m`}},
		{"a command with a bad effect, caller and program", head + "[command.go]\neffect = \"write\"\nallow = [\"robot\"]\nprogram = \"none\"\n", []string{
			`command.go: effect "write" is not read, record or act`, `command.go: allow "robot" is not person or agent`, `command.go: program "none" is not declared`}},
		{"data with a caller that is not person or agent", head + "[data.cards]\nallow = [\"robot\"]\n", []string{`data.cards: allow "robot" is not person or agent`}},
		{"data in the window and on the machine", head + "[data.filter]\nin = \"window\"\n[data.folded]\nin = \"machine\"\n", nil},
		{"data somewhere else", head + "[data.filter]\nin = \"home\"\n", []string{`data.filter: in "home" is not window or machine; leave in out for data at the home`}},
		{"window or machine data that is saved or names callers", head + "[data.filter]\nin = \"window\"\nsaved = true\n[data.folded]\nin = \"machine\"\nallow = [\"person\"]\n", []string{
			`data.filter: saved is for data at the home; leave it out with in = "window"`, `data.folded: allow is for data at the home; leave it out with in = "machine"`}},
		{"a surface in window data", head + "[data.cards]\nin = \"window\"\n[screen.a]\nsurface = \"cards\"\nplace = \"tile\"\n", []string{
			`screen.a: surface "cards" is data with in = "window", and a program draws a surface only in data at the home`}},
		{"a command with arguments and a result", head + "[command.go]\neffect = \"read\"\nallow = [\"agent\"]\nargs = { path = \"string\", \"limit?\" = \"integer\", at = { x = \"number\" } }\nresult = [{ id = \"string\", tags = [\"string\"], \"done?\" = \"boolean\" }]\n", nil},
		{"a command whose arguments and result are not types", head + "[command.go]\neffect = \"read\"\nallow = [\"agent\"]\nargs = { path = \"text\", at = { x = 1 }, id = \"string\", \"id?\" = \"string\" }\nresult = [\"string\", \"integer\"]\n", []string{
			`command.go: args.path: "text" is not a type`, "command.go: args.at.x: 1 is not a type", "command.go: args: give id or id?, not both", "command.go: result: a list type holds the one type of its items"}},
		{"a command whose arguments are not a table", head + "[command.go]\neffect = \"read\"\nallow = [\"agent\"]\nargs = \"string\"\n", []string{"command.go: args is a table of names to types"}},
		{"an event with a value and one without", head + "[event.selected]\nvalue = { path = \"string\", at = { x = \"number\" } }\n[event.refreshed]\n", nil},
		{"an event with a bad name, an unknown key and a value that is not a type", head + "[event.Selected]\nkind = \"x\"\n[event.moved]\nvalue = { path = \"text\" }\n", []string{
			`event.Selected: "Selected" is not a name`, "event.Selected.kind is not a key module.toml takes", `event.moved: value.path: "text" is not a type`}},
		{"a command nobody may call", head + "[command.go]\neffect = \"read\"\n", []string{"command.go: allow is required"}},
		{"retired keep key", head + "[data.cards]\nkeep = true\n", []string{"data.cards.keep is not a key module.toml takes"}},
		{"retired by key on data", head + "[data.cards]\nby = [\"person\"]\n", []string{"data.cards.by is not a key module.toml takes"}},
		{"retired by key on command", head + "[program.p]\nrun = [\"x\"]\nwhen = \"always\"\n[command.go]\neffect = \"read\"\nby = [\"person\"]\nprogram = \"p\"\n", []string{"command.go.by is not a key module.toml takes"}},
		{"retired start key on program", head + "[program.p]\nrun = [\"x\"]\nstart = \"always\"\n", []string{"program.p.start is not a key module.toml takes"}},
		{"a screen for the shelf", head + "[screen.a]\nscript = \"board.luau\"\nplace = \"shelf\"\n", nil},
		{"a shelf screen with what only other places take", head + "[screen.a]\nscript = \"board.luau\"\nplace = \"shelf\"\nat = \"middle\"\nopens = [\"csv\"]\n", []string{
			"screen.a: at is for a title-bar screen, not a shelf one", "screen.a: opens is only for a tile or sidebar screen"}},
		{"a spot off the title bar or not one of its three", head + "[screen.a]\nscript = \"board.luau\"\nplace = \"tile\"\nat = \"start\"\n[screen.b]\nscript = \"board.luau\"\nplace = \"title-bar\"\nat = \"left\"\n", []string{
			"screen.a: at is for a title-bar screen, not a tile one", `screen.b: at "left" is not start, middle or end`}},
	}

	files := modules.Files{"board.luau": []byte("return {}"), "b.lua": []byte("")}
	for _, c := range cases {
		t.Run(c.name, func(t *testing.T) {
			with := modules.Files{"module.toml": []byte(c.manifest)}
			for name, content := range files {
				with[name] = content
			}
			_, err := modules.ParseManifest("board", with)
			if c.problems == nil {
				if err != nil {
					t.Fatalf("refused a valid manifest: %v", err)
				}
				return
			}
			refusal, ok := modules.AsRefusal(err)
			if !ok || refusal.Code != modules.CodeBadManifest {
				t.Fatalf("got %v, want a bad_manifest refusal", err)
			}
			for _, problem := range c.problems {
				if !strings.Contains(refusal.Message, problem) {
					t.Errorf("refusal %q does not name %q", refusal.Message, problem)
				}
			}
		})
	}
}

func TestATitleBarScreenStandsAtTheEndUnlessItSaysWhere(t *testing.T) {
	m, err := modules.ParseManifest("board", modules.Files{
		"module.toml": []byte("name = \"board\"\ntitle = \"Board\"\n[screen.a]\nscript = \"a.luau\"\nplace = \"title-bar\"\n[screen.b]\nscript = \"a.luau\"\nplace = \"title-bar\"\nat = \"middle\"\n[screen.c]\nscript = \"a.luau\"\nplace = \"tile\"\n[screen.d]\nscript = \"a.luau\"\nplace = \"title-bar\"\nat = \"start\"\n"),
		"a.luau":      []byte("return {}"),
	})
	if err != nil {
		t.Fatal(err)
	}
	var got []modules.At
	for _, screen := range m.Screens {
		got = append(got, screen.At)
	}
	if want := []modules.At{modules.AtEnd, modules.AtMiddle, "", modules.AtStart}; !slices.Equal(got, want) {
		t.Fatalf("screens stand at %q, want %q", got, want)
	}
}

func TestExampleModuleManifestsParse(t *testing.T) {
	for _, name := range []string{"board", "motion", "game", "paint", "kanban"} {
		dir := filepath.Join("..", "..", "examples", "modules", name)
		entries, err := os.ReadDir(dir)
		if err != nil {
			t.Fatalf("read %s: %v", dir, err)
		}
		files := modules.Files{}
		for _, entry := range entries {
			if entry.IsDir() {
				continue
			}
			content, err := os.ReadFile(filepath.Join(dir, entry.Name()))
			if err != nil {
				t.Fatalf("read %s/%s: %v", name, entry.Name(), err)
			}
			files[entry.Name()] = content
		}
		m, err := modules.ParseManifest(name, files)
		if err != nil {
			t.Fatalf("example module %s manifest invalid: %v", name, err)
		}
		if len(m.Screens) == 0 {
			t.Fatalf("example module %s declares no screen", name)
		}
	}
}
