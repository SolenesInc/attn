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

const adapterDirs = "internal/harness/internal/*"

const monitorDir = "internal/sessionmonitor"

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
					if base == "ws_session.go" && name == "(*Daemon).findMissingFilesHere" ||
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
					} else if isUnownedGoCall(node) {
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
	sort.Strings(violations)
	return violations, nil
}

// boundsSomethingReal names the functions whose wait limits or polls a thing outside the daemon. On a stepped clock that
// stands still, such a wait would never end.
var boundsSomethingReal = map[string]bool{
	"internal/daemon/app_relay.go (*Daemon).serveRelayedApp":                      true,
	"internal/daemon/app_requests.go (*appRequests).ask":                          true,
	"internal/harness/internal/claude/cli.go extractLastAssistantWithRetry":       true,
	"internal/harness/internal/opencode/conversation.go (conversation).interrupt": true,
	"internal/daemon/daemon.go (*Daemon).awaitPIDLockRelease":                     true,
	"internal/daemon/daemon.go (*Daemon).reconcileStartupWorkerSessions":          true,
	"internal/sessionmonitor/lane_pty.go (*lane).placePTYLocked":                  true,
	"internal/harness/internal/opencode/server.go (*runtime).warm":                true,
	"internal/harness/internal/server/subprocess.go RunSubprocess":                true,
	"internal/harness/internal/server/supervisor.go (*Supervisor).PollReady":      true,
	"internal/harness/internal/server/supervisor.go (*Supervisor).StopProcess":    true,
	"internal/harness/internal/claude/trust.go lockClaudeConfig":                  true,
	"internal/daemon/plugin_rpc.go (*Daemon).monitorPluginHealth":                 true,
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
