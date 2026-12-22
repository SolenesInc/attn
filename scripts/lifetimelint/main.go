package main

import (
	"fmt"
	"go/ast"
	"go/parser"
	"go/token"
	"os"
	"path/filepath"
	"slices"
	"sort"
	"strings"
)

const daemonDir = "internal/daemon"

const adapterDirs = "internal/harness/internal/*"

const monitorDir = "internal/sessionmonitor"

// bridgeDir holds a package whose goroutines end with their connection, so only its waits are checked.
const bridgeDir = "internal/bridge"

const storeDir = "internal/store"

func main() {
	violations, err := lifetimeViolations()
	if err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(1)
	}
	if len(violations) > 0 {
		fmt.Fprintf(os.Stderr, "goroutines and timers outside the daemon lifetime (%s/lifetime.go):\n%s\n", daemonDir, strings.Join(violations, "\n"))
		os.Exit(1)
	}
}

func lifetimeViolations() ([]string, error) {
	paths, err := filepath.Glob(filepath.Join(daemonDir, "*.go"))
	if err != nil {
		return nil, err
	}
	if len(paths) == 0 {
		return nil, fmt.Errorf("no Go files in %s; run from the repository root", daemonDir)
	}
	adapters, err := filepath.Glob(filepath.Join(adapterDirs, "*.go"))
	if err != nil {
		return nil, err
	}
	paths = append(paths, adapters...)
	monitors, err := filepath.Glob(filepath.Join(monitorDir, "*.go"))
	if err != nil {
		return nil, err
	}
	paths = append(paths, monitors...)
	bridges, err := filepath.Glob(filepath.Join(bridgeDir, "*.go"))
	if err != nil {
		return nil, err
	}
	paths = append(paths, bridges...)
	fset := token.NewFileSet()
	var violations []string
	for _, path := range paths {
		base := filepath.Base(path)
		if strings.HasSuffix(base, "_test.go") || base == "lifetime.go" {
			continue
		}
		file, err := parser.ParseFile(fset, path, nil, 0)
		if err != nil {
			return nil, fmt.Errorf("parse %s: %w", path, err)
		}
		for _, decl := range file.Decls {
			name, body := "package-level declaration", ast.Node(decl)
			if fn, ok := decl.(*ast.FuncDecl); ok {
				if fn.Body == nil {
					continue
				}
				name, body = funcDeclName(fn), fn.Body
			}
			ast.Inspect(body, func(node ast.Node) bool {
				var problem string
				switch node := node.(type) {
				case *ast.GoStmt:
					if filepath.Dir(path) == bridgeDir ||
						base == "ws_session.go" && name == "(*Daemon).findMissingFilesHere" ||
						base == "brout.go" && name == "(*Daemon).startBroutLoad" ||
						base == "conn.go" && name == "(*Conn).wait" {
						return true
					}
					problem = "bare go statement: start it with d.life.Go (or Host.Life().Go in a harness adapter) so Daemon.stop waits for it (goTransport only for I/O that ends with its peer)"
				case *ast.CallExpr:
					if isTimeAfterFunc(node) {
						problem = "time.AfterFunc: use d.life.AfterFunc (or Host.Life().AfterFunc in a harness adapter) so a timer that fires during stop does nothing"
					} else if timer := wallTimer(node); timer != "" && !boundsSomethingReal[path+" "+name] {
						problem = "time." + timer + ": use d.clock.NewTimer (or Host.Clock().NewTimer in a harness adapter) so a test can step past the wait; if it limits a socket, a process, a file or a lock that a stepped clock cannot move, add the function to boundsSomethingReal"
					} else if deadline := wallDeadline(node); deadline != "" && !boundsSomethingReal[path+" "+name] {
						problem = deadline + "(time.Now().Add(...)): use bridge.StartAnswerDeadline, or a named timer whose callback ends the read, so a test can step past the wait; if it limits a socket that a stepped clock cannot move, add the function to boundsSomethingReal"
					} else if filepath.Dir(path) != bridgeDir && isUnownedGoCall(node) {
						problem = "group.Go: use d.life.Go (or Host.Life().Go in a harness adapter) so Daemon.stop waits for it, or runJoined for children joined before their shutdown-drained caller returns"
					}
				}
				if problem == "" || onMonitorHost(path, node) {
					return true
				}
				violations = append(violations, fset.Position(node.Pos()).String()+" in "+name+": "+problem)
				return true
			})
		}
	}
	stored, err := storedWallReadings(fset)
	if err != nil {
		return nil, err
	}
	violations = append(violations, stored...)
	sort.Strings(violations)
	return violations, nil
}

// storedWallReadings finds times read from the real clock that the store keeps or compares with what it keeps. The
// daemon stamps the rest on its own clock, so on a stepped one the two would disagree. Migrations run before any step
// and do not change once merged, and module_*.go stamps every module's times on the real clock alike.
func storedWallReadings(fset *token.FileSet) ([]string, error) {
	var violations []string
	for _, dir := range []string{storeDir, daemonDir} {
		paths, err := filepath.Glob(filepath.Join(dir, "*.go"))
		if err != nil {
			return nil, err
		}
		for _, path := range paths {
			base := filepath.Base(path)
			if strings.HasSuffix(base, "_test.go") || strings.HasPrefix(base, "migration_") || strings.HasPrefix(base, "module_") {
				continue
			}
			file, err := parser.ParseFile(fset, path, nil, 0)
			if err != nil {
				return nil, fmt.Errorf("parse %s: %w", path, err)
			}
			ast.Inspect(file, func(node ast.Node) bool {
				if fn, ok := node.(*ast.FuncDecl); ok && mergedMigrations[fn.Name.Name] {
					return false
				}
				call, ok := node.(*ast.CallExpr)
				if !ok {
					return true
				}
				if dir == storeDir && isTimeNow(call) {
					violations = append(violations, fset.Position(call.Pos()).String()+": time.Now: use stepclock.Process().Wall() so the store reads the daemon's clock")
				}
				if dir == daemonDir && callsStore(call) && slices.ContainsFunc(call.Args, isTimeNow) {
					violations = append(violations, fset.Position(call.Pos()).String()+": time.Now passed to the store: use d.clock.Wall() so stored times agree on a stepped clock")
				}
				return true
			})
		}
	}
	return violations, nil
}

var mergedMigrations = map[string]bool{
	"applyMigration126":            true,
	"applyMigration140":            true,
	"migrateGardenDispatchWatches": true,
	"writeProfileConversion":       true,
}

func isTimeNow(expr ast.Expr) bool {
	call, ok := expr.(*ast.CallExpr)
	if !ok {
		return false
	}
	sel, ok := call.Fun.(*ast.SelectorExpr)
	if !ok || sel.Sel.Name != "Now" {
		return false
	}
	pkg, ok := sel.X.(*ast.Ident)
	return ok && pkg.Name == "time"
}

func callsStore(call *ast.CallExpr) bool {
	method, ok := call.Fun.(*ast.SelectorExpr)
	if !ok {
		return false
	}
	switch owner := method.X.(type) {
	case *ast.SelectorExpr:
		return owner.Sel.Name == "store"
	case *ast.CallExpr:
		of, ok := owner.Fun.(*ast.SelectorExpr)
		return ok && of.Sel.Name == "profileStore"
	case *ast.Ident:
		return owner.Name == "ps"
	}
	return false
}

// boundsSomethingReal names the functions whose wait limits or polls a thing outside the daemon. On a stepped clock that
// stands still, such a wait would never end.
var boundsSomethingReal = map[string]bool{
	"internal/bridge/output_credit.go (*outputCredit).run":                        true,
	"internal/bridge/transport_linked.go (*linkedTransport).teardown":             true,
	"internal/daemon/app_relay.go (*Daemon).relayAppToHome":                       true,
	"internal/daemon/app_relay.go (*Daemon).serveRelayedApp":                      true,
	"internal/daemon/app_requests.go (*appRequests).ask":                          true,
	"internal/harness/internal/claude/cli.go extractLastAssistantWithRetry":       true,
	"internal/harness/internal/opencode/conversation.go (conversation).interrupt": true,
	"internal/daemon/daemon.go (*Daemon).awaitPIDLockRelease":                     true,
	"internal/daemon/daemon.go (*Daemon).handleConnectionContext":                 true,
	"internal/daemon/daemon.go (*Daemon).reconcileStartupWorkerSessions":          true,
	"internal/sessionmonitor/lane_pty.go (*lane).placePTYLocked":                  true,
	"internal/harness/internal/opencode/server.go (*runtime).warm":                true,
	"internal/harness/internal/server/subprocess.go RunSubprocess":                true,
	"internal/harness/internal/server/supervisor.go (*Supervisor).PollReady":      true,
	"internal/harness/internal/server/supervisor.go (*Supervisor).StopProcess":    true,
	"internal/harness/internal/claude/trust.go lockClaudeConfig":                  true,
	"internal/daemon/surface_stream.go (*surfaceStream).writeLine":                true,
	"internal/daemon/surface_stream.go writeSurfaceStreamAckError":                true,
	"internal/daemon/websocket.go (*Daemon).wsPingLoop":                           true,
	"internal/daemon/websocket.go (*wsClient).sendStream":                         true,
	"internal/daemon/ws_eviction.go (*wsClient).hangUp":                           true,
	"internal/daemon/ws_session.go (*Daemon).findMissingFilesHere":                true,
}

// onMonitorHost says that the session monitor starts this call on its own host, which is the daemon's lifetime.
func onMonitorHost(path string, node ast.Node) bool {
	call, ok := node.(*ast.CallExpr)
	return ok && filepath.Dir(path) == monitorDir && isUnownedGoCall(call)
}

func wallTimer(call *ast.CallExpr) string {
	sel, ok := call.Fun.(*ast.SelectorExpr)
	if !ok {
		return ""
	}
	if pkg, ok := sel.X.(*ast.Ident); !ok || pkg.Name != "time" {
		return ""
	}
	switch sel.Sel.Name {
	case "After", "NewTimer", "NewTicker", "Tick", "Sleep":
		return sel.Sel.Name
	}
	return ""
}

func wallDeadline(call *ast.CallExpr) string {
	set, ok := call.Fun.(*ast.SelectorExpr)
	if !ok || len(call.Args) != 1 {
		return ""
	}
	switch set.Sel.Name {
	case "SetDeadline", "SetReadDeadline", "SetWriteDeadline":
	default:
		return ""
	}
	add, ok := call.Args[0].(*ast.CallExpr)
	if !ok {
		return ""
	}
	sum, ok := add.Fun.(*ast.SelectorExpr)
	if !ok || sum.Sel.Name != "Add" {
		return ""
	}
	now, ok := sum.X.(*ast.CallExpr)
	if !ok {
		return ""
	}
	read, ok := now.Fun.(*ast.SelectorExpr)
	if !ok || read.Sel.Name != "Now" {
		return ""
	}
	if pkg, ok := read.X.(*ast.Ident); !ok || pkg.Name != "time" {
		return ""
	}
	return set.Sel.Name
}

func isUnownedGoCall(call *ast.CallExpr) bool {
	sel, ok := call.Fun.(*ast.SelectorExpr)
	if !ok || sel.Sel.Name != "Go" {
		return false
	}
	switch owner := sel.X.(type) {
	case *ast.SelectorExpr:
		return owner.Sel.Name != "life"
	case *ast.CallExpr:
		life, ok := owner.Fun.(*ast.SelectorExpr)
		return !ok || life.Sel.Name != "Life" || len(owner.Args) != 0
	}
	return true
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

func isTimeAfterFunc(call *ast.CallExpr) bool {
	sel, ok := call.Fun.(*ast.SelectorExpr)
	if !ok || sel.Sel.Name != "AfterFunc" {
		return false
	}
	pkg, ok := sel.X.(*ast.Ident)
	return ok && pkg.Name == "time"
}
