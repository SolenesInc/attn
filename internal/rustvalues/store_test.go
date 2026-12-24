package rustvalues

import (
	"os"
	"slices"
	"testing"

	"github.com/victorarias/attn/internal/storeplay"
)

type scene struct {
	Name  string             `json:"name"`
	Seeds []storeplay.Seed   `json:"seeds"`
	Calls []storeplay.Played `json:"calls"`
	Rows  storeplay.Rows     `json:"rows"`
}

const schemaImage = "../store/schema.sqlite.gz"

func aScene(t *testing.T, name string, seeds []storeplay.Seed, calls ...storeplay.Call) scene {
	t.Helper()
	dir := t.TempDir()
	if err := storeplay.NewFolder(dir, schemaImage, seeds); err != nil {
		t.Fatalf("%s: %v", name, err)
	}
	world, err := storeplay.Open(dir)
	if err != nil {
		t.Fatalf("%s: %v", name, err)
	}
	played := scene{Name: name, Seeds: seeds}
	for _, call := range calls {
		played.Calls = append(played.Calls, world.Play(call))
	}
	if err := world.Close(); err != nil {
		t.Fatalf("%s: %v", name, err)
	}
	if played.Rows, err = world.Changed(); err != nil {
		t.Fatalf("%s: %v", name, err)
	}
	return played
}

// matchesScenes compares the scenes of one group of the store's files with those that the crate replays.
func matchesScenes(t *testing.T, group string, scenes ...scene) {
	t.Helper()
	Matches(t, "../../rust/attn-store/testdata/store_"+group+".json", map[string]any{"scenes": scenes})
}

func inHome(statements ...string) []storeplay.Seed {
	var seeds []storeplay.Seed
	for _, statement := range statements {
		seeds = append(seeds, storeplay.Seed{File: "home", SQL: statement})
	}
	return seeds
}

const (
	anOutpost   = `INSERT INTO machines (id, name, transport, destination, added_at) VALUES ('box', 'box', 'ssh', 'me@box', '2025-01-01T00:00:00Z')`
	workProfile = `INSERT INTO profiles SELECT 'profile-work', 'Work', position + 1, color, created_at FROM profiles`
)

type made map[string]any

func copied(table, key string, seq int, columns made) made {
	row := made{"table": table, "key": key, "seq": seq}
	if columns != nil {
		row["columns"] = columns
	}
	return row
}

func copiedSession(id string, seq int, more made) made {
	columns := made{"id": id, "user_label": "Copied " + id, "directory": "/srv/app", "agent": "claude", "host": "box", "priority": 1.0}
	for name, value := range more {
		columns[name] = value
	}
	return copied("sessions", id, seq, columns)
}

func TestTheStoreAnswersAsRustsTestsSay(t *testing.T) {
	do := storeplay.Do
	dir := t.TempDir()
	if err := storeplay.NewFolder(dir, schemaImage, nil); err != nil {
		t.Fatal(err)
	}
	world, err := storeplay.Open(dir)
	if err != nil {
		t.Fatal(err)
	}
	world.Play(do("ApplyCopy", "", []made{}))
	if err := world.Close(); err != nil {
		t.Fatal(err)
	}
	machine, err := storeplay.Statements(dir, "machine", "schema_migrations", "machine_identity")
	if err != nil {
		t.Fatal(err)
	}
	mirror, err := storeplay.Statements(dir, "mirror", "schema_migrations")
	if err != nil {
		t.Fatal(err)
	}
	if _, err := os.Stat("../../rust/attn-store/testdata"); err != nil {
		t.Fatal(err)
	}
	Matches(t, "../../rust/attn-store/testdata/store.json", map[string]any{"machine": storeplay.Same(machine), "mirror": storeplay.Same(mirror), "scenes": storeScenes(t)})
}

func storeScenes(t *testing.T) []scene {
	do := storeplay.Do
	fact := func(name string) made { return made{"name": name, "subject": "theme", "payload": `{"n":1}`} }
	sessions := inHome(anOutpost,
		`INSERT INTO sessions (id, user_label, directory, agent, profile_id, host) VALUES
			('here', 'Here <1>', '/srv', 'claude', 'profile-00000000-0000-0000-0000-000000000000', '00000000-0000-0000-0000-000000000000'),
			('there', 'There', '/srv', 'codex', 'profile-work', 'box'),
			('there2', 'There 2', '/srv', 'codex', 'profile-work', 'box')`,
		`INSERT INTO sessions (id, user_label, directory, agent, host, closed_at) VALUES ('gone', 'Gone', '/srv', 'claude', 'box', '2025-01-02T00:00:00Z')`,
		`INSERT INTO terminal_bindings (terminal_id, session_id) VALUES ('t-there', 'there'), ('t-here', 'here'), ('t-gone', 'gone')`,
		`INSERT INTO desktop_panes (pane_id, desktop_id, kind, session_id, created_at, updated_at, runtime_id) VALUES ('p-1', 'd', 'terminal', 'here', '2025-01-03T00:00:00Z', '', 't-here'), ('p-2', 'd', 'terminal', 'there', '2025-01-02T00:00:00Z', '', 't-there')`,
		`INSERT INTO approval_rules VALUES ('rule', 'profile-work', 'Bash', 'ls', 'always', 'there', '2025-01-01T00:00:00Z')`,
	)
	cost := func(tokens int) made {
		spent := made{"input_tokens": tokens, "output_tokens": 2, "reported_cost_usd": 0.25}
		return made{"initialized": true, "sources": made{
			"main": made{"root": true, "initialized": true, "cursor": "c-1", "ledger": made{"agent|claude-<x>": spent, "agent|other|fast": made{"output_tokens": 1}},
				"observations": made{"m-1": made{"observation_id": "m-1", "model": "claude-<x>", "usage": spent}}, "finalized": []string{"m-0"}},
			"side": made{"usage_unavailable": tokens > 1, "ledger": made{"guardian|claude-<x>": spent, "agent|claude-<x>": spent}}}}
	}
	everyCopy := []made{
		copiedSession("one", 5, nil), copiedSession("two", 5, made{"command_terminal": true, "a_later_column": "x"}),
		copied("terminal_bindings", "t-one", 0, made{"terminal_id": "t-one", "session_id": "one"}),
		copied("settings", "theme", 0, made{"key": "theme", "value": "dark"}),
		copied("settings", "analytics.subject_secret", 0, made{"key": "analytics.subject_secret", "value": "s"}),
		copied("approval_rules", "r", 0, made{"id": "r", "profile_id": "profile-work", "tool": "Bash", "pattern": "ls <x>", "scope": "always", "made_in": "one", "made_at": "2025-01-01T00:00:00Z"}),
	}
	return []scene{
		aScene(t, "settings of the home and the machine", nil,
			do("SetSettingChecked", "theme", "dark", fact("setting.changed")), do("GetSetting", "theme"), do("Home.GetSetting", "theme"),
			do("SetSettingChecked", "projects_directory", "/srv <x>", fact("setting.changed"), fact("setting.again")), do("GetSetting", "projects_directory"),
			do("Home.SetSettingChecked", "other", "1"), do("Home.AllSettings"), do("Machine.AllSettings"), do("GetAllSettings"),
			do("Machine.GetSetting", "projects_directory"), do("Machine.GetSetting", "nothing"), do("Machine.SetSetting", "one", "1"), do("Machine.DeleteSetting", "one"), do("Machine.SetSetting", "two", "2"),
			do("DeleteSetting", "theme"), do("DeleteSetting", "projects_directory"), do("DeleteSetting", "nothing"), do("GetAllSettings"), do("Reopen"), do("GetAllSettings"), do("MachineID")),
		aScene(t, "a fenced home", inHome(`INSERT INTO outpost_outbox (host, tbl, key) VALUES ('box', 'settings', 'x')`),
			do("Home.Fenced"), do("Home.Fence"), do("Home.Fenced"), do("SetSettingChecked", "theme", "dark"), do("GetSetting", "theme"),
			do("SetSettingChecked", "projects_directory", "/srv"), do("AckOutbox", []int{1}), do("Lift"), do("Home.Fenced"), do("SetSettingChecked", "theme", "dark"), do("GetSetting", "theme")),
		aScene(t, "github hosts", nil, do("Home.RememberGitHubHost", "github.com"), do("Home.RememberGitHubHost", "github.com"), do("Home.IsGitHubHost", "github.com"), do("Home.IsGitHubHost", "example.com")),
		aScene(t, "what an outpost is sent", sessions,
			do("OutboxBatch", "box", 1<<20), do("OutboxBatch", "box", 10), do("OutboxBatch", "box", 900), do("OutboxBatch", "nobody", 10),
			do("SetSettingChecked", "theme", "dark"), do("SetSettingChecked", "projects_directory", "/srv"), do("OutboxBatch", "box", 1<<20),
			do("AckOutbox", []int{1, 2, 3}), do("AckOutbox", []int{}), do("OutboxBatch", "box", 1<<20), do("RequeueOutpostCopy", "box"), do("OutboxBatch", "box", 1<<20),
			do("SessionCopy", "there"), do("SessionCopy", "gone"), do("SessionCopy", "nobody"), do("LaunchCopy", "there", "t-new"), do("LaunchCopy", "there", ""),
			do("SessionHost", "here"), do("SessionHost", "there"), do("SessionHost", "gone"), do("SessionHost", "nobody"),
			do("OnTerminalBindings", nil)),
		aScene(t, "copies of a home", slices.Concat(sessions, inHome(`INSERT INTO analytics_builds VALUES (1, 'b')`, `INSERT INTO analytics_outbox (stream, seq, at, record) VALUES ('s', 1, '2025-01-01T00:00:00Z', '{}')`)),
			do("Mirror.Active"), do("OnTerminalBindings", nil), do("ApplyCopy", "home-1", everyCopy), do("Mirror.Active"), do("Mirror.HomeID"),
			do("Mirror.HasSession", "one"), do("Mirror.HasRuntime", "one"), do("Mirror.HasSession", "here"), do("SessionHost", "one"), do("SessionHost", "here"),
			do("CopiedSetting", "theme", "home-1"), do("CopiedSetting", "theme", "home-2"), do("CopiedSetting", "theme", ""), do("CopiedSettings", "home-1"), do("CopiedSettings", "home-2"),
			do("SetSettingChecked", "theme", "light"), do("DeleteSetting", "theme"), do("GetSetting", "theme"),
			do("SetTurn", "one", "2025-02-01T10:00:00.5Z", "2025-02-01T09:00:00Z"), do("TurnStamps", "one"), do("SetSessionPriority", "one", false),
			do("ApplySessionCostSnapshot", "one", cost(1), true), do("ApplySessionCostSnapshot", "one", cost(2), false), do("SessionCost", "one"),
			do("ApplyCopy", "home-1", []made{copiedSession("one", 4, made{"user_label": "Older"}), copiedSession("two", 6, made{"user_label": "Newer"})}),
			do("ApplyCopy", "home-1", []made{copied("sessions", "one", 7, nil), copied("terminal_bindings", "t-one", 0, nil), copied("settings", "theme", 0, nil)}),
			do("SessionCost", "one"), do("TurnStamps", "one"), do("ApplyCopy", "home-1", []made{copiedSession("one", 6, nil)}), do("Mirror.HasSession", "one"),
			do("StartCopyOrder"), do("ApplyCopy", "home-1", []made{copiedSession("one", 1, nil)}), do("Mirror.HasSession", "one"),
			do("AdoptCopySource", "home-9", "home-2"), do("AdoptCopySource", "home-1", "home-2"), do("Mirror.HomeID"), do("Reopen"), do("Mirror.HomeID"), do("CopiedSettings", "home-2")),
		aScene(t, "copies that are refused", nil,
			do("ApplyCopy", "home-1", []made{copiedSession("one", 1, nil), copied("sessions", "two", 1, made{"id": "other"})}), do("Mirror.HasSession", "one"), do("Mirror.Active"),
			do("ApplyCopy", "home-1", []made{copied("sessions", "two", 1, made{"id": nil})}), do("ApplyCopy", "home-1", []made{copied("sessions", "two", 1, made{"user_label": "x"})}),
			do("ApplyCopy", "home-1", []made{copied("sessions", "two", 1, made{"id": 1.5})}),
			do("ApplyCopy", "home-1", []made{copied("sessions", "two", 1, made{"id": "two"})}),
			do("ApplyCopy", "home-1", []made{copied("settings", "projects_directory", 1, made{"key": "projects_directory", "value": "/srv"})}),
			do("ApplyCopy", "home-1", []made{copied("nothing \"x\"", "k", 1, nil)}),
			do("AdoptCopySource", "", "home-2")),
		aScene(t, "leaving a home", sessions, do("DropCopyNotFrom", "home-1"), do("OnTerminalBindings", nil), do("ApplyCopy", "home-1", everyCopy),
			do("ApplyCopy", "home-1", []made{copiedSession("two", 9, made{"closed_at": "2025-01-05T00:00:00Z"})}), do("SetTurn", "one", "2025-02-01T10:00:00Z", ""),
			do("DropCopyNotFrom", "home-1"), do("Mirror.HasSession", "one"), do("Mirror.HasSession", "two"), do("CopiedSettings", "home-1"),
			do("ApplySessionCostSnapshot", "one", cost(1), true),
			do("DropCopyNotFrom", ""), do("Mirror.Active"), do("Mirror.HasSession", "one"), do("SessionCost", "one"), do("SetSettingChecked", "theme", "light")),
		aScene(t, "turns", sessions,
			do("TurnStamps", "here"), do("SetTurn", "here", "2025-02-01T10:00:00.123456789Z", ""), do("TurnStamps", "here"), do("SetTurn", "here", "", "2025-02-01T10:00:00Z"), do("TurnStamps", "here"),
			do("SetTurn", "gone", "2025-02-01T10:00:00Z", ""), do("SetTurn", "nobody", "2025-02-01T10:00:00Z", ""), do("TurnStamps", "nobody"), do("SnoozedSessions"),
			do("SetSessionPriority", "here", true), do("SetSessionPriority", "gone", true), do("SetSessionPriority", "nobody", true)),
		aScene(t, "snoozed sessions", slices.Concat(sessions, inHome(`INSERT INTO session_runtime (session_id, turn_snoozed_until, turn_agent_at, turn_requested_at, turn_capture_at) VALUES
				('here', '2025-03-01T00:00:00.000000000Z', '2025-03-01T01:00:00Z', '2025-03-01T02:00:00Z', '2025-03-01T03:00:00Z'), ('there', 'not a time', '', '', ''), ('gone', '2025-03-01T00:00:00Z', '', '', '')`)),
			do("SnoozedSessions"), do("TurnStamps", "here"), do("TurnStamps", "there")),
		aScene(t, "costs", slices.Concat(sessions, inHome(`INSERT INTO session_runtime (session_id, session_cost_json) VALUES ('there2', 'not json')`)),
			do("SessionCost", "here"), do("SessionCost", "nobody"), do("SessionCost", "there2"), do("ApplySessionCostSnapshot", "gone", cost(1), true), do("SessionCost", "gone"),
			do("ApplySessionCostSnapshot", "here", cost(1), false), do("Rows", "home.session_runtime"), do("ApplySessionCostSnapshot", "here", cost(2), false), do("Rows", "home.session_runtime"),
			do("ApplySessionCostSnapshot", "here", cost(3), true), do("Rows", "home.session_runtime"), do("ApplySessionCostSnapshot", "here", cost(4), false), do("SessionCost", "here"), do("SessionMainLoopModel", "here"),
			do("SessionCostUsages", []string{"here", "there", "there2", "nobody", "gone"}), do("SessionCostUsages", []string{})),
	}
}
