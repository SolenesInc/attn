package main

import (
	"fmt"
	"go/ast"
	"go/constant"
	"go/token"
	"go/types"
	"os"
	"path/filepath"
	"sort"
	"strings"

	"golang.org/x/tools/go/packages"
)

const (
	storePkg  = "./internal/store"
	daemonPkg = "./internal/daemon"
	storeDir  = "internal/store"
	daemonDir = "internal/daemon"
)

var persistentFacts = map[string]bool{
	"ask.opened":                     true,
	"artifact.changed":               true,
	"ask.closed":                     true,
	"ask.amended":                    true,
	"ask.command.ended":              true,
	"vent.changed":                   true,
	"profile.created":                true,
	"profile.renamed":                true,
	"profile.deleted":                true,
	"crew.registered":                true,
	"crew.bound":                     true,
	"crew.released":                  true,
	"crew.updated":                   true,
	"notification.created":           true,
	"notification.read":              true,
	"document.changed":               true,
	"document.collection.removed":    true,
	"document.collection.redeclared": true,
	"automation.changed":             true,
	"worktree.created":               true,
	"delegation.preferences.changed": true,
	"session.cap.changed":            true,
}

var allowedNonAtomic = map[string]string{
	"internal/daemon/activity.go (*Daemon).clearAllSessionActivity":                               "legacy non-atomic write; pass store.BusEvent into UpdateSessionActivity and call d.announceCommitted()",
	"internal/daemon/activity.go (*Daemon).runActivityClear":                                      "legacy non-atomic write; pass store.BusEvent into UpdateSessionActivity and call d.announceCommitted()",
	"internal/daemon/activity.go (*Daemon).sessionActivityHandler":                                "legacy non-atomic write; pass store.BusEvent into UpdateSessionActivityForConversation and call d.announceCommitted()",
	"internal/daemon/agent_inbox.go (*Daemon).agentInboxEntry":                                    "legacy non-atomic write; pass store.BusEvent into ReadInboxItem and call d.announceCommitted()",
	"internal/daemon/automations_broadcast.go (*Daemon).broadcastAutomationsChanged":              "legacy non-atomic write; commit FactAutomationChanged inside automation store writes and call d.announceCommitted()",
	"internal/daemon/brout_manage.go (*Daemon).convertTypeSafeKeyWith":                            "legacy non-atomic write; commit FactSettingChanged inside secret/setting removal and call d.announceCommitted()",
	"internal/daemon/commands_delegate_roles.go (*Daemon).commitDelegationPreferences":            "legacy non-atomic write; pass store.BusEvent into SaveDelegationPreferences and call d.announceCommitted()",
	"internal/daemon/commands_delegate_roles.go (*Daemon).delegateRolesCommands":                  "legacy non-atomic write; pass store.BusEvent into RollbackDelegationPreferences and call d.announceCommitted()",
	"internal/daemon/conversation_keep.go (*Daemon).keepConversations":                            "legacy non-atomic write; pass store.BusEvent into PutKeptConversation and call d.announceCommitted()",
	"internal/daemon/conversation_ledger.go (*Daemon).forgetConversation":                         "legacy non-atomic write; pass store.BusEvent into ForgetKeptConversation and call d.announceCommitted()",
	"internal/daemon/conversation_ledger.go (*Daemon).keepConversation":                           "legacy non-atomic write; pass store.BusEvent into PinConversation/UnpinConversation and call d.announceCommitted()",
	"internal/daemon/daemon.go (*Daemon).fetchPRDetailsImmediate":                                 "publishes ephemeral FactRateLimited on GitHub 429; SetPRHot is an unrelated poll-heat cache update",
	"internal/daemon/daemon.go (*Daemon).forgetPRsOfHostsOtherThan":                               "legacy non-atomic write; pass store.BusEvent into ForgetPRsOfHostsOtherThan and call d.announceCommitted()",
	"internal/daemon/daemon.go (*Daemon).handleInjectTestPR":                                      "test-only PR injection handler",
	"internal/daemon/daemon.go (*Daemon).handleInjectTestSession":                                 "test-only session injection handler",
	"internal/daemon/delegation_preferences.go (*Daemon).handleDelegationPreferencesSave":         "legacy non-atomic write; pass store.BusEvent into SaveDelegationPreferences and call d.announceCommitted()",
	"internal/daemon/home_update.go (*Daemon).setUpdateRow":                                       "legacy non-atomic write; pass store.BusEvent into SetUpdateRunOutpost and call d.announceCommitted()",
	"internal/daemon/inbox_delivery.go (*Daemon).ringSessionLocked":                               "legacy non-atomic write; pass store.BusEvent into RingSession and call d.announceCommitted()",
	"internal/daemon/inbox_delivery.go (*Daemon).settleInboxRing":                                 "legacy non-atomic write; pass store.BusEvent into PlaceHeldRing and call d.announceCommitted()",
	"internal/daemon/launch.go (*Daemon).openFailedLaunchTurn":                                    "legacy non-atomic write; pass store.BusEvent into SetTurn and call d.announceCommitted()",
	"internal/daemon/launch.go (*Daemon).settleFailedLaunchTurn":                                  "legacy non-atomic write; pass store.BusEvent into SetTurn and call d.announceCommitted()",
	"internal/daemon/server_adopt.go (*Daemon).commitLocalAdoption":                               "legacy non-atomic write; pass store.BusEvent into CommitAdoption and call d.announceCommitted()",
	"internal/daemon/session_context_cap.go (*Daemon).setSessionContextWindowCap":                 "legacy non-atomic write; pass store.BusEvent into SetSessionContextWindowCap and call d.announceCommitted()",
	"internal/daemon/session_pull_request_refresh.go (*Daemon).refreshSessionPullRequestsContext": "legacy non-atomic write; pass store.BusEvent into UpdateSessionPullRequestStatus and call d.announceCommitted()",
	"internal/daemon/session_pull_requests.go (*Daemon).watchSessionPullRequest":                  "legacy non-atomic write; pass store.BusEvent into WatchPullRequest and call d.announceCommitted()",
	"internal/daemon/turn.go (*Daemon).setSessionPriority":                                        "legacy non-atomic write; pass store.BusEvent into SetSessionPriority and call d.announceCommitted()",
	"internal/daemon/update_run.go (*Daemon).requestUpdate":                                       "legacy non-atomic write; pass store.BusEvent into AddUpdateRequest and call d.announceCommitted()",
	"internal/daemon/update_run.go (*Daemon).setUpdatePhase":                                      "legacy non-atomic write; pass store.BusEvent into SetUpdateRunPhase and call d.announceCommitted()",
	"internal/daemon/vents.go (*Daemon).announceVentSends":                                        "legacy non-atomic write; commit FactVentChanged inside MarkVentsSent and call d.announceCommitted()",
	"internal/daemon/worktree_surface.go (*Daemon).setWorktreeKeepProtected":                      "legacy non-atomic write; pass store.BusEvent into SetWorktreePin and call d.announceCommitted()",
	"internal/daemon/worktree_sweep.go (*Daemon).forgetMissingRepository":                         "legacy non-atomic write; pass store.BusEvent into ForgetWorktreeRepository/AppendWorktreeSweepLog and call d.announceCommitted()",
	"internal/daemon/worktree_sweep.go (*Daemon).recordSweepVerdict":                              "legacy non-atomic write; pass store.BusEvent into SetWorktreeSweep and call d.announceCommitted()",
	"internal/daemon/worktree_sweep.go (*Daemon).recordSweptWorktreeFailure":                      "legacy non-atomic write; pass store.BusEvent into AppendWorktreeSweepLog and call d.announceCommitted()",
	"internal/daemon/worktree_sweep.go (*Daemon).recordWorktreeRemoval":                           "legacy non-atomic write; pass store.BusEvent into AppendWorktreeSweepLog and call d.announceCommitted()",
	"internal/daemon/ws_plugins.go (*Daemon).uninstallPlugin":                                     "uninstall deletes plugin files on disk; DeletePluginServerOwners only cleans leftover owner rows before FactPluginUninstalled",
	"internal/daemon/ws_pr.go (*Daemon).handleMuteAuthorWS":                                       "legacy non-atomic write; pass store.BusEvent into ToggleMuteAuthor and call d.announceCommitted()",
	"internal/daemon/ws_pr.go (*Daemon).handleMutePRWS":                                           "legacy non-atomic write; pass store.BusEvent into ToggleMutePR and call d.announceCommitted()",
	"internal/daemon/ws_pr.go (*Daemon).handleMuteRepoWS":                                         "legacy non-atomic write; pass store.BusEvent into ToggleMuteRepo and call d.announceCommitted()",
	"internal/daemon/ws_pr.go (*Daemon).handlePRVisitedWS":                                        "legacy non-atomic write; pass store.BusEvent into MarkPRVisited and call d.announceCommitted()",
}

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
	pkgs, err := packages.Load(cfg, storePkg, daemonPkg)
	if err != nil {
		return nil, err
	}
	var storeP, daemonP *packages.Package
	var loadErrors []string
	for _, pkg := range pkgs {
		for _, e := range pkg.Errors {
			loadErrors = append(loadErrors, e.Error())
		}
		if strings.HasSuffix(pkg.PkgPath, "/"+storeDir) {
			storeP = pkg
		} else if strings.HasSuffix(pkg.PkgPath, "/"+daemonDir) {
			daemonP = pkg
		}
	}
	if len(loadErrors) > 0 {
		return nil, fmt.Errorf("packages do not type-check:\n  %s", strings.Join(loadErrors, "\n  "))
	}
	if storeP == nil || daemonP == nil {
		return nil, fmt.Errorf("expected %s and %s; run from the repository root", storePkg, daemonPkg)
	}

	storeWrites, err := findStoreWrites(root, storeP)
	if err != nil {
		return nil, err
	}
	basePublish, batchPublish, publishWrappers := findPublishFns(daemonP)
	if basePublish == nil || batchPublish == nil {
		return nil, fmt.Errorf("could not locate (*Daemon).publishFact and (*Daemon).publishFacts in %s", daemonPkg)
	}

	var violations []string
	usedNonAtomic := map[string]bool{}
	for _, file := range daemonP.Syntax {
		relPath, ok, err := pkgRelPath(root, daemonP.Fset, file, daemonDir)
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

			violations = append(violations, loopPublishViolations(daemonP.Fset, daemonP.TypesInfo, fn.Body, relPath, name, batchPublish, publishWrappers)...)

			if atomicFound := nonAtomicViolations(daemonP.Fset, daemonP.TypesInfo, fn.Body, relPath, name, basePublish, batchPublish, publishWrappers, storeWrites); len(atomicFound) > 0 {
				if allowedNonAtomic[key] != "" {
					usedNonAtomic[key] = true
				} else {
					violations = append(violations, atomicFound...)
				}
			}
		}
	}
	for key := range allowedNonAtomic {
		if !usedNonAtomic[key] {
			violations = append(violations, key+": non-atomic allowance names no function that breaks this rule; remove it")
		}
	}
	sort.Strings(violations)
	return violations, nil
}

func pkgRelPath(root string, fset *token.FileSet, file *ast.File, dir string) (string, bool, error) {
	filename := fset.Position(file.Pos()).Filename
	relPath, err := filepath.Rel(root, filename)
	if err != nil {
		return "", false, err
	}
	relPath = filepath.ToSlash(relPath)
	base := filepath.Base(relPath)
	if !strings.HasPrefix(relPath, dir+"/") || strings.HasSuffix(base, "_test.go") {
		return "", false, nil
	}
	return relPath, true, nil
}

type storeWriteInfo struct {
	factParamIdx int
}

func findStoreWrites(root string, pkg *packages.Package) (map[*types.Func]storeWriteInfo, error) {
	decls := map[*types.Func]*ast.FuncDecl{}
	for _, file := range pkg.Syntax {
		relPath, ok, err := pkgRelPath(root, pkg.Fset, file, storeDir)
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
			if obj, ok := pkg.TypesInfo.Defs[fn.Name].(*types.Func); ok {
				decls[obj] = fn
			}
		}
	}

	mutates := map[*types.Func]bool{}
	callers := map[*types.Func][]*types.Func{}
	for fnObj, decl := range decls {
		ast.Inspect(decl.Body, func(n ast.Node) bool {
			call, ok := n.(*ast.CallExpr)
			if !ok {
				return true
			}
			target := calledFunc(pkg.TypesInfo, call)
			if target == nil {
				return true
			}
			if isSQLiteWriteCall(target) {
				mutates[fnObj] = true
				return true
			}
			if _, internal := decls[target]; internal && !isReadTxWrapper(target) {
				callers[target] = append(callers[target], fnObj)
			}
			return true
		})
	}

	queue := make([]*types.Func, 0, len(mutates))
	for fn := range mutates {
		queue = append(queue, fn)
	}
	for len(queue) > 0 {
		cur := queue[0]
		queue = queue[1:]
		for _, caller := range callers[cur] {
			if !mutates[caller] {
				mutates[caller] = true
				queue = append(queue, caller)
			}
		}
	}

	out := map[*types.Func]storeWriteInfo{}
	for fn := range mutates {
		if !isExportedStoreMethod(fn) {
			continue
		}
		out[fn] = storeWriteInfo{factParamIdx: factParamIndex(fn)}
	}
	return out, nil
}

func isSQLiteWriteCall(fn *types.Func) bool {
	name := fn.Name()
	if name == "execLog" && fn.Pkg() != nil && strings.HasSuffix(fn.Pkg().Path(), "/"+storeDir) {
		return true
	}
	if name != "Exec" && name != "ExecContext" {
		return false
	}
	sig, ok := fn.Type().(*types.Signature)
	if !ok || sig.Recv() == nil {
		return false
	}
	recv := sig.Recv().Type().String()
	return strings.HasSuffix(recv, "database/sql.DB") ||
		strings.HasSuffix(recv, "database/sql.Tx") ||
		strings.HasSuffix(recv, "database/sql.Stmt") ||
		strings.Contains(recv, "/"+storeDir+".execer")
}

func isExportedStoreMethod(fn *types.Func) bool {
	if !fn.Exported() {
		return false
	}
	sig, ok := fn.Type().(*types.Signature)
	if !ok || sig.Recv() == nil {
		return false
	}
	named := namedType(sig.Recv().Type())
	return named != nil && named.Obj().Name() == "Store"
}

func factParamIndex(fn *types.Func) int {
	sig, ok := fn.Type().(*types.Signature)
	if !ok {
		return -1
	}
	params := sig.Params()
	for i := 0; i < params.Len(); i++ {
		p := params.At(i)
		if p.Name() == "closedAskFact" {
			return i
		}
		if typeMentionsBusEvent(p.Type()) {
			return i
		}
	}
	return -1
}

func isReadTxWrapper(fn *types.Func) bool {
	return fn.Name() == "profilesTx" || fn.Name() == "profilesTxSeq"
}

func typeMentionsBusEvent(t types.Type) bool {
	switch u := t.(type) {
	case *types.Named:
		name := u.Obj().Name()
		return (name == "BusEvent" || name == "SuccessionFacts") && u.Obj().Pkg() != nil && strings.HasSuffix(u.Obj().Pkg().Path(), "/"+storeDir)
	case *types.Alias:
		return typeMentionsBusEvent(types.Unalias(u))
	case *types.Pointer:
		return typeMentionsBusEvent(u.Elem())
	case *types.Slice:
		return typeMentionsBusEvent(u.Elem())
	case *types.Signature:
		for i := 0; i < u.Results().Len(); i++ {
			if typeMentionsBusEvent(u.Results().At(i).Type()) {
				return true
			}
		}
	}
	return false
}

func findPublishFns(pkg *packages.Package) (*types.Func, *types.Func, map[*types.Func]string) {
	var basePublish, batchPublish *types.Func
	for _, file := range pkg.Syntax {
		for _, decl := range file.Decls {
			fn, ok := decl.(*ast.FuncDecl)
			if !ok || fn.Recv == nil {
				continue
			}
			obj, ok := pkg.TypesInfo.Defs[fn.Name].(*types.Func)
			if !ok {
				continue
			}
			switch fn.Name.Name {
			case "publishFact":
				basePublish = obj
			case "publishFacts":
				batchPublish = obj
			}
		}
	}
	if basePublish == nil {
		return nil, nil, nil
	}
	wrappers := map[*types.Func]string{basePublish: "d.publishFact"}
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
				wrappers[obj] = fn.Name.Name
			}
		}
	}
	return basePublish, batchPublish, wrappers
}

func loopPublishViolations(fset *token.FileSet, info *types.Info, body *ast.BlockStmt, relPath, fnName string, batchPublish *types.Func, publishFns map[*types.Func]string) []string {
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
						label := publishFns[target]
						if target == batchPublish {
							label = "d.publishFacts"
						}
						if label != "" {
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

type scopeFindings struct {
	firstWriteLine int
	firstWriteName string
	firstPubLine   int
	firstPubName   string
	persistentHits []string
	hasBatchPub    bool
	batchEvents    []struct {
		line int
		name string
	}
}

func nonAtomicViolations(
	fset *token.FileSet,
	info *types.Info,
	body *ast.BlockStmt,
	relPath, fnName string,
	basePublish, batchPublish *types.Func,
	publishWrappers map[*types.Func]string,
	storeWrites map[*types.Func]storeWriteInfo,
) []string {
	var out []string
	var checkScope func(node ast.Node)
	checkScope = func(node ast.Node) {
		var s scopeFindings
		ast.Inspect(node, func(n ast.Node) bool {
			if n == nil {
				return false
			}
			if call, ok := n.(*ast.CallExpr); ok {
				if isAsyncLauncher(info, call) {
					for _, arg := range call.Args {
						if lit, ok := arg.(*ast.FuncLit); ok {
							checkScope(lit.Body)
						}
					}
					return false
				}
				target := calledFunc(info, call)
				if target != nil {
					if infoWrite, isWrite := storeWrites[target]; isWrite {
						passedFact := infoWrite.factParamIdx >= 0 && len(call.Args) > infoWrite.factParamIdx
						if !passedFact && s.firstWriteLine == 0 {
							s.firstWriteLine = fset.Position(call.Pos()).Line
							s.firstWriteName = "(*Store)." + target.Name()
						}
					}
					if target == basePublish {
						if s.firstPubLine == 0 {
							s.firstPubLine = fset.Position(call.Pos()).Line
							s.firstPubName = "d.publishFact"
						}
						if len(call.Args) > 0 {
							if name, ok := constString(info, call.Args[0]); ok && persistentFacts[name] {
								s.persistentHits = append(s.persistentHits, fmt.Sprintf(
									"%s:%d in %s: publishes persistent fact %q via d.publishFact; pass busFact(%q, ...) into the internal/store transaction and call d.announceCommitted()",
									relPath, fset.Position(call.Pos()).Line, fnName, name, name,
								))
							}
						}
					} else if target == batchPublish {
						s.hasBatchPub = true
						if s.firstPubLine == 0 {
							s.firstPubLine = fset.Position(call.Pos()).Line
							s.firstPubName = "d.publishFacts"
						}
					} else if label, ok := publishWrappers[target]; ok {
						if s.firstPubLine == 0 {
							s.firstPubLine = fset.Position(call.Pos()).Line
							s.firstPubName = label
						}
					} else if target.Name() == "busEventJSON" && target.Pkg() != nil && strings.HasSuffix(target.Pkg().Path(), "/"+daemonDir) && len(call.Args) > 0 {
						if name, ok := constString(info, call.Args[0]); ok && persistentFacts[name] {
							s.batchEvents = append(s.batchEvents, struct {
								line int
								name string
							}{line: fset.Position(call.Pos()).Line, name: name})
						}
					}
				}
			}
			if comp, ok := n.(*ast.CompositeLit); ok {
				if isBusEventLit(info, comp) {
					if name, ok := busEventLitName(info, comp); ok && persistentFacts[name] {
						s.batchEvents = append(s.batchEvents, struct {
							line int
							name string
						}{line: fset.Position(comp.Pos()).Line, name: name})
					}
				}
			}
			return true
		})

		out = append(out, s.persistentHits...)
		if s.hasBatchPub {
			for _, ev := range s.batchEvents {
				out = append(out, fmt.Sprintf(
					"%s:%d in %s: publishes persistent fact %q via d.publishFacts; commit store.BusEvent in the internal/store transaction and call d.announceCommitted()",
					relPath, ev.line, fnName, ev.name,
				))
			}
		}
		if s.firstWriteLine > 0 && s.firstPubLine > 0 && len(s.persistentHits) == 0 && !(s.hasBatchPub && len(s.batchEvents) > 0) {
			out = append(out, fmt.Sprintf(
				"%s:%d in %s: writes SQLite via %s (line %d) and publishes non-atomically via %s; pass store.BusEvent into %s and call d.announceCommitted()",
				relPath, s.firstPubLine, fnName, s.firstWriteName, s.firstWriteLine, s.firstPubName, s.firstWriteName,
			))
		}
	}
	checkScope(body)
	return out
}

func isAsyncLauncher(info *types.Info, call *ast.CallExpr) bool {
	fn := calledFunc(info, call)
	if fn == nil {
		return false
	}
	switch fn.Name() {
	case "Go", "AfterFunc", "every", "OnChange", "Subscribe", "Typed":
		return true
	}
	return false
}

func constString(info *types.Info, expr ast.Expr) (string, bool) {
	tv, ok := info.Types[expr]
	if !ok || tv.Value == nil || tv.Value.Kind() != constant.String {
		return "", false
	}
	return constant.StringVal(tv.Value), true
}

func isBusEventLit(info *types.Info, comp *ast.CompositeLit) bool {
	tv, ok := info.Types[comp]
	if !ok || tv.Type == nil {
		return false
	}
	named := namedType(tv.Type)
	return named != nil && named.Obj().Name() == "Event" && named.Obj().Pkg() != nil && strings.HasSuffix(named.Obj().Pkg().Path(), "/internal/bus")
}

func busEventLitName(info *types.Info, comp *ast.CompositeLit) (string, bool) {
	for _, elt := range comp.Elts {
		kv, ok := elt.(*ast.KeyValueExpr)
		if !ok {
			continue
		}
		if key, ok := kv.Key.(*ast.Ident); ok && key.Name == "Name" {
			return constString(info, kv.Value)
		}
	}
	return "", false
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
