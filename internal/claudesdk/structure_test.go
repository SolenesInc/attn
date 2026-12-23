package claudesdk_test

import (
	"bufio"
	"bytes"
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
	"github.com/victorarias/attn/internal/sdkparity/corpus"
)

const repoRoot = "../.."

// portDirs hold the port's files: the core, its query driver and the parity driver.
var portDirs = []string{"internal/claudesdk", "internal/sdkparity/portdriver"}

// TestEveryFileHasOneFamily: families.txt names each of the port's files once, under a family the manifest knows, so
// two families never edit one file.
func TestEveryFileHasOneFamily(t *testing.T) {
	data, err := os.ReadFile("families.txt")
	if err != nil {
		t.Fatal(err)
	}
	listed := map[string]string{}
	lines := bufio.NewScanner(bytes.NewReader(data))
	for n := 1; lines.Scan(); n++ {
		fields := strings.Fields(lines.Text())
		if len(fields) == 0 {
			continue
		}
		if len(fields) != 2 {
			t.Errorf("families.txt:%d: want \"<file> <family>\", got %q", n, lines.Text())
			continue
		}
		if _, twice := listed[fields[0]]; twice {
			t.Errorf("families.txt:%d: %s is listed twice", n, fields[0])
		}
		if !slices.Contains(sdkparity.Families, fields[1]) {
			t.Errorf("families.txt:%d: %s is not a family", n, fields[1])
		}
		listed[fields[0]] = fields[1]
	}
	files := portFiles(t)
	for _, f := range files {
		if _, ok := listed[f]; !ok {
			t.Errorf("%s has no family in families.txt", f)
		}
	}
	for f := range listed {
		if !slices.Contains(files, f) {
			t.Errorf("families.txt lists %s, which does not exist", f)
		}
	}
}

func portFiles(t *testing.T) []string {
	t.Helper()
	var files []string
	for _, dir := range portDirs {
		err := filepath.WalkDir(filepath.Join(repoRoot, dir), func(p string, d fs.DirEntry, err error) error {
			if err != nil || d.IsDir() || !strings.HasSuffix(p, ".go") || strings.HasSuffix(p, "_test.go") {
				return err
			}
			rel, err := filepath.Rel(repoRoot, p)
			files = append(files, filepath.ToSlash(rel))
			return err
		})
		if err != nil {
			t.Fatal(err)
		}
	}
	return files
}

// coreForbidden are the imports through which the core could do I/O, read a clock or draw a random number.
var coreForbidden = []string{"os", "os/exec", "os/signal", "net", "net/http", "math/rand", "math/rand/v2", "crypto/rand", "log", "sync", "runtime", "io/fs", "path/filepath"}

// coreForbiddenCalls are the functions of allowed imports that would do the same.
var coreForbiddenCalls = map[string][]string{
	"time":    {"Now", "Since", "Until", "Sleep", "After", "AfterFunc", "NewTimer", "NewTicker", "Tick"},
	"io":      {"ReadAll", "Copy", "CopyN", "ReadFull", "WriteString", "Pipe"},
	"syscall": {"Kill", "Exec", "ForkExec", "Getpid", "Open", "Read", "Write"},
	"fmt":     {"Print", "Printf", "Println", "Scan", "Scanf", "Scanln", "Fprint", "Fprintf", "Fprintln"},
}

// TestCoreImportsNoIO: the contract core does no I/O, reads no clock, draws no random number and starts no goroutine,
// so a step depends only on the state and the event.
func TestCoreImportsNoIO(t *testing.T) {
	fset := token.NewFileSet()
	matches, err := filepath.Glob("*.go")
	if err != nil {
		t.Fatal(err)
	}
	for _, path := range matches {
		if strings.HasSuffix(path, "_test.go") {
			continue
		}
		f, err := parser.ParseFile(fset, path, nil, 0)
		if err != nil {
			t.Fatal(err)
		}
		local := map[string]string{}
		for _, imp := range f.Imports {
			p, _ := strconv.Unquote(imp.Path.Value)
			if slices.Contains(coreForbidden, p) {
				t.Errorf("%s imports %s", fset.Position(imp.Pos()), p)
			}
			name := p[strings.LastIndex(p, "/")+1:]
			if imp.Name != nil {
				name = imp.Name.Name
			}
			local[name] = p
		}
		ast.Inspect(f, func(n ast.Node) bool {
			switch n := n.(type) {
			case *ast.GoStmt:
				t.Errorf("%s starts a goroutine", fset.Position(n.Pos()))
			case *ast.SelectorExpr:
				if pkg, ok := n.X.(*ast.Ident); ok && slices.Contains(coreForbiddenCalls[local[pkg.Name]], n.Sel.Name) {
					t.Errorf("%s uses %s.%s", fset.Position(n.Pos()), local[pkg.Name], n.Sel.Name)
				}
			}
			return true
		})
	}
}

// TestEveryPortedRowNamesAGoIdentifier: each ported row names the Go identifier that ports it, and the identifier
// exists, so a reader goes from a manifest row to its code.
func TestEveryPortedRowNamesAGoIdentifier(t *testing.T) {
	names := goIdentifiers(t, map[string]string{"claudesdk": "internal/claudesdk", "query": "internal/claudesdk/query", "transcripts": "internal/claudesdk/transcripts"})
	for id, l := range classification(t).Rows {
		if l.Status != sdkparity.Ported {
			continue
		}
		if !names[l.Detail] {
			t.Errorf("%s:%d: %s is ported by %s, which the port does not declare", l.Family, l.Line, id, l.Detail)
		}
	}
}

// goIdentifiers is every top-level name, method and struct field of each package, as pkg.Name, pkg.Type.Method and
// pkg.Type.Field.
func goIdentifiers(t *testing.T, packages map[string]string) map[string]bool {
	t.Helper()
	names := map[string]bool{}
	fset := token.NewFileSet()
	for pkg, dir := range packages {
		matches, err := filepath.Glob(filepath.Join(repoRoot, dir, "*.go"))
		if err != nil {
			t.Fatal(err)
		}
		for _, path := range matches {
			if strings.HasSuffix(path, "_test.go") {
				continue
			}
			f, err := parser.ParseFile(fset, path, nil, 0)
			if err != nil {
				t.Fatal(err)
			}
			for _, decl := range f.Decls {
				switch d := decl.(type) {
				case *ast.FuncDecl:
					if d.Recv == nil {
						names[pkg+"."+d.Name.Name] = true
						continue
					}
					recv := d.Recv.List[0].Type
					if star, ok := recv.(*ast.StarExpr); ok {
						recv = star.X
					}
					if ident, ok := recv.(*ast.Ident); ok {
						names[pkg+"."+ident.Name+"."+d.Name.Name] = true
					}
				case *ast.GenDecl:
					for _, spec := range d.Specs {
						switch s := spec.(type) {
						case *ast.TypeSpec:
							names[pkg+"."+s.Name.Name] = true
							if st, ok := s.Type.(*ast.StructType); ok {
								for _, field := range st.Fields.List {
									for _, n := range field.Names {
										names[pkg+"."+s.Name.Name+"."+n.Name] = true
									}
								}
							}
						case *ast.ValueSpec:
							for _, n := range s.Names {
								names[pkg+"."+n.Name] = true
							}
						}
					}
				}
			}
		}
	}
	return names
}

// TestEveryPortedWireRowIsExercised: a ported row that a recording can show is shown by a recording in force, so
// some replay proves it.
func TestEveryPortedWireRowIsExercised(t *testing.T) {
	m, err := corpus.Manifest()
	if err != nil {
		t.Fatal(err)
	}
	exercised := map[string]bool{}
	for _, e := range corpus.InForce(t) {
		for _, id := range m.Exercised(e.Scenario, *e.Recording) {
			exercised[id] = true
		}
	}
	for id, l := range classification(t).Rows {
		if l.Status == sdkparity.Ported && sdkparity.Exercisable(id) && !exercised[id] {
			t.Errorf("%s:%d: %s is ported, but no scenario in force exercises it", l.Family, l.Line, id)
		}
	}
}

func classification(t *testing.T) sdkparity.Classification {
	t.Helper()
	m, err := corpus.Manifest()
	if err != nil {
		t.Fatal(err)
	}
	files, err := corpus.ClassificationFiles()
	if err != nil {
		t.Fatal(err)
	}
	return sdkparity.Classify(m, files)
}
