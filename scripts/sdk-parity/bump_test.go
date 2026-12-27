package main

import (
	"bytes"
	"encoding/json"
	"go/ast"
	"go/parser"
	"go/token"
	"io/fs"
	"os"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/sdkparity"
)

func TestABumpKeepsARecordingOnlyWhileItsNormalizedChannelsAreUnchanged(t *testing.T) {
	const scenario = "turns/one-word-reply"
	committed, err := committedRecording(scenario)
	if err != nil {
		t.Fatal(err)
	}
	sdk := committed.Meta.SDK
	for name, c := range map[string]struct {
		fresh    func(r sdkparity.Recording) sdkparity.Recording
		changed  []sdkparity.Channel
		identity bool
	}{
		"new raw ids and times": {
			fresh: func(r sdkparity.Recording) sdkparity.Recording {
				r.Meta.DurationMS += 40
				for i := range r.Wire {
					r.Wire[i].T += 3.5
				}
				return remap(t, r, func(s string) string { return strings.ReplaceAll(s, "msg_", "msg_0") })
			},
		},
		"a different reply": {
			fresh: func(r sdkparity.Recording) sdkparity.Recording {
				return remap(t, r, func(s string) string { return strings.ReplaceAll(s, `"result":"`, `"result":"x`) })
			},
			changed: []sdkparity.Channel{sdkparity.ChannelStdout, sdkparity.ChannelYielded},
		},
		"the next SDK release": {
			fresh: func(r sdkparity.Recording) sdkparity.Recording {
				r.Meta.SDK = "0.3.999"
				return remap(t, r, func(s string) string {
					return strings.ReplaceAll(s, "CLAUDE_AGENT_SDK_VERSION="+sdk, "CLAUDE_AGENT_SDK_VERSION=0.3.999")
				})
			},
			changed: []sdkparity.Channel{"meta", sdkparity.ChannelEnv},
		},
		"an SDK that names its client app": {
			fresh: func(r sdkparity.Recording) sdkparity.Recording {
				r.Meta.SDK = "0.3.999"
				r = remap(t, r, func(s string) string {
					return strings.ReplaceAll(s, "CLAUDE_AGENT_SDK_VERSION="+sdk, "CLAUDE_AGENT_SDK_VERSION=0.3.999")
				})
				r.Spawns[0].Env = append(slices.Clone(r.Spawns[0].Env), "+CLAUDE_AGENT_SDK_CLIENT_APP=attn")
				return r
			},
			changed:  []sdkparity.Channel{"meta", sdkparity.ChannelEnv},
			identity: true,
		},
	} {
		t.Run(name, func(t *testing.T) {
			dir := t.TempDir()
			committedDir, freshDir := filepath.Join(dir, "committed"), filepath.Join(dir, "fresh")
			if err := committed.Write(committedDir); err != nil {
				t.Fatal(err)
			}
			before := readTree(t, committedDir)
			fresh := c.fresh(committed)
			if err := fresh.Write(freshDir); err != nil {
				t.Fatal(err)
			}
			outcome, err := settleRecording(committedDir, freshDir)
			if err != nil {
				t.Fatal(err)
			}
			slices.Sort(outcome.changed)
			slices.Sort(c.changed)
			if !slices.Equal(outcome.changed, c.changed) {
				t.Fatalf("the bump saw %v change, want %v", outcome.changed, c.changed)
			}
			if got := len(outcome.identity) > 0; got != c.identity {
				t.Fatalf("the bump reported identity differences %v, want some: %v", outcome.identity, c.identity)
			}
			after := readTree(t, committedDir)
			want := before
			if len(c.changed) > 0 {
				want = readTree(t, freshDir)
			}
			if !equalTrees(after, want) {
				t.Fatalf("the committed recording holds %d files that are not what the bump should leave (kept: %v)", len(after), len(c.changed) == 0)
			}
		})
	}
}

func TestABumpMovesThePortsConstantsWithThePin(t *testing.T) {
	want := pin{SDK: "0.3.400", CLI: "2.1.400", Floor: "2.1.390"}
	declared := map[string]func(*testing.T, []byte) pin{
		"internal/claudesdk/version.go":                 declaredPin,
		"rust/attn-claude-sdk/src/claudesdk/version.rs": declaredRustPin,
	}
	for _, constants := range portVersions {
		t.Run(constants.file, func(t *testing.T) {
			src, err := os.ReadFile(filepath.Join(repoRoot(), filepath.FromSlash(constants.file)))
			if err != nil {
				t.Fatal(err)
			}
			out, err := constants.moveTo(src, want)
			if err != nil {
				t.Fatal(err)
			}
			if got := declared[constants.file](t, out); got != want {
				t.Fatalf("it declares %+v after the bump, want %+v", got, want)
			}
			if _, err := constants.moveTo([]byte("a file without the constants\n"), want); err == nil {
				t.Fatal("a file without the pin's constants was rewritten without an error")
			}
		})
	}
}

func declaredRustPin(t *testing.T, src []byte) pin {
	t.Helper()
	values := map[string]string{}
	for line := range strings.Lines(string(src)) {
		name, value, ok := strings.Cut(strings.TrimRight(strings.TrimSpace(line), ",;"), " \"")
		if ok {
			values[strings.TrimRight(name, ":= ")] = strings.TrimSuffix(value, "\"")
		}
	}
	return pin{SDK: values["sdk"], CLI: values["cli"], Floor: values["pub const FLOOR: &str"]}
}

func remap(t *testing.T, r sdkparity.Recording, f func(string) string) sdkparity.Recording {
	t.Helper()
	data, err := json.Marshal(r)
	if err != nil {
		t.Fatal(err)
	}
	var out sdkparity.Recording
	if err := json.Unmarshal([]byte(f(string(data))), &out); err != nil {
		t.Fatal(err)
	}
	return out
}

func readTree(t *testing.T, dir string) map[string][]byte {
	t.Helper()
	files := map[string][]byte{}
	err := fs.WalkDir(os.DirFS(dir), ".", func(p string, d fs.DirEntry, err error) error {
		if err != nil || d.IsDir() {
			return err
		}
		files[p], err = os.ReadFile(filepath.Join(dir, p))
		return err
	})
	if err != nil {
		t.Fatal(err)
	}
	return files
}

func equalTrees(a, b map[string][]byte) bool {
	if len(a) != len(b) {
		return false
	}
	for p, data := range a {
		if !bytes.Equal(data, b[p]) {
			return false
		}
	}
	return true
}

func declaredPin(t *testing.T, src []byte) pin {
	t.Helper()
	file, err := parser.ParseFile(token.NewFileSet(), "version.go", src, 0)
	if err != nil {
		t.Fatal(err)
	}
	var p pin
	text := func(e ast.Expr) string {
		lit, ok := e.(*ast.BasicLit)
		if !ok {
			t.Fatalf("%T is not a string literal", e)
		}
		s, err := strconv.Unquote(lit.Value)
		if err != nil {
			t.Fatal(err)
		}
		return s
	}
	ast.Inspect(file, func(n ast.Node) bool {
		spec, ok := n.(*ast.ValueSpec)
		if !ok || len(spec.Values) != 1 {
			return true
		}
		switch spec.Names[0].Name {
		case "Floor":
			p.Floor = text(spec.Values[0])
		case "Pinned":
			for _, elt := range spec.Values[0].(*ast.CompositeLit).Elts {
				kv := elt.(*ast.KeyValueExpr)
				switch kv.Key.(*ast.Ident).Name {
				case "SDK":
					p.SDK = text(kv.Value)
				case "CLI":
					p.CLI = text(kv.Value)
				}
			}
		}
		return true
	})
	return p
}
