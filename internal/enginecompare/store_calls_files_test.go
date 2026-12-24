package enginecompare_test

import (
	"fmt"
	"maps"
	"os"

	"github.com/victorarias/attn/internal/storeplay"
)

const thisMachine = "00000000-0000-0000-0000-000000000000"

func (p picker) worktreePath() string { return p.one("/w/1", "/w/2", "/w/3", "/w/4", "/w/nothing") }

func (p picker) checkoutRepo() string { return p.one("/r1", "/r1", "/r2") }

func (p picker) branch() string { return p.one("main", "b1", "b2", "a <b>", "") }

func (p picker) setupPlugins() map[string]any {
	return map[string]any{"Known": p.flip(), "Plugins": p.some(2, func() any { return p.one("p", "q <1>") })}
}

func (p picker) givenWorktree() map[string]any {
	return map[string]any{"path": p.worktreePath(), "branch": p.branch(), "main_repo": p.checkoutRepo(), "created_at": "2025-01-01T05:30:0" + fmt.Sprint(p.Intn(10)) + "+05:30", "origin": p.one("attn", "git", ""), "Setup": p.setupPlugins()}
}

func (p picker) generation() string { return p.one("g1", "g2", "g3", "g4", "g5") }

func (p picker) phase() string { return p.one("saving", "saving", "saved", "restoring") }

// savedCheckout is mostly of one folder and branch, so that a later one supersedes an earlier one.
func (p picker) savedCheckout() map[string]any {
	return map[string]any{"Generation": p.generation(), "MainRepo": p.one("/r1", "/r1", "/r1", "/r2"), "Path": p.one("/w/1", "/w/1", "/w/1", "/w/2"), "Branch": p.one("main", "main", "main", "b1"), "Ref": p.text(), "Commit": p.text(), "Head": p.text(), "GitDir": "/g", "Owner": p.one("profile-work", ""),
		"Ignored": p.some(2, func() any { return p.text() }), "Plugins": p.setupPlugins(),
		"Setup": p.some(2, func() any {
			setup := map[string]any{"plugin": p.text(), "rebuildable": p.some(2, func() any { return map[string]any{"path": p.text(), "from": p.one("", "x"), "sha256": p.one("", "0")} })}
			if p.flip() {
				setup["setup"] = []any{p.text(), p.Intn(9), nil, map[string]any{"b": 1.5, "a": p.flip()}}
			}
			return setup
		})}
}

// fileUse is in a year to come for the profile that is read, where the order of the files does not depend on the time
// that passes between the two stores.
func (p picker) fileUse() map[string]any {
	year, profile := "2099", "profile-work"
	if p.Intn(4) == 0 {
		year, profile = "2024", "profile-other"
	}
	return map[string]any{"ProfileID": profile, "Host": p.one("box", thisMachine, ""), "Path": p.one("/f/1", "/f/2", "/f/3", "/f/4"), "Source": p.one("opened", "edited"), "SessionID": p.one("here", "there", ""),
		"At": fmt.Sprintf("%s-01-0%dT%02d:%02d:%02d.%dZ", year, 1+p.Intn(9), p.Intn(24), p.Intn(60), p.Intn(60), p.Intn(10))}
}

func (p picker) prID() string { return fmt.Sprintf("%s:%s#%d", p.prHost(), p.prRepo(), p.prNumber()) }

// prNumber is of few, so that a look for one pull request mostly finds it.
func (p picker) prNumber() int { return 1 + p.Intn(2) }

func (p picker) prHost() string { return p.one("github.com", "github.com", "git.example.com") }

func (p picker) prRepo() string { return p.one("o/a", "o/b", "o/muted") }

func (p picker) pr(host string) map[string]any {
	repo, number := p.prRepo(), p.prNumber()
	pr := map[string]any{"id": fmt.Sprintf("%s:%s#%d", host, repo, number), "host": host, "repo": repo, "number": number, "title": p.text(), "url": "https://" + host, "author": p.one("me", "you"),
		"role": p.one("author", "reviewer"), "state": p.one("waiting", "working"), "reason": p.one("", "review_needed"), "muted": p.Intn(4) == 0, "approved_by_me": p.Intn(4) == 0,
		"details_fetched": p.flip(), "comment_count": p.Intn(4), "head_sha": p.one("", "s1", "s2"), "ci_status": p.one("", "pending", "success", "failure")}
	if p.flip() {
		pr["details_fetched_at"], pr["mergeable"], pr["mergeable_state"], pr["review_status"] = "2025-01-01T00:00:00Z", p.flip(), p.one("", "clean"), "approved"
	}
	if p.flip() {
		pr["heat_state"], pr["last_heat_activity_at"], pr["head_branch"] = p.one("hot", "warm", "cold"), "2025-01-01T00:00:00Z", "b"
	}
	if p.Intn(4) == 0 {
		pr["merge_queue_state"], pr["merge_queue_position"] = "queued", p.Intn(3)
	}
	if p.Intn(6) == 0 {
		pr["id"], pr["host"] = fmt.Sprintf("%s#%d", repo, number), ""
	}
	return pr
}

// polled are of one host at most, because Go saves those of several in the random order of a map.
func (p picker) polled() map[string]any {
	host, found, seen := p.prHost(), []any{}, map[any]bool{}
	for _, each := range p.some(4, func() any { return p.pr(host) }) {
		pr := each.(map[string]any)
		number := fmt.Sprint(pr["repo"], pr["number"])
		if pr["host"] != "" && !seen[number] {
			seen[number] = true
			found = append(found, pr)
		}
	}
	return map[string]any{host: found, "none.example.com": []any{}}
}

func (p picker) movedHome() []any {
	moved := map[string]any{"Home": thisMachine, "Target": p.one("box", "box", "box", "nobody"), "HomeTransport": p.one("ssh", "ssh", "reverse", "x"), "HomeDial": p.text(), "HomeHostKey": p.one("", "key"), "HomeDaemonID": "d",
		"Remaps": []any{map[string]any{"from": "/notes", "to": p.one("/n", "/N <1>"), "profiles": []string{"profile-work"}}}, "TargetStream": p.one("", "-1", "-2"), "HomeDir": p.one("", "/notes")}
	return []any{moved, "{folder}/snapshot.db", p.one("", "{folder}/home.db", "{folder}/nothing.db"), p.one("", "{folder}/mirror.db"), "{folder}/moved.db", ""}
}

func init() {
	for _, op := range []string{"Snapshot", "BuildMovedHome", "BuildMovedOutpost", "ReplacePRsOfHosts", "ForgetPRsOfHostsOtherThan"} {
		seldom[op] = true
	}
	madeUpStoreSeeds = append(madeUpStoreSeeds, storeplay.Seed{File: "snapshot", SQL: `CREATE TABLE schema_migrations (version INTEGER PRIMARY KEY); INSERT INTO schema_migrations VALUES (3)`})
	folder, err := os.Getwd()
	if err != nil {
		panic(err)
	}
	spec := `{"api_version":"1","name":"n","trigger":{"type":"manual"},"prompt":"p","location":{"type":"path","path":"~/a","repository_sources":{"default":{"type":"path","path":"/notes"},"overrides":{"o/a":{"type":"path","path":"/x"}}}}}`
	for _, sql := range []string{
		`INSERT INTO repos VALUES ('o/muted', 1, 0)`,
		`INSERT INTO recent_locations (profile_id, host, path, last_seen, use_count, repo_root) VALUES
			('profile-work', 'box', '/usr', '2025-01-01T00:00:00Z', 3, '/r'), ('profile-work', 'box', '/a', '2025-01-01T00:00:00Z', 1, NULL), ('profile-work', 'box', '/b', '2025-01-01T00:00:00Z', 1, NULL),
			('profile-work', '` + thisMachine + `', '/', '2025-01-03T00:00:00Z', 2, '/old'), ('profile-work', '` + thisMachine + `', '/usr', '2025-01-01T00:00:00Z', 5, NULL), ('profile-work', '` + thisMachine + `', '` + folder + `', '2025-01-02T00:00:00Z', 2, NULL)`,
		`INSERT INTO document_collections (id, namespace, collection, fields_json, updated_at) VALUES (900, 'core/crew', 'members', '[]', '')`,
		`CREATE TABLE doc_900 (id TEXT PRIMARY KEY, body TEXT NOT NULL, rev INTEGER NOT NULL, created_at TEXT NOT NULL, updated_at TEXT NOT NULL)`,
		`INSERT INTO doc_900 VALUES ('keel', '{"id":"keel","home_dir":"/notes/keel","awareness_dirs":["/notes"]}', 1, '', '')`,
		`INSERT INTO automation_definitions (name, enabled, revision, spec_json, created_at, updated_at, profile_id) VALUES ('one', 1, 1, '` + spec + `', '', '', 'profile-work')`,
		`INSERT INTO automation_definition_versions (definition_id, revision, spec_json, saved_at) SELECT id, 1, spec_json, '' FROM automation_definitions WHERE id NOT IN (SELECT definition_id FROM automation_definition_versions)`,
		`INSERT INTO notebook_folders (id, folder_key, root_path, created_at) VALUES ('n-1', 'k-1', '/notes', '')`,
		`INSERT INTO sessions (id, user_label, directory, launch_intent, command_terminal, host) VALUES ('runs', '', '', '{"command":{"outpost_id":"box"}}', 1, 'box')`,
		`INSERT INTO session_pull_requests (session_id, pr_id, repository, number, url, created_at, state, head_sha, head_branch) VALUES ('here', 'p-1', 'o/a', 1, 'u1', '', 'merged', 'sha', 'one')`,
	} {
		madeUpStoreSeeds = append(madeUpStoreSeeds, storeplay.Seed{File: "home", SQL: sql})
	}

	for _, host := range []string{"github.com", "git.example.com"} {
		for _, repo := range []string{"o/a", "o/b", "o/muted"} {
			for number := 1; number <= 2; number++ {
				madeUpStoreSeeds = append(madeUpStoreSeeds, storeplay.Seed{File: "home", SQL: fmt.Sprintf(`INSERT INTO prs (id, host, repo, number, title, url, author, role, state, reason) VALUES ('%[1]s:%[2]s#%[3]d', '%[1]s', '%[2]s', %[3]d, 'seeded', '', 'me', 'author', 'waiting', '')`, host, repo, number)})
			}
		}
	}

	repo := func(p picker) []any { return []any{p.checkoutRepo()} }
	prRepo := func(p picker) []any { return []any{p.one("o/a", "o/b")} }
	prID := func(p picker) []any { return []any{p.prID()} }
	fileUse := func(p picker) []any { return []any{p.fileUse()} }
	maps.Copy(madeUpCalls, map[string]func(p picker) []any{
		"AddWorktree":                   func(p picker) []any { return append([]any{p.givenWorktree()}, p.facts()...) },
		"GetWorktree":                   func(p picker) []any { return []any{p.worktreePath()} },
		"RemoveWorktree":                func(p picker) []any { return append([]any{p.worktreePath()}, p.facts()...) },
		"ListWorktreesByRepo":           repo,
		"ListWorktrees":                 nothing,
		"MonitorWorktreeRepository":     repo,
		"ForgetWorktreeRepository":      repo,
		"DiscardForgottenWorktreePins":  repo,
		"MonitoredWorktreeRepositories": nothing,
		"ApplyWorktreeInventory": func(p picker) []any {
			return []any{p.worktreePath(), p.branch(), p.text(), p.flip(), p.flip()}
		},
		"RecordWorktreeObservation": func(p picker) []any {
			seen := map[string]any{"Branch": p.branch(), "HeadSHA": p.text(), "Detached": p.flip(), "Dirty": p.flip(), "DirtyFiles": p.Intn(3), "Stashes": p.Intn(3), "Unpushed": p.Intn(3), "MergedSignal": p.one("", "tree"), "Prunable": p.flip()}
			if p.flip() {
				seen["LastActivityAt"] = "2025-01-01T05:30:00+05:30"
			}
			return []any{p.worktreePath(), seen, p.at()}
		},
		"RecordWorktreeRefreshError": func(p picker) []any { return []any{p.worktreePath(), p.text()} },
		"SetWorktreeSweep": func(p picker) []any {
			return []any{p.worktreePath(), p.one("scheduled", "pinned", ""), p.text(), p.moment()}
		},
		"SetWorktreePin": func(p picker) []any { return []any{p.worktreePath(), p.flip(), p.at()} },
		"AppendWorktreeSweepLog": func(p picker) []any {
			return []any{map[string]any{"id": p.one("e1", "e2", "e3", "e4"), "path": p.worktreePath(), "main_repo": p.checkoutRepo(), "branch": p.branch(), "action": "removed", "reason": p.text(), "at": p.moment()}, p.at()}
		},
		"WorktreeSweepLog":         func(p picker) []any { return []any{p.one("", "/r1", "/r2"), p.Intn(5)} },
		"SetRepoIntegrationBranch": func(p picker) []any { return []any{p.checkoutRepo(), p.branch(), p.text(), p.at()} },
		"RepoIntegrationBranch":    repo,
		"RecordRepoMergedBranches": func(p picker) []any {
			return []any{p.checkoutRepo(), p.some(3, func() any {
				return map[string]any{"branch": p.branch(), "merged_at": p.text(), "number": p.Intn(3), "url": p.text(), "head_sha": p.text()}
			}), p.at()}
		},
		"RepoMergedBranches":               repo,
		"MergedSessionPullRequestBranches": nothing,

		"BeginSavingCheckout": func(p picker) []any { return []any{p.savedCheckout(), p.at()} },
		"RecordSavedCheckout": func(p picker) []any { return []any{p.savedCheckout(), p.at()} },
		"MoveSavedCheckout": func(p picker) []any {
			return []any{p.generation(), p.phase(), p.phase(), p.text(), p.at()}
		},
		"NoteSavedCheckoutFailure": func(p picker) []any { return []any{p.generation(), p.text(), p.at()} },
		"ForgetSavedCheckout":      func(p picker) []any { return []any{p.generation()} },
		"SetSavedCheckoutOwner":    func(p picker) []any { return []any{p.generation(), p.one("profile-work", ""), p.at()} },
		"MarkSavedCheckoutRemoved": func(p picker) []any { return []any{p.generation(), p.at()} },
		"SavedCheckoutsFor":        func(p picker) []any { return []any{p.checkoutRepo(), p.worktreePath(), p.branch()} },
		"UnsettledSavedCheckouts":  nothing,
		"SavedCheckouts":           func(p picker) []any { return []any{p.one("", "/r1", "/r2")} },

		"RecordFileActivity":  fileUse,
		"CatchUpFileActivity": fileUse,
		"GetRecentFiles":      func(p picker) []any { return []any{p.one("profile-work", "profile-work", "")} },
		"DeleteFileActivity": func(p picker) []any {
			return append([]any{p.one("profile-work", ""), p.one("box", thisMachine)}, p.some(2, func() any { return p.one("/f/1", "/f/2") })...)
		},

		// What is seen now goes to a profile of its own: whether two calls are in one second would order the answers.
		"UpsertRecentLocation": func(p picker) []any {
			if p.flip() {
				return []any{"profile-other", thisMachine, folder, "/ignored"}
			}
			return []any{p.one("profile-other", ""), "box", p.one("/usr", "/a"), p.one("", "/r")}
		},
		"GetRecentLocations":    func(p picker) []any { return []any{p.one("profile-work", "profile-work", ""), p.Intn(8), p.flip()} },
		"GetAllRecentLocations": func(p picker) []any { return []any{p.Intn(5), true} },

		"SaveAdapterTerminal":        func(p picker) []any { return []any{p.one("t-1", "t-2", "t-3"), p.session()} },
		"DeleteAdapterTerminal":      func(p picker) []any { return []any{p.one("t-1", "t-2", "t-3")} },
		"AdapterTerminalOwner":       func(p picker) []any { return []any{p.one("t-1", "t-2", "t-3")} },
		"AdapterTerminals":           nothing,
		"UnfinishedOutpostTerminals": func(p picker) []any { return []any{p.one("box", "nobody")} },

		"ReplacePRsOfHosts": func(p picker) []any { return []any{p.polled()} },
		"ForgetPRsOfHostsOtherThan": func(p picker) []any {
			return []any{map[string]any{"github.com": p.Intn(8) > 0, "git.example.com": p.Intn(8) > 0}}
		},
		"AddPR":   func(p picker) []any { return []any{p.pr(p.prHost())} },
		"ListPRs": func(p picker) []any { return []any{p.one("", "waiting", "working")} },
		"GetPR":   prID, "ToggleMutePR": prID, "MarkPRVisited": prID, "MarkPRApproved": prID, "SetPRHot": prID,
		// Only of the repository that stays muted: whether another is to be looked at again would depend on the seconds
		// that passed since.
		"UpdatePRDetails": func(p picker) []any {
			var mergeable any
			if p.flip() {
				mergeable = p.flip()
			}
			return []any{fmt.Sprintf("%s:o/muted#%d", p.prHost(), p.prNumber()), mergeable, p.one("", "clean"), p.one("pending", "success"), p.one("", "approved"), p.one("", "s1", "s2"), p.one("", "b")}
		},
		"ListPRsByRepo":              prRepo,
		"ListPRsByRepoHost":          func(p picker) []any { return []any{p.prRepo(), p.prHost()} },
		"GetPRsNeedingDetailRefresh": nothing,
		"DecayHeatStates":            nothing,
		"GetRepoState":               prRepo,
		"ToggleMuteRepo":             prRepo,
		"SetRepoCollapsed":           func(p picker) []any { return []any{p.prRepo(), p.flip()} },
		"ListRepoStates":             nothing,
		"ToggleMuteAuthor":           func(p picker) []any { return []any{p.one("me", "you", "bot")} },
		"ListAuthorStates":           nothing,

		"HomeBoundPaths": nothing,
		"ExpandFromHome": func(p picker) []any { return []any{p.one("~", "~/a/../b", "/a", "~b", ""), p.one("", "/home/me")} },
		"FollowNotebook": func(p picker) []any {
			return []any{p.one("/a", "/a/b", "/ab", "/a/../b", "a", "/b/c"), p.some(2, func() any { return map[string]any{"from": p.one("/a", "/b", "/"), "to": "/new"} })}
		},
		"Snapshot":       func(p picker) []any { return []any{"{folder}/snapshot.db"} },
		"BuildMovedHome": picker.movedHome,
		"BuildMovedOutpost": func(p picker) []any {
			return []any{"{folder}/snapshot.db", "{folder}/outpost.db", p.home(), p.one("box", thisMachine)}
		},
		"Rows": func(p picker) []any {
			return []any{p.one("home.prs", "home.file_activity", "machine.worktrees", "machine.saved_checkouts")}
		},
	})
}
