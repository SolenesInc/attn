package rustvalues

import (
	"archive/tar"
	"bytes"
	"compress/gzip"
	"context"
	"encoding/base64"
	"encoding/json"
	"fmt"
	"io/fs"
	"os"
	"path/filepath"
	"regexp"
	"slices"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/plugins"
)

const pluginValues = "../../rust/attn-modules/testdata/plugins_"

type pluginNode struct {
	Path    string `json:"path"`
	Content string `json:"content,omitempty"`
	Base64  string `json:"base64,omitempty"`
	Times   int    `json:"times,omitempty"`
	Mode    uint32 `json:"mode,omitempty"`
	Link    string `json:"link,omitempty"`
	Nest    int    `json:"nest,omitempty"`
	Head    string `json:"head,omitempty"`
	Tail    string `json:"tail,omitempty"`
}

func (n pluginNode) text(root string) string {
	nested := strings.Repeat("[", n.Nest) + strings.Repeat("]", n.Nest)
	return n.Head + nested + strings.Repeat(strings.ReplaceAll(n.Content, "$ROOT", root), max(n.Times, 1)) + n.Tail
}

type step map[string]string

type scenario struct {
	Name    string       `json:"name"`
	Tree    []pluginNode `json:"tree"`
	Steps   []step       `json:"steps"`
	Results []any        `json:"results"`
}

func textFile(path, content string) pluginNode {
	return pluginNode{Path: path, Content: content, Mode: 0o644}
}
func program(path, body string) pluginNode     { return pluginNode{Path: path, Content: body, Mode: 0o755} }
func symlinkTo(path, target string) pluginNode { return pluginNode{Path: path, Link: target} }
func folder(path string) pluginNode            { return pluginNode{Path: path + "/"} }
func binary(path string, content []byte) pluginNode {
	return pluginNode{Path: path, Base64: base64.StdEncoding.EncodeToString(content), Mode: 0o644}
}

func processManifest(name string) string {
	return fmt.Sprintf("name = %q\nversion = \"1.0.0\"\nattn_api_version = 7\n\n[plugin]\nentrypoint = \"index.ts\"\n", name)
}

func processPlugin(dir, name string) []pluginNode {
	return []pluginNode{textFile(dir+"/attn-plugin.toml", processManifest(name)), textFile(dir+"/index.ts", "// "+name+"\n")}
}

const declared = "name = \"kit\"\nversion = \"1\"\nattn_api_version = 7\n"

var (
	installSuffix = regexp.MustCompile(`\.install-[0-9a-f]+`)
	scratchDir    = regexp.MustCompile(`[^ "':]*/attn-plugin-(source|archive)-[0-9a-f]+`)
	installedAt   = regexp.MustCompile(`"installed_at": "[^"]+"`)
)

func normalize(root, value string) string {
	value = strings.ReplaceAll(value, root, "$ROOT")
	value = installSuffix.ReplaceAllString(value, ".install-N")
	value = scratchDir.ReplaceAllString(value, "$$SCRATCH-$1")
	return installedAt.ReplaceAllString(value, `"installed_at": "TIME"`)
}

func build(t *testing.T, root string, tree []pluginNode) {
	t.Helper()
	for _, n := range tree {
		path := filepath.Join(root, n.Path)
		if strings.HasSuffix(n.Path, "/") {
			if err := os.MkdirAll(path, 0o755); err != nil {
				t.Fatal(err)
			}
			continue
		}
		if err := os.MkdirAll(filepath.Dir(path), 0o755); err != nil {
			t.Fatal(err)
		}
		var err error
		if n.Link != "" {
			err = os.Symlink(strings.ReplaceAll(n.Link, "$ROOT", root), path)
		} else {
			content := []byte(n.text(root))
			if n.Base64 != "" {
				if content, err = base64.StdEncoding.DecodeString(n.Base64); err != nil {
					t.Fatal(err)
				}
			}
			_ = os.Remove(path)
			err = os.WriteFile(path, content, fs.FileMode(n.Mode))
		}
		if err != nil {
			t.Fatal(err)
		}
	}
}

func listing(root, dir string) any {
	found := []any{}
	_ = filepath.WalkDir(dir, func(path string, entry fs.DirEntry, err error) error {
		if err != nil || path == dir {
			return nil
		}
		rel, _ := filepath.Rel(dir, path)
		info, _ := entry.Info()
		item := map[string]any{"path": normalize(root, rel)}
		switch {
		case entry.Type()&fs.ModeSymlink != 0:
			target, _ := os.Readlink(path)
			item["link"] = normalize(root, target)
		case entry.IsDir():
			item["dir"] = true
		default:
			content, _ := os.ReadFile(path)
			item["mode"] = uint32(info.Mode().Perm())
			item["content"] = normalize(root, string(content))
		}
		found = append(found, item)
		return nil
	})
	return found
}

func runScenario(t *testing.T, s *scenario) {
	t.Helper()
	root := t.TempDir()
	build(t, root, s.Tree)
	at := func(rel string) string {
		if rel == "" {
			return ""
		}
		return root + "/" + rel
	}
	options := plugins.InstallOptions{Env: []string{"PATH=" + root + "/bin:/usr/bin:/bin", "ROOT=" + root}}
	var swap *plugins.SwapHandle
	answer := func(value any, err error) any {
		if err != nil {
			return map[string]any{"error": normalize(root, err.Error())}
		}
		encoded, marshalErr := json.Marshal(value)
		if marshalErr != nil {
			t.Fatal(marshalErr)
		}
		var decoded any
		if err := json.Unmarshal([]byte(normalize(root, string(encoded))), &decoded); err != nil {
			t.Fatal(err)
		}
		return map[string]any{"ok": decoded}
	}
	swapped := func(manifest plugins.Manifest, handle *plugins.SwapHandle, err error) any {
		if err != nil {
			return answer(nil, err)
		}
		swap = handle
		return answer(map[string]any{"manifest": manifest, "replaced": handle.Replaced()}, nil)
	}
	issueLines := func(found []plugins.ManifestIssue) []string {
		lines := []string{}
		for _, issue := range found {
			lines = append(lines, issue.Error())
		}
		return lines
	}
	loaded := func(path string, then func(plugins.Manifest) any) any {
		manifest, err := plugins.LoadManifest(at(path))
		if err != nil {
			return answer(nil, err)
		}
		return then(manifest)
	}
	for _, st := range s.Steps {
		var result any
		source := strings.ReplaceAll(st["source"], "$ROOT", root)
		switch st["op"] {
		case "load":
			result = loaded(st["path"], func(manifest plugins.Manifest) any {
				commands := []string{}
				for _, server := range manifest.MCPServers {
					commands = append(commands, manifest.ResolvedMCPCommand(server))
				}
				return answer(map[string]any{"manifest": manifest, "surfaces": list(manifest.DeclaredSurfaces()), "process": manifest.HasProcess(), "commands": commands}, nil)
			})
		case "module":
			result = loaded(st["path"], func(manifest plugins.Manifest) any {
				module, err := manifest.ModuleSource(st["name"])
				files, executables := map[string]string{}, []string{}
				for name, content := range module.Files {
					files[name] = string(content)
					if module.Executables[name] {
						executables = append(executables, name)
					}
				}
				slices.Sort(executables)
				return answer(map[string]any{"plugin": module.Plugin, "files": files, "executables": executables}, err)
			})
		case "skills":
			result = loaded(st["path"], func(manifest plugins.Manifest) any {
				skills, err := manifest.BundledSkills()
				found := []any{}
				for _, skill := range skills {
					found = append(found, map[string]any{"plugin": skill.Plugin, "name": skill.Name, "dir": skill.Dir})
				}
				return answer(found, err)
			})
		case "discover":
			manifests, found := plugins.Discover(at(st["dir"]))
			result = answer(map[string]any{"manifests": list(manifests), "issues": issueLines(found)}, nil)
		case "install":
			if !plugins.IsGitSource(source) && strings.TrimSpace(source) != "" {
				source = at(source)
			}
			ctx, cancel := context.WithCancel(context.Background())
			if st["cancelled"] != "" {
				cancel()
			}
			result = swapped(plugins.ReplaceSourceWithOptionsContext(ctx, source, at("installed"), options))
			cancel()
		case "link":
			result = swapped(plugins.ReplaceLinkPath(at(st["source"]), at("installed"), options))
		case "update":
			result = swapped(plugins.UpdateWithOptionsContext(context.Background(), st["name"], at("installed"), options))
		case "reload":
			manifest, err := plugins.PrepareReload(st["name"], at("installed"), plugins.ReloadOptions{Env: options.Env, SkipInstall: st["skip"] != ""})
			result = answer(manifest, err)
		case "remove":
			result = answer(nil, plugins.Remove(at("installed"), st["name"]))
		case "commit":
			result = answer(nil, swap.Commit())
		case "discard":
			result = answer(nil, swap.DiscardPrevious())
		case "rollback":
			result = answer(nil, swap.Rollback())
		case "pending":
			result = answer(nil, plugins.CheckNoPendingSwap(at("installed"), st["name"]))
		case "recover":
			result = answer(issueLines(plugins.RecoverInterruptedSwaps(at("installed"))), nil)
		case "write":
			build(t, root, []pluginNode{textFile(st["path"], st["content"])})
		case "tree":
			result = listing(root, at(st["dir"]))
		case "log":
			content, _ := os.ReadFile(at("log"))
			result = normalize(root, string(content))
		default:
			t.Fatalf("no step %q", st["op"])
		}
		s.Results = append(s.Results, result)
	}
}

func loadCase(name string, tree ...pluginNode) scenario {
	return scenario{Name: name, Tree: tree, Steps: []step{{"op": "load", "path": "p/attn-plugin.toml"}}}
}

func pluginManifestScenarios() []scenario {
	plugin := func(body string) string { return declared + "[plugin]\n" + body + "\n" }
	server := func(body string) string { return declared + "[[mcp_servers]]\n" + body + "\n" }
	named := func(body string) string { return server("name = \"a\"\n" + body) }
	module := func(body string) string { return declared + "[[modules]]\n" + body + "\n" }
	nul := "\\" + "u0000"
	cases := map[string]string{
		"entrypoint":             plugin(`entrypoint = " index.ts "`),
		"executable":             plugin("kind = \"executable\"\npath = \"run.sh\""),
		"bun kind":               plugin("kind = \"bun\"\npath = \"./index.ts\""),
		"trimmed and cased":      "Name = \" kit \"\nVERSION = \" 1 \"\nattn_api_version = 7\ndescription = \" d \"\nunknown = 3\n[Plugin]\nEntryPoint = \"index.ts\"\n",
		"empty":                  "",
		"no version":             "name = \"kit\"\n",
		"blank name":             "name = \"  \"\nversion = \"1\"\n",
		"old api":                "name = \"kit\"\nversion = \"1\"\nattn_api_version = 6\n",
		"nothing declared":       declared,
		"both forms":             plugin("entrypoint = \"index.ts\"\nkind = \"bun\""),
		"bad kind":               plugin("kind = \"node\"\npath = \"index.ts\""),
		"no path":                plugin("kind = \"bun\""),
		"no kind":                plugin("path = \"index.ts\""),
		"absolute path":          plugin("entrypoint = \"/etc/passwd\""),
		"path leaves":            plugin("entrypoint = \"../outside.ts\""),
		"path missing":           plugin("entrypoint = \"gone.ts\""),
		"path through a file":    plugin("entrypoint = \"index.ts/x\""),
		"path is folder":         plugin("entrypoint = \".\""),
		"not executable":         plugin("kind = \"executable\"\npath = \"index.ts\""),
		"name of wrong type":     "name = 3\n",
		"api of wrong type":      "attn_api_version = \"7\"\n",
		"plugin of wrong type":   "plugin = \"index.ts\"\n",
		"path of wrong type":     plugin("path = 1"),
		"modules of wrong type":  "modules = \"a\"\n",
		"module of wrong type":   "modules = [1]\n",
		"skills of wrong type":   "skills = \"a\"\n",
		"skill of wrong type":    "skills = [true]\n",
		"servers of wrong type":  "mcp_servers = 3\n",
		"args of wrong type":     server("args = [1]"),
		"header of wrong type":   server("headers = { a = 1 }"),
		"env of no table":        named("command = \"c\"\nenv = 3"),
		"server ok":              server("name = \" web \"\nurl = \" https://example.com/mcp \"\nheaders = { Authorization = \"Bearer ${TOKEN}\" }\ndescription = \" one \""),
		"stdio ok":               server("name = \"local\"\ncommand = \"./run.sh\"\nargs = [\"a\"]\nenv = { A_1 = \"${HOME}/x${B}\" }"),
		"path command":           named("command = \"npx\""),
		"absolute command":       named("command = \"/bin/sh\""),
		"server name":            server("name = \"a b\""),
		"server name empty":      server("url = \"http://x\""),
		"server reserved":        server("name = \"AtTn\""),
		"server twice":           declared + "[[mcp_servers]]\nname = \"a\"\ncommand = \"c\"\n[[mcp_servers]]\nname = \"A\"\ncommand = \"c\"\n",
		"server description":     named("description = \"a\\nb\""),
		"server both":            named("command = \"c\"\nurl = \"http://x\""),
		"server neither":         named(""),
		"url scheme":             named("url = \"ftp://x\""),
		"url no host":            named("url = \"http:///x\""),
		"url unreadable":         named("url = \"http://[x\""),
		"url with args":          named("url = \"http://x\"\nargs = [\"a\"]"),
		"header name":            named("url = \"http://x\"\nheaders = { \"a b\" = \"v\" }"),
		"header value":           named("url = \"http://x\"\nheaders = { a = \"v\\r\" }"),
		"header unclosed":        named("url = \"http://x\"\nheaders = { a = \"${V\" }"),
		"command control":        named("command = \"a\\nb\""),
		"stdio headers":          named("command = \"c\"\nheaders = { a = \"v\" }"),
		"command leaves":         named("command = \"../outside.ts\""),
		"command missing":        named("command = \"./gone\""),
		"command folder":         named("command = \"./\""),
		"command not executable": named("command = \"./index.ts\""),
		"arg nul":                named("command = \"c\"\nargs = [\"a" + nul + "\"]"),
		"env key":                named("command = \"c\"\nenv = { \"1A\" = \"v\" }"),
		"env nul":                named("command = \"c\"\nenv = { A = \"" + nul + "\" }"),
		"env reference":          named("command = \"c\"\nenv = { A = \"${a-b}\" }"),
		"module name":            module("name = \"A\"\npath = \"m\""),
		"module reserved":        module("name = \"attn\"\npath = \"m\""),
		"module no path":         module("name = \"a\""),
		"module path leaves":     module("name = \"a\"\npath = \"..\""),
		"module path absolute":   module("name = \"a\"\npath = \"/tmp\""),
		"module path missing":    module("name = \"a\"\npath = \"gone\""),
		"module path file":       module("name = \"a\"\npath = \"index.ts\""),
		"module no manifest":     module("name = \"a\"\npath = \".\""),
		"skill empty":            declared + "skills = [\" \"]\n",
		"skill folder twice":     declared + "skills = [\"s\", \"./s\"]\n",
		"skill folder missing":   declared + "skills = [\"gone\"]\n",
		"skill folder is file":   declared + "skills = [\"index.ts\"]\n",
		"skill folder empty":     declared + "skills = [\".\"]\n",
		"skill folder leaves":    declared + "skills = [\"..\"]\n",
	}
	names := make([]string, 0, len(cases))
	for name := range cases {
		names = append(names, name)
	}
	slices.Sort(names)
	scenarios := []scenario{}
	for _, name := range names {
		scenarios = append(scenarios, loadCase(name,
			textFile("p/attn-plugin.toml", cases[name]), textFile("p/index.ts", "x"), program("p/run.sh", "#!/bin/sh\n"), textFile("outside.ts", "x")))
	}
	missing := loadCase("no manifest", folder("p"))
	folderAsManifest := loadCase("manifest is a folder", folder("p/attn-plugin.toml"))
	return append(scenarios, missing, folderAsManifest)
}

func provenanceScenarios() []scenario {
	bodies := []string{
		`{"source":"/s","kind":"path","installed_at":"2026-01-02T03:04:05.5Z"}`,
		`{"SOURCE":"/a","source":"/b","Kind":"git","commit":"c","other":[1,{"a":null}]}`,
		`{"source":null,"kind":null,"installed_at":null}`,
		`null`,
		"",
		"  ",
		"{",
		"{}x",
		"nope",
		`{"source" "a"}`,
		`{"source":"a",}`,
		`{"source":"a" "b"}`,
		`[1 2]`,
		`[]`,
		`"text"`,
		`3`,
		`true`,
		`{"source":3}`,
		`{"kind":[],"source":{}}`,
		`{"commit":false}`,
		`{"installed_at":3}`,
		`{"installed_at":true}`,
		`{"installed_at":{}}`,
		`{"installed_at":[],"source":3}`,
		`{"source":3,"installed_at":true}`,
		`{"installed_at":"abc"}`,
		`{"installed_at":""}`,
		`{"installed_at":"2026-13-02T03:04:05Z"}`,
		`{"installed_at":"2026-01-02T03:04:05+02:00"}`,
		`{"installed_at":"abc","source":3}`,
		`{"source":3,"installed_at":"abc"}`,
		`tru`,
		`fals `,
		`[nul]`,
		`{"a":1}  {`,
		`01`,
		`1.`,
		`-`,
		`{"a":1}]`,
	}
	files := []pluginNode{}
	for _, body := range bodies {
		files = append(files, textFile("p/.attn-source.json", body))
	}
	files = append(files,
		pluginNode{Path: "p/.attn-source.json", Mode: 0o644, Nest: 9000},
		pluginNode{Path: "p/.attn-source.json", Mode: 0o644, Head: `{"other":`, Nest: 9999, Tail: `,"source":"/deep"}`},
		pluginNode{Path: "p/.attn-source.json", Mode: 0o644, Content: "[", Times: 100000},
	)
	scenarios := []scenario{}
	for i, file := range files {
		tree := append(processPlugin("p", "kit"), file)
		scenarios = append(scenarios, loadCase(fmt.Sprintf("provenance %d", i), tree...))
	}
	return append(scenarios, loadCase("provenance is a folder", append(processPlugin("p", "kit"), folder("p/.attn-source.json"))...))
}

const moduleManifest = "name = \"status\"\ntitle = \"Status\"\n\n[screen.status]\nscript = \"status.luau\"\nplace = \"tile\"\n"
const moduleScreen = "return { render = function() end }\n"
const skillBody = "---\nname: deploy\ndescription: Deploy\n---\n"

func declarativeScenarios() []scenario {
	bundle := declared + "skills = [\"skills\", \"more\"]\n[[modules]]\nname = \" status \"\npath = \" mod \"\n"
	good := func(more ...pluginNode) []pluginNode {
		return append([]pluginNode{
			textFile("p/attn-plugin.toml", bundle),
			textFile("p/mod/module.toml", moduleManifest),
			textFile("p/mod/status.luau", moduleScreen),
			program("p/mod/bin/go", "#!/bin/sh\n"),
			textFile("p/mod/.hidden", "h"),
			textFile("p/mod/.cache/x", "h"),
			textFile("p/mod/notes~", "h"),
			textFile("p/skills/deploy/SKILL.md", skillBody),
			textFile("p/skills/deploy/.draft/x", "h"),
			textFile("p/skills/notes.txt", "n"),
			folder("p/skills/empty"),
			textFile("p/skills/.hidden/SKILL.md", skillBody),
			textFile("p/more/alpha/SKILL.md", skillBody),
			textFile("outside/secret", "s"),
		}, more...)
	}
	of := func(name string, tree []pluginNode) scenario {
		return scenario{Name: name, Tree: tree, Steps: []step{
			{"op": "load", "path": "p/attn-plugin.toml"},
			{"op": "module", "path": "p/attn-plugin.toml", "name": "status"},
			{"op": "module", "path": "p/attn-plugin.toml", "name": "none"},
			{"op": "skills", "path": "p/attn-plugin.toml"},
		}}
	}
	return []scenario{
		of("bundle", good()),
		of("module file link inside", good(symlinkTo("p/mod/alias.luau", "status.luau"))),
		of("module file link outside", good(symlinkTo("p/mod/alias", "../../outside/secret"))),
		of("module file link dangling", good(symlinkTo("p/mod/alias", "gone"))),
		of("module folder link", good(symlinkTo("p/mod/linked", "bin"))),
		of("module manifest link outside", []pluginNode{textFile("p/attn-plugin.toml", bundle), textFile("m.toml", moduleManifest), symlinkTo("p/mod/module.toml", "../../m.toml")}),
		of("module manifest folder", []pluginNode{textFile("p/attn-plugin.toml", bundle), folder("p/mod/module.toml")}),
		of("module too large", good(pluginNode{Path: "p/mod/big", Content: "a", Times: 4<<20 + 1, Mode: 0o644})),
		of("module refused", good(textFile("p/mod/module.toml", "name = \"other\"\n"))),
		of("skill link", good(symlinkTo("p/skills/deploy/alias", "SKILL.md"))),
		of("skill link outside", good(symlinkTo("p/skills/deploy/alias", "../../../outside/secret"))),
		of("skill folder link outside", good(symlinkTo("p/skills/away", "../../outside"))),
		of("skill file is folder", good(folder("p/skills/x/SKILL.md"))),
		of("skill reserved", good(textFile("p/skills/attn/SKILL.md", skillBody))),
		of("skill reserved workflow", good(textFile("p/skills/attn-workflow/SKILL.md", skillBody))),
		of("skill twice", good(textFile("p/more/deploy/SKILL.md", skillBody))),
		of("skill name", good(textFile("p/skills/a\\b/SKILL.md", skillBody))),
	}
}

func discoveryScenarios() []scenario {
	tree := []pluginNode{}
	tree = append(tree, processPlugin("installed/zeta", "alpha")...)
	tree = append(tree, processPlugin("installed/beta", "beta")...)
	tree = append(tree, processPlugin("installed/.gamma.install-1", "gamma")...)
	tree = append(tree, processPlugin("elsewhere/linked", "linked")...)
	tree = append(tree,
		textFile("elsewhere/linked/.attn-source.json", `{"source":"/s","kind":"path"}`),
		symlinkTo("installed/linked", "../elsewhere/linked"),
		symlinkTo("installed/dangling", "$ROOT/gone"),
		symlinkTo("installed/tofile", "$ROOT/elsewhere/linked/index.ts"),
		folder("installed/nomanifest"),
		textFile("installed/broken/attn-plugin.toml", "name = 1\n"),
		textFile("installed/entry/attn-plugin.toml", processManifest("entry")),
		textFile("installed/afile", "x"),
	)
	steps := []step{
		{"op": "discover", "dir": "installed"},
		{"op": "discover", "dir": "gone"},
		{"op": "discover", "dir": ""},
		{"op": "discover", "dir": "installed/afile"},
		{"op": "reload", "name": "linked", "skip": "yes"},
		{"op": "reload", "name": "zeta", "skip": "yes"},
	}
	for _, name := range []string{"nomanifest", "gone", "dangling", "tofile", "broken", ".x", "a/b", "  "} {
		steps = append(steps, step{"op": "reload", "name": name})
	}
	steps = append(steps,
		step{"op": "reload", "name": " beta ", "skip": "yes"},
		step{"op": "update", "name": "linked"},
		step{"op": "update", "name": "beta"},
		step{"op": "remove", "name": "linked"},
		step{"op": "remove", "name": "beta"},
		step{"op": "remove", "name": "beta"},
		step{"op": "remove", "name": ".."},
		step{"op": "tree", "dir": "elsewhere"},
	)
	return []scenario{{Name: "discover", Tree: tree, Steps: steps}}
}

const fakeBun = `#!/bin/sh
echo "bun $* in $PWD" >> "$ROOT/log"
if [ -f fail-install ]; then echo "  error: no such package  " >&2; exit 3; fi
if [ -f fail-quietly ]; then exit 4; fi
`

const fakeGit = `#!/bin/sh
echo "git $1" >> "$ROOT/log"
if [ "$1" = clone ]; then
  case "$4" in
    *fail*) echo "fatal: unable to access '$4': $4 SECRET q=TOK frag user:SECRET token"; exit 128;;
    *quiet*) exit 7;;
  esac
  cp -R "$ROOT/remote" "$5"
  mkdir -p "$5/.git" && echo ref > "$5/.git/HEAD"
  case "$4" in *nohead*) touch "$5/.git/nohead";; esac
  exit 0
fi
if [ -f "$2/.git/nohead" ]; then echo nope >&2; exit 128; fi
echo "  0123abc  "
`

func installScenarios() []scenario {
	with := func(more ...[]pluginNode) []pluginNode {
		tree := []pluginNode{program("bin/bun", fakeBun), program("bin/git", fakeGit)}
		for _, nodes := range more {
			tree = append(tree, nodes...)
		}
		return tree
	}
	source := func(dir, name string) []pluginNode {
		return append(processPlugin(dir, name),
			textFile(dir+"/lib/a.txt", "a"), program(dir+"/lib/run", "#!/bin/sh\n"), textFile(dir+"/.git/config", "c"), folder(dir+"/empty"), textFile(dir+"/.env", "e"))
	}
	one := func(nodes ...pluginNode) []pluginNode { return nodes }
	installed, log := step{"op": "tree", "dir": "installed"}, step{"op": "log"}
	install := func(source string) step { return step{"op": "install", "source": source} }
	linking := func(source string) step { return step{"op": "link", "source": source} }
	op := func(name string) step { return step{"op": name} }
	on := func(name, plugin string) step { return step{"op": name, "name": plugin} }
	change := func(path, content string) step { return step{"op": "write", "path": path, "content": content} }
	scenarios := []scenario{
		{Name: "from a folder, replaced, committed", Tree: with(source("src", "kit")), Steps: []step{
			install("src"), installed, op("commit"), op("discard"),
			change("src/index.ts", "// two\n"),
			install("src"), installed, on("pending", "kit"), install("src"), on("remove", "kit"),
			op("commit"), installed, op("discard"), installed,
			on("update", "kit"), op("rollback"), installed,
			on("reload", "kit"), on("remove", "kit"), installed, {"op": "tree", "dir": "src"}, log,
		}},
		{Name: "rolled back", Tree: with(source("src", "kit")), Steps: []step{
			install("src"), op("rollback"), installed, install("src"), op("commit"), op("discard"),
			change("src/index.ts", "// two\n"), install("src"), op("rollback"), installed,
		}},
		{Name: "recovery", Tree: with(
			processPlugin("installed/.kit.replacing", "kit"), processPlugin("installed/kit", "half"),
			processPlugin("installed/.old.replaced", "old"), processPlugin("installed/.other.replacing", "other"),
			one(folder("installed/..replacing"), folder("installed/.x.install-1"), folder("installed/.replacing")),
		), Steps: []step{on("pending", "kit"), on("remove", "kit"), on("reload", "kit"), op("recover"), installed, op("recover")}},
		{Name: "linked", Tree: with(source("src", "kit")), Steps: []step{
			linking("src"), installed, on("update", "kit"), on("reload", "kit"),
			linking("src"), op("commit"), op("discard"), installed, on("remove", "kit"), installed, {"op": "tree", "dir": "src"},
			linking("gone"), log,
		}},
		{Name: "link from inside", Tree: with(source("installed/src", "kit")), Steps: []step{linking("installed/src")}},
		{Name: "no recorded source", Tree: with(source("installed/kit", "kit")), Steps: []step{on("update", "kit")}},
		{Name: "another plugin's folder", Tree: with(source("installed/kit", "other")), Steps: []step{on("reload", "kit"), on("update", "kit")}},
		{Name: "source renamed", Tree: with(source("src", "kit")), Steps: []step{
			install("src"), change("src/attn-plugin.toml", processManifest("renamed")), on("update", "kit"), installed,
		}},
		{Name: "bun fails", Tree: with(source("src", "kit"), one(textFile("src/fail-install", ""))), Steps: []step{install("src"), installed, linking("src"), installed}},
		{Name: "bun fails quietly", Tree: with(source("src", "kit"), one(textFile("src/fail-quietly", ""))), Steps: []step{install("src"), installed}},
		{Name: "reload runs bun", Tree: with(source("installed/kit", "kit"), one(textFile("installed/kit/fail-install", ""))), Steps: []step{on("reload", "kit"), {"op": "reload", "name": "kit", "skip": "yes"}, log}},
		{Name: "no process runs no bun", Tree: with(one(textFile("src/attn-plugin.toml", declared+"skills = [\"s\"]\n"), textFile("src/s/x/SKILL.md", skillBody), textFile("src/fail-install", ""))), Steps: []step{install("src"), on("reload", "kit"), installed, log}},
		{Name: "symlink in source", Tree: with(source("src", "kit"), one(symlinkTo("src/lib/alias", "a.txt"))), Steps: []step{install("src"), installed}},
		{Name: "source is a link", Tree: with(source("src", "kit"), one(symlinkTo("alias", "src"))), Steps: []step{install("alias"), installed}},
		{Name: "source refusals", Tree: with(source("src", "a/b"), source("dot", ".dot"), one(folder("none"))), Steps: []step{
			install("  "), install("src"), install("dot"), install("none"), install("gone"), install("gone.tar.gz"), linking("src"), linking("none"), installed,
		}},
		{Name: "plugin folder is a file", Tree: with(source("src", "kit"), one(textFile("installed", "x"))), Steps: []step{install("src")}},
		{Name: "target is a file", Tree: with(source("src", "kit"), one(textFile("installed/kit", "x"))), Steps: []step{install("src"), installed, op("rollback"), installed}},
		{Name: "git cancelled", Tree: with(source("remote", "kit")), Steps: []step{{"op": "install", "source": "https://example.com/repo", "cancelled": "yes"}, installed, log}},
		{Name: "git quiet failure", Tree: with(source("remote", "kit")), Steps: []step{install("https://example.com/quiet"), installed}},
		{Name: "git no head", Tree: with(source("remote", "kit")), Steps: []step{install("https://example.com/nohead")}},
		{Name: "git without a manifest", Tree: with(one(folder("remote"))), Steps: []step{install("https://example.com/repo")}},
	}
	for _, address := range []string{
		"https://example.com/repo.git", "https://token@example.com/repo.git", "https://user:SECRET@example.com/repo.git?q=TOK#frag",
		"ssh://git@example.com/repo.git", "ssh://git:SECRET@example.com/repo.git", "git@github.com:me/repo.git", "git://example.com/repo.git#frag",
		"http://us%3Aer@example.com:8080/a%20b?q=TOK", "HTTPS://Token@Example.com/Repo",
	} {
		failing := address + "/fail"
		if strings.Contains(address, "?") {
			failing = address + "-fail"
		}
		scenarios = append(scenarios,
			scenario{Name: "git " + address, Tree: with(source("remote", "kit")), Steps: []step{install(address), installed, on("update", "kit")}},
			scenario{Name: "git failing " + address, Tree: with(source("remote", "kit")), Steps: []step{install(failing)}})
	}
	return scenarios
}

type tarEntry struct {
	name string
	kind byte
	mode int64
	body string
}

func pluginTarred(entries ...tarEntry) []byte {
	var out bytes.Buffer
	writer := tar.NewWriter(&out)
	for _, e := range entries {
		header := &tar.Header{Name: e.name, Typeflag: e.kind, Mode: e.mode}
		switch e.kind {
		case tar.TypeReg:
			header.Size = int64(len(e.body))
		case tar.TypeSymlink, tar.TypeLink:
			header.Linkname = "index.ts"
		case tar.TypeXGlobalHeader:
			header = &tar.Header{Typeflag: e.kind, PAXRecords: map[string]string{"comment": "c"}}
		}
		if err := writer.WriteHeader(header); err != nil {
			panic(err)
		}
		if header.Size > 0 {
			if _, err := writer.Write([]byte(e.body)); err != nil {
				panic(err)
			}
		}
	}
	if err := writer.Close(); err != nil {
		panic(err)
	}
	return out.Bytes()
}

func gzipped(body []byte) []byte {
	var out bytes.Buffer
	writer, err := gzip.NewWriterLevel(&out, gzip.BestCompression)
	if err != nil {
		panic(err)
	}
	if _, err := writer.Write(body); err != nil {
		panic(err)
	}
	if err := writer.Close(); err != nil {
		panic(err)
	}
	return out.Bytes()
}

func regular(name, body string) tarEntry {
	return tarEntry{name: name, kind: tar.TypeReg, mode: 0o644, body: body}
}
func special(name string, kind byte) tarEntry { return tarEntry{name: name, kind: kind, mode: 0o644} }

func signSum(header []byte) {
	sum := 0
	for i, b := range header {
		if i >= 148 && i < 156 {
			b = ' '
		}
		sum += int(int8(b))
	}
	copy(header[148:156], fmt.Sprintf("%06o\x00 ", sum))
}

func archiveScenarios() []scenario {
	manifest := regular("attn-plugin.toml", processManifest("kit"))
	index := regular("index.ts", "// entry\n")
	under := func(dir string, e tarEntry) tarEntry { e.name = dir + e.name; return e }
	long := strings.Repeat("long-folder-name/", 9) + "file.txt"
	cut := pluginTarred(manifest, index, regular("big", strings.Repeat("b", 2000)))
	whole := gzipped(pluginTarred(manifest, index))
	badSum := pluginTarred(manifest, index)
	badSum[0] ^= 1
	wrongCRC := gzipped(pluginTarred(manifest, index))
	wrongCRC[len(wrongCRC)-6] ^= 1
	plain := pluginTarred(manifest, index)
	archives := map[string][]byte{
		"flat": gzipped(pluginTarred(manifest, index, tarEntry{name: "bin/", kind: tar.TypeDir, mode: 0o555},
			tarEntry{name: "tool", kind: tar.TypeReg, mode: 0o4755, body: "#!"}, regular("deep/er/x", "x"), tarEntry{name: "./", kind: tar.TypeDir, mode: 0o755})),
		"one folder":     gzipped(pluginTarred(tarEntry{name: "kit-1.0/", kind: tar.TypeDir, mode: 0o755}, under("kit-1.0/", manifest), under("kit-1.0/", index))),
		"two folders":    gzipped(pluginTarred(under("a/", manifest), under("b/", index))),
		"too deep":       gzipped(pluginTarred(under("a/b/", manifest), under("a/b/", index))),
		"empty tar":      gzipped(pluginTarred()),
		"global header":  gzipped(pluginTarred(tarEntry{kind: tar.TypeXGlobalHeader}, manifest, index)),
		"long name":      gzipped(pluginTarred(manifest, index, regular(long, "long"))),
		"absolute":       gzipped(pluginTarred(manifest, regular("/etc/x", "x"))),
		"leaves":         gzipped(pluginTarred(manifest, regular("../x", "x"))),
		"leaves later":   gzipped(pluginTarred(manifest, regular("a/../../x", "x"))),
		"returns":        gzipped(pluginTarred(manifest, index, regular("a/../y", "y"))),
		"symlink":        gzipped(pluginTarred(manifest, special("alias", tar.TypeSymlink))),
		"hard link":      gzipped(pluginTarred(manifest, special("alias", tar.TypeLink))),
		"fifo":           gzipped(pluginTarred(manifest, special("pipe", tar.TypeFifo))),
		"device":         gzipped(pluginTarred(manifest, special("null", tar.TypeChar))),
		"twice":          gzipped(pluginTarred(manifest, index, index)),
		"file as folder": gzipped(pluginTarred(manifest, index, regular("index.ts/x", "x"))),
		"nothing":        {},
		"short":          whole[:5],
		"not gzip":       []byte("this is not a gzip stream at all"),
		"cut stream":     whole[:len(whole)/2],
		"not tar":        gzipped(bytes.Repeat([]byte("x"), 1024)),
		"short tar":      gzipped([]byte("short")),
		"cut entry":      gzipped(cut[:len(cut)-2000]),
		"no trailer":     gzipped(plain[:2048]),
		"bad header sum": gzipped(badSum),
		"wrong checksum": wrongCRC,
		"two members":    append(gzipped(plain[:1024]), gzipped(plain[1024:])...),
		"trailing bytes": append(gzipped(plain), []byte("junk")...),
	}
	signed := pluginTarred(manifest, index)
	signed[265] = 0xff
	signSum(signed[:512])
	archives["signed header sum"] = gzipped(signed)
	archives["path too long"] = gzipped(pluginTarred(manifest, regular(strings.Repeat(strings.Repeat("p", 200)+"/", 21)+"x", "x")))
	names := make([]string, 0, len(archives))
	for name := range archives {
		names = append(names, name)
	}
	slices.Sort(names)
	scenarios := []scenario{}
	for i, name := range names {
		at := "a.tar.gz"
		if i%2 == 1 {
			at = "a.TGZ"
		}
		tree := []pluginNode{program("bin/bun", fakeBun), binary(at, archives[name])}
		scenarios = append(scenarios, scenario{Name: "archive " + name, Tree: tree, Steps: []step{{"op": "install", "source": at}, {"op": "tree", "dir": "installed"}}})
	}
	return scenarios
}

func TestPluginManifestsForRust(t *testing.T) {
	scenarios := append(pluginManifestScenarios(), provenanceScenarios()...)
	scenarios = append(scenarios, declarativeScenarios()...)
	for i := range scenarios {
		runScenario(t, &scenarios[i])
	}
	matches(t, pluginValues+"manifests.json", scenarios)
}

func TestPluginInstallsForRust(t *testing.T) {
	scenarios := append(discoveryScenarios(), installScenarios()...)
	scenarios = append(scenarios, archiveScenarios()...)
	for i := range scenarios {
		runScenario(t, &scenarios[i])
	}
	git := map[string]bool{}
	for _, address := range []string{
		"", "repo", "/abs/repo", "git@host", "git@host:repo", "https://host/repo", "http://host", "ssh://host/r", "git://host/r",
		"file:///r", "ftp://host/r", "https:///r", "https://[bad", "HTTPS://HOST/r", "host:repo", "./a.tar.gz",
	} {
		git[address] = plugins.IsGitSource(address)
	}
	valid := map[string]bool{}
	for _, name := range []string{"", ".", "..", "a", "a b", "a/b", "a\\b", ".a", "a.", "-", "ü"} {
		valid[name] = plugins.ValidInstallName(name)
	}
	matches(t, pluginValues+"installs.json", map[string]any{"scenarios": scenarios, "git": git, "names": valid})
}
