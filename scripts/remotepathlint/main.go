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

type trackedField struct {
	pkgSuffix string
	typeName  string
	field     string
}

var remotePathFields = []trackedField{
	{pkgSuffix: "/internal/protocol", typeName: "Session", field: "Directory"},
	{pkgSuffix: "/internal/protocol", typeName: "SessionLedgerEntry", field: "Directory"},
	{pkgSuffix: "/internal/garden", typeName: "Execution", field: "Cwd"},
	{pkgSuffix: "/internal/garden", typeName: "Execution", field: "RepositoryRoot"},
	{pkgSuffix: "/internal/garden", typeName: "RepoPath", field: "Path"},
	{pkgSuffix: "/internal/store", typeName: "SessionConversation", field: "TranscriptPath"},
	{pkgSuffix: "/internal/protocol", typeName: "SpawnSessionMessage", field: "Cwd"},
	{pkgSuffix: "/internal/protocol", typeName: "CheckoutInspection", field: "Cwd"},
	{pkgSuffix: "/internal/ptybackend", typeName: "SpawnOptions", field: "CWD"},
	{pkgSuffix: "/internal/harness", typeName: "ConversationRef", field: "Dir"},
}

const checkoutPkgSuffix = "/internal/daemon/internal/checkout"

var directoryDecisionFields = []trackedField{
	{pkgSuffix: "/internal/protocol", typeName: "CheckoutInspection", field: "Exists"},
	{pkgSuffix: "/internal/protocol", typeName: "CheckoutInspection", field: "IsDirectory"},
}

const checkoutInspectionProducer = "internal/daemon/checkout_machine.go"

var uncheckedDirectories = map[string]bool{"AdmitRecorded": true, "ChatDirectory": true}

type sinkSpec struct {
	pkgPath   string
	pkgSuffix string
	name      string
}

var localFSSinks = []sinkSpec{
	{pkgPath: "os", name: "Stat"},
	{pkgPath: "os", name: "Lstat"},
	{pkgPath: "os", name: "Open"},
	{pkgSuffix: "/internal/git", name: "ReadRepoTraits"},
	{pkgSuffix: "/internal/daemon", name: "repoTraits"},
}

var allowed = map[string]string{
	"internal/daemon/session_transcript.go (*Daemon).openInspectableTranscript":   "checks that the session is local or copied from the home before opening the session's transcript path",
	"internal/daemon/daemon.go New":                                               "stats recent files the file browser lists",
	"internal/daemon/ws_pty.go (*Daemon).reviveSession":                           "revives in the session's recorded directory; the machine checks it with checkout.WithReady",
	"internal/daemon/reload.go (*Daemon).reloadLiveOrPlanResume":                  "reloads in the session's recorded directory; the machine checks it with checkout.WithReady",
	"internal/daemon/session_lifetime.go (*Daemon).spawnShowing":                  "shows the session in its recorded directory; the machine checks it with checkout.WithReady",
	"internal/daemon/delegate.go (*Daemon).delegateOperationProtected":            "recovers a delegated runtime in its recorded directory; the machine checks it with checkout.WithReady",
	"internal/daemon/crew_handoff.go (*Daemon).crewSwitchHarness":                 "starts the successor in the crew member's directory; the machine checks it with checkout.WithReady",
	"internal/daemon/terminal_machine.go (*Daemon).startOnMachine":                "a chat's harness owns its directory, and one with a live agent or a parked chat never uses it",
	"internal/daemon/reload.go (*Daemon).buildReloadSpawnOptionsFromLaunchParams": "describes the reload the home sends; the machine starts it inside checkout.WithReady",
	"internal/daemon/spawn_pipeline.go (*Daemon).resolveSpawnIntent":              "describes the launch the home sends; the machine starts it inside checkout.WithReady",
}

func main() {
	root, err := os.Getwd()
	if err != nil {
		fmt.Fprintln(os.Stderr, "remotepathlint:", err)
		os.Exit(1)
	}
	violations, err := remotePathViolations(root, allowed)
	if err != nil {
		fmt.Fprintln(os.Stderr, "remotepathlint:", err)
		os.Exit(1)
	}
	if len(violations) > 0 {
		fmt.Fprintf(os.Stderr, "filesystem path lookup without verified machine ownership:\n%s\n", strings.Join(violations, "\n"))
		os.Exit(1)
	}
}

func remotePathViolations(root string, allowed map[string]string) ([]string, error) {
	cfg := &packages.Config{
		Dir: root,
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
		return nil, fmt.Errorf("the package does not type-check:\n  %s", strings.Join(loadErrors, "\n  "))
	}

	var violations []string
	used := map[string]bool{}
	for _, pkg := range pkgs {
		checkedFiles := make(map[string]bool, len(pkg.Syntax))
		for _, file := range pkg.Syntax {
			filename := pkg.Fset.Position(file.Pos()).Filename
			relPath, err := filepath.Rel(root, filename)
			if err != nil {
				return nil, err
			}
			relPath = filepath.ToSlash(relPath)
			base := filepath.Base(relPath)
			if !strings.HasPrefix(relPath, daemonDir+"/") || strings.HasSuffix(base, "_test.go") || base == "machine_path.go" {
				continue
			}
			checkedFiles[filename] = true
			for _, decl := range file.Decls {
				fn, ok := decl.(*ast.FuncDecl)
				if !ok || fn.Body == nil {
					continue
				}
				name := funcDeclName(fn)
				key := relPath + " " + name
				c := &funcChecker{
					fset:    pkg.Fset,
					info:    pkg.TypesInfo,
					fnName:  name,
					tainted: map[types.Object]string{},
				}
				c.walkStmt(fn.Body)
				c.violations = append(c.violations, directoryDecisionViolations(pkg.Fset, pkg.TypesInfo, fn, name, relPath)...)
				if len(c.violations) == 0 {
					continue
				}
				if allowed[key] != "" {
					used[key] = true
					continue
				}
				violations = append(violations, c.violations...)
			}
		}
		for ident, obj := range pkg.TypesInfo.Uses {
			fn, ok := obj.(*types.Func)
			if !ok || !isRawSymlinkResolver(fn) {
				continue
			}
			where := pkg.Fset.Position(ident.Pos())
			if checkedFiles[where.Filename] {
				violations = append(violations, fmt.Sprintf(
					"%s: uses %s.%s outside machine_path.go; use the path's machine to resolve it",
					where, fn.Pkg().Name(), fn.Name(),
				))
			}
		}
	}
	for key := range allowed {
		if !used[key] {
			violations = append(violations, key+": allowance names no function that breaks this rule; remove it")
		}
	}
	sort.Strings(violations)
	return violations, nil
}

type funcChecker struct {
	fset       *token.FileSet
	info       *types.Info
	fnName     string
	tainted    map[types.Object]string
	violations []string
}

func (c *funcChecker) walkStmt(stmt ast.Stmt) {
	if stmt == nil {
		return
	}
	switch s := stmt.(type) {
	case *ast.BlockStmt:
		for _, item := range s.List {
			c.walkStmt(item)
		}
	case *ast.DeclStmt:
		gen, ok := s.Decl.(*ast.GenDecl)
		if !ok {
			return
		}
		for _, spec := range gen.Specs {
			vs, ok := spec.(*ast.ValueSpec)
			if !ok {
				continue
			}
			for _, val := range vs.Values {
				c.inspectExpr(val)
			}
			if len(vs.Values) == len(vs.Names) {
				for i, ident := range vs.Names {
					c.assignVar(ident, c.taintOf(vs.Values[i]))
				}
			}
		}
	case *ast.AssignStmt:
		for _, rhs := range s.Rhs {
			c.inspectExpr(rhs)
		}
		if len(s.Lhs) == len(s.Rhs) {
			for i, lhs := range s.Lhs {
				if ident, ok := lhs.(*ast.Ident); ok {
					c.assignVar(ident, c.taintOf(s.Rhs[i]))
				}
			}
		}
	case *ast.ExprStmt:
		c.inspectExpr(s.X)
	case *ast.ReturnStmt:
		for _, res := range s.Results {
			c.inspectExpr(res)
		}
	case *ast.DeferStmt:
		c.inspectExpr(s.Call)
	case *ast.GoStmt:
		c.inspectExpr(s.Call)
	case *ast.SendStmt:
		c.inspectExpr(s.Chan)
		c.inspectExpr(s.Value)
	case *ast.IfStmt:
		c.walkStmt(s.Init)
		c.inspectExpr(s.Cond)
		c.walkStmt(s.Body)
		c.walkStmt(s.Else)
	case *ast.ForStmt:
		c.walkStmt(s.Init)
		c.inspectExpr(s.Cond)
		c.walkStmt(s.Post)
		c.walkStmt(s.Body)
	case *ast.RangeStmt:
		c.inspectExpr(s.X)
		if ident, ok := s.Value.(*ast.Ident); ok {
			c.assignVar(ident, c.taintOf(s.X))
		}
		c.walkStmt(s.Body)
	case *ast.SwitchStmt:
		c.walkStmt(s.Init)
		c.inspectExpr(s.Tag)
		c.walkStmt(s.Body)
	case *ast.TypeSwitchStmt:
		c.walkStmt(s.Init)
		c.walkStmt(s.Assign)
		c.walkStmt(s.Body)
	case *ast.CaseClause:
		for _, expr := range s.List {
			c.inspectExpr(expr)
		}
		for _, item := range s.Body {
			c.walkStmt(item)
		}
	case *ast.SelectStmt:
		c.walkStmt(s.Body)
	case *ast.CommClause:
		c.walkStmt(s.Comm)
		for _, item := range s.Body {
			c.walkStmt(item)
		}
	case *ast.LabeledStmt:
		c.walkStmt(s.Stmt)
	}
}

func (c *funcChecker) assignVar(ident *ast.Ident, source string) {
	if ident == nil || ident.Name == "_" {
		return
	}
	obj := c.info.ObjectOf(ident)
	if obj == nil {
		return
	}
	if source == "" {
		delete(c.tainted, obj)
		return
	}
	c.tainted[obj] = source
}

func (c *funcChecker) inspectExpr(expr ast.Expr) {
	if expr == nil {
		return
	}
	ast.Inspect(expr, func(node ast.Node) bool {
		switch n := node.(type) {
		case *ast.FuncLit:
			c.walkStmt(n.Body)
			return false
		case *ast.CallExpr:
			if sink, ok := c.sinkName(n); ok {
				for _, arg := range n.Args {
					if source := c.taintOf(arg); source != "" {
						c.violations = append(c.violations, fmt.Sprintf(
							"%s in %s: passes %s to %s; guard with d.localDirectory, machine.local, or machine.normalize",
							c.fset.Position(n.Pos()), c.fnName, source, sink,
						))
					}
				}
			}
		}
		return true
	})
}

func isRawSymlinkResolver(fn *types.Func) bool {
	if fn.Pkg() == nil {
		return false
	}
	pkg, name := fn.Pkg().Path(), fn.Name()
	return pkg == "path/filepath" && name == "EvalSymlinks" ||
		strings.HasSuffix(pkg, "/internal/git") && name == "CanonicalizePath"
}

func (c *funcChecker) taintOf(expr ast.Expr) string {
	switch e := expr.(type) {
	case *ast.ParenExpr:
		return c.taintOf(e.X)
	case *ast.BinaryExpr:
		if source := c.taintOf(e.X); source != "" {
			return source
		}
		return c.taintOf(e.Y)
	case *ast.Ident:
		if obj := c.info.ObjectOf(e); obj != nil {
			return c.tainted[obj]
		}
	case *ast.SelectorExpr:
		if source := c.trackedFieldName(e); source != "" {
			return source
		}
	case *ast.CompositeLit:
		for _, elt := range e.Elts {
			if kv, ok := elt.(*ast.KeyValueExpr); ok {
				elt = kv.Value
			}
			if source := c.taintOf(elt); source != "" {
				return source
			}
		}
	case *ast.CallExpr:
		if isPassThroughCall(c.info, e) {
			for _, arg := range e.Args {
				if source := c.taintOf(arg); source != "" {
					return source
				}
			}
		}
	}
	return ""
}

func isPassThroughCall(info *types.Info, call *ast.CallExpr) bool {
	fn := calledFunc(info, call)
	if fn == nil || fn.Pkg() == nil {
		return false
	}
	pkg, name := fn.Pkg().Path(), fn.Name()
	switch pkg {
	case "strings":
		return name == "TrimSpace" || name == "TrimRight" || name == "TrimPrefix" || name == "TrimSuffix"
	case "path/filepath":
		return name == "Clean" || name == "Join" || name == "Dir" || name == "Abs"
	}
	return strings.HasSuffix(pkg, "/internal/protocol") && name == "Deref"
}

func (c *funcChecker) trackedFieldName(sel *ast.SelectorExpr) string {
	selection := c.info.Selections[sel]
	if selection == nil || selection.Kind() != types.FieldVal {
		return ""
	}
	named := namedType(selection.Recv())
	if named == nil || named.Obj().Pkg() == nil {
		return ""
	}
	pkgPath := named.Obj().Pkg().Path()
	typeName := named.Obj().Name()
	field := sel.Sel.Name
	for _, tracked := range remotePathFields {
		if strings.HasSuffix(pkgPath, tracked.pkgSuffix) && typeName == tracked.typeName && field == tracked.field {
			return named.Obj().Pkg().Name() + "." + typeName + "." + field
		}
	}
	return ""
}

func (c *funcChecker) sinkName(call *ast.CallExpr) (string, bool) {
	fn := calledFunc(c.info, call)
	if fn == nil || fn.Pkg() == nil {
		return "", false
	}
	pkgPath, name := fn.Pkg().Path(), fn.Name()
	for _, sink := range localFSSinks {
		if name != sink.name {
			continue
		}
		if sink.pkgPath != "" && pkgPath == sink.pkgPath {
			return fn.Pkg().Name() + "." + name, true
		}
		if sink.pkgSuffix != "" && strings.HasSuffix(pkgPath, sink.pkgSuffix) {
			if sink.pkgSuffix == "/internal/daemon" {
				return name, true
			}
			return fn.Pkg().Name() + "." + name, true
		}
	}
	return "", false
}

func calledFunc(info *types.Info, call *ast.CallExpr) *types.Func {
	switch fun := call.Fun.(type) {
	case *ast.Ident:
		fn, _ := info.Uses[fun].(*types.Func)
		return fn
	case *ast.SelectorExpr:
		fn, _ := info.Uses[fun.Sel].(*types.Func)
		return fn
	case *ast.IndexExpr:
		return calledFunc(info, &ast.CallExpr{Fun: fun.X})
	case *ast.IndexListExpr:
		return calledFunc(info, &ast.CallExpr{Fun: fun.X})
	}
	return nil
}

func namedType(t types.Type) *types.Named {
	for {
		switch u := t.(type) {
		case *types.Pointer:
			t = u.Elem()
		case *types.Alias:
			t = types.Unalias(u)
		case *types.Named:
			return u
		default:
			return nil
		}
	}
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

func directoryDecisionViolations(fset *token.FileSet, info *types.Info, fn *ast.FuncDecl, name, relPath string) []string {
	var violations []string
	report := func(node ast.Node, format string, args ...any) {
		violations = append(violations, fmt.Sprintf("%s in %s: %s", fset.Position(node.Pos()), name, fmt.Sprintf(format, args...)))
	}
	written := map[ast.Expr]bool{}
	readyPaths := map[types.Object]bool{}
	callees := map[ast.Expr]bool{}
	ast.Inspect(fn.Body, func(node ast.Node) bool {
		switch n := node.(type) {
		case *ast.CallExpr:
			callees[n.Fun] = true
		case *ast.AssignStmt:
			for _, lhs := range n.Lhs {
				written[lhs] = true
			}
			fromPath := len(n.Rhs) == 1 && isReadyPath(info, n.Rhs[0])
			for i, lhs := range n.Lhs {
				ident, ok := lhs.(*ast.Ident)
				if !ok || ident.Name == "_" {
					continue
				}
				if obj := info.ObjectOf(ident); obj != nil {
					readyPaths[obj] = i == 0 && fromPath || len(n.Lhs) == len(n.Rhs) && isReadyDerived(info, n.Rhs[i], readyPaths)
				}
			}
		}
		return true
	})
	ast.Inspect(fn.Body, func(node ast.Node) bool {
		switch n := node.(type) {
		case *ast.SelectorExpr:
			if fn := selectedFunc(info, n); fn != nil && fn.Pkg() != nil && fn.Pkg().Path() == "os" && (fn.Name() == "Stat" || fn.Name() == "Lstat") && !callees[n] {
				report(n, "aliases os.%s; decide a directory with the checkout package", fn.Name())
			}
			if field := fieldOf(info, n, directoryDecisionFields); field != "" && !written[n] && relPath != checkoutInspectionProducer {
				report(n, "decides from %s; read the directory through checkout.Decide", field)
			}
		case *ast.CallExpr:
			if fn := calledFunc(info, n); fn != nil && fn.Pkg() != nil && strings.HasSuffix(fn.Pkg().Path(), checkoutPkgSuffix) && uncheckedDirectories[fn.Name()] {
				report(n, "takes a directory through checkout.%s, which checks nothing; check it with an admission or checkout.WithReady", fn.Name())
			}
		case *ast.KeyValueExpr:
			switch {
			case isField(info, n, "/internal/harness", "DirMissing"):
				if !callsVerdict(info, n.Value) {
					report(n, "sets ConversationRef.DirMissing without a checkout.Verdict")
				}
			case isField(info, n, "/internal/ptybackend", "CWD"):
				if !isReadyPath(info, n.Value) && !isReadyDerived(info, n.Value, readyPaths) {
					report(n, "sets SpawnOptions.CWD from a path no checkout.Ready verified")
				}
			}
		case *ast.AssignStmt:
			for i, lhs := range n.Lhs {
				sel, ok := lhs.(*ast.SelectorExpr)
				if !ok {
					continue
				}
				switch fieldOf(info, sel, []trackedField{{pkgSuffix: "/internal/harness", typeName: "ConversationRef", field: "DirMissing"}}) {
				case "":
				default:
					if len(n.Lhs) != len(n.Rhs) || !callsVerdict(info, n.Rhs[i]) {
						report(sel, "sets ConversationRef.DirMissing without a checkout.Verdict")
					}
					continue
				}
				if fieldOf(info, sel, []trackedField{{pkgSuffix: "/internal/ptybackend", typeName: "SpawnOptions", field: "CWD"}}) == "" {
					continue
				}
				fromReady := len(n.Rhs) == 1 && i == 0 && isReadyPath(info, n.Rhs[0]) ||
					len(n.Lhs) == len(n.Rhs) && isReadyDerived(info, n.Rhs[i], readyPaths)
				if !fromReady {
					report(sel, "sets SpawnOptions.CWD from a path no checkout.Ready verified")
				}
			}
		}
		return true
	})
	return violations
}

func selectedFunc(info *types.Info, sel *ast.SelectorExpr) *types.Func {
	fn, _ := info.Uses[sel.Sel].(*types.Func)
	return fn
}

func fieldOf(info *types.Info, sel *ast.SelectorExpr, fields []trackedField) string {
	selection := info.Selections[sel]
	if selection == nil || selection.Kind() != types.FieldVal {
		return ""
	}
	named := namedType(selection.Recv())
	if named == nil || named.Obj().Pkg() == nil {
		return ""
	}
	for _, tracked := range fields {
		if strings.HasSuffix(named.Obj().Pkg().Path(), tracked.pkgSuffix) && named.Obj().Name() == tracked.typeName && sel.Sel.Name == tracked.field {
			return named.Obj().Pkg().Name() + "." + tracked.typeName + "." + tracked.field
		}
	}
	return ""
}

func isField(info *types.Info, kv *ast.KeyValueExpr, pkgSuffix, name string) bool {
	key, ok := kv.Key.(*ast.Ident)
	if !ok || key.Name != name {
		return false
	}
	obj, ok := info.Uses[key].(*types.Var)
	return ok && obj.IsField() && obj.Pkg() != nil && strings.HasSuffix(obj.Pkg().Path(), pkgSuffix)
}

func checkoutMethod(info *types.Info, call *ast.CallExpr, typeName, method string) bool {
	sel, ok := call.Fun.(*ast.SelectorExpr)
	if !ok {
		return false
	}
	fn := selectedFunc(info, sel)
	if fn == nil || fn.Name() != method || fn.Pkg() == nil || !strings.HasSuffix(fn.Pkg().Path(), checkoutPkgSuffix) {
		return false
	}
	recv := fn.Type().(*types.Signature).Recv()
	named := recv != nil && namedType(recv.Type()) != nil && namedType(recv.Type()).Obj().Name() == typeName
	return named
}

func callsVerdict(info *types.Info, expr ast.Expr) bool {
	found := false
	ast.Inspect(expr, func(node ast.Node) bool {
		call, ok := node.(*ast.CallExpr)
		if !ok {
			return true
		}
		sel, ok := call.Fun.(*ast.SelectorExpr)
		if !ok {
			return true
		}
		if fn := selectedFunc(info, sel); fn != nil && fn.Pkg() != nil && strings.HasSuffix(fn.Pkg().Path(), checkoutPkgSuffix) {
			if recv := fn.Type().(*types.Signature).Recv(); recv != nil && namedType(recv.Type()) != nil && namedType(recv.Type()).Obj().Name() == "Verdict" {
				found = true
			}
		}
		return !found
	})
	return found
}

func isReadyPath(info *types.Info, expr ast.Expr) bool {
	call, ok := expr.(*ast.CallExpr)
	return ok && checkoutMethod(info, call, "Ready", "Path")
}

func isReadyDerived(info *types.Info, expr ast.Expr, readyPaths map[types.Object]bool) bool {
	ident, ok := expr.(*ast.Ident)
	if !ok {
		return false
	}
	obj := info.ObjectOf(ident)
	return obj != nil && readyPaths[obj]
}
