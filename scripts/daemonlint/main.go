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
	"internal/daemon/module_source.go (*Daemon).modulesTurnedOn":             "sendModuleSources sends module state scoped to client.selectedProfile()",
	"internal/daemon/module_source.go (*Daemon).syncSurfaceModules":          "sends surface module state scoped to client.selectedProfile()",
	"internal/daemon/module_source.go (*Daemon).toProfileClients":            "filters to client.selectedProfile() == profile",
	"internal/daemon/plugin_declarative.go (*Daemon).reconcilePluginModules": "sends plugin module state scoped to client.selectedProfile()",
	"internal/daemon/profiles.go (*Daemon).handleProfileDelete":              "re-selects clients on the deleted profile onto the remaining profile and refreshes their snapshots",
	"internal/daemon/surface_commands.go (*Daemon).askSurfaceTile":           "filters to trusted apps on profileID",
	"internal/daemon/surface_session.go (*Daemon).surfacesSettingChanged":    "sendSessionSurfaces sends session surfaces scoped to client.selectedProfile()",
}

var profileScopedStoreMethods = map[string]bool{
	"Get":                                  true,
	"List":                                 true,
	"ListForProfile":                       true,
	"SessionLedger":                        true,
	"SessionLedgerEntry":                   true,
	"SessionFocusTimes":                    true,
	"SessionPlacement":                     true,
	"GetSessionExitScreen":                 true,
	"GetSessionExit":                       true,
	"GetSessionAnnotationDraft":            true,
	"SaveSessionAnnotationDraft":           true,
	"ClearSessionAnnotationDraft":          true,
	"SetSessionPriority":                   true,
	"SetSessionContextWindowCap":           true,
	"SetSessionRouting":                    true,
	"UpdateSessionLabel":                   true,
	"GetDesktop":                           true,
	"CreateDesktop":                        true,
	"CloseDesktop":                         true,
	"RenameDesktop":                        true,
	"ReorderDesktop":                       true,
	"SetDesktopOrder":                      true,
	"SetCurrentDesktop":                    true,
	"SetActivePane":                        true,
	"ShowLeaf":                             true,
	"ShowSession":                          true,
	"EditDesktopArrangement":               true,
	"RemoveLeaf":                           true,
	"SetDesktopWantedWidth":                true,
	"SetDesktopAccordion":                  true,
	"SetDesktopNarrowestCols":              true,
	"PopOutLeaf":                           true,
	"BringBackLeaf":                        true,
	"SetDesktopSplitRatio":                 true,
	"MoveLeafInStack":                      true,
	"MoveLeaf":                             true,
	"MoveLeafGroup":                        true,
	"ResetHomeDesktop":                     true,
	"ProfileArrangement":                   true,
	"ProfileArrangementSeq":                true,
	"LaunchDesktopItems":                   true,
	"LaunchDesktopItem":                    true,
	"LaunchDesktopChoices":                 true,
	"SetLaunchDesktop":                     true,
	"GetAsk":                               true,
	"GetOpenAsk":                           true,
	"AnswerAsk":                            true,
	"AnswerAskWithNote":                    true,
	"SaveAskDraft":                         true,
	"ListAutomationDefinitions":            true,
	"GetAutomationDefinition":              true,
	"ListAutomationRuns":                   true,
	"ListAutomationRunsWithOccurrenceKeys": true,
	"GetAutomationRun":                     true,
	"ApprovalRules":                        true,
	"RevokeApprovalRule":                   true,
	"GetCommandUsage":                      true,
	"RecordCommandUsage":                   true,
	"ModelCalls":                           true,
	"TaskCosts":                            true,
	"NoticeRunCost":                        true,
	"PairedSenders":                        true,
	"AddPairedSender":                      true,
	"RemovePairedSender":                   true,
	"Vents":                                true,
	"Vent":                                 true,
	"DeleteDismissedVents":                 true,
	"ListNotifications":                    true,
	"MarkNotificationRead":                 true,
	"MarkAllNotificationsRead":             true,
	"ViewAnswers":                          true,
	"SaveViewAnswer":                       true,
	"CommitViewFiles":                      true,
	"RecordViewSent":                       true,
	"StartViewCommands":                    true,
	"AttnDocSidecar":                       true,
	"SaveAttnDocSidecar":                   true,
	"AppendAttnDocSidecarOp":               true,
	"AttnDocSidecarOpsSince":               true,
	"FindAttnDocSidecarOpByID":             true,
	"DeleteAttnDocSidecar":                 true,
	"QuickCapture":                         true,
	"QuickCaptures":                        true,
	"SaveQuickCapture":                     true,
	"QuickCaptureReplay":                   true,
	"Attachment":                           true,
	"AttachmentsOwnedBy":                   true,
	"Artifact":                             true,
	"LiveArtifacts":                        true,
	"Bots":                                 true,
	"PhonePairings":                        true,
	"ActivePhonePairings":                  true,
	"GetRecentFiles":                       true,
	"GetRecentLocations":                   true,
	"RecordFileActivity":                   true,
	"UpsertRecentLocation":                 true,
	"SavedCheckouts":                       true,
	"SavedCheckoutsFor":                    true,
	"GetDelegationOperation":               true,
}

var allowedUnscopedHandlerStoreCalls = map[string]string{
	"internal/daemon/daemon.go (*Daemon).handleQuery":               "unscoped human CLI fallback when callerProfile is empty; uses d.profileStore(callerProfile).ListSessions otherwise",
	"internal/daemon/session_ledger.go (*Daemon).handleSessionShow": "unscoped human CLI fallback when callerProfile is empty; uses d.profileStore(callerProfile).SessionLedgerEntry otherwise",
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
	paths, err := filepath.Glob(filepath.Join(dir, "*.go"))
	if err != nil {
		return nil, err
	}
	if len(paths) == 0 {
		return nil, fmt.Errorf("no Go files in %s; run from the repository root", dir)
	}
	fset := token.NewFileSet()
	var violations []string
	usedStdio := map[string]bool{}
	usedGlobal := map[string]bool{}
	usedMatching := map[string]bool{}
	usedClientLoopSend := map[string]bool{}
	usedUnscopedHandler := map[string]bool{}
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
			inProjection := strings.HasPrefix(bareName, "project") || bareName == "buildWireProjections"
			inWSHub := strings.HasPrefix(name, "(*wsHub).")
			isRequestHandler := funcTakesParamType(fn, "wsClient") || funcTakesParamType(fn, "net.Conn")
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
					if isRequestHandler && isRawProfileScopedStoreCall(sel) {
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
	for cmd := range wsRegistered {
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

	var violations []string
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

func isRawProfileScopedStoreCall(sel *ast.SelectorExpr) bool {
	if !profileScopedStoreMethods[sel.Sel.Name] {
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
