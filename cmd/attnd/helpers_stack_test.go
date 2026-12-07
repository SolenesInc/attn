package main_test

import (
	"bytes"
	"encoding/json"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"reflect"
	"regexp"
	"strings"
	"testing"
	"time"

	"github.com/google/uuid"
	"github.com/victorarias/attn/internal/analytics"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func refused(t *testing.T, got testworld.Result, code int, want string) {
	t.Helper()
	if got.Code != code || !strings.Contains(got.Stderr, want) || got.Stdout != "" {
		t.Errorf("exited %d with stdout %q and stderr:\n%s\nwant %d and %q", got.Code, got.Stdout, got.Stderr, code, want)
	}
}

type argvRefusal struct {
	args    []string
	session string
	want    string
}

func requireRefusals(t *testing.T, s *testworld.Stack, rows []argvRefusal) {
	t.Helper()
	for _, row := range rows {
		prefix := strings.Join(row.args[:2], " ") + ": "
		refused := s.Run(testworld.Invocation{Args: row.args, Session: row.session})
		if refused.Code != 2 || !strings.HasPrefix(refused.Stderr, prefix) || !strings.Contains(refused.Stderr, row.want) {
			t.Errorf("attn %q exited %d with stderr %q, want a refusal naming %q", row.args, refused.Code, refused.Stderr, row.want)
		}
	}
}

func register(t *testing.T, s *testworld.Stack, id, label string) {
	t.Helper()
	if err := s.InjectSession(id, label, s.Path(label), "claude"); err != nil {
		t.Fatalf("register %s: %v", id, err)
	}
}

func requireFailure(t *testing.T, got testworld.Result, prefix string, want ...string) {
	t.Helper()
	if got.Code != 1 || got.Stdout != "" || !strings.HasPrefix(got.Stderr, prefix) {
		t.Errorf("exited %d with stdout %q and stderr %q, want exit 1, no stdout and %q", got.Code, got.Stdout, got.Stderr, prefix)
	}
	requireLines(t, prefix, got.Stderr, want...)
}

func requireScreen(t *testing.T, peek, heading, want string) {
	t.Helper()
	_, screen, found := strings.Cut(peek, "\n"+heading+" (")
	if !found || !strings.Contains(screen, want) || strings.Contains(peek, "screen unavailable") {
		t.Errorf("peek does not show %q under %q:\n%s", want, heading, peek)
	}
}

func cliRecords(t *testing.T, app *testworld.Peer) []analytics.Record {
	t.Helper()
	id := uuid.NewString()
	listed := testworld.Request(app, protocol.ListAnalyticsRecordsMessage{Cmd: protocol.CmdListAnalyticsRecords, RequestID: protocol.Ptr(id), Limit: 100, Stream: protocol.Ptr("cli")},
		protocol.EventListAnalyticsRecordsResult, func(r protocol.ListAnalyticsRecordsResultMessage) bool { return r.RequestID == id })
	var records []analytics.Record
	for _, row := range listed.Records {
		var record analytics.Record
		if err := json.Unmarshal([]byte(row.Record), &record); err != nil {
			t.Fatal(err)
		}
		records = append(records, record)
	}
	return records
}

func requireSameJSONNumbers(t *testing.T, agent *fakeagent.Run, occurrence, want string) {
	t.Helper()
	if prompt := agent.Prompted(); !strings.Contains(prompt, occurrence) {
		t.Fatalf("the agent was prompted with %q, want it pointed at %s", prompt, occurrence)
	}
	stored, err := os.ReadFile(occurrence)
	if err != nil {
		t.Fatal(err)
	}
	if !reflect.DeepEqual(numbersKept(t, stored), numbersKept(t, []byte(want))) {
		t.Fatalf("the agent's occurrence file holds %s, want %s", stored, want)
	}
}

func numbersKept(t *testing.T, raw []byte) any {
	t.Helper()
	decoder := json.NewDecoder(bytes.NewReader(raw))
	decoder.UseNumber()
	var value any
	if err := decoder.Decode(&value); err != nil {
		t.Fatalf("decode %s: %v", raw, err)
	}
	return value
}

func setSetting(t *testing.T, app *testworld.Peer, key, value string) {
	t.Helper()
	requestID := uuid.NewString()
	set := testworld.Request(app, protocol.SetSettingMessage{Cmd: protocol.CmdSetSetting, Key: key, Value: value, RequestID: protocol.Ptr(requestID)},
		protocol.EventSettingsUpdated, func(m protocol.SettingsUpdatedMessage) bool { return protocol.Deref(m.RequestID) == requestID })
	if !protocol.Deref(set.Success) {
		t.Fatalf("set %s=%s: %s", key, value, protocol.Deref(set.Error))
	}
}

type busLog struct {
	Earliest  int    `json:"earliest"`
	Head      int    `json:"head"`
	Rows      int    `json:"rows"`
	Bytes     int    `json:"bytes"`
	OldestAt  string `json:"oldest_at"`
	NewestAt  string `json:"newest_at"`
	Producers []struct {
		Name            string  `json:"name"`
		Events          int     `json:"events"`
		Bytes           int     `json:"bytes"`
		Subjects        int     `json:"subjects"`
		RecentPerHour   float64 `json:"recent_per_hour"`
		BaselinePerHour float64 `json:"baseline_per_hour"`
	} `json:"producers"`
	Consumers []struct {
		Name                string `json:"name"`
		Cursor              int    `json:"cursor"`
		Lag                 int    `json:"lag"`
		Enabled             bool   `json:"enabled"`
		HoldsRetentionFloor bool   `json:"holds_retention_floor"`
		PinAlarm            bool   `json:"pin_alarm"`
		PinnedBytes         int    `json:"pinned_bytes"`
	} `json:"consumers"`
	PinAlarmSeconds float64 `json:"pin_alarm_seconds"`
}

func readBusLog(t *testing.T, s *testworld.Stack, env ...string) busLog {
	t.Helper()
	var log busLog
	s.Run(testworld.Invocation{Args: []string{"bus", "status", "--json"}, Env: env}).JSON(t, &log)
	return log
}

func gitRepo(t *testing.T, dir string) {
	t.Helper()
	if err := os.MkdirAll(dir, 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(dir, "README.md"), []byte("shop\n"), 0o644); err != nil {
		t.Fatal(err)
	}
	for _, args := range [][]string{
		{"init", "-q", "-b", "main"},
		{"add", "README.md"},
		{"-c", "user.name=attn", "-c", "user.email=attn@example.invalid", "commit", "-q", "-m", "start"},
	} {
		cmd := exec.Command("git", args...)
		cmd.Dir = dir
		if out, err := cmd.CombinedOutput(); err != nil {
			t.Fatalf("git %s: %v: %s", strings.Join(args, " "), err, out)
		}
	}
}

func saveDelegationPreferences(t *testing.T, app *testworld.Peer, preferences protocol.DelegationPreferences) {
	t.Helper()
	id := uuid.NewString()
	saved := testworld.Request(app, protocol.DelegationPreferencesSaveMessage{Cmd: protocol.CmdDelegationPreferencesSave, RequestID: id, Preferences: preferences},
		protocol.EventDelegationPreferencesResult, func(m protocol.DelegationPreferencesResultMessage) bool { return m.RequestID == id })
	if !saved.Success {
		t.Fatalf("saving delegation preferences: %s", protocol.Deref(saved.Error))
	}
}

type delegated struct {
	Agent     string `json:"agent"`
	Branch    string `json:"branch"`
	Checkout  string `json:"checkout"`
	Directory string `json:"directory"`
	Effort    string `json:"effort"`
	Model     string `json:"model"`
	SeedID    string `json:"seed_id"`
	SessionID string `json:"session_id"`
}

type ghComment struct {
	id, author, body string
	at               time.Time
}

func feedbackJSON(comments ...ghComment) string {
	nodes := make([]map[string]any, 0, len(comments))
	for _, c := range comments {
		nodes = append(nodes, map[string]any{"id": c.id, "bodyText": c.body, "createdAt": c.at.UTC().Format(time.RFC3339), "author": map[string]string{"login": c.author}, "viewerDidAuthor": true})
	}
	body, _ := json.Marshal(map[string]any{"data": map[string]any{"repository": map[string]any{"pullRequest": map[string]any{
		"comments": map[string]any{"nodes": nodes}, "reviews": map[string]any{"nodes": []any{}}, "reviewThreads": map[string]any{"nodes": []any{}},
	}}}})
	return string(body)
}

func serveForgeAt(t *testing.T, s *testworld.Stack, forge string, repos ...string) {
	t.Helper()
	git := func(dir string, args ...string) {
		t.Helper()
		cmd := exec.Command("git", append([]string{"-c", "user.name=attn", "-c", "user.email=attn@example.invalid"}, args...)...)
		cmd.Dir = dir
		if out, err := cmd.CombinedOutput(); err != nil {
			t.Fatalf("git %s: %v: %s", strings.Join(args, " "), err, out)
		}
	}
	for _, repo := range repos {
		work := s.Path("forge-work", repo)
		gitRepo(t, work)
		bare := filepath.Join(forge, repo+".git")
		git(work, "init", "-q", "--bare", "-b", "main", bare)
		git(work, "push", "-q", bare, "main")
	}
	config := s.Path("gitconfig")
	rewrite := fmt.Sprintf("[url \"file://%s/\"]\n\tinsteadOf = https://example.test/\n", forge)
	if err := os.WriteFile(config, []byte(rewrite), 0o644); err != nil {
		t.Fatal(err)
	}
	s.Vars = append(s.Vars, "GIT_CONFIG_GLOBAL="+config, "LC_ALL=C")
}

func rowOf(table, session string) string {
	for _, line := range strings.Split(table, "\n") {
		if strings.HasPrefix(line, shortID(session)) {
			return line
		}
	}
	return ""
}

var ventRecorded = regexp.MustCompile(`^vent (v-[0-9a-z]{6}) recorded\. Keep working; nobody replies to vents\.\n$`)

func turnOnAnalytics(t *testing.T, app *testworld.Peer) {
	t.Helper()
	turnOn(t, app, "analytics.enabled")
}

func turnOn(t *testing.T, app *testworld.Peer, key string) {
	t.Helper()
	enabled := testworld.Request(app, protocol.SetSettingMessage{Cmd: protocol.CmdSetSetting, Key: key, Value: "true", RequestID: protocol.Ptr(key)},
		protocol.EventSettingsUpdated, func(m protocol.SettingsUpdatedMessage) bool { return protocol.Deref(m.RequestID) == key })
	if !protocol.Deref(enabled.Success) {
		t.Fatalf("turn %s on: %s", key, protocol.Deref(enabled.Error))
	}
}
