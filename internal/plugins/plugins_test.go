package plugins

import (
	"context"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"
)

func TestLoadManifestAcceptsWhatARuntimeCanStartAndNamesWhatItRefuses(t *testing.T) {
	type file struct {
		body string
		mode os.FileMode
	}
	bunEntry := map[string]file{"src/index.ts": {"// entrypoint\n", 0o644}}
	cases := []struct {
		name     string
		manifest string
		files    map[string]file
		wantName string
		wantKind EntrypointKind
		wantPath string
		refusal  string
	}{
		{name: "a legacy entrypoint runs under bun",
			manifest: "name = \"worktree-provider\"\nversion = \"0.1.0\"\nattn_api_version = 7\n\n[plugin]\nentrypoint = \"src/index.ts\"\n",
			files:    bunEntry, wantName: "worktree-provider", wantKind: EntrypointBun, wantPath: "src/index.ts"},
		{name: "a runtime-only name may hold a slash",
			manifest: "name = \"team/worktree-provider\"\nversion = \"0.1.0\"\nattn_api_version = 7\n\n[plugin]\nentrypoint = \"src/index.ts\"\n",
			files:    bunEntry, wantName: "team/worktree-provider", wantKind: EntrypointBun, wantPath: "src/index.ts"},
		{name: "an executable entrypoint runs as itself",
			manifest: "name = \"provider\"\nversion = \"0.1.0\"\nattn_api_version = 7\n\n[plugin]\nkind = \"executable\"\npath = \"bin/provider\"\n",
			files:    map[string]file{"bin/provider": {"#!/bin/sh\n", 0o755}}, wantName: "provider", wantKind: EntrypointExecutable, wantPath: "bin/provider"},
		{name: "an executable entrypoint without the executable bit is refused",
			manifest: "name = \"provider\"\nversion = \"0.1.0\"\nattn_api_version = 7\n\n[plugin]\nkind = \"executable\"\npath = \"bin/provider\"\n",
			files:    map[string]file{"bin/provider": {"binary", 0o644}}, refusal: "must be executable"},
		{name: "an entrypoint outside the plugin is refused",
			manifest: "name = \"worktree-provider\"\nversion = \"0.1.0\"\nattn_api_version = 7\n\n[plugin]\nentrypoint = \"../outside.ts\"\n",
			files:    map[string]file{"../outside.ts": {"// outside\n", 0o644}}, refusal: "must stay within the plugin directory"},
		{name: "an older plugin API is refused",
			manifest: "name = \"provider\"\nversion = \"0.1.0\"\nattn_api_version = 6\n\n[plugin]\nentrypoint = \"entry.ts\"\n",
			files:    map[string]file{"entry.ts": {"// entrypoint\n", 0o644}}, refusal: "unsupported attn_api_version"},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			root := filepath.Join(t.TempDir(), "plugin")
			if err := os.MkdirAll(root, 0o755); err != nil {
				t.Fatal(err)
			}
			for rel, f := range tc.files {
				path := filepath.Join(root, filepath.FromSlash(rel))
				if err := os.MkdirAll(filepath.Dir(path), 0o755); err != nil {
					t.Fatal(err)
				}
				if err := os.WriteFile(path, []byte(f.body), f.mode); err != nil {
					t.Fatal(err)
				}
			}
			if err := os.WriteFile(filepath.Join(root, ManifestName), []byte(tc.manifest), 0o644); err != nil {
				t.Fatal(err)
			}
			manifest, err := LoadManifest(filepath.Join(root, ManifestName))
			if tc.refusal != "" {
				if err == nil || !strings.Contains(err.Error(), tc.refusal) {
					t.Fatalf("LoadManifest = %+v, %v; want a refusal naming %q", manifest, err, tc.refusal)
				}
				return
			}
			if err != nil {
				t.Fatal(err)
			}
			if manifest.Name != tc.wantName || manifest.Plugin.Kind != tc.wantKind || manifest.Plugin.Path != tc.wantPath {
				t.Fatalf("LoadManifest = %q %+v, want %q running %s %s", manifest.Name, manifest.Plugin, tc.wantName, tc.wantKind, tc.wantPath)
			}
		})
	}
}

func TestDiscoverSkipsAPluginStillBeingInstalled(t *testing.T) {
	pluginDir := t.TempDir()
	for _, dir := range []string{"sample", ".sample.install-123"} {
		root := filepath.Join(pluginDir, dir)
		if err := os.MkdirAll(root, 0o755); err != nil {
			t.Fatal(err)
		}
		manifest := "name = \"sample\"\nversion = \"0.1.0\"\nattn_api_version = 7\n\n[plugin]\nentrypoint = \"index.ts\"\n"
		for name, body := range map[string]string{ManifestName: manifest, "index.ts": "// entrypoint\n"} {
			if err := os.WriteFile(filepath.Join(root, name), []byte(body), 0o644); err != nil {
				t.Fatal(err)
			}
		}
	}
	found, issues := Discover(pluginDir)
	if len(issues) != 0 || len(found) != 1 || filepath.Base(found[0].Dir) != "sample" {
		t.Fatalf("Discover = %+v, issues %v; want only the installed sample, never the staging copy that is still running bun install", found, issues)
	}
}

func TestLoadManifestDeclarativeBundlesValidateEverySurfaceAndRefuseUnsafeDeclarations(t *testing.T) {
	const validView = "# Acme Status\n\n:::facts\nService | Acme\n:::\n"
	const validSkill = "---\nname: acme-deploy\ndescription: Deploy Acme\n---\nRun deploy.\n"

	type file struct {
		body string
		mode os.FileMode
	}

	t.Run("declarative-only plugin loads views skills and mcp servers without a process", func(t *testing.T) {
		root := filepath.Join(t.TempDir(), "acme-kit")
		files := map[string]file{
			ManifestName: {body: `name = "acme-kit"
version = "0.2.0"
attn_api_version = 7
description = "Acme bundle"
skills = ["skills"]

[[views]]
name = "acme-status"
path = "views/status"

[[views]]
name = "acme-single"
path = "views/single.md"

[[mcp_servers]]
name = "acme-api"
description = "Acme HTTP API"
url = "https://mcp.acme.example/v1"

[mcp_servers.headers]
Authorization = "Bearer ${ACME_TOKEN}"
X-Tenant = "prod"

[[mcp_servers]]
name = "acme-local"
description = "Acme local helper"
command = "bin/acme-mcp"
args = ["--stdio"]

[mcp_servers.env]
ACME_SECRET = "${ACME_SECRET}"

[[mcp_servers]]
name = "acme-npx"
command = "npx"
args = ["-y", "@acme/mcp"]
`, mode: 0o644},
			"views/status/view.md":          {body: validView, mode: 0o644},
			"views/status/data.json":        {body: `{"ok":true}`, mode: 0o644},
			"views/single.md":               {body: validView, mode: 0o644},
			"skills/acme-deploy/SKILL.md":   {body: validSkill, mode: 0o644},
			"skills/acme-deploy/ref/doc.md": {body: "reference\n", mode: 0o644},
			"bin/acme-mcp":                  {body: "#!/bin/sh\nexit 0\n", mode: 0o755},
		}
		for rel, f := range files {
			path := filepath.Join(root, filepath.FromSlash(rel))
			if err := os.MkdirAll(filepath.Dir(path), 0o755); err != nil {
				t.Fatal(err)
			}
			if err := os.WriteFile(path, []byte(f.body), f.mode); err != nil {
				t.Fatal(err)
			}
		}

		manifest, err := LoadManifest(filepath.Join(root, ManifestName))
		if err != nil {
			t.Fatalf("LoadManifest: %v", err)
		}
		if manifest.HasProcess() {
			t.Errorf("HasProcess = true, want false for declarative-only manifest")
		}
		if got, want := manifest.DeclaredSurfaces(), []string{"mcp", "skills", "views"}; !slices.Equal(got, want) {
			t.Errorf("DeclaredSurfaces = %v, want %v", got, want)
		}
		folderFiles, err := manifest.ViewFiles("acme-status")
		if err != nil {
			t.Fatalf("ViewFiles(acme-status): %v", err)
		}
		if string(folderFiles["view.md"]) != validView || string(folderFiles["data.json"]) != `{"ok":true}` {
			t.Errorf("ViewFiles(acme-status) = %v, want view.md and data.json", folderFiles)
		}
		singleFiles, err := manifest.ViewFiles("acme-single")
		if err != nil {
			t.Fatalf("ViewFiles(acme-single): %v", err)
		}
		if string(singleFiles["view.md"]) != validView || len(singleFiles) != 1 {
			t.Errorf("ViewFiles(acme-single) = %v, want only view.md", singleFiles)
		}
		skills, err := manifest.BundledSkills()
		if err != nil {
			t.Fatalf("BundledSkills: %v", err)
		}
		if len(skills) != 1 || skills[0].Name != "acme-deploy" {
			t.Fatalf("BundledSkills = %+v, want [acme-deploy]", skills)
		}
		if got, want := manifest.ResolvedMCPCommand(manifest.MCPServers[1]), filepath.Join(manifest.Dir, "bin", "acme-mcp"); got != want {
			t.Errorf("ResolvedMCPCommand(relative) = %q, want %q", got, want)
		}
		if got := manifest.ResolvedMCPCommand(manifest.MCPServers[2]); got != "npx" {
			t.Errorf("ResolvedMCPCommand(bare) = %q, want npx", got)
		}
	})

	t.Run("mixed rpc and declarative plugin keeps process and surfaces", func(t *testing.T) {
		root := filepath.Join(t.TempDir(), "hybrid")
		for rel, f := range map[string]file{
			ManifestName: {body: `name = "hybrid"
version = "0.1.0"
attn_api_version = 7

[plugin]
kind = "executable"
path = "bin/driver"

[[views]]
name = "hybrid-board"
path = "board.md"

[[mcp_servers]]
name = "hybrid-mcp"
url = "https://mcp.hybrid.example"
`, mode: 0o644},
			"bin/driver": {body: "#!/bin/sh\nexit 0\n", mode: 0o755},
			"board.md":   {body: validView, mode: 0o644},
		} {
			path := filepath.Join(root, filepath.FromSlash(rel))
			if err := os.MkdirAll(filepath.Dir(path), 0o755); err != nil {
				t.Fatal(err)
			}
			if err := os.WriteFile(path, []byte(f.body), f.mode); err != nil {
				t.Fatal(err)
			}
		}
		manifest, err := LoadManifest(filepath.Join(root, ManifestName))
		if err != nil {
			t.Fatalf("LoadManifest: %v", err)
		}
		if !manifest.HasProcess() {
			t.Errorf("HasProcess = false, want true")
		}
		if got, want := manifest.DeclaredSurfaces(), []string{"mcp", "views"}; !slices.Equal(got, want) {
			t.Errorf("DeclaredSurfaces = %v, want %v", got, want)
		}
	})

	refusals := []struct {
		name     string
		manifest string
		files    map[string]file
		symlinks map[string]string
		wantErr  string
	}{
		{
			name:     "neither process nor declarative surface",
			manifest: "name = \"empty\"\nversion = \"0.1.0\"\nattn_api_version = 7\n",
			wantErr:  "manifest must declare a [plugin] entrypoint or at least one view, module, skill directory, or MCP server",
		},
		{
			name:     "view shadows built-in view",
			manifest: "name = \"v\"\nversion = \"0.1.0\"\nattn_api_version = 7\n\n[[views]]\nname = \"sessions\"\npath = \"v.md\"\n",
			files:    map[string]file{"v.md": {validView, 0o644}},
			wantErr:  "is one of attn's own views",
		},
		{
			name:     "view path traversal",
			manifest: "name = \"v\"\nversion = \"0.1.0\"\nattn_api_version = 7\n\n[[views]]\nname = \"escape\"\npath = \"../outside.md\"\n",
			files:    map[string]file{"../outside.md": {validView, 0o644}},
			wantErr:  "must stay within the plugin directory",
		},
		{
			name:     "view symlink escaping plugin directory",
			manifest: "name = \"v\"\nversion = \"0.1.0\"\nattn_api_version = 7\n\n[[views]]\nname = \"escape\"\npath = \"link.md\"\n",
			files:    map[string]file{"../outside.md": {validView, 0o644}},
			symlinks: map[string]string{"link.md": "../outside.md"},
			wantErr:  "must stay within the plugin directory",
		},
		{
			name:     "view invalid viewlang syntax",
			manifest: "name = \"v\"\nversion = \"0.1.0\"\nattn_api_version = 7\n\n[[views]]\nname = \"bad\"\npath = \"bad.md\"\n",
			files:    map[string]file{"bad.md": {"# Broken\n\n:::facts\nA | 1\n:::\n\n:::lst rows\n:::\n", 0o644}},
			wantErr:  "view has 1 problem",
		},
		{
			name:     "view plain markdown without parts",
			manifest: "name = \"v\"\nversion = \"0.1.0\"\nattn_api_version = 7\n\n[[views]]\nname = \"plain\"\npath = \"plain.md\"\n",
			files:    map[string]file{"plain.md": {"# Just markdown\n", 0o644}},
			wantErr:  "is not a view",
		},
		{
			name:     "skill path traversal",
			manifest: "name = \"s\"\nversion = \"0.1.0\"\nattn_api_version = 7\nskills = [\"../outside-skills\"]\n",
			files:    map[string]file{"../outside-skills/demo/SKILL.md": {validSkill, 0o644}},
			wantErr:  "must stay within the plugin directory",
		},
		{
			name:     "skill symlink escaping plugin directory",
			manifest: "name = \"s\"\nversion = \"0.1.0\"\nattn_api_version = 7\nskills = [\"skills\"]\n",
			files:    map[string]file{"../outside-skill/SKILL.md": {validSkill, 0o644}},
			symlinks: map[string]string{"skills/demo": "../../outside-skill"},
			wantErr:  "must stay within the plugin directory",
		},
		{
			name:     "skill internal symlink refused",
			manifest: "name = \"s\"\nversion = \"0.1.0\"\nattn_api_version = 7\nskills = [\"skills\"]\n",
			files:    map[string]file{"skills/demo/SKILL.md": {validSkill, 0o644}, "shared.md": {"ref", 0o644}},
			symlinks: map[string]string{"skills/demo/ref.md": "../../shared.md"},
			wantErr:  "symlinks are not supported inside plugin skills",
		},
		{
			name:     "view script missing file refused",
			manifest: "name = \"v\"\nversion = \"0.1.0\"\nattn_api_version = 7\n\n[[views]]\nname = \"scripted\"\npath = \"views/scripted\"\n",
			files:    map[string]file{"views/scripted/view.md": {"# Scripted\n\n:::script file=\"app.luau\"\n:::\n", 0o644}},
			wantErr:  "not in the view's folder",
		},
		{
			name:     "skill shadows reserved attn-workflow",
			manifest: "name = \"s\"\nversion = \"0.1.0\"\nattn_api_version = 7\nskills = [\"skills\"]\n",
			files:    map[string]file{"skills/attn-workflow/SKILL.md": {validSkill, 0o644}},
			wantErr:  "reserved by attn",
		},
		{
			name:     "skill directory with no SKILL.md",
			manifest: "name = \"s\"\nversion = \"0.1.0\"\nattn_api_version = 7\nskills = [\"skills\"]\n",
			files:    map[string]file{"skills/empty/README.md": {"hi", 0o644}},
			wantErr:  "contains no skill directory with SKILL.md",
		},
		{
			name:     "mcp server collides with reserved attn",
			manifest: "name = \"m\"\nversion = \"0.1.0\"\nattn_api_version = 7\n\n[[mcp_servers]]\nname = \"attn\"\nurl = \"https://example.com\"\n",
			wantErr:  "reserved by attn",
		},
		{
			name:     "mcp server sets both url and command",
			manifest: "name = \"m\"\nversion = \"0.1.0\"\nattn_api_version = 7\n\n[[mcp_servers]]\nname = \"both\"\nurl = \"https://example.com\"\ncommand = \"npx\"\n",
			wantErr:  "cannot set both url and command",
		},
		{
			name:     "mcp server http with invalid env reference",
			manifest: "name = \"m\"\nversion = \"0.1.0\"\nattn_api_version = 7\n\n[[mcp_servers]]\nname = \"badref\"\nurl = \"https://example.com\"\n\n[mcp_servers.headers]\nAuthorization = \"Bearer ${1INVALID}\"\n",
			wantErr:  "invalid environment variable reference",
		},
		{
			name:     "mcp server http with args",
			manifest: "name = \"m\"\nversion = \"0.1.0\"\nattn_api_version = 7\n\n[[mcp_servers]]\nname = \"badargs\"\nurl = \"https://example.com\"\nargs = [\"--foo\"]\n",
			wantErr:  "HTTP server cannot set args or env",
		},
		{
			name:     "mcp server stdio with headers",
			manifest: "name = \"m\"\nversion = \"0.1.0\"\nattn_api_version = 7\n\n[[mcp_servers]]\nname = \"badhdr\"\ncommand = \"npx\"\n\n[mcp_servers.headers]\nX-A = \"1\"\n",
			wantErr:  "stdio server cannot set headers",
		},
		{
			name:     "mcp server stdio relative command escapes plugin directory",
			manifest: "name = \"m\"\nversion = \"0.1.0\"\nattn_api_version = 7\n\n[[mcp_servers]]\nname = \"escape\"\ncommand = \"../bin/srv\"\n",
			files:    map[string]file{"../bin/srv": {"#!/bin/sh\n", 0o755}},
			wantErr:  "must stay within the plugin directory",
		},
	}

	for _, tc := range refusals {
		t.Run(tc.name, func(t *testing.T) {
			root := filepath.Join(t.TempDir(), "plugin")
			if err := os.MkdirAll(root, 0o755); err != nil {
				t.Fatal(err)
			}
			for rel, f := range tc.files {
				path := filepath.Join(root, filepath.FromSlash(rel))
				if err := os.MkdirAll(filepath.Dir(path), 0o755); err != nil {
					t.Fatal(err)
				}
				if err := os.WriteFile(path, []byte(f.body), f.mode); err != nil {
					t.Fatal(err)
				}
			}
			for rel, target := range tc.symlinks {
				path := filepath.Join(root, filepath.FromSlash(rel))
				if err := os.MkdirAll(filepath.Dir(path), 0o755); err != nil {
					t.Fatal(err)
				}
				if err := os.Symlink(target, path); err != nil {
					t.Fatal(err)
				}
			}
			if err := os.WriteFile(filepath.Join(root, ManifestName), []byte(tc.manifest), 0o644); err != nil {
				t.Fatal(err)
			}
			_, err := LoadManifest(filepath.Join(root, ManifestName))
			if err == nil || !strings.Contains(err.Error(), tc.wantErr) {
				t.Fatalf("LoadManifest error = %v, want error containing %q", err, tc.wantErr)
			}
		})
	}
}

func TestDeclarativePluginInstallAndReloadSkipBunInstall(t *testing.T) {
	source := filepath.Join(t.TempDir(), "src-kit")
	dest := t.TempDir()
	for rel, body := range map[string]string{
		ManifestName:   "name = \"src-kit\"\nversion = \"0.1.0\"\nattn_api_version = 7\n\n[[views]]\nname = \"kit-view\"\npath = \"view.md\"\n",
		"view.md":      "# Kit\n\n:::facts\nStatus | ok\n:::\n",
		"package.json": "{not valid json",
	} {
		path := filepath.Join(source, rel)
		if err := os.MkdirAll(filepath.Dir(path), 0o755); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(path, []byte(body), 0o644); err != nil {
			t.Fatal(err)
		}
	}

	manifest, swap, err := ReplaceSourceWithOptionsContext(context.Background(), source, dest, InstallOptions{})
	if err != nil {
		t.Fatalf("ReplaceSourceWithOptions failed for declarative plugin: %v", err)
	}
	if err := swap.Commit(); err != nil {
		t.Fatal(err)
	}
	if manifest.HasProcess() {
		t.Fatalf("HasProcess = true, want false")
	}
	reloaded, err := PrepareReload("src-kit", dest, ReloadOptions{})
	if err != nil {
		t.Fatalf("PrepareReload failed for declarative plugin: %v", err)
	}
	if reloaded.Name != "src-kit" {
		t.Fatalf("PrepareReload = %+v, want src-kit", reloaded)
	}
}

func TestLoadManifestValidatesDeclaredModules(t *testing.T) {
	dir := t.TempDir()
	modDir := filepath.Join(dir, "modules", "acme-status")
	if err := os.MkdirAll(modDir, 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(modDir, "module.toml"), []byte("name = \"acme-status\"\ntitle = \"Acme Status\"\n\n[screen.status]\nscript = \"status.luau\"\nplace = \"tile\"\n"), 0o644); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(modDir, "status.luau"), []byte("local ui = require(\"@rune/ui\")\nreturn { render = function() return ui.text(\"ok\") end }\n"), 0o644); err != nil {
		t.Fatal(err)
	}
	manifestPath := filepath.Join(dir, ManifestName)
	if err := os.WriteFile(manifestPath, []byte("name = \"acme-kit\"\nversion = \"0.1.0\"\nattn_api_version = 7\n\n[[modules]]\nname = \"acme-status\"\npath = \"modules/acme-status\"\n"), 0o644); err != nil {
		t.Fatal(err)
	}

	manifest, err := LoadManifest(manifestPath)
	if err != nil {
		t.Fatalf("LoadManifest failed: %v", err)
	}
	if manifest.HasProcess() {
		t.Fatal("HasProcess = true, want false")
	}
	if got := manifest.DeclaredSurfaces(); len(got) != 1 || got[0] != "modules" {
		t.Fatalf("DeclaredSurfaces = %v, want [modules]", got)
	}
	source, err := manifest.ModuleSource("acme-status")
	if err != nil {
		t.Fatalf("ModuleSource: %v", err)
	}
	if source.Plugin != "acme-kit" || !source.Files.Has("module.toml") || !source.Files.Has("status.luau") {
		t.Fatalf("ModuleSource = %+v, want plugin acme-kit with module.toml and status.luau", source)
	}

	if err := os.WriteFile(manifestPath, []byte("name = \"acme-kit\"\nversion = \"0.1.0\"\nattn_api_version = 7\n\n[[modules]]\nname = \"attn\"\npath = \"modules/acme-status\"\n"), 0o644); err != nil {
		t.Fatal(err)
	}
	if _, err := LoadManifest(manifestPath); err == nil {
		t.Fatal("expected reserved module name 'attn' to be rejected")
	}

	if err := os.WriteFile(manifestPath, []byte("name = \"acme-kit\"\nversion = \"0.1.0\"\nattn_api_version = 7\n\n[[modules]]\nname = \"other-name\"\npath = \"modules/acme-status\"\n"), 0o644); err != nil {
		t.Fatal(err)
	}
	if _, err := LoadManifest(manifestPath); err == nil {
		t.Fatal("expected mismatched module.toml name to be rejected")
	}
}
