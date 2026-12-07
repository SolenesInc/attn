package main

import (
	"fmt"
	"go/ast"
	"go/parser"
	"go/token"
	"os"
	"path/filepath"
	"sort"
	"strings"
)

const daemonDir = "internal/daemon"

var allowedStdio = map[string]string{
	"internal/daemon/daemon.go (*Daemon).awaitRunningDaemonExit": "startup takeover prints before the daemon loop runs and also calls d.logf",
}

var broadcastHubMethods = map[string]bool{
	"Broadcast":                        true,
	"BroadcastValue":                   true,
	"SendArrangementToMatchingClients": true,
}

func main() {
	violations, err := daemonViolations()
	if err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(1)
	}
	if len(violations) > 0 {
		fmt.Fprintf(os.Stderr, "daemonlint violations in %s:\n%s\n", daemonDir, strings.Join(violations, "\n"))
		os.Exit(1)
	}
}

func daemonViolations() ([]string, error) {
	paths, err := filepath.Glob(filepath.Join(daemonDir, "*.go"))
	if err != nil {
		return nil, err
	}
	if len(paths) == 0 {
		return nil, fmt.Errorf("no Go files in %s; run from the repository root", daemonDir)
	}
	fset := token.NewFileSet()
	var violations []string
	usedStdio := map[string]bool{}
	for _, path := range paths {
		if strings.HasSuffix(path, "_test.go") {
			continue
		}
		file, err := parser.ParseFile(fset, path, nil, 0)
		if err != nil {
			return nil, fmt.Errorf("parse %s: %w", path, err)
		}
		slashPath := filepath.ToSlash(path)
		for _, decl := range file.Decls {
			fn, ok := decl.(*ast.FuncDecl)
			if !ok || fn.Body == nil {
				continue
			}
			name := funcDeclName(fn)
			bareName := fn.Name.Name
			key := slashPath + " " + name
			inProjection := strings.HasPrefix(bareName, "project") || bareName == "buildWireProjections" || bareName == "broadcastMessage"
			ast.Inspect(fn.Body, func(node ast.Node) bool {
				switch node := node.(type) {
				case *ast.SelectorExpr:
					if isPkgIdent(node.X, "os") && (node.Sel.Name == "Stderr" || node.Sel.Name == "Stdout") {
						if allowedStdio[key] != "" {
							usedStdio[key] = true
						} else {
							violations = append(violations, fmt.Sprintf("%s in %s: uses os.%s; daemon background stdio is lost, use d.logf or LogFunc", fset.Position(node.Pos()), name, node.Sel.Name))
						}
					}
				case *ast.CallExpr:
					sel, ok := node.Fun.(*ast.SelectorExpr)
					if !ok {
						return true
					}
					if isStdioLogCall(sel) {
						if allowedStdio[key] != "" {
							usedStdio[key] = true
						} else {
							violations = append(violations, fmt.Sprintf("%s in %s: prints to stdio; daemon background stderr is lost, use d.logf or LogFunc", fset.Position(node.Pos()), name))
						}
					}
					if !inProjection && isWireBroadcastCall(sel) {
						violations = append(violations, fmt.Sprintf("%s in %s: broadcasts wire traffic outside a project* function; publish a bus fact and broadcast from a projection", fset.Position(node.Pos()), name))
					}
				}
				return true
			})
		}
	}
	for key := range allowedStdio {
		if !usedStdio[key] {
			violations = append(violations, key+": stdio allowance matches nothing; remove it")
		}
	}
	sort.Strings(violations)
	return violations, nil
}

func isStdioLogCall(sel *ast.SelectorExpr) bool {
	if isPkgIdent(sel.X, "fmt") && strings.HasPrefix(sel.Sel.Name, "Print") {
		return true
	}
	if isPkgIdent(sel.X, "log") {
		for _, prefix := range []string{"Print", "Fatal", "Panic"} {
			if strings.HasPrefix(sel.Sel.Name, prefix) {
				return true
			}
		}
	}
	return false
}

func isWireBroadcastCall(sel *ast.SelectorExpr) bool {
	if sel.Sel.Name == "broadcastMessage" {
		return true
	}
	if !broadcastHubMethods[sel.Sel.Name] {
		return false
	}
	owner, ok := sel.X.(*ast.SelectorExpr)
	return ok && owner.Sel.Name == "wsHub"
}

func isPkgIdent(expr ast.Expr, name string) bool {
	ident, ok := expr.(*ast.Ident)
	return ok && ident.Name == name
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
