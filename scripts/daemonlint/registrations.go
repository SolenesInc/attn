package main

import (
	"fmt"
	"go/ast"
	"go/parser"
	"go/token"
	"path/filepath"
	"strings"
)

const (
	registrationRoot = "registerCommands"
	appRoute         = "WS"
	socketRoute      = "Unix-socket"
)

type registrationForm struct {
	route         string
	recoveryIndex int
}

var registrationForms = map[string]registrationForm{
	"onApp":        {route: appRoute, recoveryIndex: 3},
	"onAppCall":    {route: appRoute, recoveryIndex: 3},
	"onSocket":     {route: socketRoute, recoveryIndex: 2},
	"onSocketCall": {route: socketRoute, recoveryIndex: 2},
}

var recoveryRules = map[string]bool{"servedInRecovery": true, "refusedInRecovery": true}

var registrationsMadeByHarnesses = map[string]bool{"RegisterClientCommand": true, "RegisterSocketCommand": true}

type registration struct {
	route    string
	command  string
	recovery string
	inside   *ast.FuncDecl
	call     *ast.CallExpr
	position token.Position
}

func registrationsIn(fset *token.FileSet, file *ast.File) []registration {
	var found []registration
	for _, decl := range file.Decls {
		fn, ok := decl.(*ast.FuncDecl)
		if !ok || fn.Body == nil {
			continue
		}
		if _, registers := registrationForms[fn.Name.Name]; registers || registrationsMadeByHarnesses[fn.Name.Name] {
			continue
		}
		ast.Inspect(fn.Body, func(n ast.Node) bool {
			call, ok := n.(*ast.CallExpr)
			if !ok {
				return true
			}
			name, ok := call.Fun.(*ast.Ident)
			if !ok {
				return true
			}
			form, ok := registrationForms[name.Name]
			if !ok || len(call.Args) <= form.recoveryIndex {
				return true
			}
			command, _ := protocolCmdKey(call.Args[1])
			recovery := ""
			if rule, ok := call.Args[form.recoveryIndex].(*ast.Ident); ok && recoveryRules[rule.Name] {
				recovery = rule.Name
			}
			found = append(found, registration{route: form.route, command: command, recovery: recovery, inside: fn, call: call, position: fset.Position(call.Pos())})
			return true
		})
	}
	return found
}

func (r registration) daemonMethods() []string {
	if r.inside.Recv == nil || len(r.inside.Recv.List[0].Names) == 0 {
		return nil
	}
	daemon := r.inside.Recv.List[0].Names[0].Name
	var methods []string
	ast.Inspect(r.call, func(n ast.Node) bool {
		if sel, ok := n.(*ast.SelectorExpr); ok && isPkgIdent(sel.X, daemon) && sel.Sel.Name != "serveRunCommand" {
			methods = append(methods, sel.Sel.Name)
		}
		return true
	})
	return methods
}

func featuresRegistered(file *ast.File) map[string]bool {
	features := map[string]bool{}
	for _, decl := range file.Decls {
		fn, ok := decl.(*ast.FuncDecl)
		if !ok || fn.Name.Name != registrationRoot || fn.Body == nil {
			continue
		}
		ast.Inspect(fn.Body, func(n ast.Node) bool {
			if call, ok := n.(*ast.CallExpr); ok {
				if sel, ok := call.Fun.(*ast.SelectorExpr); ok {
					features[sel.Sel.Name] = true
				}
			}
			return true
		})
	}
	return features
}

func registeredCommands(dir string) (byRoute map[string]map[string]bool, violations []string, err error) {
	paths, err := filepath.Glob(filepath.Join(dir, "*.go"))
	if err != nil {
		return nil, nil, err
	}
	fset := token.NewFileSet()
	features := map[string]bool{}
	var all []registration
	for _, path := range paths {
		if strings.HasSuffix(path, "_test.go") {
			continue
		}
		file, err := parser.ParseFile(fset, path, nil, 0)
		if err != nil {
			return nil, nil, fmt.Errorf("parse %s: %w", path, err)
		}
		all = append(all, registrationsIn(fset, file)...)
		for feature := range featuresRegistered(file) {
			features[feature] = true
		}
	}
	byRoute = map[string]map[string]bool{appRoute: {}, socketRoute: {}}
	for _, r := range all {
		if r.command == "" {
			violations = append(violations, fmt.Sprintf("%s: a registration must name its command as a protocol.Cmd constant", r.position))
			continue
		}
		if r.recovery == "" {
			violations = append(violations, fmt.Sprintf("%s: the registration of %s command %s does not say what recovery does: name servedInRecovery or refusedInRecovery", r.position, r.route, r.command))
		}
		if !features[r.inside.Name.Name] {
			violations = append(violations, fmt.Sprintf("%s: %s is not called from %s, so %s command %s is never registered", r.position, r.inside.Name.Name, registrationRoot, r.route, r.command))
			continue
		}
		if byRoute[r.route][r.command] {
			violations = append(violations, fmt.Sprintf("%s: %s command %s is registered twice", r.position, r.route, r.command))
		}
		byRoute[r.route][r.command] = true
	}
	return byRoute, violations, nil
}
