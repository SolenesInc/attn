package main

import (
	"fmt"
	"go/ast"
	"go/parser"
	"go/token"
	"io/fs"
	"os"
	"path/filepath"
	"sort"
	"strconv"
	"strings"
)

const daemonDir = "internal/daemon"

var allowedStdio = map[string]string{
	"internal/daemon/daemon.go (*Daemon).awaitRunningDaemonExit": "startup takeover prints before the daemon loop runs and also calls d.logf",
}

var broadcastHubMethods = map[string]bool{
	"PublishGlobal":                    true,
	"PublishToProfile":                 true,
	"PublishToMatching":                true,
	"PublishPerProfile":                true,
	"PublishPerScope":                  true,
	"SendArrangementToMatchingClients": true,
}

var allowedGlobalBroadcasts = map[string]string{
	"internal/daemon/daemon.go (*Daemon).projectGitHubHostsUpdated":                           "GitHub hosts are home-wide",
	"internal/daemon/daemon.go (*Daemon).projectRateLimited":                                  "GitHub rate limits are home-wide",
	"internal/daemon/delegation_preferences.go (*Daemon).projectDelegationPreferencesChanged": "delegation preferences are home-wide",
	"internal/daemon/harness_catalog.go (*Daemon).projectHarnessCatalog":                      "installed harnesses are machine-wide",
	"internal/daemon/profiles.go (*Daemon).projectProfilesChanged":                            "the profile switcher lists every live profile",
	"internal/daemon/update_run.go (*Daemon).projectUpdateRun":                                "self-update runs are machine/home-wide",
	"internal/daemon/ws_outposts.go (*Daemon).projectOutpostsUpdated":                         "enrolled outposts are home-wide",
	"internal/daemon/ws_plugins.go (*Daemon).projectPluginsUpdated":                           "installed plugins are machine-wide",
	"internal/daemon/ws_pr.go (*Daemon).projectAuthorStatesUpdated":                           "GitHub author mute states are home-wide",
	"internal/daemon/ws_pr.go (*Daemon).projectPRsUpdated":                                    "GitHub PRs are home-wide",
	"internal/daemon/ws_pr.go (*Daemon).projectRepoStatesUpdated":                             "GitHub repo states are home-wide",
}

var allowedMatchingBroadcasts = map[string]string{
	"internal/daemon/bus.go buildWireProjections":                          "quick-capture read event filters to trusted apps on the owning profile",
	"internal/daemon/daemon.go (*Daemon).projectSessionMessage":            "session wire events filter to the owning profile (or machineLink/outpost/move-check)",
	"internal/daemon/inbox_delivery.go (*Daemon).projectReturnedRing":      "quick-capture unread event filters to trusted apps on the owning profile",
	"internal/daemon/worktree_surface.go (*Daemon).projectWorktreeMessage": "worktree and git-operation events filter to owning profiles (or machineLink/outpost)",
}

var allowedClientLoopSends = map[string]string{
	"internal/daemon/commands_doc.go (*Daemon).broadcastDocCollabChanged":    "filters to trusted apps on profileID",
	"internal/daemon/fs.go (*Daemon).sendFsChangedToNotebookClients":         "filters to clients whose selected profile owns the matching notebook root",
	"internal/daemon/garden.go (*Daemon).projectGardenSeeds":                 "computes and sends per-client garden delta for client.selectedProfile()",
	"internal/daemon/garden.go (*Daemon).projectGardenUnchanged":             "sendGardenUnchanged sends each client its own profile's unchanged garden version",
	"internal/daemon/home_paths.go (*Daemon).sendHomePathsToEachApp":         "computes and sends home paths scoped to client.selectedProfile()",
	"internal/daemon/module_source.go (*Daemon).builtInModuleChanged":        "sends module state scoped to client.selectedProfile()",
	"internal/daemon/module_source.go (*Daemon).modulesTurnedOff":            "sendModuleSources sends module state scoped to client.selectedProfile()",
	"internal/daemon/module_source.go (*Daemon).modulesTurnedOn":             "sendModuleSources sends module state scoped to client.selectedProfile()",
	"internal/daemon/module_source.go (*Daemon).syncSurfaceModules":          "sends surface module state scoped to client.selectedProfile()",
	"internal/daemon/module_source.go (*Daemon).toProfileClients":            "filters to client.selectedProfile() == profile",
	"internal/daemon/plugin_declarative.go (*Daemon).reconcilePluginModules": "sends plugin module state scoped to client.selectedProfile()",
	"internal/daemon/profiles.go (*Daemon).handleProfileDelete":              "re-selects clients on the deleted profile onto the remaining profile and refreshes their snapshots",
	"internal/daemon/surface_session.go (*Daemon).surfacesSettingChanged":    "sendSessionSurfaces sends session surfaces scoped to client.selectedProfile()",
}

var profileStoreLookupPrimitives = map[string]bool{
	"SessionProfileID": true,
	"DesktopProfileID": true,
	"TileProfileID":    true,
	"LiveProfile":      true,
	"GetProfile":       true,
	"DefaultProfile":   true,
	"HasProfile":       true,
	"ListProfiles":     true,
	"ProfileCode":      true,
	"ProfileCount":     true,
}

func loadProfileScopedStoreMethods() (map[string]bool, error) {
	candidates := []string{
		filepath.Join("internal", "store", "profile_store.go"),
		filepath.Join("..", "..", "internal", "store", "profile_store.go"),
	}
	var path string
	for _, c := range candidates {
		if _, err := os.Stat(c); err == nil {
			path = c
			break
		}
	}
	if path == "" {
		return nil, fmt.Errorf("could not locate internal/store/profile_store.go")
	}
	fset := token.NewFileSet()
	file, err := parser.ParseFile(fset, path, nil, 0)
	if err != nil {
		return nil, fmt.Errorf("parse %s: %w", path, err)
	}
	methods := map[string]bool{}
	for _, decl := range file.Decls {
		fn, ok := decl.(*ast.FuncDecl)
		if !ok || fn.Body == nil || fn.Recv == nil || len(fn.Recv.List) == 0 {
			continue
		}
		if receiverName(fn.Recv.List[0].Type) != "ProfileStore" {
			continue
		}
		ast.Inspect(fn.Body, func(n ast.Node) bool {
			call, ok := n.(*ast.CallExpr)
			if !ok {
				return true
			}
			sel, ok := call.Fun.(*ast.SelectorExpr)
			if !ok {
				return true
			}
			owner, ok := sel.X.(*ast.SelectorExpr)
			if !ok || owner.Sel.Name != "store" {
				return true
			}
			if !profileStoreLookupPrimitives[sel.Sel.Name] {
				methods[sel.Sel.Name] = true
				for _, suffix := range []string{"ForProfile", "For"} {
					if base, ok := strings.CutSuffix(sel.Sel.Name, suffix); ok && base != "" && !profileStoreLookupPrimitives[base] {
						methods[base] = true
					}
				}
			}
			return true
		})
	}
	return methods, nil
}

var allowedUnscopedHandlerStoreCalls = map[string]string{
	"internal/daemon/artifacts.go (*Daemon).servedArtifact":                       "HTTP artifact capability-subdomain lookup has no caller profile header",
	"internal/daemon/commands.go (*Daemon).sessionsForCaller":                     "unscoped human CLI fallback when command.Caller.Profile is empty; uses d.profileStore(c.Profile).ListSessions otherwise",
	"internal/daemon/crew_create.go (*Daemon).createCrewMember":                   "reads global crew_members primary keys to avoid cross-profile key collision; writes through d.profileStore(profileID).CreateCrewMember",
	"internal/daemon/current_state.go (*Daemon).sessionsForProfile":               "machineLink outpost/bridge clients request machineWide=true; profile clients filter strictly to profileID",
	"internal/daemon/daemon.go (*Daemon).handleHealth":                            "/health reports daemon-wide session count",
	"internal/daemon/daemon.go (*Daemon).handleQuery":                             "unscoped human CLI fallback when callerProfile is empty; uses d.profileStore(callerProfile).ListSessions otherwise",
	"internal/daemon/home_move_wrap_up.go (*Daemon).homeAgents":                   "home move wraps up running automations across all profiles on the home",
	"internal/daemon/profiles.go (*Daemon).reconcileDeletedProfileSavedCheckouts": "profile deletion reconciles shared saved_checkouts ownership across surviving live profiles",
	"internal/daemon/session_ledger.go (*Daemon).handleSessionShow":               "unscoped human CLI fallback when callerProfile is empty; uses d.profileStore(callerProfile).SessionLedgerEntry otherwise",
	"internal/daemon/worktree_recovery.go (*Daemon).savedWorktrees":               "unscoped human CLI and outpost worktree_list fallback when access.profile is empty; profile callers use d.profileStore(access.profile).SavedCheckouts",
	"internal/daemon/ws_outposts.go (*Daemon).changeOutpost":                      "outpost removal closes sessions across all profiles hosted on that outpost",
}

func main() {
	violations, err := daemonViolations(daemonDir)
	if err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(1)
	}
	if len(violations) > 0 {
		fmt.Fprintf(os.Stderr, "daemonlint violations in %s:\n%s\n", daemonDir, strings.Join(violations, "\n"))
		os.Exit(1)
	}
}

func daemonViolations(dir string) ([]string, error) {
	profileScopedStoreMethods, err := loadProfileScopedStoreMethods()
	if err != nil {
		return nil, err
	}
	paths, err := filepath.Glob(filepath.Join(dir, "*.go"))
	if err != nil {
		return nil, err
	}
	if len(paths) == 0 {
		return nil, fmt.Errorf("no Go files in %s; run from the repository root", dir)
	}
	fset := token.NewFileSet()
	type parsedFile struct {
		path      string
		slashPath string
		file      *ast.File
	}
	var parsed []parsedFile
	directHandlers := map[string]bool{}
	commandHandlers := map[string]bool{}
	daemonCallees := map[string]map[string]bool{}
	daemonCallers := map[string]map[string]bool{}
	daemonMethodSet := map[string]bool{}
	for _, path := range paths {
		if strings.HasSuffix(path, "_test.go") {
			continue
		}
		file, err := parser.ParseFile(fset, path, nil, 0)
		if err != nil {
			return nil, fmt.Errorf("parse %s: %w", path, err)
		}
		for _, r := range registrationsIn(fset, file) {
			for _, handler := range r.daemonMethods() {
				directHandlers[handler] = true
			}
		}
		slashPath := filepath.ToSlash(path)
		parsed = append(parsed, parsedFile{path: path, slashPath: slashPath, file: file})
		isScopeGate := filepath.Base(path) == "command_scope.go"
		for _, decl := range file.Decls {
			fn, ok := decl.(*ast.FuncDecl)
			if !ok || fn.Body == nil {
				continue
			}
			bareName := fn.Name.Name
			isDaemonMethod := fn.Recv != nil && len(fn.Recv.List) > 0 && receiverName(fn.Recv.List[0].Type) == "*Daemon"
			if isDaemonMethod {
				daemonMethodSet[bareName] = true
			}
			if !isScopeGate && (funcTakesParamType(fn, "wsClient") || funcTakesParamType(fn, "net.Conn") || funcTakesParamType(fn, "http.ResponseWriter") || funcTakesParamType(fn, "homeGatewayConn")) {
				directHandlers[bareName] = true
			}
			if !isScopeGate && funcTakesParamType(fn, "command.Caller") {
				commandHandlers[bareName] = true
			}
			recvIdent := ""
			if isDaemonMethod && len(fn.Recv.List[0].Names) > 0 {
				recvIdent = fn.Recv.List[0].Names[0].Name
			}
			callerKey := funcDeclName(fn)
			callees := map[string]bool{}
			ast.Inspect(fn.Body, func(n ast.Node) bool {
				switch node := n.(type) {
				case *ast.SelectorExpr:
					if recvIdent != "" && isPkgIdent(node.X, recvIdent) {
						target := node.Sel.Name
						callees[target] = true
						if daemonCallers[target] == nil {
							daemonCallers[target] = map[string]bool{}
						}
						daemonCallers[target][callerKey] = true
					}
				case *ast.CallExpr:
					if sel, ok := node.Fun.(*ast.SelectorExpr); ok {
						if isPkgIdent(sel.X, "command") && sel.Sel.Name == "Typed" && len(node.Args) == 1 {
							if argSel, ok := node.Args[0].(*ast.SelectorExpr); ok && recvIdent != "" && isPkgIdent(argSel.X, recvIdent) {
								commandHandlers[argSel.Sel.Name] = true
							}
						}
					}
				}
				return true
			})
			if bareName == "handleClientMessage" || bareName == "handleConnectionContext" {
				ast.Inspect(fn.Body, func(n ast.Node) bool {
					cc, ok := n.(*ast.CaseClause)
					if !ok || len(cc.List) == 0 {
						return true
					}
					for _, stmt := range cc.Body {
						ast.Inspect(stmt, func(inner ast.Node) bool {
							call, ok := inner.(*ast.CallExpr)
							if !ok {
								return true
							}
							sel, ok := call.Fun.(*ast.SelectorExpr)
							if !ok || recvIdent == "" || !isPkgIdent(sel.X, recvIdent) {
								return true
							}
							if sel.Sel.Name == "serveRunCommand" || sel.Sel.Name == "router" {
								return true
							}
							directHandlers[sel.Sel.Name] = true
							return true
						})
					}
					return true
				})
			}
			if isDaemonMethod {
				daemonCallees[bareName] = callees
			}
		}
	}
	for _, routedHandler := range []string{"applySetting", "readSettings", "attachmentPut"} {
		if daemonMethodSet[routedHandler] {
			directHandlers[routedHandler] = true
		}
	}

	requestHandlers := map[string]bool{}
	for fnName := range directHandlers {
		if strings.HasPrefix(fnName, "project") || fnName == "buildWireProjections" {
			continue
		}
		requestHandlers[fnName] = true
	}
	for changed := true; changed; {
		changed = false
		for fnName := range requestHandlers {
			for callee := range daemonCallees[fnName] {
				if requestHandlers[callee] || !daemonMethodSet[callee] {
					continue
				}
				if strings.HasPrefix(callee, "project") || callee == "buildWireProjections" {
					continue
				}
				callers := daemonCallers[callee]
				if len(callers) == 0 {
					continue
				}
				allFromRequestLayer := true
				for caller := range callers {
					bareCaller := strings.TrimPrefix(caller, "(*Daemon).")
					if !requestHandlers[bareCaller] && !commandHandlers[bareCaller] {
						allFromRequestLayer = false
						break
					}
				}
				if allFromRequestLayer {
					requestHandlers[callee] = true
					changed = true
				}
			}
		}
	}

	var violations []string
	usedStdio := map[string]bool{}
	usedGlobal := map[string]bool{}
	usedMatching := map[string]bool{}
	usedClientLoopSend := map[string]bool{}
	usedUnscopedHandler := map[string]bool{}
	for _, pf := range parsed {
		slashPath := pf.slashPath
		isScopeGate := filepath.Base(pf.path) == "command_scope.go"
		for _, decl := range pf.file.Decls {
			fn, ok := decl.(*ast.FuncDecl)
			if !ok || fn.Body == nil {
				continue
			}
			name := funcDeclName(fn)
			bareName := fn.Name.Name
			key := slashPath + " " + name
			inProjection := strings.HasPrefix(bareName, "project") || bareName == "buildWireProjections"
			inWSHub := strings.HasPrefix(name, "(*wsHub).")
			isRequestHandler := !isScopeGate && requestHandlers[bareName]
			var forEachPos token.Pos
			hasDirectSend := false
			hasForEachCallbackSend := false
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
					if !inProjection && !inWSHub && isWireBroadcastCall(sel) {
						violations = append(violations, fmt.Sprintf("%s in %s: broadcasts wire traffic outside a project* function; publish a bus fact and broadcast from a projection", fset.Position(node.Pos()), name))
					}
					if isGlobalBroadcastCall(sel) {
						if allowedGlobalBroadcasts[key] != "" {
							usedGlobal[key] = true
						} else {
							violations = append(violations, fmt.Sprintf("%s in %s: uses wsHub.PublishGlobal without an explicit home/machine-global allowance; use PublishToProfile or PublishPerProfile for profile-owned data", fset.Position(node.Pos()), name))
						}
					}
					if !inWSHub && isMatchingBroadcastCall(sel) {
						if allowedMatchingBroadcasts[key] != "" {
							usedMatching[key] = true
						} else {
							violations = append(violations, fmt.Sprintf("%s in %s: uses wsHub.PublishToMatching without an explicit profile-isolation allowance; use PublishToProfile/PublishPerProfile or audit and allowlist the predicate", fset.Position(node.Pos()), name))
						}
					}
					if !inWSHub && isForEachClientCall(sel) {
						if forEachPos == token.NoPos {
							forEachPos = node.Pos()
						}
						if len(node.Args) == 1 {
							if _, isLit := node.Args[0].(*ast.FuncLit); !isLit {
								hasForEachCallbackSend = true
							}
						}
					}
					if !inWSHub && isClientSendCall(sel) {
						hasDirectSend = true
					}
					if isRequestHandler && isRawProfileScopedStoreCall(sel, profileScopedStoreMethods) {
						if allowedUnscopedHandlerStoreCalls[key] != "" {
							usedUnscopedHandler[key] = true
						} else {
							violations = append(violations, fmt.Sprintf("%s in %s: calls raw d.store.%s in a WS/socket handler; use d.clientStore(client) or d.profileStore(profileID)", fset.Position(node.Pos()), name, sel.Sel.Name))
						}
					}
				}
				return true
			})
			if !inWSHub && forEachPos != token.NoPos && (hasDirectSend || hasForEachCallbackSend) {
				if allowedClientLoopSends[key] != "" {
					usedClientLoopSend[key] = true
				} else {
					violations = append(violations, fmt.Sprintf("%s in %s: sends wire messages inside or from a wsHub.ForEachClient loop without an explicit profile-isolation allowance; use PublishToProfile/PublishPerProfile or audit and allowlist", fset.Position(forEachPos), name))
				}
			}
		}
	}
	if dir == daemonDir {
		for key := range allowedStdio {
			if !usedStdio[key] {
				violations = append(violations, key+": stdio allowance matches nothing; remove it")
			}
		}
		for key := range allowedGlobalBroadcasts {
			if !usedGlobal[key] {
				violations = append(violations, key+": global broadcast allowance matches nothing; remove it")
			}
		}
		for key := range allowedMatchingBroadcasts {
			if !usedMatching[key] {
				violations = append(violations, key+": PublishToMatching allowance matches nothing; remove it")
			}
		}
		for key := range allowedClientLoopSends {
			if !usedClientLoopSend[key] {
				violations = append(violations, key+": ForEachClient send allowance matches nothing; remove it")
			}
		}
		for key := range allowedUnscopedHandlerStoreCalls {
			if !usedUnscopedHandler[key] {
				violations = append(violations, key+": unscoped handler store allowance matches nothing; remove it")
			}
		}
		scopeViolations, err := commandScopeViolations(dir)
		if err != nil {
			return nil, err
		}
		violations = append(violations, scopeViolations...)
	}
	sort.Strings(violations)
	return violations, nil
}

func commandScopeViolations(dir string) ([]string, error) {
	wsDispatched, err := extractSwitchCaseCommands(filepath.Join(dir, "websocket.go"), "handleClientMessage")
	if err != nil {
		return nil, err
	}
	socketDispatched, err := extractSwitchCaseCommands(filepath.Join(dir, "daemon.go"), "handleConnectionContext")
	if err != nil {
		return nil, err
	}
	wsRegistered, socketRegistered, err := extractHarnessRegisteredCommands("internal/harness")
	if err != nil {
		return nil, err
	}
	registered, violations, err := registeredCommands(dir)
	if err != nil {
		return nil, err
	}
	for cmd := range wsRegistered {
		wsDispatched[cmd] = true
	}
	for cmd := range registered["WS"] {
		if wsDispatched[cmd] {
			violations = append(violations, fmt.Sprintf("%s: WS command %s has a registration and is served a second way", dir, cmd))
		}
		wsDispatched[cmd] = true
	}
	for cmd := range socketRegistered {
		socketDispatched[cmd] = true
	}

	wsScoped, err := extractScopeTableKeys(filepath.Join(dir, "command_scope.go"), "buildWSCommandScopes")
	if err != nil {
		return nil, err
	}
	socketScoped, err := extractScopeTableKeys(filepath.Join(dir, "command_scope.go"), "buildSocketCommandScopes")
	if err != nil {
		return nil, err
	}

	for cmd := range wsDispatched {
		if !wsScoped[cmd] {
			violations = append(violations, fmt.Sprintf("%s/command_scope.go: WS command %s is dispatched but missing from buildWSCommandScopes", dir, cmd))
		}
	}
	for cmd := range wsScoped {
		if !wsDispatched[cmd] {
			violations = append(violations, fmt.Sprintf("%s/command_scope.go: WS command %s is registered in buildWSCommandScopes but not dispatched", dir, cmd))
		}
	}
	for cmd := range socketDispatched {
		if !socketScoped[cmd] {
			violations = append(violations, fmt.Sprintf("%s/command_scope.go: Unix-socket command %s is dispatched but missing from buildSocketCommandScopes", dir, cmd))
		}
	}
	for cmd := range socketScoped {
		if !socketDispatched[cmd] {
			violations = append(violations, fmt.Sprintf("%s/command_scope.go: Unix-socket command %s is registered in buildSocketCommandScopes but not dispatched", dir, cmd))
		}
	}
	return violations, nil
}

func extractSwitchCaseCommands(path, funcName string) (map[string]bool, error) {
	fset := token.NewFileSet()
	file, err := parser.ParseFile(fset, path, nil, 0)
	if err != nil {
		return nil, fmt.Errorf("parse %s: %w", path, err)
	}
	out := map[string]bool{}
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
			for _, stmt := range sw.Body.List {
				cc, ok := stmt.(*ast.CaseClause)
				if !ok {
					continue
				}
				for _, expr := range cc.List {
					if name, ok := protocolCmdKey(expr); ok {
						out[name] = true
					}
				}
			}
			return true
		})
	}
	return out, nil
}

func extractScopeTableKeys(path, funcName string) (map[string]bool, error) {
	fset := token.NewFileSet()
	file, err := parser.ParseFile(fset, path, nil, 0)
	if err != nil {
		return nil, fmt.Errorf("parse %s: %w", path, err)
	}
	out := map[string]bool{}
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
			if name, ok := protocolCmdKey(kv.Key); ok {
				out[name] = true
			}
			return true
		})
	}
	return out, nil
}

func extractHarnessRegisteredCommands(root string) (wsCmds, socketCmds map[string]bool, err error) {
	wsCmds = map[string]bool{}
	socketCmds = map[string]bool{}
	fset := token.NewFileSet()
	err = filepath.WalkDir(root, func(path string, entry fs.DirEntry, walkErr error) error {
		if walkErr != nil {
			return walkErr
		}
		if entry.IsDir() || !strings.HasSuffix(path, ".go") || strings.HasSuffix(path, "_test.go") {
			return nil
		}
		file, parseErr := parser.ParseFile(fset, path, nil, 0)
		if parseErr != nil {
			return fmt.Errorf("parse %s: %w", path, parseErr)
		}
		ast.Inspect(file, func(n ast.Node) bool {
			call, ok := n.(*ast.CallExpr)
			if !ok || len(call.Args) == 0 {
				return true
			}
			sel, ok := call.Fun.(*ast.SelectorExpr)
			if !ok {
				return true
			}
			switch sel.Sel.Name {
			case "RegisterClientCommand":
				if name, ok := protocolCmdKey(call.Args[0]); ok {
					wsCmds[name] = true
				}
			case "RegisterSocketCommand":
				if name, ok := protocolCmdKey(call.Args[0]); ok {
					socketCmds[name] = true
				}
			}
			return true
		})
		return nil
	})
	return wsCmds, socketCmds, err
}

func protocolCmdKey(expr ast.Expr) (string, bool) {
	switch e := expr.(type) {
	case *ast.SelectorExpr:
		if isPkgIdent(e.X, "protocol") && strings.HasPrefix(e.Sel.Name, "Cmd") {
			return "protocol." + e.Sel.Name, true
		}
	case *ast.BasicLit:
		if e.Kind == token.STRING {
			if unquoted, err := strconv.Unquote(e.Value); err == nil && unquoted != "" {
				return strconv.Quote(unquoted), true
			}
		}
	}
	return "", false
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
	if !broadcastHubMethods[sel.Sel.Name] {
		return false
	}
	owner, ok := sel.X.(*ast.SelectorExpr)
	return ok && owner.Sel.Name == "wsHub"
}

func isGlobalBroadcastCall(sel *ast.SelectorExpr) bool {
	if sel.Sel.Name != "PublishGlobal" {
		return false
	}
	owner, ok := sel.X.(*ast.SelectorExpr)
	return ok && owner.Sel.Name == "wsHub"
}

func isMatchingBroadcastCall(sel *ast.SelectorExpr) bool {
	if sel.Sel.Name != "PublishToMatching" {
		return false
	}
	owner, ok := sel.X.(*ast.SelectorExpr)
	return ok && owner.Sel.Name == "wsHub"
}

func isForEachClientCall(sel *ast.SelectorExpr) bool {
	if sel.Sel.Name != "ForEachClient" {
		return false
	}
	owner, ok := sel.X.(*ast.SelectorExpr)
	return ok && owner.Sel.Name == "wsHub"
}

func isClientSendCall(sel *ast.SelectorExpr) bool {
	return sel.Sel.Name == "sendOutbound" || sel.Sel.Name == "sendToClient" || strings.HasPrefix(sel.Sel.Name, "send")
}

func isRawProfileScopedStoreCall(sel *ast.SelectorExpr, methods map[string]bool) bool {
	if !methods[sel.Sel.Name] {
		return false
	}
	owner, ok := sel.X.(*ast.SelectorExpr)
	return ok && owner.Sel.Name == "store"
}

func funcTakesParamType(fn *ast.FuncDecl, want string) bool {
	if fn.Type == nil || fn.Type.Params == nil {
		return false
	}
	for _, field := range fn.Type.Params.List {
		if paramTypeMatches(field.Type, want) {
			return true
		}
	}
	return false
}

func paramTypeMatches(expr ast.Expr, want string) bool {
	switch e := expr.(type) {
	case *ast.StarExpr:
		return paramTypeMatches(e.X, want)
	case *ast.Ident:
		return e.Name == want
	case *ast.SelectorExpr:
		if pkg, ok := e.X.(*ast.Ident); ok {
			return pkg.Name+"."+e.Sel.Name == want
		}
	}
	return false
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
