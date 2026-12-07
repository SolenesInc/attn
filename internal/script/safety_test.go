package script

import (
	"go/ast"
	"go/parser"
	"go/token"
	"os"
	"path/filepath"
	"regexp"
	"strings"
	"testing"
)

var quickjsModLine = regexp.MustCompile(`(?m)^\s*github\.com/buke/quickjs-go\s+(\S+)`)

func TestHeapLayoutVersionMatchesGoMod(t *testing.T) {
	data, err := os.ReadFile(filepath.Join("..", "..", "go.mod"))
	if err != nil {
		t.Fatalf("read go.mod: %v", err)
	}
	match := quickjsModLine.FindStringSubmatch(string(data))
	if len(match) < 2 {
		t.Fatal("github.com/buke/quickjs-go missing from go.mod")
	}
	if match[1] != quickjsGoVersion {
		t.Fatalf("go.mod pins quickjs-go %s, but heap.go was verified against %s; re-check JSRuntime's prefix fields before updating quickjsGoVersion", match[1], quickjsGoVersion)
	}
}

func TestContextEvalOnlyRunsConstantCode(t *testing.T) {
	paths, err := filepath.Glob("*.go")
	if err != nil {
		t.Fatal(err)
	}
	fset := token.NewFileSet()
	for _, path := range paths {
		if strings.HasSuffix(path, "_test.go") {
			continue
		}
		file, err := parser.ParseFile(fset, path, nil, 0)
		if err != nil {
			t.Fatalf("parse %s: %v", path, err)
		}
		ast.Inspect(file, func(node ast.Node) bool {
			call, ok := node.(*ast.CallExpr)
			if !ok || len(call.Args) == 0 {
				return true
			}
			sel, ok := call.Fun.(*ast.SelectorExpr)
			if !ok || sel.Sel.Name != "Eval" {
				return true
			}
			switch arg := call.Args[0].(type) {
			case *ast.BasicLit:
				if arg.Kind == token.STRING {
					return true
				}
			case *ast.Ident:
				if arg.Name == "prelude" {
					return true
				}
			}
			t.Errorf("%s passes non-constant source to Eval; run caller script text through the prelude's JS eval so import/export/await cannot escape into an unlimited module runtime", fset.Position(call.Pos()))
			return true
		})
	}
}
