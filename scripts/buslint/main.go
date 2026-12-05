package main

import (
	"fmt"
	"go/ast"
	"go/token"
	"go/types"
	"os"
	"path/filepath"
	"sort"
	"strings"

	"golang.org/x/tools/go/packages"
)

const (
	daemonPkg = "./internal/daemon"
	daemonDir = "internal/daemon"
)

var allowedLoopPublishes = map[string]string{}

func main() {
	violations, err := check()
	if err != nil {
		fmt.Fprintln(os.Stderr, "buslint:", err)
		os.Exit(1)
	}
	if len(violations) > 0 {
		fmt.Fprintf(os.Stderr, "event bus rules broken:\n%s\n", strings.Join(violations, "\n"))
		os.Exit(1)
	}
}

func check() ([]string, error) {
	root, err := os.Getwd()
	if err != nil {
		return nil, err
	}
	cfg := &packages.Config{
		Mode: packages.NeedName | packages.NeedFiles | packages.NeedCompiledGoFiles |
			packages.NeedSyntax | packages.NeedTypes | packages.NeedTypesInfo,
	}
	pkgs, err := packages.Load(cfg, daemonPkg)
	if err != nil {
		return nil, err
	}
	if len(pkgs) == 0 {
		return nil, fmt.Errorf("no package found at %s; run from the repository root", daemonPkg)
	}
	var loadErrors []string
	for _, pkg := range pkgs {
		for _, e := range pkg.Errors {
			loadErrors = append(loadErrors, e.Error())
		}
	}
	if len(loadErrors) > 0 {
		return nil, fmt.Errorf("package does not type-check:\n  %s", strings.Join(loadErrors, "\n  "))
	}

	pkg := pkgs[0]
	publishFns := findPublishFactWrappers(pkg)
	if len(publishFns) == 0 {
		return nil, fmt.Errorf("could not locate (*Daemon).publishFact in %s", daemonPkg)
	}

	var violations []string
	usedLoop := map[string]bool{}
	for _, file := range pkg.Syntax {
		relPath, ok, err := daemonRelPath(root, pkg.Fset, file)
		if err != nil {
			return nil, err
		}
		if !ok || filepath.Base(relPath) == "bus.go" {
			continue
		}
		for _, decl := range file.Decls {
			fn, ok := decl.(*ast.FuncDecl)
			if !ok || fn.Body == nil {
				continue
			}
			name := funcDeclName(fn)
			key := relPath + " " + name
			found := loopPublishViolations(pkg.Fset, pkg.TypesInfo, fn.Body, relPath, name, publishFns)
			if len(found) == 0 {
				continue
			}
			if allowedLoopPublishes[key] != "" {
				usedLoop[key] = true
				continue
			}
			violations = append(violations, found...)
		}
	}
	for key := range allowedLoopPublishes {
		if !usedLoop[key] {
			violations = append(violations, key+": loop-publish allowance names no function that breaks this rule; remove it")
		}
	}
	sort.Strings(violations)
	return violations, nil
}

func daemonRelPath(root string, fset *token.FileSet, file *ast.File) (string, bool, error) {
	filename := fset.Position(file.Pos()).Filename
	relPath, err := filepath.Rel(root, filename)
	if err != nil {
		return "", false, err
	}
	relPath = filepath.ToSlash(relPath)
	base := filepath.Base(relPath)
	if !strings.HasPrefix(relPath, daemonDir+"/") || strings.HasSuffix(base, "_test.go") {
		return "", false, nil
	}
	return relPath, true, nil
}

func findPublishFactWrappers(pkg *packages.Package) map[*types.Func]string {
	var basePublish *types.Func
	for _, file := range pkg.Syntax {
		for _, decl := range file.Decls {
			fn, ok := decl.(*ast.FuncDecl)
			if !ok || fn.Name.Name != "publishFact" || fn.Recv == nil {
				continue
			}
			if obj, ok := pkg.TypesInfo.Defs[fn.Name].(*types.Func); ok {
				basePublish = obj
			}
		}
	}
	if basePublish == nil {
		return nil
	}
	out := map[*types.Func]string{basePublish: "d.publishFact"}
	for _, file := range pkg.Syntax {
		for _, decl := range file.Decls {
			fn, ok := decl.(*ast.FuncDecl)
			if !ok || fn.Body == nil || len(fn.Body.List) != 1 {
				continue
			}
			exprStmt, ok := fn.Body.List[0].(*ast.ExprStmt)
			if !ok {
				continue
			}
			call, ok := exprStmt.X.(*ast.CallExpr)
			if !ok {
				continue
			}
			if calledFunc(pkg.TypesInfo, call) != basePublish {
				continue
			}
			if obj, ok := pkg.TypesInfo.Defs[fn.Name].(*types.Func); ok {
				out[obj] = fn.Name.Name
			}
		}
	}
	return out
}

func loopPublishViolations(fset *token.FileSet, info *types.Info, body *ast.BlockStmt, relPath, fnName string, publishFns map[*types.Func]string) []string {
	var out []string
	var walk func(node ast.Node, loopDepth int)
	walk = func(node ast.Node, loopDepth int) {
		if node == nil {
			return
		}
		ast.Inspect(node, func(n ast.Node) bool {
			if n == nil {
				return false
			}
			switch stmt := n.(type) {
			case *ast.ForStmt:
				walk(stmt.Init, loopDepth)
				walk(stmt.Cond, loopDepth)
				walk(stmt.Post, loopDepth)
				walk(stmt.Body, loopDepth+1)
				return false
			case *ast.RangeStmt:
				walk(stmt.X, loopDepth)
				walk(stmt.Body, loopDepth+1)
				return false
			case *ast.FuncLit:
				walk(stmt.Body, 0)
				return false
			case *ast.CallExpr:
				if loopDepth > 0 {
					if target := calledFunc(info, stmt); target != nil {
						if label, ok := publishFns[target]; ok {
							pos := fset.Position(stmt.Pos())
							out = append(out, fmt.Sprintf(
								"%s:%d in %s: calls %s inside a loop; collect []bus.Event and call d.publishFacts once after the loop",
								relPath, pos.Line, fnName, label,
							))
						}
					}
				}
			}
			return true
		})
	}
	walk(body, 0)
	return out
}

func calledFunc(info *types.Info, call *ast.CallExpr) *types.Func {
	switch fun := call.Fun.(type) {
	case *ast.SelectorExpr:
		if fn, ok := info.Uses[fun.Sel].(*types.Func); ok {
			return fn
		}
	case *ast.Ident:
		if fn, ok := info.Uses[fun].(*types.Func); ok {
			return fn
		}
	}
	return nil
}

func funcDeclName(fn *ast.FuncDecl) string {
	if fn.Recv == nil || len(fn.Recv.List) == 0 {
		return fn.Name.Name
	}
	return "(" + receiverName(fn.Recv.List[0].Type) + ")." + fn.Name.Name
}

func receiverName(expr ast.Expr) string {
	switch expr := expr.(type) {
	case *ast.StarExpr:
		return "*" + receiverName(expr.X)
	case *ast.IndexExpr:
		return receiverName(expr.X)
	case *ast.IndexListExpr:
		return receiverName(expr.X)
	case *ast.Ident:
		return expr.Name
	}
	return "?"
}
