package enginecompare_test

import (
	"encoding/json"
	"fmt"
	"maps"
	"math/rand"
	"os"
	"os/exec"
	"path/filepath"
	"regexp"
	"strings"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/storeplay"
)

const madeUpStoreCalls = 30000

type picker struct{ *rand.Rand }

func (p picker) one(from ...string) string { return from[p.Intn(len(from))] }

func (p picker) session() string {
	return p.one("here", "here2", "there", "there2", "gone", "copy1", "copy2", "copy3", "nobody")
}

func (p picker) home() string { return p.one("home-1", "home-1", "home-1", "home-2", "") }

func (p picker) setting() string {
	return p.one("theme", "other", "projects_directory", "analytics.cleared_at", "")
}

func (p picker) text() string {
	return p.one("", "dark", "a <b> & c", "é 日本 "+string(rune(0x2028)), "\"quoted\"", "line\nline")
}

func (p picker) flip() bool { return p.Intn(2) == 0 }

func (p picker) moment() string {
	if p.Intn(4) == 0 {
		return ""
	}
	return time.Date(2025, 1, 1, 0, 0, p.Intn(100), p.Intn(3)*123456789, time.UTC).Format(time.RFC3339Nano)
}

func (p picker) some(n int, make func() any) []any {
	out := []any{}
	for range p.Intn(n + 1) {
		out = append(out, make())
	}
	return out
}

func (p picker) facts() []any {
	return p.some(2, func() any {
		return map[string]any{"name": "setting.changed", "subject": p.setting(), "payload": `{"text":"a <b>"}`}
	})
}

func (p picker) usage() map[string]any {
	return map[string]any{"input_tokens": p.Intn(1000), "output_tokens": p.Intn(1000), "cache_read_input_tokens": p.Intn(1000), "reported_cost_usd": float64(p.Intn(100)) / 64}
}

func (p picker) checkpoint() map[string]any {
	sources := map[string]any{}
	for _, name := range []string{"main", "side <1>"} {
		if p.Intn(4) == 0 {
			continue
		}
		sources[name] = map[string]any{"root": name == "main", "initialized": p.flip(), "cursor": p.text(), "usage_unavailable": p.Intn(5) == 0, "measurement_incomplete": p.Intn(5) == 0,
			"ledger":       map[string]any{"agent|claude-a": p.usage(), "guardian|claude-b|fast": p.usage()},
			"observations": map[string]any{p.one("m-1", "m-2"): map[string]any{"observation_id": "m", "model": "claude-a", "usage": p.usage()}},
			"finalized":    []string{"m-0", "m-1"}}
	}
	return map[string]any{"initialized": p.flip(), "sources": sources}
}

func (p picker) copyRow() any {
	row := map[string]any{"seq": p.Intn(50)}
	table := p.one("sessions", "sessions", "sessions", "settings", "terminal_bindings", "approval_rules")
	if p.Intn(200) == 0 {
		table = "nothing"
	}
	var columns map[string]any
	key := p.one("copy1", "copy2", "copy3")
	switch table {
	case "sessions":
		columns = map[string]any{"id": key, "user_label": p.text(), "directory": "/srv", "agent": p.one("claude", "codex"), "host": "box", "profile_id": p.one("profile-work", ""),
			"priority": p.Intn(2), "context_window_cap": float64(p.Intn(3)) * 1000, "command_terminal": p.flip(), "of_a_later_build": 1, "closed_at": p.one("", "", "", "2025-01-02T00:00:00Z")}
	case "settings":
		key = p.one("theme", "other", "analytics.cleared_at", "analytics.subject_secret")
		if p.Intn(100) == 0 {
			key = "projects_directory"
		}
		columns = map[string]any{"key": key, "value": p.text()}
	case "terminal_bindings":
		key = p.one("t-1", "t-2")
		columns = map[string]any{"terminal_id": key, "session_id": p.one("copy1", "copy2")}
	case "approval_rules":
		key = p.one("r-1", "r-2")
		columns = map[string]any{"id": key, "profile_id": "profile-work", "tool": "Bash", "pattern": p.text(), "scope": p.one("always", "session"), "made_in": "copy1", "made_at": "2025-01-01T00:00:00Z"}
	}
	row["table"], row["key"] = table, key
	if p.Intn(5) > 0 {
		row["columns"] = columns
	}
	if p.Intn(100) == 0 {
		row["key"] = "another key"
	}
	return row
}

func nothing(picker) []any { return nil }

// madeUpCalls make up what each method of the store is given. A method that is converted gets a line here.
var madeUpCalls = map[string]func(p picker) []any{
	"Reopen":                  nothing,
	"MachineID":               nothing,
	"Home.Fence":              nothing,
	"Home.Fenced":             nothing,
	"Lift":                    nothing,
	"Home.GetSetting":         func(p picker) []any { return []any{p.setting()} },
	"Home.AllSettings":        nothing,
	"Home.SetSettingChecked":  func(p picker) []any { return append([]any{p.setting(), p.text()}, p.facts()...) },
	"Home.RememberGitHubHost": func(p picker) []any { return []any{p.one("github.com", "git.example.com")} },
	"Home.IsGitHubHost":       func(p picker) []any { return []any{p.one("github.com", "git.example.com", "")} },
	"Machine.GetSetting":      func(p picker) []any { return []any{p.setting()} },
	"Machine.SetSetting":      func(p picker) []any { return []any{p.one("projects_directory", "other"), p.text()} },
	"Machine.DeleteSetting":   func(p picker) []any { return []any{p.setting()} },
	"Machine.AllSettings":     nothing,
	"Mirror.Active":           nothing,
	"Mirror.HomeID":           nothing,
	"Mirror.HasSession":       func(p picker) []any { return []any{p.session()} },
	"Mirror.HasRuntime":       func(p picker) []any { return []any{p.session()} },
	"GetSetting":              func(p picker) []any { return []any{p.setting()} },
	"GetAllSettings":          nothing,
	"SetSettingChecked":       func(p picker) []any { return append([]any{p.setting(), p.text()}, p.facts()...) },
	"DeleteSetting":           func(p picker) []any { return []any{p.setting()} },
	"CopiedSetting":           func(p picker) []any { return []any{p.setting(), p.home()} },
	"CopiedSettings":          func(p picker) []any { return []any{p.home()} },
	"OutboxBatch":             func(p picker) []any { return []any{p.one("box", "box", "nobody"), 1 << p.Intn(14)} },
	"AckOutbox":               func(p picker) []any { return []any{p.some(3, func() any { return p.Intn(200) })} },
	"SessionCopy":             func(p picker) []any { return []any{p.session()} },
	"LaunchCopy":              func(p picker) []any { return []any{p.session(), p.one("t-9", "")} },
	"RequeueOutpostCopy":      func(p picker) []any { return []any{"box"} },
	"ApplyCopy":               func(p picker) []any { return []any{p.home(), p.some(5, p.copyRow)} },
	"StartCopyOrder":          nothing,
	"DropCopyNotFrom":         func(p picker) []any { return []any{p.home()} },
	"AdoptCopySource":         func(p picker) []any { return []any{p.home(), p.one("home-1", "home-2")} },
	"SessionHost":             func(p picker) []any { return []any{p.session()} },
	"OnTerminalBindings":      func(p picker) []any { return []any{nil} },
	"TurnStamps":              func(p picker) []any { return []any{p.session()} },
	"SetTurn":                 func(p picker) []any { return []any{p.session(), p.moment(), p.moment()} },
	"SetSessionPriority":      func(p picker) []any { return []any{p.session(), p.flip()} },
	"SnoozedSessions":         nothing,
	"SessionCost":             func(p picker) []any { return []any{p.session()} },
	"SessionCostCheckpoint":   func(p picker) []any { return []any{p.session()} },
	"SessionMainLoopModel":    func(p picker) []any { return []any{p.session()} },
	"SessionCostUsages":       func(p picker) []any { return []any{p.some(4, func() any { return p.session() })} },
	"ApplySessionCostSnapshot": func(p picker) []any {
		return []any{p.session(), p.checkpoint(), p.flip()}
	},
}

// seldom are the calls after which most others answer the same for long.
var seldom = map[string]bool{"Home.Fence": true, "Reopen": true, "DropCopyNotFrom": true, "AdoptCopySource": true}

func madeUpCall(p picker, ops []string) storeplay.Call {
	for {
		op := ops[p.Intn(len(ops))]
		if !seldom[op] || p.Intn(8) == 0 {
			return storeplay.Do(op, madeUpCalls[op](p)...)
		}
	}
}

var madeUpStoreSeeds = []storeplay.Seed{
	{File: "home", SQL: `INSERT INTO machines (id, name, transport, destination, added_at) VALUES ('box', 'box', 'ssh', 'me@box', '2025-01-01T00:00:00Z')`},
	{File: "home", SQL: `INSERT INTO profiles (id, name, current_desktop_id, last_used_at, created_at) VALUES ('profile-work', 'Work', '', '', '2025-01-01T00:00:00Z')`},
	{File: "home", SQL: `INSERT INTO sessions (id, user_label, directory, agent, profile_id, host, closed_at) VALUES
		('here', 'Here <1>', '/srv', 'claude', 'profile-00000000-0000-0000-0000-000000000000', '00000000-0000-0000-0000-000000000000', ''),
		('here2', 'Here 2', '/srv', 'claude', 'profile-work', '00000000-0000-0000-0000-000000000000', ''),
		('there', 'There', '/srv', 'codex', 'profile-work', 'box', ''), ('there2', 'There 2', '/srv', 'codex', 'profile-work', 'box', ''),
		('gone', 'Gone', '/srv', 'claude', 'profile-work', 'box', '2025-01-02T00:00:00Z')`},
	{File: "home", SQL: `INSERT INTO terminal_bindings (terminal_id, session_id) VALUES ('t-there', 'there'), ('t-here', 'here'), ('t-gone', 'gone')`},
	{File: "home", SQL: `INSERT INTO session_runtime (session_id, turn_snoozed_until, turn_opened_at) VALUES ('here2', '2025-03-01T00:00:00Z', '2025-02-01T00:00:00Z')`},
	{File: "home", SQL: `INSERT INTO approval_rules VALUES ('rule', 'profile-work', 'Bash', 'ls', 'always', 'there', '2025-01-01T00:00:00Z')`},
	{File: "home", SQL: `INSERT INTO analytics_outbox (stream, seq, at, record) VALUES ('s', 1, '2025-01-01T00:00:00Z', '{}')`},
}

func TestBothStoresAnswerTheSameCalls(t *testing.T) {
	work, answerCalls := setting(t, "ATTN_COMPARE_DIR"), setting(t, "ATTN_COMPARE_ANSWER_CALLS")
	dir, err := os.MkdirTemp(work, "calls-")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = os.RemoveAll(dir) })
	folder := func(name string) string {
		t.Helper()
		folder := filepath.Join(dir, name)
		if err := os.Mkdir(folder, 0o700); err != nil {
			t.Fatal(err)
		}
		if err := storeplay.NewFolder(folder, "../store/schema.sqlite.gz", madeUpStoreSeeds); err != nil {
			t.Fatal(err)
		}
		return folder
	}
	goFolder, rustFolder := folder("go"), folder("rust")
	world, err := storeplay.Open(goFolder)
	if err != nil {
		t.Fatal(err)
	}
	p := picker{rand.New(rand.NewSource(1))}
	requests, answers := keepIn(t, filepath.Join(dir, "requests.jsonl")), keepIn(t, filepath.Join(dir, "go-answers.jsonl"))
	ops := sortedKeys(madeUpCalls)
	play := func(call storeplay.Call) {
		requests.add(call)
		played := world.Play(call)
		answers.add(map[string]any{"answer": played.Answer, "heard": played.Heard})
	}
	opened := func() {
		for range 3 {
			play(storeplay.Do("ForProfile", madeUpCalls["ForProfile"](p)...))
		}
	}
	opened()
	for range madeUpStoreCalls {
		call := madeUpCall(p, ops)
		play(call)
		if call.Op == "Reopen" {
			opened()
		}
	}
	if err := world.Close(); err != nil {
		t.Fatal(err)
	}
	mirror, err := storeplay.Statements(goFolder, "mirror", "schema_migrations")
	if err != nil {
		t.Fatal(err)
	}
	asked, answered := requests.written(), filepath.Join(dir, "rust-answers.jsonl")
	command := exec.Command(answerCalls, rustFolder, asked, answered)
	statements, err := json.Marshal(mirror)
	if err != nil {
		t.Fatal(err)
	}
	command.Env = append(os.Environ(), "MIRROR_STATEMENTS="+string(statements), "TZ="+storeplay.ZoneOfRust)
	if out, err := command.CombinedOutput(); err != nil {
		t.Fatalf("answer_calls: %v: %s", err, out)
	}
	report := newReport(t, work)
	nextRequest, nextGo, nextRust := linesOf(t, asked), linesOf(t, answers.written()), linesOf(t, answered)
	for line := nextRequest(); line != ""; line = nextRequest() {
		var call storeplay.Call
		if err := json.Unmarshal([]byte(line), &call); err != nil {
			t.Fatal(err)
		}
		gos, rusts := decoded(nextGo()), decoded(nextRust())
		if call.Op == "OutboxBatch" {
			gos, rusts = sizeUnsaid(gos), sizeUnsaid(rusts)
		}
		if strings.HasSuffix(call.Op, "ResetHomeDesktop") {
			gos = heardOnce(gos)
		}
		report.compare(call.Op, json.RawMessage(line), gos, rusts)
	}
	left, right := rowsIn(t, goFolder), rowsIn(t, rustFolder)
	for _, table := range sortedKeys(left) {
		report.compare("rows of "+table, nil, left[table], right[table])
	}
	for _, table := range sortedKeys(right) {
		if _, both := left[table]; !both {
			report.compare("rows of "+table, nil, nil, right[table])
		}
	}
	report.finish()
}

func rowsIn(t *testing.T, folder string) storeplay.Rows {
	t.Helper()
	rows, err := storeplay.ReadRows(folder)
	if err != nil {
		t.Fatal(fmt.Errorf("%s: %w", folder, err))
	}
	return rows
}

// heardOnce leaves of what Go's reset of Home announced only its last step. Go takes four steps and announces each, also the
// first of a reset that it then refuses; Rust takes one, and a refused one announces nothing.
func heardOnce(played any) any {
	of := played.(map[string]any)
	heard, _ := of["heard"].([]any)
	if len(heard) == 0 {
		return played
	}
	once := maps.Clone(of)
	once["heard"] = heard[len(heard)-1:]
	if answer, isObject := of["answer"].(map[string]any); isObject && answer["error"] != nil {
		once["heard"] = nil
	}
	return once
}

var batchSize = regexp.MustCompile(`is \d+ bytes, over the`)

// sizeUnsaid leaves out how large a batch grew: the moments in it are written without their trailing zeros.
func sizeUnsaid(answer any) any {
	raw, err := json.Marshal(answer)
	if err != nil {
		panic(err)
	}
	return decoded(batchSize.ReplaceAllString(string(raw), "is some bytes, over the"))
}
