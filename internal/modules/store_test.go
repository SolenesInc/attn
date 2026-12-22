package modules

import (
	"maps"
	"testing"
)

func TestProgramHashCountsLuauFilesOnlyWhenModuleRunsLuau(t *testing.T) {
	sourceOf := func(t *testing.T, manifestText string, files Files) Source {
		t.Helper()
		all := Files{ManifestName: []byte(manifestText)}
		maps.Copy(all, files)
		manifest, err := ParseManifest("demo", all)
		if err != nil {
			t.Fatalf("ParseManifest: %v", err)
		}
		return Source{Name: manifest.Name, Manifest: manifest, Files: all}
	}

	cases := []struct {
		name           string
		manifest       string
		files          Files
		wantLuauCounts bool
	}{
		{
			name: "glance-like layout where only module.toml names luau",
			manifest: `name = "demo"
title = "Demo"

[screen.main]
script = "main.luau"
place = "tile"

[program.sync]
run = ["./sync.py"]
when = "always"
`,
			files: Files{
				"sync.py":     []byte("#!/usr/bin/env python3\nprint('hi')\n"),
				"main.luau":   []byte("-- luau screen\nlocal h = require('./helper')\nreturn h\n"),
				"helper.luau": []byte("return 1\n"),
				".luaurc":     []byte(`{"aliases":{}}`),
			},
			wantLuauCounts: false,
		},
		{
			name: "wrapper script that invokes luau",
			manifest: `name = "demo"
title = "Demo"

[screen.main]
script = "main.luau"
place = "tile"

[program.worker]
run = ["./worker"]
when = "always"
`,
			files: Files{
				"worker":      []byte("#!/bin/sh\nexec luau helper.luau\n"),
				"main.luau":   []byte("return 1\n"),
				"helper.luau": []byte("return 1\n"),
				".luaurc":     []byte(`{"aliases":{}}`),
			},
			wantLuauCounts: true,
		},
		{
			name: "program run line runs luau directly",
			manifest: `name = "demo"
title = "Demo"

[screen.main]
script = "main.luau"
place = "tile"

[program.worker]
run = ["luau", "x.luau"]
when = "always"
`,
			files: Files{
				"x.luau":      []byte("local h = require('./helper')\nprint(h)\n"),
				"main.luau":   []byte("return 1\n"),
				"helper.luau": []byte("return 1\n"),
				".luaurc":     []byte(`{"aliases":{}}`),
			},
			wantLuauCounts: true,
		},
	}

	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			base := sourceOf(t, tc.manifest, tc.files)
			baseHash := base.ProgramHash(base.Manifest.Programs[0])

			for _, luauFile := range []string{"main.luau", "helper.luau", ".luaurc"} {
				edited := maps.Clone(tc.files)
				edited[luauFile] = append(append([]byte{}, tc.files[luauFile]...), []byte("\n")...)
				next := sourceOf(t, tc.manifest, edited)
				got := next.ProgramHash(next.Manifest.Programs[0])
				if tc.wantLuauCounts && got == baseHash {
					t.Errorf("changing %s left ProgramHash unchanged, want hash change", luauFile)
				}
				if !tc.wantLuauCounts && got != baseHash {
					t.Errorf("changing %s changed ProgramHash, want unchanged", luauFile)
				}
			}

			nonLuau := maps.Clone(tc.files)
			nonLuau["data.txt"] = []byte("v1")
			withExtra := sourceOf(t, tc.manifest, nonLuau)
			if withExtra.ProgramHash(withExtra.Manifest.Programs[0]) == baseHash {
				t.Error("adding non-Luau file data.txt left ProgramHash unchanged, want hash change")
			}
		})
	}
}
