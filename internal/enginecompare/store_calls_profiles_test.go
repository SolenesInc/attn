package enginecompare_test

import (
	"maps"
	"time"

	"github.com/victorarias/attn/internal/storeplay"
)

const defaultProfile = "profile-00000000-0000-0000-0000-000000000000"

// arrangedSeeds give profile-work desktops with tiles. The calls leave profile-still alone but for its order, and may
// delete the spare ones. Each session keeps a terminal that no call takes from it, because an id made up for a new one
// would sort differently in the two stores. The migration is over, because it places several sessions at one moment.
func arrangedSeeds() []storeplay.Seed {
	var seeds []storeplay.Seed
	for _, statement := range []string{
		`UPDATE profile_migration SET launch_review_complete = 1`,
		`UPDATE profiles SET current_desktop_id = 'profile-work/desktop_1' WHERE id = 'profile-work'`,
		`INSERT INTO profiles (id, name, current_desktop_id, last_used_at, created_at) VALUES ('profile-still', 'Still', 'still-1', '', '2025-01-02T00:00:00Z'), ('profile-spare-1', 'Spare 1', 'spare-1', '', '2025-01-03T00:00:00Z'), ('profile-spare-2', 'Spare 2', 'spare-2', '', '2025-01-04T00:00:00Z')`,
		`INSERT INTO desktops (id, profile_id, name, kind, order_key, tree_json, active_pane_id, created_at, updated_at) VALUES ('profile-work/home', 'profile-work', '', 'home', '9', '', '', '', ''),
			('profile-work/desktop_1', 'profile-work', '', 'desktop', 'i', '{"type":"split","split_id":"sp-1","direction":"vertical","ratio":0.4,"children":[{"type":"pane","pane_id":"p-1"},{"type":"split","split_id":"sp-2","direction":"horizontal","ratio":0.5,"children":[{"type":"pane","pane_id":"p-2"},{"type":"tile","tile_id":"w-1","tile_kind":"markdown","tile_params":"/a <b>.md"}]}]}', 'p-1', '', ''),
			('profile-work/desktop_2', 'profile-work', 'Second', 'desktop', 'r', '{"type":"pane","pane_id":"p-3"}', 'p-3', '', ''), ('named', 'profile-work', 'Named', 'desktop', 'v', '', '', '', ''),
			('still-1', 'profile-still', 'One', 'desktop', 'i', '', '', '', ''), ('still-2', 'profile-still', 'Two', 'desktop', 'r', '', '', '', ''), ('still-3', 'profile-still', 'Three', 'desktop', 'v', '', '', '', ''), ('spare-1', 'profile-spare-1', '', 'desktop', 'i', '', '', '', ''), ('spare-2', 'profile-spare-2', '', 'desktop', 'i', '', '', '', '')`,
		`INSERT INTO terminal_bindings (terminal_id, session_id) VALUES ('kept-here', 'here'), ('kept-here2', 'here2'), ('kept-there', 'there'), ('kept-there2', 'there2')`,
		`INSERT INTO sessions (id, user_label, directory, agent, profile_id, host, closed_at) SELECT 's-' || value, '', '/srv/s', 'claude', 'profile-work', 'box', '' FROM json_each('[1,2,3,4,5,6]')`,
		`INSERT INTO terminal_bindings (terminal_id, session_id) SELECT 'kept-' || id, id FROM sessions WHERE id LIKE 's-%'`,
		`INSERT INTO desktop_panes (pane_id, desktop_id, kind, session_id, runtime_id, status, created_at, updated_at) VALUES ('p-1', 'profile-work/desktop_1', 'agent', 'here2', 'kept-here2', 'ready', '2025-01-01T00:00:00Z', ''), ('p-2', 'profile-work/desktop_1', 'agent', 'there', 'kept-there', 'ready', '2025-01-02T00:00:00Z', ''), ('p-3', 'profile-work/desktop_2', 'agent', 'there2', 'kept-there2', 'ready', '2025-01-03T00:00:00Z', '')`,
		`INSERT INTO sessions (id, user_label, directory, agent, profile_id, host, closed_at) VALUES ('of-spare-1', '', '', 'claude', 'profile-spare-1', 'box', '2025-01-02T00:00:00Z'), ('of-spare-2', '', '', 'claude', 'profile-spare-2', 'box', '2025-01-02T00:00:00Z')`,
		`INSERT INTO asks (id, session_id, address, subject, markdown, base_dir, created_at, host, answered_at, answers) VALUES ('ask-open', 'here2', 'session:here', '', '', '', '', 'box', '', ''), ('ask-answered', 'here2', 'session:here', '', '', '', '', 'box', '2025-01-01T00:00:00Z', '[]'), ('ask-1', 'of-spare-1', 'session:here', '', '', '', '', 'box', '', ''), ('ask-2', 'of-spare-2', 'session:here', '', '', '', '', 'box', '', '')`,
		`INSERT INTO automation_definitions (id, name, enabled, revision, spec_json, created_at, updated_at, profile_id) VALUES (21, 'Nightly', 1, 1, '{}', '', '', 'profile-work'), (22, 'To a member', 1, 1, '{"member":"ada"}', '', '', 'profile-work')`,
		`INSERT INTO crew_members (member_key, profile_id, name) VALUES ('ada', 'profile-work', 'Ada'), ('bee', 'profile-work', 'Bee'), ('eve', '` + defaultProfile + `', 'Eve'), ('s-work', 'profile-work', 'S')`,
		`INSERT INTO launch_desktops VALUES ('crew', 'ada', 'named', 1), ('automation', '21', 'missing', 0)`,
		`INSERT INTO document_collections (id, namespace, collection, fields_json, text_json, updated_at) VALUES (7, 'core/garden', 'seeds', '[]', '[]', '')`,
		`CREATE TABLE doc_7 (id TEXT NOT NULL PRIMARY KEY, body TEXT NOT NULL, rev INTEGER NOT NULL DEFAULT 1, created_at TEXT NOT NULL, updated_at TEXT NOT NULL) WITHOUT ROWID`,
		`INSERT INTO doc_900 (id, body, rev, created_at, updated_at) VALUES ('ada', '{}', 1, '', ''), ('bee', '{}', 1, '', '')`,
		`INSERT INTO doc_7 (id, body, created_at, updated_at) VALUES ('s-1', '{"profile_id":"profile-spare-1","status":"harvested"}', '', ''), ('s-here', '{"profile_id":"` + defaultProfile + `","status":"growing"}', '', '')`,
		`INSERT INTO delegation_operations (request_id, operation_id, request_json, state, progress, session_id, created_at, updated_at) VALUES ('d-1', 'd-1', '{"profile_id":"profile-x"}', 'accepted', '', 'nobody', '', '')`,
	} {
		seeds = append(seeds, storeplay.Seed{File: "home", SQL: statement})
	}
	return seeds
}

func (p picker) ownProfile() string {
	return p.one("profile-work", "profile-work", "profile-work", "profile-work", "profile-work", defaultProfile, "profile-spare-1", "nobody")
}

func (p picker) desktop() string {
	return p.one("profile-work/desktop_1", "profile-work/desktop_1", "profile-work/desktop_1", "profile-work/desktop_2", "profile-work/desktop_2", "profile-work/desktop_3", "profile-work/desktop_4", "named", "profile-work/home", defaultProfile+"/desktop_1", "nothing")
}

func (p picker) leaf() string { return p.one("w-1", "w-2", "w-3", "w-4", "w-5", "p-1", "x") }

// tile is mostly one that the arrangements put there.
func (p picker) tile() (desktop, leaf string) {
	if p.Intn(5) == 0 {
		return p.desktop(), p.leaf()
	}
	return "profile-work/desktop_1", p.leaf()
}

// placeable is mostly a session that can stand on a desktop of profile-work.
func (p picker) placeable() string {
	return p.one("s-1", "s-2", "s-3", "s-4", "s-5", "s-6", "here2", "there", "here", p.session())
}

func (p picker) terminal() string { return p.one("t-1", "t-2", "t-3", "t-4", "t-5", "") }

func (p picker) direction() string { return p.one("vertical", "vertical", "horizontal", "") }

func (p picker) share() float64 { return float64(p.Intn(9)) / 8 }

// arrangement is most of the tiles in some order, side by side or stacked, with here2 beside them for some.
func (p picker) arrangement() map[string]any {
	leaves := []any{}
	for _, n := range p.Perm(5) {
		if p.Intn(5) > 0 {
			id := "w-" + string(rune('1'+n))
			leaves = append(leaves, map[string]any{"type": "tile", "tile_id": id, "tile_kind": "markdown", "tile_params": "/" + id})
		}
	}
	out := map[string]any{"active_pane_id": p.leaf()}
	if p.Intn(4) == 0 {
		leaves = append(leaves, map[string]any{"type": "pane", "pane_id": "p-1"})
		out["panes"] = []any{map[string]any{"pane_id": "p-1", "kind": "agent", "session_id": "here2", "runtime_id": "kept-here2"}}
	}
	if len(leaves) == 0 {
		return out
	}
	tree := leaves[0]
	for n, leaf := range leaves[1:] {
		tree = map[string]any{"type": "split", "split_id": "sp-" + string(rune('1'+n)), "direction": p.one("vertical", "horizontal"), "ratio": 0.5, "children": []any{tree, leaf}}
	}
	out["tree"] = tree
	return out
}

func (p picker) leafMove() map[string]any {
	source, leaf := p.tile()
	out := map[string]any{"source_desktop_id": source, "leaf_id": leaf, "direction": p.direction(), "before": p.flip(), "leaf_share": p.share(), "activate": p.flip(), "whole_column": p.Intn(4) == 0, "use_active_anchor": p.Intn(3) == 0}
	switch p.Intn(5) {
	case 0:
		out["target_shortcut_slot"] = p.Intn(6)
	case 1, 2:
		out["target_desktop_id"] = out["source_desktop_id"]
	default:
		out["target_desktop_id"] = p.desktop()
	}
	if p.flip() {
		out["anchor_id"] = p.leaf()
	}
	return out
}

func (p picker) launchItem() (kind, id string) {
	if p.Intn(3) == 0 {
		return "automation", p.one("21", "21", "22", "99")
	}
	return p.one("crew", "crew", "crew", "crew", "crew", "other"), p.one("ada", "bee", "eve", "nobody")
}

func (p picker) launchSetting() map[string]any {
	switch p.Intn(4) {
	case 0:
		return map[string]any{"own": true}
	case 1:
		return map[string]any{"desktop_name": p.one("Fresh", " Fresh "), "desktop_id": p.one("profile-work/desktop_5", "")}
	}
	return map[string]any{"desktop_id": p.one(p.desktop(), p.desktop(), p.desktop(), "")}
}

func (p picker) crewSettings() []any {
	collection, table, id, body := "members", "doc_900", p.one("ada", "bee", "nobody"), p.one("{}", `{"name":"A <b>"}`)
	namespace := "core/crew"
	if p.flip() {
		namespace, collection, table, id = "core/garden", "seeds", "doc_7", p.one("s-work", "s-work", "s-here")
		body = `{"id":"` + id + `","profile_id":"` + p.one("profile-work", "profile-work", "profile-work", defaultProfile, "") + `","status":"growing"` + p.one("", `,"tender":"session:`+p.session()+`"`, `,"tender":"member:`+p.one("ada", "eve", "nobody")+`"`, `,"edges":[{"type":"blocks","to":"s-here"}]`) + "}"
	}
	write := map[string]any{"schema": map[string]any{"namespace": namespace, "collection": collection, "table": table}, "id": id, "body": body}
	if p.Intn(4) == 0 {
		write["expected"] = p.Intn(4)
	}
	fact := map[string]any{"name": "document.changed", "subject": namespace + "/" + collection + "/" + id, "payload": `{"namespace":"` + namespace + `","collection":"` + collection + `","id":"` + id + `"}`}
	return append([]any{write, fact, p.at(), p.launchSetting()}, p.facts()...)
}

func (p picker) dispatchers() any {
	out := map[string]any{}
	for range p.Intn(4) {
		out[p.session()] = p.session()
	}
	return out
}

func init() {
	madeUpStoreSeeds = append(madeUpStoreSeeds, arrangedSeeds()...)
	maps.Copy(seldom, map[string]bool{"RemoveLeaf": true})
	onDesktop := func(p picker) []any { return []any{p.desktop()} }
	onLeaf := func(p picker) []any {
		desktop, leaf := p.tile()
		return []any{desktop, leaf}
	}
	ofProfile := func(p picker) []any { return []any{p.ownProfile()} }
	ofSession := func(p picker) []any { return []any{p.session()} }
	ofItem := func(p picker) []any {
		kind, id := p.launchItem()
		return []any{kind, id}
	}
	maps.Copy(madeUpCalls, map[string]func(p picker) []any{
		"CreateProfile": func(p picker) []any {
			return []any{p.one("New ", "New ", "work", " ") + p.one("", "1", "2", "3"), p.one("profile.created", "")}
		},
		"LiveProfile":             ofProfile,
		"GetProfile":              ofProfile,
		"ListProfiles":            func(p picker) []any { return []any{p.flip()} },
		"MostRecentlyUsedProfile": nothing,
		"RenameProfile": func(p picker) []any {
			return append([]any{p.one("profile-still", "profile-still", p.ownProfile()), p.one("Still", "Job", "work", " A <b> ", ""), 1 + p.Intn(4)}, p.facts()...)
		},
		"SelectProfile":         ofProfile,
		"ProfileArrangement":    func(p picker) []any { return []any{p.one(p.ownProfile(), "profile-still")} },
		"ProfileArrangementSeq": ofProfile,
		"ArrangementCursor.MovesSince": func(p picker) []any {
			return []any{p.Intn(4), p.Intn(4)}
		},
		"ProfileSessionIDs": ofProfile,
		"DeleteProfile": func(p picker) []any {
			out := []any{p.one("profile-spare-1", "profile-spare-1", "profile-spare-2", "profile-work"), 1 + p.Intn(3)/2, p.Intn(8) / 7}
			if p.flip() {
				out = append(out, map[string]any{"ask_closed": "ask.closed", "phones_changed": p.one("phones.changed", ""), "profile_deleted": "profile.deleted"})
			}
			return out
		},
		"ProfileChiefs":  nothing,
		"CreateDesktop":  func(p picker) []any { return []any{p.ownProfile(), p.one("", " New "), p.Intn(11), p.flip()} },
		"GetDesktop":     onDesktop,
		"RenameDesktop":  func(p picker) []any { return []any{p.desktop(), p.one("", "Named", " A <b> ")} },
		"ReorderDesktop": func(p picker) []any { return []any{p.desktop(), p.one("", p.desktop()), p.one("", p.desktop())} },
		"SetDesktopOrder": func(p picker) []any {
			return []any{"profile-still", []string{p.one("still-1", "still-2"), "still-3", p.one("still-1", "still-2")}}
		},
		"CloseDesktop": func(p picker) []any {
			return []any{p.one("profile-work/desktop_6", "profile-work/desktop_7", "profile-work/desktop_8", "profile-work/desktop_9", p.desktop()), 1 + p.Intn(2)}
		},
		"SetCurrentDesktop": func(p picker) []any { return []any{p.ownProfile(), p.desktop()} },
		"SetActivePane":     onLeaf,
		"ShowLeaf":          onLeaf,
		"ShowSession":       func(p picker) []any { return []any{p.placeable()} },
		"EditDesktopArrangement": func(p picker) []any {
			return []any{p.one("profile-work/desktop_1", "profile-work/desktop_1", "profile-work/desktop_1", p.desktop()), p.arrangement()}
		},
		"LaunchDesktop":         func(p picker) []any { return []any{p.ownProfile(), p.one(p.desktop(), "")} },
		"RemoveLeaf":            onLeaf,
		"SetDesktopWantedWidth": func(p picker) []any { return append(onLeaf(p), 40*p.Intn(6)-1, 200) },
		"SetDesktopAccordion":   func(p picker) []any { return append(onLeaf(p), p.flip()) },
		"PopOutLeaf": func(p picker) []any {
			return append(onLeaf(p), map[string]any{"x": p.share(), "width": 100 * p.Intn(6), "height": 200.5})
		},
		"BringBackLeaf": onLeaf,
		"SetDesktopSplitRatio": func(p picker) []any {
			return []any{p.one("profile-work/desktop_1", "profile-work/desktop_1", p.desktop()), p.one("sp-1", "sp-2", "sp-3", "x"), p.share()}
		},
		"MoveLeafInStack": func(p picker) []any { return append(onLeaf(p), p.flip()) },
		"MoveLeaf":        func(p picker) []any { return []any{p.leafMove()} },
		"MoveLeafGroup":   func(p picker) []any { return []any{p.leafMove(), p.dispatchers()} },
		"MoveTerminalToDesktop": func(p picker) []any {
			session := p.placeable()
			return []any{p.one("kept-"+session, "kept-"+session, p.terminal()), session, p.desktop(), p.text()}
		},
		"TileProfileID":           func(p picker) []any { return []any{p.leaf()} },
		"SessionProfileID":        ofSession,
		"SessionPlacement":        ofSession,
		"RemoveTerminalTile":      func(p picker) []any { return []any{p.terminal()} },
		"ListHomeDesktop":         func(p picker) []any { return []any{p.flip()} },
		"HomeDesktop":             ofProfile,
		"ResetHomeDesktop":        ofProfile,
		"SetDesktopNarrowestCols": func(p picker) []any { return []any{p.desktop(), 40*p.Intn(4) - 1} },
		"PlaceLaunchedSession": func(p picker) []any {
			return []any{map[string]any{"desktop_id": p.one(p.desktop(), p.desktop(), ""), "session_id": p.placeable(), "kind": p.one("agent", "", "", "chat"), "runtime_id": p.terminal(), "anchor_pane_id": p.one(p.leaf(), ""),
				"direction": p.direction(), "new_pane_share": p.share(), "title": p.text(), "status": p.one("ready", ""), "focus": p.flip(), "adds_terminal": p.flip()}}
		},
		"ProfileSetting":    func(p picker) []any { return []any{p.ownProfile(), p.setting()} },
		"SetProfileSetting": func(p picker) []any { return append([]any{p.ownProfile(), p.setting(), p.text()}, p.facts()...) },
		"SetProfileSettings": func(p picker) []any {
			return append([]any{p.ownProfile(), p.some(3, func() any { return map[string]any{"key": p.setting(), "value": p.text()} })}, p.facts()...)
		},
		"FinishPendingProfileMigration": nothing,
		"GardenSessionProfileIDs":       func(p picker) []any { return []any{p.some(4, func() any { return p.session() })} },
		"LaunchDesktopLabel":            onDesktop,
		"LaunchDesktopItem":             ofItem,
		"LaunchDesktopItems":            ofProfile,
		"LaunchDesktopChoices":          ofItem,
		"SetLaunchDesktop":              func(p picker) []any { return append(append(ofItem(p), p.launchSetting()), p.facts()...) },
		"PlaceBackgroundSession": func(p picker) []any {
			kind, id := p.launchItem()
			if p.Intn(4) == 0 {
				kind, id = "", ""
			}
			return []any{p.placeable(), p.one("agent", "agent", "chat"), p.one(p.terminal(), ""), kind, id, p.flip()}
		},
		"CommitCrewSettings":  picker.crewSettings,
		"OnEmptyDesktop":      func(picker) []any { return []any{nil} },
		"RemoveEmptyDesktops": func(p picker) []any { return []any{int64(p.Intn(2)) * int64(time.Hour)} },
		"PlaceInAsk": func(p picker) []any {
			return []any{p.session(), p.terminal(), p.one("ask-open", "ask-answered", "nothing")}
		},
		"PlaceInMoveCheck": func(p picker) []any { return []any{p.session(), p.terminal(), p.one("check-1", "check-2")} },
		"PlaceInChatSignIn": func(p picker) []any {
			return []any{p.session(), p.terminal(), map[string]any{"agent": p.one("claude", "codex")}}
		},
		"TerminalsOfMoveChecks":    func(p picker) []any { return []any{p.one("box", "nobody", "00000000-0000-0000-0000-000000000000")} },
		"TerminalsOfAllMoveChecks": nothing,
		"TerminalsOfClosedAsks":    nothing,
		"SessionLabels":            ofSession,
		"DefaultSessionLabel":      func(p picker) []any { return []any{p.one("/srv/app", "/", "", "."), p.session()} },
		"SessionLabelIsPlaceholder": func(p picker) []any {
			return []any{p.one("app", " s-1a2b3c ", "deploy", "ABC-1", "0a1b2c3d", "A name"), p.one("/srv/app", "/"), p.session()}
		},
	})
}
