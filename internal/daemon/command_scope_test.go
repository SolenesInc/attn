package daemon_test

import (
	"go/ast"
	"go/parser"
	"go/token"
	"io/fs"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"testing"
)

func protocolCmdConstants(t *testing.T) map[string]string {
	t.Helper()
	fset := token.NewFileSet()
	file, err := parser.ParseFile(fset, filepath.Join("..", "protocol", "constants.go"), nil, 0)
	if err != nil {
		t.Fatalf("parse protocol/constants.go: %v", err)
	}
	out := map[string]string{}
	for _, decl := range file.Decls {
		gd, ok := decl.(*ast.GenDecl)
		if !ok || gd.Tok != token.CONST {
			continue
		}
		for _, spec := range gd.Specs {
			vs, ok := spec.(*ast.ValueSpec)
			if !ok {
				continue
			}
			for i, ident := range vs.Names {
				if !strings.HasPrefix(ident.Name, "Cmd") || i >= len(vs.Values) {
					continue
				}
				lit, ok := vs.Values[i].(*ast.BasicLit)
				if ok && lit.Kind == token.STRING {
					out[ident.Name] = strings.Trim(lit.Value, `"`)
				}
			}
		}
	}
	return out
}

func dispatchedCommandsInFunc(t *testing.T, filename, funcName string, consts map[string]string) []string {
	t.Helper()
	fset := token.NewFileSet()
	file, err := parser.ParseFile(fset, filename, nil, 0)
	if err != nil {
		t.Fatalf("parse %s: %v", filename, err)
	}
	seen := map[string]bool{}
	var out []string
	for _, decl := range file.Decls {
		fn, ok := decl.(*ast.FuncDecl)
		if !ok || fn.Name.Name != funcName || fn.Body == nil {
			continue
		}
		ast.Inspect(fn.Body, func(n ast.Node) bool {
			sw, ok := n.(*ast.SwitchStmt)
			if !ok {
				return true
			}
			ident, ok := sw.Tag.(*ast.Ident)
			if !ok || ident.Name != "cmd" {
				return true
			}
			for _, stmt := range sw.Body.List {
				cc, ok := stmt.(*ast.CaseClause)
				if !ok {
					continue
				}
				for _, expr := range cc.List {
					sel, ok := expr.(*ast.SelectorExpr)
					if !ok {
						continue
					}
					pkg, ok := sel.X.(*ast.Ident)
					if !ok || pkg.Name != "protocol" || !strings.HasPrefix(sel.Sel.Name, "Cmd") {
						continue
					}
					val, exists := consts[sel.Sel.Name]
					if !exists {
						t.Fatalf("%s:%s references unknown protocol constant %s", filename, funcName, sel.Sel.Name)
					}
					if !seen[val] {
						seen[val] = true
						out = append(out, val)
					}
				}
			}
			return true
		})
	}
	slices.Sort(out)
	return out
}

func registeredCommands(t *testing.T, forms []string, consts map[string]string) []string {
	t.Helper()
	paths, err := filepath.Glob("*.go")
	if err != nil {
		t.Fatal(err)
	}
	fset := token.NewFileSet()
	var out []string
	for _, path := range paths {
		if strings.HasSuffix(path, "_test.go") {
			continue
		}
		file, err := parser.ParseFile(fset, path, nil, 0)
		if err != nil {
			t.Fatalf("parse %s: %v", path, err)
		}
		ast.Inspect(file, func(n ast.Node) bool {
			call, ok := n.(*ast.CallExpr)
			if !ok || len(call.Args) < 2 {
				return true
			}
			if form, ok := call.Fun.(*ast.Ident); !ok || !slices.Contains(forms, form.Name) {
				return true
			}
			sel, ok := call.Args[1].(*ast.SelectorExpr)
			if !ok {
				return true
			}
			cmd, exists := consts[sel.Sel.Name]
			if !exists {
				t.Fatalf("%s: a registration references unknown protocol constant %s", fset.Position(call.Pos()), sel.Sel.Name)
			}
			out = append(out, cmd)
			return true
		})
	}
	return out
}

func adapterRegisteredCommands(t *testing.T, methodName string, consts map[string]string) []string {
	t.Helper()
	fset := token.NewFileSet()
	seen := map[string]bool{}
	var out []string
	err := filepath.WalkDir(filepath.Join("..", "harness"), func(path string, d fs.DirEntry, err error) error {
		if err != nil || d.IsDir() || !strings.HasSuffix(path, ".go") || strings.HasSuffix(path, "_test.go") {
			return err
		}
		file, parseErr := parser.ParseFile(fset, path, nil, 0)
		if parseErr != nil {
			return parseErr
		}
		ast.Inspect(file, func(n ast.Node) bool {
			call, ok := n.(*ast.CallExpr)
			if !ok || len(call.Args) == 0 {
				return true
			}
			sel, ok := call.Fun.(*ast.SelectorExpr)
			if !ok || sel.Sel.Name != methodName {
				return true
			}
			argSel, ok := call.Args[0].(*ast.SelectorExpr)
			if !ok {
				return true
			}
			pkg, ok := argSel.X.(*ast.Ident)
			if !ok || pkg.Name != "protocol" || !strings.HasPrefix(argSel.Sel.Name, "Cmd") {
				return true
			}
			val, exists := consts[argSel.Sel.Name]
			if !exists {
				t.Fatalf("%s %s references unknown protocol constant %s", path, methodName, argSel.Sel.Name)
			}
			if !seen[val] {
				seen[val] = true
				out = append(out, val)
			}
			return true
		})
		return nil
	})
	if err != nil {
		t.Fatalf("walk internal/harness: %v", err)
	}
	slices.Sort(out)
	return out
}

type parsedScopeRule struct {
	helper string
	reason string
}

func registeredCommandScopes(t *testing.T, funcName string, consts map[string]string) map[string]parsedScopeRule {
	t.Helper()
	fset := token.NewFileSet()
	file, err := parser.ParseFile(fset, "command_scope.go", nil, 0)
	if err != nil {
		t.Fatalf("parse command_scope.go: %v", err)
	}
	out := map[string]parsedScopeRule{}
	for _, decl := range file.Decls {
		fn, ok := decl.(*ast.FuncDecl)
		if !ok || fn.Name.Name != funcName || fn.Body == nil {
			continue
		}
		ast.Inspect(fn.Body, func(n ast.Node) bool {
			kv, ok := n.(*ast.KeyValueExpr)
			if !ok {
				return true
			}
			sel, ok := kv.Key.(*ast.SelectorExpr)
			if !ok {
				return true
			}
			pkg, ok := sel.X.(*ast.Ident)
			if !ok || pkg.Name != "protocol" || !strings.HasPrefix(sel.Sel.Name, "Cmd") {
				return true
			}
			cmd, exists := consts[sel.Sel.Name]
			if !exists {
				t.Fatalf("command_scope.go:%s references unknown constant %s", funcName, sel.Sel.Name)
			}
			call, ok := kv.Value.(*ast.CallExpr)
			if !ok {
				t.Fatalf("command_scope.go:%s entry %q must use a scope helper constructor", funcName, cmd)
			}
			ident, ok := call.Fun.(*ast.Ident)
			if !ok {
				t.Fatalf("command_scope.go:%s entry %q must call a scope helper", funcName, cmd)
			}
			rule := parsedScopeRule{helper: ident.Name}
			if ident.Name == "globalScope" && len(call.Args) == 1 {
				if lit, ok := call.Args[0].(*ast.BasicLit); ok && lit.Kind == token.STRING {
					if unq, err := strconv.Unquote(lit.Value); err == nil {
						rule.reason = unq
					}
				}
			}
			out[cmd] = rule
			return true
		})
	}
	return out
}

func TestCommandScopeRegistryCoversEveryDispatchedWSAndSocketCommand(t *testing.T) {
	consts := protocolCmdConstants(t)

	wsDispatched := dispatchedCommandsInFunc(t, "websocket.go", "handleClientMessage", consts)
	wsDispatched = append(wsDispatched, registeredCommands(t, []string{"onApp", "onAppCall"}, consts)...)
	wsDispatched = append(wsDispatched, adapterRegisteredCommands(t, "RegisterClientCommand", consts)...)
	slices.Sort(wsDispatched)
	wsDispatched = slices.Compact(wsDispatched)

	sockDispatched := dispatchedCommandsInFunc(t, "daemon.go", "handleConnectionContext", consts)
	sockDispatched = append(sockDispatched, adapterRegisteredCommands(t, "RegisterSocketCommand", consts)...)
	slices.Sort(sockDispatched)
	sockDispatched = slices.Compact(sockDispatched)

	if len(wsDispatched) < 280 {
		t.Fatalf("expected >= 280 WS commands, parsed %d", len(wsDispatched))
	}
	if len(sockDispatched) < 90 {
		t.Fatalf("expected >= 90 Unix-socket commands, parsed %d", len(sockDispatched))
	}

	checkRegistry := func(kind string, dispatched []string, registry map[string]parsedScopeRule) {
		t.Helper()
		dispatchedSet := make(map[string]bool, len(dispatched))
		for _, cmd := range dispatched {
			dispatchedSet[cmd] = true
			rule, ok := registry[cmd]
			if !ok {
				t.Errorf("%s command %q is dispatched but missing from scope registry (must fail closed)", kind, cmd)
				continue
			}
			switch rule.helper {
			case "globalScope":
				if strings.TrimSpace(rule.reason) == "" {
					t.Errorf("%s global command %q must state a non-empty reason", kind, cmd)
				}
			case "profileAuthorized", "profileAuthorizedAndScoped", "profileHandlerScoped":
			default:
				t.Errorf("%s command %q uses unexpected scope constructor %q", kind, cmd, rule.helper)
			}
		}
		for cmd := range registry {
			if !dispatchedSet[cmd] {
				t.Errorf("%s scope registry has stale entry %q not dispatched in code", kind, cmd)
			}
		}
	}

	checkRegistry("WebSocket", wsDispatched, registeredCommandScopes(t, "buildWSCommandScopes", consts))
	checkRegistry("Unix socket", sockDispatched, registeredCommandScopes(t, "buildSocketCommandScopes", consts))
}
