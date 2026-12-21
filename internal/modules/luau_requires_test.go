package modules

import (
	"maps"
	"testing"
)

func testModuleSource(t *testing.T, name, manifestText string, files Files) Source {
	t.Helper()
	all := Files{ManifestName: []byte(manifestText)}
	maps.Copy(all, files)
	manifest, err := ParseManifest(name, all)
	if err != nil {
		t.Fatalf("ParseManifest: %v", err)
	}
	return Source{Name: manifest.Name, Manifest: manifest, Files: all}
}

func TestProgramHashFollowsLuauRequires(t *testing.T) {
	manifest := `name = "demo"
title = "Demo"

[screen.main]
script = "screen.luau"
place = "tile"

[program.adapter]
run = ["./runner", "adapter.luau"]
when = "always"
`
	baseFiles := Files{
		"runner":             []byte("#!/bin/sh\n"),
		"screen.luau":        []byte("local ui = require(\"@rune/ui\")\nlocal helper = require(\"./screen_helper\")\nlocal shared = require(\"./shared\")\nreturn { render = function() return ui.text(helper.x .. shared.y) end }\n"),
		"screen_helper.luau": []byte("local nested = require(\"./sub/leaf\")\nreturn { x = nested.v }\n"),
		"sub/leaf.luau":      []byte("local pkg = require(\"./pkg\")\nreturn { v = pkg.v }\n"),
		"sub/pkg/init.luau":  []byte("local inner = require(\"@self/inner\")\nreturn { v = inner.v }\n"),
		"sub/pkg/inner.luau": []byte("return { v = \"ok\" }\n"),
		"shared.luau":        []byte("return { y = \"v1\" }\n"),
		"adapter.luau":       []byte("local lib = require(\"./lib\")\nlocal shared = require(\"./shared\")\nprint(lib.v, shared.y)\n"),
		"lib.luau":           []byte("return { v = \"v1\" }\n"),
		"orphan.luau":        []byte("return { unused = true }\n"),
	}
	base := testModuleSource(t, "demo", manifest, baseFiles)
	prog := base.Manifest.Programs[0]
	baseHash := base.ProgramHash(prog)

	withChange := func(file, content string) string {
		changed := maps.Clone(baseFiles)
		changed[file] = []byte(content)
		src := testModuleSource(t, "demo", manifest, changed)
		return src.ProgramHash(src.Manifest.Programs[0])
	}

	for _, screenOnly := range []string{"screen.luau", "screen_helper.luau", "sub/leaf.luau", "sub/pkg/init.luau", "sub/pkg/inner.luau"} {
		if got := withChange(screenOnly, string(baseFiles[screenOnly])+"\n-- comment\n"); got != baseHash {
			t.Errorf("changing screen-only file %s changed ProgramHash (%s -> %s), want unchanged", screenOnly, baseHash, got)
		}
	}

	for _, mustCount := range []string{"adapter.luau", "lib.luau", "shared.luau", "orphan.luau", "runner"} {
		if got := withChange(mustCount, string(baseFiles[mustCount])+"\n-- v2\n"); got == baseHash {
			t.Errorf("changing %s left ProgramHash unchanged, want hash change", mustCount)
		}
	}
}

func TestProgramHashTreatsSessionsScreenHelpersAsScreenOnly(t *testing.T) {
	shipped, ok := Shipped("sessions")
	if !ok {
		t.Fatal("Shipped(\"sessions\") not found")
	}
	manifestText := string(shipped[ManifestName]) + "\n[program.watcher]\nrun = [\"./watcher\"]\nwhen = \"always\"\n"
	files := maps.Clone(shipped)
	delete(files, ManifestName)
	files["watcher"] = []byte("#!/bin/sh\n")
	files["unreached.luau"] = []byte("return 1\n")

	base := testModuleSource(t, "sessions", manifestText, files)
	prog := base.Manifest.Programs[0]
	baseHash := base.ProgramHash(prog)

	for _, screenFile := range []string{"sessions.luau", "bar.luau", "rules.luau", "groups.luau", "row.luau"} {
		changed := maps.Clone(files)
		changed[screenFile] = append(append([]byte{}, files[screenFile]...), []byte("\n-- edit\n")...)
		src := testModuleSource(t, "sessions", manifestText, changed)
		if got := src.ProgramHash(src.Manifest.Programs[0]); got != baseHash {
			t.Errorf("changing Sessions screen file %s changed ProgramHash, want unchanged", screenFile)
		}
	}

	changed := maps.Clone(files)
	changed["unreached.luau"] = []byte("return 2\n")
	src := testModuleSource(t, "sessions", manifestText, changed)
	if got := src.ProgramHash(src.Manifest.Programs[0]); got == baseHash {
		t.Error("changing unreached.luau left ProgramHash unchanged, want hash change")
	}
}

func TestProgramHashComputedRequireCountsEveryLuauFile(t *testing.T) {
	manifest := `name = "dyn"
title = "Dyn"

[screen.main]
script = "screen.luau"
place = "tile"

[program.adapter]
run = ["./runner", "adapter.luau"]
when = "always"
`
	cases := []struct {
		name        string
		screen      string
		adapter     string
		wantDynamic bool
	}{
		{
			name:        "variable require in program",
			screen:      `local h = require("./helper")`,
			adapter:     `local name = "./lib"; local m = require(name)`,
			wantDynamic: true,
		},
		{
			name:        "concatenated require in screen",
			screen:      `local h = require("./" .. "helper")`,
			adapter:     `print("hi")`,
			wantDynamic: true,
		},
		{
			name:        "interpolated string require in program",
			screen:      `local h = require("./helper")`,
			adapter:     "local x = \"lib\"\nlocal m = require(`./{x}`)",
			wantDynamic: true,
		},
		{
			name:        "indirect pcall require in program",
			screen:      `local h = require("./helper")`,
			adapter:     `local ok, m = pcall(require, "./lib")`,
			wantDynamic: true,
		},
		{
			name:        "aliased require in program",
			screen:      `local h = require("./helper")`,
			adapter:     "local r = require\nlocal m = r(\"./lib\")",
			wantDynamic: true,
		},
		{
			name:        "dynamic require after concat operator",
			screen:      `local h = require("./helper")`,
			adapter:     `local s = "x" .. require(mod)`,
			wantDynamic: true,
		},
		{
			name:        "static require after concat operator and varargs",
			screen:      "local function f(...)\n\tlocal a = ...\n\treturn \"x\" .. require(\"./helper\").v .. tostring(a)\nend\n",
			adapter:     `print("hi")`,
			wantDynamic: false,
		},
		{
			name:        "dynamic require inside comment and string and method call stays static",
			screen:      "local h = require(\"./helper\")\n-- require(dynamic)\n--[[ require(dynamic) ]]\nlocal s = \"require(dynamic)\"\nlocal o = { require = function(x) return x end }\no.require(s)\no:require(s)\n",
			adapter:     `print("hi")`,
			wantDynamic: false,
		},
	}

	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			files := Files{
				"runner":       []byte("#!/bin/sh\n"),
				"screen.luau":  []byte(tc.screen),
				"helper.luau":  []byte("return 1\n"),
				"adapter.luau": []byte(tc.adapter),
			}
			base := testModuleSource(t, "dyn", manifest, files)
			baseHash := base.ProgramHash(base.Manifest.Programs[0])

			changed := maps.Clone(files)
			changed["helper.luau"] = []byte("return 2\n")
			next := testModuleSource(t, "dyn", manifest, changed)
			nextHash := next.ProgramHash(next.Manifest.Programs[0])

			if tc.wantDynamic && nextHash == baseHash {
				t.Errorf("computed require must count helper.luau, but ProgramHash stayed %s", baseHash)
			}
			if !tc.wantDynamic && nextHash != baseHash {
				t.Errorf("static require must keep helper.luau screen-only, but ProgramHash changed")
			}
		})
	}
}

func TestProgramHashResolvesParentTraversalAliasesCyclesAndNoParenCalls(t *testing.T) {
	manifest := `name = "nested"
title = "Nested"

[screen.main]
script = "ui/screen.luau"
place = "tile"

[program.worker]
run = ["./worker"]
when = "always"
`
	files := Files{
		".luaurc":           []byte(`{"aliases":{"widgets":"./widgets"}}`),
		"worker":            []byte("#!/bin/sh\n"),
		"ui/screen.luau":    []byte("local top = require \"../top\"\nlocal w = require [[@widgets/chip]]\nlocal cyc = require('./cyc_a')\nreturn { top = top, w = w, cyc = cyc }\n"),
		"top.luau":          []byte("return 1\n"),
		"widgets/chip.luau": []byte("return 2\n"),
		"ui/cyc_a.luau":     []byte("local b = require('./cyc_b')\nreturn b\n"),
		"ui/cyc_b.luau":     []byte("local a = require('./cyc_a')\nreturn a\n"),
	}
	base := testModuleSource(t, "nested", manifest, files)
	baseHash := base.ProgramHash(base.Manifest.Programs[0])

	for _, screenOnly := range []string{"ui/screen.luau", "top.luau", "widgets/chip.luau", "ui/cyc_a.luau", "ui/cyc_b.luau"} {
		changed := maps.Clone(files)
		changed[screenOnly] = append(append([]byte{}, files[screenOnly]...), []byte("-- edit\n")...)
		src := testModuleSource(t, "nested", manifest, changed)
		if got := src.ProgramHash(src.Manifest.Programs[0]); got != baseHash {
			t.Errorf("changing screen-only %s changed ProgramHash, want unchanged", screenOnly)
		}
	}

	changedRC := maps.Clone(files)
	changedRC[".luaurc"] = []byte(`{"aliases":{"widgets":"./widgets","extra":"./extra"}}`)
	src := testModuleSource(t, "nested", manifest, changedRC)
	if got := src.ProgramHash(src.Manifest.Programs[0]); got == baseHash {
		t.Error("changing .luaurc left ProgramHash unchanged, want hash change")
	}
}

func TestProgramHashWalksWrapperLaunchedLuauTransitiveRequires(t *testing.T) {
	manifest := `name = "wrapped"
title = "Wrapped"

[screen.main]
script = "screen.luau"
place = "tile"

[program.worker]
run = ["./worker"]
when = "always"
`
	files := Files{
		"worker":       []byte("#!/bin/sh\nexec luau adapter.luau\n"),
		"screen.luau":  []byte("local s = require(\"./shared\")\nlocal h = require(\"./helper\")\nreturn { s = s, h = h }\n"),
		"helper.luau":  []byte("return 1\n"),
		"shared.luau":  []byte("return 1\n"),
		"adapter.luau": []byte("local s = \"v\" .. require(\"./shared\")\nreturn s\n"),
	}
	base := testModuleSource(t, "wrapped", manifest, files)
	baseHash := base.ProgramHash(base.Manifest.Programs[0])

	helperEdit := maps.Clone(files)
	helperEdit["helper.luau"] = []byte("return 2\n")
	if got := testModuleSource(t, "wrapped", manifest, helperEdit).ProgramHash(base.Manifest.Programs[0]); got != baseHash {
		t.Error("changing screen-only helper.luau changed ProgramHash, want unchanged")
	}

	sharedEdit := maps.Clone(files)
	sharedEdit["shared.luau"] = []byte("return 2\n")
	if got := testModuleSource(t, "wrapped", manifest, sharedEdit).ProgramHash(base.Manifest.Programs[0]); got == baseHash {
		t.Error("changing shared.luau required by wrapper-launched adapter.luau left ProgramHash unchanged, want hash change")
	}
}
